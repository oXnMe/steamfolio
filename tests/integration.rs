use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use steamfolio::categorizer::{
    audit_collection_quality, detect_non_game_kind, detect_nsfw, steam_collection_cmp,
    CategorizationEngine, SORTED_EMOJIS,
};
use steamfolio::enricher::{
    apply_achievements_payload, apply_ai_payload, apply_igdb_payload, apply_reviews_payload,
    apply_steamcmd_payload, apply_steamspy_payload, apply_store_browse_item, apply_store_payload,
    apply_wiki_payload, backfill_unresolved_tag_ids, clean_wiki_series_label,
    parse_pcgw_cargo_items, parse_populartags_json, parse_release_year, parse_wikidata_bindings,
};
use steamfolio::local_reader::{
    compute_shortcut_appid, discover_accounts, parse_cloud_collections, steam_id64_to_account_id,
    strip_windows_verbatim_prefix, LocalSteamReader,
};
use steamfolio::models::{AppConfig, CustomRule, GameRecord, SeriesAliasRule};
use steamfolio::service::SteamCateService;
use steamfolio::vdf_parser::{
    appinfo_v42_shard_index, ci_get_str, parse_appinfo_from_steam_dir, parse_packageinfo_vdf,
    parse_text_vdf,
};
use steamfolio::web::build_mcp_router;
use tempfile::TempDir;
use tower::ServiceExt;

enum MockVal {
    Obj(Vec<(&'static str, MockVal)>),
    Str(&'static str),
    Int(i32),
}

fn encode_bvdf(entries: &[(&str, MockVal)], string_table: Option<&mut Vec<String>>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut st_opt = string_table;
    for (k, v) in entries {
        let tb = match v {
            MockVal::Obj(_) => 0x00,
            MockVal::Str(_) => 0x01,
            MockVal::Int(_) => 0x02,
        };
        out.push(tb);
        if let Some(ref mut table) = st_opt {
            let idx = match table.iter().position(|s| s == k) {
                Some(i) => i,
                None => {
                    table.push((*k).to_string());
                    table.len() - 1
                }
            };
            out.extend_from_slice(&(idx as u32).to_le_bytes());
        } else {
            out.extend_from_slice(k.as_bytes());
            out.push(0);
        }
        match v {
            MockVal::Obj(children) => {
                let sub = match st_opt {
                    Some(ref mut table) => encode_bvdf(children, Some(table)),
                    None => encode_bvdf(children, None),
                };
                out.extend_from_slice(&sub);
            }
            MockVal::Str(s) => {
                out.extend_from_slice(s.as_bytes());
                out.push(0);
            }
            MockVal::Int(i) => {
                out.extend_from_slice(&i.to_le_bytes());
            }
        }
    }
    out.push(0x08);
    out
}

fn write_mock_appinfo_v29(path: &Path, apps: Vec<(u32, Vec<(&'static str, MockVal)>)>) {
    let mut string_table: Vec<String> = Vec::new();
    let mut entries_blob = Vec::new();

    for (aid, info) in apps {
        let root = vec![("appinfo", MockVal::Obj(info))];
        let vdf_bytes = encode_bvdf(&root, Some(&mut string_table));
        let mut payload = vec![0u8; 60]; // v28/v29 60-byte header
        payload.extend_from_slice(&vdf_bytes);
        entries_blob.extend_from_slice(&aid.to_le_bytes());
        entries_blob.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        entries_blob.extend_from_slice(&payload);
    }
    entries_blob.extend_from_slice(&0u32.to_le_bytes());

    let table_offset = (16 + entries_blob.len()) as i64;
    let mut table_blob = Vec::new();
    table_blob.extend_from_slice(&(string_table.len() as u32).to_le_bytes());
    for s in string_table {
        table_blob.extend_from_slice(s.as_bytes());
        table_blob.push(0);
    }

    let mut full = Vec::new();
    full.extend_from_slice(&0x07564429u32.to_le_bytes());
    full.extend_from_slice(&1u32.to_le_bytes());
    full.extend_from_slice(&table_offset.to_le_bytes());
    full.extend_from_slice(&entries_blob);
    full.extend_from_slice(&table_blob);

    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, full).unwrap();
}

fn create_mock_steam_dir(root: &Path) -> (String, u64) {
    let sid64 = "76561198000001234".to_string();
    let acc_id = steam_id64_to_account_id(&sid64).unwrap();
    let now_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;

    fs::create_dir_all(root.join("config")).unwrap();
    fs::write(
        root.join("config/loginusers.vdf"),
        format!(
            "\"users\"\n{{\n  \"{}\"\n  {{\n    \"AccountName\" \"testgamer\"\n    \"PersonaName\" \"TestGamer\"\n    \"MostRecent\" \"1\"\n    \"Timestamp\" \"1730000000\"\n  }}\n}}\n",
            sid64
        ),
    )
    .unwrap();

    let steamapps = root.join("steamapps");
    fs::create_dir_all(&steamapps).unwrap();
    fs::write(
        steamapps.join("libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n  \"0\"\n  {{\n    \"path\" \"{}\"\n    \"apps\"\n    {{\n      \"1145360\" \"100\"\n      \"292030\" \"200\"\n      \"999001\" \"300\"\n    }}\n  }}\n}}\n",
            root.display()
        ),
    )
    .unwrap();

    fs::write(
        steamapps.join("appmanifest_1145360.acf"),
        format!(
            "\"AppState\"\n{{\n  \"appid\" \"1145360\"\n  \"name\" \"Hades\"\n  \"installdir\" \"Hades\"\n  \"SizeOnDisk\" \"11000000000\"\n  \"LastOwner\" \"{}\"\n}}\n",
            sid64
        ),
    )
    .unwrap();

    // Family shared (different LastOwner)
    fs::write(
        steamapps.join("appmanifest_999001.acf"),
        "\"AppState\"\n{\n  \"appid\" \"999001\"\n  \"name\" \"Elden Ring\"\n  \"installdir\" \"ELDEN RING\"\n  \"LastOwner\" \"76561198999999999\"\n}\n",
    )
    .unwrap();

    let ud_cfg = root.join("userdata").join(acc_id.to_string()).join("config");
    fs::create_dir_all(ud_cfg.join("cloudstorage")).unwrap();
    fs::write(
        ud_cfg.join("localconfig.vdf"),
        format!(
            "\"UserLocalConfigStore\"\n{{\n  \"Software\"\n  {{\n    \"Valve\"\n    {{\n      \"Steam\"\n      {{\n        \"apps\"\n        {{\n          \"1145360\" {{ \"LastPlayed\" \"{}\" \"Playtime\" \"3200\" \"Playtime2wks\" \"180\" }}\n          \"292030\" {{ \"LastPlayed\" \"{}\" \"Playtime\" \"7200\" }}\n          \"431960\" {{ \"LastPlayed\" \"{}\" \"Playtime\" \"500\" }}\n        }}\n      }}\n    }}\n  }}\n}}\n",
            now_ts - 86400,
            now_ts - 400 * 86400,
            now_ts - 3600
        ),
    )
    .unwrap();

    let manual_val = json!({"id": "uc-manual1", "name": "My Favorites", "added": [1145360], "removed": []}).to_string();
    let hidden_val = json!({"id": "hidden", "added": [555000], "removed": []}).to_string();
    let cloud = json!([
        [
            "user-collections.uc-manual1",
            {
                "key": "user-collections.uc-manual1",
                "timestamp": 1700000000,
                "value": manual_val,
                "version": "3",
                "conflictResolutionMethod": "custom",
                "strMethodId": "union-collections"
            }
        ],
        [
            "user-collections.hidden",
            {
                "key": "user-collections.hidden",
                "timestamp": 1700000000,
                "value": hidden_val,
                "version": "1"
            }
        ]
    ]);
    fs::write(
        ud_cfg.join("cloudstorage/cloud-storage-namespace-1.json"),
        cloud.to_string(),
    )
    .unwrap();

    // Non-Steam shortcut
    let shortcut_bytes = encode_bvdf(
        &[(
            "shortcuts",
            MockVal::Obj(vec![(
                "0",
                MockVal::Obj(vec![
                    ("AppName", MockVal::Str("Genshin Impact")),
                    ("Exe", MockVal::Str("\"/Games/Genshin.exe\"")),
                    ("IsHidden", MockVal::Int(0)),
                    ("LastPlayTime", MockVal::Int((now_ts - 7200) as i32)),
                ]),
            )]),
        )],
        None,
    );
    fs::write(ud_cfg.join("shortcuts.vdf"), shortcut_bytes).unwrap();

    // appinfo.vdf v29 with string table
    write_mock_appinfo_v29(
        &root.join("appcache/appinfo.vdf"),
        vec![
            (
                1145360,
                vec![(
                    "common",
                    MockVal::Obj(vec![
                        ("name", MockVal::Str("Hades")),
                        ("name_localized", MockVal::Obj(vec![("schinese", MockVal::Str("哈迪斯"))])),
                        ("type", MockVal::Str("Game")),
                        ("oslist", MockVal::Str("windows,macos")),
                        ("controller_support", MockVal::Str("full")),
                        ("steam_deck_compatibility", MockVal::Obj(vec![("category", MockVal::Str("3"))])),
                        (
                            "supported_languages",
                            MockVal::Obj(vec![("schinese", MockVal::Obj(vec![("supported", MockVal::Str("1"))]))]),
                        ),
                        (
                            "store_tags",
                            MockVal::Obj(vec![
                                ("0", MockVal::Str("42804")),
                                ("1", MockVal::Str("1716")),
                                ("2", MockVal::Str("1646")),
                                ("3", MockVal::Str("4182")),
                            ]),
                        ),
                        ("review_percentage", MockVal::Str("98")),
                        ("metacritic_score", MockVal::Str("93")),
                        ("steam_release_date", MockVal::Str("1600300800")),
                        (
                            "associations",
                            MockVal::Obj(vec![(
                                "0",
                                MockVal::Obj(vec![
                                    ("type", MockVal::Str("developer")),
                                    ("name", MockVal::Str("Supergiant Games")),
                                ]),
                            )]),
                        ),
                        (
                            "category",
                            MockVal::Obj(vec![
                                ("category_2", MockVal::Str("1")),
                                ("category_28", MockVal::Str("1")),
                            ]),
                        ),
                    ]),
                )],
            ),
            (
                292030,
                vec![(
                    "common",
                    MockVal::Obj(vec![
                        ("name", MockVal::Str("The Witcher 3: Wild Hunt")),
                        ("name_localized", MockVal::Obj(vec![("schinese", MockVal::Str("巫师 3：狂猎"))])),
                        ("type", MockVal::Str("Game")),
                        ("community_hub_visible", MockVal::Str("1")),
                        ("oslist", MockVal::Str("windows")),
                        (
                            "supported_languages",
                            MockVal::Obj(vec![("schinese", MockVal::Obj(vec![("supported", MockVal::Str("1"))]))]),
                        ),
                        (
                            "store_tags",
                            MockVal::Obj(vec![
                                ("0", MockVal::Str("122")),
                                ("1", MockVal::Str("1695")),
                                ("2", MockVal::Str("4231")),
                                ("3", MockVal::Str("12095")),
                                ("4", MockVal::Str("6650")),
                            ]),
                        ),
                        (
                            "content_descriptors",
                            MockVal::Obj(vec![("0", MockVal::Str("1")), ("1", MockVal::Str("4"))]),
                        ),
                        ("review_percentage", MockVal::Str("96")),
                        ("metacritic_score", MockVal::Str("92")),
                        ("steam_release_date", MockVal::Str("1431993600")),
                        (
                            "associations",
                            MockVal::Obj(vec![(
                                "0",
                                MockVal::Obj(vec![
                                    ("type", MockVal::Str("developer")),
                                    ("name", MockVal::Str("CD PROJEKT RED")),
                                ]),
                            )]),
                        ),
                    ]),
                )],
            ),
            (
                431960,
                vec![(
                    "common",
                    MockVal::Obj(vec![
                        ("name", MockVal::Str("Wallpaper Engine")),
                        ("type", MockVal::Str("Application")),
                        ("store_tags", MockVal::Obj(vec![("0", MockVal::Str("87")), ("1", MockVal::Str("8013"))])),
                    ]),
                )],
            ),
        ],
    );

    (sid64, acc_id)
}

#[test]
fn test_appinfo_v42_sharded_parser() {
    let tmp = TempDir::new().unwrap();
    let shard_dir = tmp.path().join("appcache/appinfo");
    fs::create_dir_all(&shard_dir).unwrap();

    let app_id: u32 = 1145360;
    let shard_idx = appinfo_v42_shard_index(app_id);

    // Build string table and data entry for Hades (1145360)
    let mut string_table: Vec<String> = Vec::new();
    let vdf_bytes = encode_bvdf(
        &[(
            "appinfo",
            MockVal::Obj(vec![(
                "common",
                MockVal::Obj(vec![
                    ("name", MockVal::Str("Hades")),
                    ("type", MockVal::Str("Game")),
                ]),
            )]),
        )],
        Some(&mut string_table),
    );
    let mut data_block = vec![0u8; 20]; // 20-byte binary SHA-1
    data_block.extend_from_slice(&vdf_bytes);

    let mut str_block = Vec::new();
    for s in &string_table {
        str_block.extend_from_slice(s.as_bytes());
        str_block.push(0);
    }

    // Build 1 index entry: app_id(4) + data_offset(4) + data_size(4) + summary_size(4) + dummy summary(40)
    let summary_size: u32 = 40;
    let mut index_block = Vec::new();
    index_block.extend_from_slice(&app_id.to_le_bytes());
    index_block.extend_from_slice(&0u32.to_le_bytes()); // data_offset = 0
    index_block.extend_from_slice(&(data_block.len() as u32).to_le_bytes());
    index_block.extend_from_slice(&summary_size.to_le_bytes());
    index_block.extend_from_slice(&vec![0u8; summary_size as usize]);

    // Build 44-byte shard header (magic 0x0756442A)
    let mut shard = Vec::new();
    shard.extend_from_slice(&0x0756_442Au32.to_le_bytes()); // magic
    shard.extend_from_slice(&1u32.to_le_bytes()); // universe
    shard.extend_from_slice(&(shard_idx as u32).to_le_bytes()); // shard_index
    shard.extend_from_slice(&256u32.to_le_bytes()); // shard_count
    shard.extend_from_slice(&1u32.to_le_bytes()); // app_count
    shard.extend_from_slice(&(index_block.len() as u32).to_le_bytes()); // index_size
    shard.extend_from_slice(&(string_table.len() as u32).to_le_bytes()); // string_count
    shard.extend_from_slice(&(str_block.len() as u32).to_le_bytes()); // string_table_size
    shard.extend_from_slice(&(data_block.len() as u32).to_le_bytes()); // data_size
    shard.extend_from_slice(&0u32.to_le_bytes()); // index_crc
    shard.extend_from_slice(&0u32.to_le_bytes()); // header_crc
    shard.extend_from_slice(&index_block);
    shard.extend_from_slice(&str_block);
    shard.extend_from_slice(&data_block);

    fs::write(shard_dir.join(format!("appinfo_{:02x}.vdf", shard_idx)), shard).unwrap();

    let mut targets = std::collections::HashSet::new();
    targets.insert(app_id as u64);
    let parsed = parse_appinfo_from_steam_dir(tmp.path(), Some(&targets)).unwrap();
    assert!(parsed.contains_key(&(app_id as u64)));
    assert_eq!(ci_get_str(&parsed[&(app_id as u64)], &["common", "name"]), "Hades");
    assert_eq!(ci_get_str(&parsed[&(app_id as u64)], &["common", "type"]), "Game");
}

#[test]
fn test_packageinfo_v28_parser() {
    let tmp = TempDir::new().unwrap();
    let pkg_path = tmp.path().join("packageinfo.vdf");

    let mut blob = Vec::new();
    blob.extend_from_slice(&0x06565528u32.to_le_bytes()); // v28
    blob.extend_from_slice(&1u32.to_le_bytes()); // universe

    // Package 0 (should be skipped)
    blob.extend_from_slice(&0u32.to_le_bytes());
    blob.extend_from_slice(&[0u8; 32]); // sha1(20) + change(4) + token(8)
    blob.extend_from_slice(&encode_bvdf(
        &[("0", MockVal::Obj(vec![("appids", MockVal::Obj(vec![("0", MockVal::Int(480))]))]))],
        None,
    ));

    // Package 12345 with AppIDs 1145360 and 292030
    blob.extend_from_slice(&12345u32.to_le_bytes());
    blob.extend_from_slice(&[0u8; 32]);
    blob.extend_from_slice(&encode_bvdf(
        &[(
            "12345",
            MockVal::Obj(vec![(
                "appids",
                MockVal::Obj(vec![("0", MockVal::Int(1145360)), ("1", MockVal::Int(292030))]),
            )]),
        )],
        None,
    ));

    // EOF sentinel
    blob.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    fs::write(&pkg_path, blob).unwrap();

    let pkgs = parse_packageinfo_vdf(&pkg_path).unwrap();
    assert!(!pkgs.contains_key(&0));
    assert_eq!(pkgs.get(&12345), Some(&vec![1145360, 292030]));
}

#[test]
fn test_strip_windows_verbatim_prefix() {
    assert_eq!(
        strip_windows_verbatim_prefix(r"\\?\C:\Program Files (x86)\Steam"),
        r"C:\Program Files (x86)\Steam"
    );
    assert_eq!(
        strip_windows_verbatim_prefix(r"\\?\UNC\server\share\Steam"),
        r"\\server\share\Steam"
    );
    assert_eq!(
        strip_windows_verbatim_prefix("/Users/demo/Steam"),
        "/Users/demo/Steam"
    );
}

#[test]
fn test_text_vdf_parser_escapes_comments_and_conditionals() {
    let raw = r#"
    // Leading comment
    "Root"
    {
        "Quoted" "Hello \"Steam\""
        "WinOnly" "1" [$WINDOWS]
        "Nested" { "Key" "Val" }
        "Nested" { "Key2" "Val2" }
    }
    "#;
    let parsed = parse_text_vdf(raw);
    assert_eq!(ci_get_str(&parsed, &["Root", "Quoted"]), r#"Hello "Steam""#);
    assert_eq!(ci_get_str(&parsed, &["Root", "Nested", "Key"]), "Val");
    assert_eq!(ci_get_str(&parsed, &["Root", "Nested", "Key2"]), "Val2");
}

#[test]
fn test_local_reader_merges_all_sources_including_v29_appinfo_and_shortcuts() {
    let tmp = TempDir::new().unwrap();
    let (sid64, acc_id) = create_mock_steam_dir(tmp.path());

    let accounts = discover_accounts(tmp.path());
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].steam_id64, sid64);
    assert_eq!(accounts[0].account_id, acc_id);

    let reader = LocalSteamReader::new(tmp.path().to_path_buf(), accounts[0].clone());
    let (games, existing_cols, _diag) = reader.read_all();

    assert!(games.contains_key(&1145360));
    assert!(games.contains_key(&292030));
    assert!(games.contains_key(&431960));
    assert!(games.contains_key(&999001));
    assert!(games.contains_key(&555000));

    let hades = &games[&1145360];
    assert_eq!(hades.localized_name, "哈迪斯");
    assert_eq!(hades.steam_deck_category, 3);
    assert!(hades.has_chinese());
    assert!(hades.is_installed);
    assert!(hades.tags.contains_key("Roguelike"));
    assert!(hades.os_list.contains(&"macos".to_string()));

    assert!(games[&999001].is_family_shared);
    assert!(games[&555000].is_hidden);

    let expected_shortcut = compute_shortcut_appid("\"/Games/Genshin.exe\"", "Genshin Impact");
    assert!(games.contains_key(&expected_shortcut));
    assert!(games[&expected_shortcut].is_non_steam);
    assert_eq!(games[&expected_shortcut].name, "Genshin Impact");

    assert!(existing_cols.contains_key("uc-manual1"));
}

#[test]
fn test_nsfw_and_non_game_edge_cases() {
    let mut witcher = GameRecord::new(292030);
    witcher.name = "The Witcher 3: Wild Hunt".into();
    witcher.tags.insert("RPG".into(), 500);
    witcher.tags.insert("Open World".into(), 480);
    witcher.tags.insert("Action RPG".into(), 400);
    witcher.tags.insert("Sexual Content".into(), 120);
    witcher.tags.insert("Nudity".into(), 110);
    witcher.content_descriptors = vec![1, 4];
    assert!(!detect_nsfw(&witcher));

    let mut r18 = GameRecord::new(888888);
    r18.name = "Explicit Adult Visual Novel".into();
    r18.tags.insert("Hentai".into(), 300);
    r18.content_descriptors = vec![3];
    assert!(detect_nsfw(&r18));

    // Troll Hentai/NSFW meme tags on mainstream all-ages games (e.g. Cookie Clicker, AppID 1454400)
    // even with synthetic appinfo.vdf weights or high meme votes MUST NOT trigger R18 when Valve
    // declares zero sexual content descriptors!
    let mut cookie = GameRecord::new(1454400);
    cookie.name = "Cookie Clicker".into();
    cookie.add_source("steam_store_batch");
    cookie.add_source("appinfo.vdf");
    for (t, w) in [
        ("Clicker", 200),
        ("Idler", 190),
        ("Casual", 180),
        ("Singleplayer", 170),
        ("Indie", 160),
        ("2D", 150),
        ("Hentai", 80), // troll meme tag with 40% synthetic weight but empty content_descriptors!
        ("NSFW", 50),
    ] {
        cookie.tags.insert(t.into(), w);
    }
    assert!(!detect_nsfw(&cookie));

    // Genuine R18 game with sexual descriptor (4) + top Hentai tag MUST still be isolated
    let mut real_hentai = GameRecord::new(999123);
    real_hentai.name = "Real Adult Galgame".into();
    real_hentai.add_source("steam_store_batch");
    real_hentai.content_descriptors = vec![4];
    real_hentai.tags.insert("Hentai".into(), 450);
    real_hentai.tags.insert("Visual Novel".into(), 500);
    assert!(detect_nsfw(&real_hentai));

    let mut proton = GameRecord::new(1);
    proton.name = "Proton Experimental".into();
    assert_eq!(detect_non_game_kind(&proton), Some("runtime"));

    let mut ost = GameRecord::new(2);
    ost.name = "Hades Original Soundtrack".into();
    assert_eq!(detect_non_game_kind(&ost), Some("media"));

    let mut playtest = GameRecord::new(3);
    playtest.name = "Monster Hunter Wilds Playtest".into();
    assert_eq!(detect_non_game_kind(&playtest), Some("demo_beta"));

    let mut tool = GameRecord::new(4);
    tool.name = "Wallpaper Engine".into();
    tool.app_type = "application".into();
    assert_eq!(detect_non_game_kind(&tool), Some("tool_software"));
}

#[test]
fn test_multidimensional_series_developer_and_custom_rules() {
    let mut games = BTreeMap::new();

    let mut re2 = GameRecord::new(1);
    re2.name = "Resident Evil 2".into();
    re2.localized_name = "生化危机2 重制版".into();
    re2.tags.insert("Survival Horror".into(), 500);
    re2.tags.insert("Horror".into(), 450);
    re2.developers.push("CAPCOM Co., Ltd.".into());
    re2.playtime_minutes = 900;
    re2.release_year = Some(2019);
    re2.achievements_total = 44;
    re2.achievements_unlocked = 44;
    re2.supported_languages.push("Simplified Chinese".into());
    games.insert(1, re2);

    let mut re4 = GameRecord::new(2);
    re4.name = "Resident Evil 4".into();
    re4.localized_name = "生化危机4 重制版".into();
    re4.tags.insert("Survival Horror".into(), 500);
    re4.developers.push("CAPCOM Co., Ltd.".into());
    re4.release_year = Some(2023);
    games.insert(2, re4);

    let mut hm1 = GameRecord::new(3);
    hm1.name = "Hotline Miami".into();
    hm1.tags.insert("Top-Down Shooter".into(), 500);
    hm1.developers.push("Dennaton Games".into());
    games.insert(3, hm1);

    let mut hm2 = GameRecord::new(4);
    hm2.name = "Hotline Miami 2: Wrong Number".into();
    hm2.tags.insert("Top-Down Shooter".into(), 500);
    hm2.developers.push("Dennaton Games".into());
    games.insert(4, hm2);

    let mut adult = GameRecord::new(5);
    adult.name = "Adult Hentai VN".into();
    adult.tags.insert("Hentai".into(), 300);
    adult.tags.insert("Visual Novel".into(), 200);
    adult.content_descriptors = vec![3];
    games.insert(5, adult);

    let mut delisted = GameRecord::new(6);
    delisted.name = "Delisted Mystery Game".into();
    delisted.is_delisted = true;
    games.insert(6, delisted);

    let mut cfg = AppConfig::default();
    cfg.naming_style = "numbered".into();
    cfg.sub_item_logical_order = false;
    cfg.min_developer_games = 2;
    cfg.min_series_size = 2;
    cfg.exclude_nsfw_from_general = true;
    cfg.custom_rules.push(CustomRule {
        id: "r1".into(),
        name: "卡普空精品".into(),
        developers_any: vec!["CAPCOM".into()],
        ..Default::default()
    });
    cfg.manual_add.insert("6".into(), vec!["绝版收藏".into()]);

    let engine = CategorizationEngine::new(cfg);
    let plans = engine.categorize(&mut games);
    let by_name: BTreeMap<String, Vec<u64>> = plans
        .into_iter()
        .map(|p| (p.name, p.app_ids))
        .collect();

    assert_eq!(by_name["08.[系列] 生化危机 / Resident Evil"], vec![1, 2]);
    assert_eq!(by_name["08.[系列] 迈阿密热线 / Hotline Miami"], vec![3, 4]);
    assert_eq!(by_name["09.[厂商] Capcom / 卡普空"], vec![1, 2]);
    assert!(by_name["01.[状态] 全成就 / 白金达成"].contains(&1));

    // NSFW isolated ONLY in special R18
    assert!(by_name["10.[特殊] 成人 / R18 隔离"].contains(&5));
    for (name, aids) in &by_name {
        if name.contains("[题材]") {
            assert!(!aids.contains(&5), "R18 leaked into genre: {}", name);
        }
    }

    assert!(by_name["10.[特殊] 已下架 / 绝版游戏"].contains(&6));
    assert!(by_name["02.[题材] 待分类 / 信息不足"].contains(&6));
    assert!(by_name["00.[自定] 绝版收藏"].contains(&6));
    assert_eq!(by_name["00.[自定] 卡普空精品"], vec![1, 2]);
}

#[test]
fn test_series_prefix_consolidation_aliases_merge_rename_and_ignore() {
    let mut games = BTreeMap::new();
    // 100 hidden birds / cats / snails -> should all merge into ONE "100 Hidden 寻物系列"
    for (id, name) in [
        (10, "100 hidden birds"),
        (11, "100 hidden birds 2"),
        (12, "100 hidden cats"),
        (13, "100 hidden snails"),
    ] {
        let mut r = GameRecord::new(id);
        r.name = name.into();
        r.developers.push("Anatoliy Loginovskikh".into());
        games.insert(id, r);
    }

    // Unknown indie 2-word prefix by same studio -> auto-consolidated!
    for (id, name) in [
        (20, "Neon Drift Tokyo"),
        (21, "Neon Drift Tokyo 2"),
        (22, "Neon Drift Paris"),
        (23, "Neon Drift Paris 2"),
    ] {
        let mut r = GameRecord::new(id);
        r.name = name.into();
        r.developers.push("IndieDrift Studio".into());
        games.insert(id, r);
    }

    // Custom keyword alias
    for (id, name) in [(30, "Kiseki Sky"), (31, "Cold Steel Kiseki")] {
        let mut r = GameRecord::new(id);
        r.name = name.into();
        games.insert(id, r);
    }

    let mut cfg = AppConfig::default();
    cfg.naming_style = "numbered".into();
    cfg.sub_item_logical_order = false;
    cfg.series_aliases.push(SeriesAliasRule {
        id: "sa1".into(),
        series_name: "轨迹专属合集".into(),
        keywords: vec!["kiseki".into()],
    });
    cfg.category_renames.insert(
        "08.[系列] 100 Hidden 寻物系列".into(),
        "08.[系列] 100 寻物全家桶".into(),
    );
    cfg.ignored_collections
        .push("02.[题材] 待分类 / 信息不足".into());

    let engine = CategorizationEngine::new(cfg);
    let plans = engine.categorize(&mut games);
    let by_name: BTreeMap<String, Vec<u64>> = plans.into_iter().map(|p| (p.name, p.app_ids)).collect();

    assert_eq!(by_name["08.[系列] 100 寻物全家桶"], vec![10, 11, 12, 13]);
    assert_eq!(by_name["08.[系列] Neon Drift"], vec![20, 21, 22, 23]);
    assert_eq!(by_name["08.[系列] 轨迹专属合集"], vec![30, 31]);
    assert!(!by_name.contains_key("02.[题材] 待分类 / 信息不足"));
}

#[tokio::test]
async fn test_safe_write_rollback_and_web_api_router() {
    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("steam");
    let data_dir = tmp.path().join("data");
    let (sid64, acc_id) = create_mock_steam_dir(&steam_root);

    let service = Arc::new(SteamCateService::new(Some(&data_dir)).unwrap());
    service
        .update_config_patch(&json!({
            "steam_path": steam_root.to_string_lossy(),
            "steam_id64": sid64,
        }))
        .unwrap();

    service.scan_and_enrich(true, None, None).await.unwrap();

    // Verify dry-run diff preserves manual collection
    let diff = service.preview_diff(false).unwrap();
    assert!(diff["summary"]["create"].as_u64().unwrap() > 0);
    assert_eq!(diff["summary"]["preserve_manual"].as_u64().unwrap(), 1);

    // Apply with force=true
    let res = service.apply_to_steam(false, true).unwrap();
    assert_eq!(res["success"], json!(true));
    let backup_id = res["backup"]["backup_id"].as_str().unwrap().to_string();

    let cloud_path = steam_root
        .join("userdata")
        .join(acc_id.to_string())
        .join("config/cloudstorage/cloud-storage-namespace-1.json");
    let (cols_after, hidden_after, _) = parse_cloud_collections(&cloud_path).unwrap();
    assert!(cols_after.contains_key("uc-manual1"));
    assert!(hidden_after.contains(&555000));
    assert!(cols_after.keys().any(|k| k.starts_with("scate-")));

    // Clear managed -> manual stays intact
    service.clear_managed_in_steam(true).unwrap();
    let (cols_cleared, _, _) = parse_cloud_collections(&cloud_path).unwrap();
    assert!(cols_cleared.contains_key("uc-manual1"));
    assert!(!cols_cleared.keys().any(|k| k.starts_with("scate-")));

    // Rollback restores exact initial state
    service.rollback_backup(&backup_id, true).unwrap();
    let (cols_rb, _, _) = parse_cloud_collections(&cloud_path).unwrap();
    assert_eq!(cols_rb.keys().cloned().collect::<Vec<_>>(), vec!["uc-manual1"]);

    // Verify library payload directly from service
    let lib = service.library_payload();
    assert!(lib["collections"].as_array().unwrap().len() > 3);
    assert!(lib["games"].as_array().unwrap().len() >= 5);

    // Test export markdown & json
    let md_path = service.export_reports("markdown", None).unwrap();
    assert!(md_path.exists());
    assert!(fs::read_to_string(&md_path).unwrap().contains("哈迪斯"));
}

#[test]
fn test_enricher_payload_parsers() {
    let mut rec = GameRecord::new(646570);
    rec.name = "Slay the Spire".into();

    apply_store_payload(
        &mut rec,
        &json!({
            "name": "杀戮尖塔",
            "type": "game",
            "is_free": false,
            "genres": [{"description": "策略"}],
            "categories": [{"id": 2, "description": "单人"}, {"id": 30, "description": "Steam 创意工坊"}],
            "developers": ["Mega Crit Games"],
            "supported_languages": "English, Simplified Chinese<strong>*</strong>",
            "platforms": {"windows": true, "mac": true, "linux": true},
            "release_date": {"date": "2019 年 1 月 23 日"},
            "metacritic": {"score": 89}
        }),
    );
    apply_steamspy_payload(
        &mut rec,
        &json!({"tags": {"Roguelike Deckbuilder": 5000}, "median_forever": 2400}),
    );
    apply_reviews_payload(
        &mut rec,
        &json!({"total_reviews": 120000, "total_positive": 117000, "review_score_desc": "Overwhelmingly Positive"}),
    );
    apply_achievements_payload(&mut rec, &json!({"total": 46, "unlocked": 46}));
    apply_ai_payload(
        &mut rec,
        &json!({"tags": ["Deckbuilding"], "series": "杀戮尖塔", "is_nsfw": false, "is_utility": false, "notes": "经典肉鸽卡牌"}),
    );

    assert_eq!(rec.localized_name, "杀戮尖塔");
    assert_eq!(rec.release_year, Some(2019));
    assert!(rec.has_chinese());
    assert!(rec.is_perfect_achievements());
    assert_eq!(rec.metacritic_score, Some(89));
    assert_eq!(parse_release_year("Aug 3, 2023"), Some(2023));
    assert!(rec.tags.contains_key("Deckbuilding"));
    assert_eq!(rec.ai_series, "杀戮尖塔");

    // Verify IStoreBrowseService batched item parsing
    let mut browse_rec = GameRecord::new(1145360);
    apply_store_browse_item(
        &mut browse_rec,
        &json!({
            "id": 1145360,
            "appid": 1145360,
            "success": 1,
            "visible": true,
            "name": "Hades",
            "type": 0,
            "is_free": false,
            "tags": [{"tagid": 42804, "weight": 1049}, {"tagid": 1716, "weight": 622}],
            "categories": {
                "supported_player_categoryids": [2],
                "feature_categoryids": [22, 62],
                "controller_categoryids": [28]
            },
            "reviews": {
                "summary_filtered": {
                    "review_count": 289325,
                    "percent_positive": 97,
                    "review_score_label": "好评如潮"
                }
            },
            "basic_info": {
                "developers": [{"name": "Supergiant Games"}],
                "franchises": [{"name": "Hades"}]
            },
            "release": {"steam_release_date": 1600353507},
            "platforms": {"windows": true, "mac": true, "steam_deck_compat_category": 3},
            "supported_languages": [{"elanguage": 6, "supported": true}]
        }),
    );
    assert_eq!(browse_rec.localized_name, "Hades");
    assert_eq!(browse_rec.review_total, 289325);
    assert_eq!(browse_rec.review_positive_pct, Some(97.0));
    assert_eq!(browse_rec.steam_deck_category, 3);
    assert!(browse_rec.has_chinese());
    assert_eq!(browse_rec.controller_support, "full");
    assert_eq!(browse_rec.steam_franchises, vec!["Hades"]);
    assert_eq!(browse_rec.tags.get("Action Roguelike"), Some(&1049));

    let mut delisted_rec = GameRecord::new(17585);
    apply_store_browse_item(
        &mut delisted_rec,
        &json!({"id": 17585, "success": 15, "visible": false, "name": ""}),
    );
    assert!(delisted_rec.is_delisted);
}

#[test]
fn test_steam_collection_cmp_sorted_emojis_and_naming_styles() {
    // 1. Verify SORTED_EMOJIS strictly ascend by first-char Unicode codepoint
    let cps: Vec<u32> = SORTED_EMOJIS
        .iter()
        .map(|s| s.chars().next().unwrap() as u32)
        .collect();
    for w in cps.windows(2) {
        assert!(w[0] < w[1], "SORTED_EMOJIS must strictly increase: {:X} vs {:X}", w[0], w[1]);
    }

    // 2. Verify exact Keylol t1047959 Steam sidebar sort tiers
    let mut names = vec![
        "中文分类",
        "~ [特殊] 软件工具",
        "Zelda",
        "alpha",
        "[题材] 动作",
        "🎮 题材｜肉鸽",
        "⚡ 自定｜最爱",
        "2.其他",
        "10.其他",
        "01.[状态] 1.正在游玩",
        "* 置顶二",
        "# [自定] 最爱",
    ];
    names.sort_by(|a, b| steam_collection_cmp(a, b));
    assert_eq!(
        names,
        vec![
            "# [自定] 最爱",
            "* 置顶二",
            "01.[状态] 1.正在游玩",
            "10.其他",
            "2.其他",
            "⚡ 自定｜最爱",
            "🎮 题材｜肉鸽",
            "[题材] 动作",
            "alpha",
            "Zelda",
            "~ [特殊] 软件工具",
            "中文分类",
        ]
    );

    // 3. Verify pinned_hybrid + sub_item_logical_order + custom dimension_order
    let mut games = BTreeMap::new();
    let mut g1 = GameRecord::new(101);
    g1.name = "Hades".into();
    g1.playtime_minutes = 600;
    g1.achievements_total = 49;
    g1.achievements_unlocked = 49;
    g1.tags.insert("Roguelike".into(), 500);
    games.insert(101, g1);

    let mut g2 = GameRecord::new(102);
    g2.name = "Wallpaper Engine".into();
    g2.app_type = "application".into();
    games.insert(102, g2);

    let mut cfg = AppConfig::default();
    assert_eq!(cfg.naming_style, "pinned_hybrid");
    assert!(cfg.sub_item_logical_order);
    cfg.manual_add.insert("101".into(), vec!["年度最爱".into()]);
    let plans = CategorizationEngine::new(cfg.clone()).categorize(&mut games);
    let plan_names: Vec<String> = plans.iter().map(|p| p.name.clone()).collect();
    assert_eq!(plan_names.first().unwrap(), "# [自定] 年度最爱");
    assert!(plan_names.iter().any(|n| n == "01.[状态] 2.全成就 / 白金达成"));
    assert!(plan_names.last().unwrap().starts_with("~ [特殊]"));

    // 4. Verify bottom_quiet sinks everything with `~`
    cfg.naming_style = "bottom_quiet".into();
    let plans_quiet = CategorizationEngine::new(cfg.clone()).categorize(&mut games);
    assert!(plans_quiet.iter().all(|p| p.name.starts_with('~')));

    // 5. Verify emoji_sorted produces strictly ascending emojis matching dimension_order
    cfg.naming_style = "emoji_sorted".into();
    let plans_emoji = CategorizationEngine::new(cfg).categorize(&mut games);
    assert!(plans_emoji.first().unwrap().name.starts_with("⚡ 自定｜"));
}

#[test]
fn test_igdb_payload_series_priority_and_anti_meme_horror() {
    let mut games = BTreeMap::new();

    // Game 1: Cozy farming sim falsely meme-tagged "Psychological Horror" on Steam,
    // while IGDB clearly classifies it as Simulator/Indie (NO Horror/Thriller).
    let mut cozy = GameRecord::new(501);
    cozy.name = "Cozy Farm Simulator".into();
    cozy.tags.insert("Farming Sim".into(), 400);
    cozy.tags.insert("Psychological Horror".into(), 220); // meme tag!
    apply_igdb_payload(
        &mut cozy,
        &json!({
            "id": 9001,
            "genres": [{"name": "Simulator"}, {"name": "Indie"}],
            "themes": [{"name": "Sandbox"}],
            "game_modes": [{"name": "Single player"}],
            "collections": [{"name": "Cozy Farm Series"}],
            "franchises": [],
            "player_perspectives": [{"name": "Bird view / Isometric"}],
            "total_rating": 88.5
        }),
    );
    assert_eq!(cozy.igdb_id, Some(9001));
    assert_eq!(cozy.igdb_collections, vec!["Cozy Farm Series"]);
    assert_eq!(cozy.igdb_rating, Some(88.5));
    games.insert(501, cozy);

    // Game 2: Second entry in the same IGDB collection with completely different title
    let mut cozy_spinoff = GameRecord::new(502);
    cozy_spinoff.name = "Harvest Moonlit Valley".into();
    apply_igdb_payload(
        &mut cozy_spinoff,
        &json!({
            "id": 9002,
            "genres": [{"name": "Simulator"}],
            "themes": [],
            "game_modes": [{"name": "Single player"}],
            "collections": [{"name": "Cozy Farm Series"}],
            "franchises": [],
            "player_perspectives": []
        }),
    );
    games.insert(502, cozy_spinoff);

    // Game 3: Genuine Horror game backed by IGDB Horror theme
    let mut real_horror = GameRecord::new(503);
    real_horror.name = "Silent Shadows".into();
    real_horror.tags.insert("Psychological Horror".into(), 220);
    apply_igdb_payload(
        &mut real_horror,
        &json!({
            "id": 9003,
            "genres": [{"name": "Adventure"}],
            "themes": [{"name": "Horror"}],
            "game_modes": [{"name": "Single player"}],
            "collections": [],
            "franchises": [],
            "player_perspectives": [{"name": "First person"}]
        }),
    );
    games.insert(503, real_horror);

    let mut cfg = AppConfig::default();
    cfg.min_series_size = 2;
    cfg.igdb.prefer_igdb_series = true;
    cfg.igdb.prefer_igdb_genres = true;

    let plans = CategorizationEngine::new(cfg).categorize(&mut games);
    let by_name: BTreeMap<String, Vec<u64>> = plans.into_iter().map(|p| (p.name, p.app_ids)).collect();

    // IGDB collection grouped 501 and 502 despite completely different titles!
    assert_eq!(by_name.get("08.[系列] Cozy Farm Series"), Some(&vec![501, 502]));

    // Cozy game 501 MUST NOT be put into Horror, while true horror 503 MUST be in Horror!
    let horror_apps = by_name.get("02.[题材] 恐怖 / 惊悚").cloned().unwrap_or_default();
    assert!(!horror_apps.contains(&501), "IGDB should suppress meme Psychological Horror on cozy game");
    assert!(horror_apps.contains(&503), "Genuine IGDB Horror game should be classified as Horror");
}

#[test]
fn test_open_wiki_wikidata_pcgw_series_and_anti_meme_horror() {
    assert_eq!(clean_wiki_series_label("Series:The Legend of Heroes"), "The Legend of Heroes");
    assert_eq!(clean_wiki_series_label("英雄传说系列"), "英雄传说");
    assert_eq!(clean_wiki_series_label("Resident Evil (video game series)"), "Resident Evil");

    // 1. Parse real-shaped Wikidata SPARQL JSON bindings (for a series NOT in built-in regex table!)
    let wd_json = json!({
        "results": {
            "bindings": [
                {
                    "steamId": {"type": "literal", "value": "251150"},
                    "seriesZhs": {"type": "literal", "value": "伊甸编年史系列"},
                    "seriesEns": {"type": "literal", "value": "Eden Chronicles (video game series)"},
                    "franZhs": {"type": "literal", "value": ""},
                    "franEns": {"type": "literal", "value": ""},
                    "genreEns": {"type": "literal", "value": "Japanese role-playing game"},
                    "modeEns": {"type": "literal", "value": "single-player video game"}
                }
            ]
        }
    });
    let wd_map = parse_wikidata_bindings(&wd_json);
    assert!(wd_map.contains_key(&251150));
    assert_eq!(wd_map[&251150].series_zh, vec!["伊甸编年史"]);
    assert_eq!(wd_map[&251150].series, vec!["Eden Chronicles"]);

    // 2. Parse real-shaped PCGamingWiki Cargo JSON response
    let pcgw_json = json!({
        "cargoquery": [
            {
                "title": {
                    "Steam AppID": "538680, 999999",
                    "Series": "Series:Eden Chronicles",
                    "Genres": "Role-playing (RPG), JRPG",
                    "Modes": "Singleplayer"
                }
            }
        ]
    });
    let mut allowed = std::collections::HashSet::new();
    allowed.insert(538680u64);
    let pcgw_map = parse_pcgw_cargo_items(&pcgw_json, &allowed);
    assert!(pcgw_map.contains_key(&538680));
    assert!(!pcgw_map.contains_key(&999999));
    assert_eq!(pcgw_map[&538680].series, vec!["Eden Chronicles"]);

    // 3. Apply Wiki payloads to two differently-named games & verify series clustering + anti-meme Horror suppression
    let mut games = BTreeMap::new();
    let mut g1 = GameRecord::new(251150);
    g1.name = "Dawn of Solaris".into();
    g1.tags.insert("Psychological Horror".into(), 260); // troll Steam tag!
    apply_wiki_payload(&mut g1, &wd_map[&251150].to_json());
    games.insert(251150, g1);

    let mut g2 = GameRecord::new(538680);
    g2.name = "Eclipse of Lunaris".into();
    apply_wiki_payload(&mut g2, &wd_map[&251150].to_json());
    games.insert(538680, g2);

    let mut cfg = AppConfig::default();
    cfg.min_series_size = 2;
    let plans = CategorizationEngine::new(cfg).categorize(&mut games);
    let by_name: BTreeMap<String, Vec<u64>> = plans.into_iter().map(|p| (p.name, p.app_ids)).collect();

    // Bilingual Chinese/English series name from Wikidata automatically grouped both!
    assert_eq!(
        by_name.get("08.[系列] 伊甸编年史 / Eden Chronicles"),
        Some(&vec![251150, 538680])
    );
    // JRPG recognized from Wikidata P136 editorial genre
    assert!(by_name
        .get("02.[题材] 日式角色扮演 / JRPG")
        .map(|v| v.contains(&251150))
        .unwrap_or(false));
    // Troll Psychological Horror suppressed because Wikidata says JRPG, NOT Horror!
    assert!(!by_name
        .get("02.[题材] 恐怖 / 惊悚")
        .map(|v| v.contains(&251150))
        .unwrap_or(false));
}

#[tokio::test]
async fn test_mcp_jsonrpc_and_http_endpoint_workflow() {
    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("steam");
    let data_dir = tmp.path().join("data");
    let (sid64, _acc_id) = create_mock_steam_dir(&steam_root);

    let service = Arc::new(SteamCateService::new(Some(&data_dir)).unwrap());
    service
        .update_config_patch(&json!({
            "steam_path": steam_root.to_string_lossy(),
            "steam_id64": sid64,
        }))
        .unwrap();
    service.scan_and_enrich(true, None, None).await.unwrap();

    // 1. Test MCP `initialize` & `tools/list` directly via JSON-RPC dispatcher
    let init_resp = steamfolio::mcp::handle_mcp_jsonrpc(
        &service,
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}),
    )
    .await
    .unwrap();
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "steamfolio");

    let list_resp = steamfolio::mcp::handle_mcp_jsonrpc(
        &service,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    )
    .await
    .unwrap();
    let tools = list_resp["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 11);
    assert!(tools
        .iter()
        .any(|t| t["name"].as_str() == Some("manage_sort_names")));

    // Notification returns None
    assert!(steamfolio::mcp::handle_mcp_jsonrpc(
        &service,
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )
    .await
    .is_none());

    // 2. Test MCP Streamable HTTP endpoint (`POST /mcp`) calling `batch_enrich_games` + `manage_collections`
    let app = build_mcp_router(Arc::clone(&service));
    let call_body = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "batch_enrich_games",
            "arguments": {
                "items": [{
                    "app_id": 555000,
                    "tags": ["Metroidvania", "Platformer"],
                    "series": "MCP Test Series",
                    "notes": "Classified by MCP Agent"
                }]
            }
        }
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("content-type", "application/json")
                .body(Body::from(call_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    let rpc: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(rpc["result"]["isError"], json!(false));

    // Verify the Agent's enrichment was persisted & categorized!
    let game_555 = service.state.read().unwrap().games.get(&555000).cloned().unwrap();
    assert!(game_555.ai_enriched);
    assert!(game_555.tags.contains_key("Metroidvania"));
    assert!(game_555
        .assigned_categories
        .iter()
        .any(|c| c.contains("银河恶魔城")));
}

#[test]
fn test_build_local_game_image_index_covers_all_steam_layouts() {
    use steamfolio::local_reader::build_local_game_image_index;

    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("steam");
    let lib_cache = steam_root.join("appcache").join("librarycache");
    let userdata_dir = steam_root.join("userdata").join("123456");
    let grid = userdata_dir.join("config").join("grid");
    fs::create_dir_all(&lib_cache).unwrap();
    fs::create_dir_all(&grid).unwrap();

    // 1. Flat layout: header.jpg beats library_600x900.jpg
    fs::write(lib_cache.join("1145360_library_600x900.jpg"), b"low").unwrap();
    fs::write(lib_cache.join("1145360_header.jpg"), b"high").unwrap();

    // 2. Nested 2024+ layout: <appid>/header.jpg
    let nested = lib_cache.join("292030");
    fs::create_dir_all(&nested).unwrap();
    fs::write(nested.join("header.jpg"), b"nested_hdr").unwrap();

    // 3. Nested hashed 2025+ layout: <appid>/<sha1>/capsule_231x87.jpg
    let hashed = lib_cache.join("570").join("abcdef1234567890");
    fs::create_dir_all(&hashed).unwrap();
    fs::write(hashed.join("capsule_231x87.jpg"), b"hashed_cap").unwrap();

    // 4. Custom grid artwork fallback
    fs::write(grid.join("999.png"), b"custom_grid").unwrap();

    let index = build_local_game_image_index(&steam_root, Some(&userdata_dir));
    assert_eq!(index.len(), 4);
    assert!(index[&1145360].ends_with("1145360_header.jpg"));
    assert!(index[&292030].ends_with("header.jpg"));
    assert!(index[&570].ends_with("capsule_231x87.jpg"));
    assert!(index[&999].ends_with("999.png"));
}

#[test]
fn test_default_keybindings_parse_without_panic() {
    let bindings = steamfolio::ui::default_keybindings();
    assert!(bindings.len() >= 10);

    // Also explicitly validate every keystroke string used on BOTH macOS and Windows/Linux
    for ks in [
        "cmd-q",
        "cmd-w",
        "cmd-h",
        "cmd-alt-h",
        "cmd-m",
        "cmd-1",
        "cmd-2",
        "cmd-3",
        "cmd-4",
        "cmd-,",
        "cmd-f",
        "cmd-k",
        "cmd-r",
        "alt-f4",
        "ctrl-w",
        "ctrl-1",
        "ctrl-2",
        "ctrl-3",
        "ctrl-4",
        "ctrl-,",
        "ctrl-f",
        "ctrl-k",
        "ctrl-r",
        "escape",
    ] {
        let parsed = gpui_kit::Keystroke::parse(ks);
        assert!(parsed.is_ok(), "invalid GPUI keystroke {:?}: {:?}", ks, parsed);
    }
}

#[test]
fn test_lru_bookkeeper_caps_capacity_and_evicts_oldest() {
    use steamfolio::ui::image_cache::LruBookkeeper;

    let mut lru = LruBookkeeper::new(160);
    for id in 1u64..=500 {
        lru.access(id);
    }
    assert_eq!(lru.len(), 160);
    assert_eq!(lru.evicted, 340);
    assert!(!lru.contains(1));
    assert!(!lru.contains(340));
    assert!(lru.contains(341));
    assert!(lru.contains(500));

    // Touching an older live entry keeps it alive across subsequent evictions
    lru.access(341);
    lru.access(501);
    assert!(lru.contains(341));
    assert!(!lru.contains(342));
}

#[test]
fn test_phase1_10k_library_performance_benchmark() {
    use std::time::Instant;

    let mut games = BTreeMap::new();
    let sample_tags = [
        ("Action Roguelike", 850i64),
        ("Roguelike", 600),
        ("Singleplayer", 1200),
        ("Indie", 900),
        ("Great Soundtrack", 450),
        ("Metroidvania", 300),
    ];
    let sample_devs = ["Supergiant Games", "Capcom", "Valve", "FromSoftware", "Indie Studio"];
    let sample_titles = [
        "Hades",
        "Resident Evil",
        "Dark Souls",
        "Hollow Knight",
        "Slay the Spire",
        "Cyber Drift",
        "100 Hidden Cats",
        "Starlight Chronicle",
    ];

    for i in 0u64..10_000 {
        let mut r = GameRecord::new(100_000 + i);
        r.name = format!("{} {}", sample_titles[(i as usize) % sample_titles.len()], i % 25);
        r.playtime_minutes = if i % 3 == 0 { 0 } else { (i % 400) * 15 };
        r.is_installed = i % 50 == 0;
        r.is_hidden = i % 4 == 0;
        r.review_total = 1500;
        r.review_positive_pct = Some(92.0);
        r.developers.push(sample_devs[(i as usize) % sample_devs.len()].into());
        r.genres.push("Action".into());
        r.genres.push("Indie".into());
        for (k, v) in sample_tags.iter().take(4 + (i as usize % 3)) {
            r.tags.insert((*k).into(), *v);
        }
        games.insert(r.app_id, r);
    }

    let cfg = AppConfig::default();
    let engine = CategorizationEngine::new(cfg);

    // Warm up OnceLock regex sets first, then time steady-state interactive categorize_fast on 10,000 games
    let _warmup = engine.categorize_fast(&mut games, false);
    let t0 = Instant::now();
    let plans = engine.categorize_fast(&mut games, false);
    let cat_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(plans.len() >= 10);

    // On-demand explainability for 1 inspected game
    let sample_game = games.values().next().unwrap().clone();
    let t_exp = Instant::now();
    let reasons = engine.explain_single_game(&sample_game);
    let exp_ms = t_exp.elapsed().as_secs_f64() * 1000.0;
    assert!(!reasons.is_empty());

    // Direct typed snapshot serialization + deserialization (no intermediate serde_json::Value DOM)
    let games_vec: Vec<&GameRecord> = games.values().collect();
    let t_ser = Instant::now();
    let raw_json = serde_json::to_string(&games_vec).unwrap();
    let ser_ms = t_ser.elapsed().as_secs_f64() * 1000.0;

    let t_de = Instant::now();
    let restored: Vec<GameRecord> = serde_json::from_str(&raw_json).unwrap();
    let de_ms = t_de.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(restored.len(), 10_000);

    // Precomputed zero-allocation search haystack across 10,000 games
    let haystacks: Vec<Box<str>> = restored
        .iter()
        .map(|g| format!("{}\x1f{}\x1f{}", g.display_name().to_lowercase(), g.app_id, g.developers.join(" ").to_lowercase()).into_boxed_str())
        .collect();
    let t_search = Instant::now();
    let hits = haystacks.iter().filter(|h| h.contains("hades")).count();
    let search_ms = t_search.elapsed().as_secs_f64() * 1000.0;
    assert!(hits >= 1000);

    eprintln!(
        "[BENCH 10,000 games] categorize_fast={:.2}ms | explain_1={:.3}ms | ser={:.2}ms ({:.2} MB) | de={:.2}ms | search={:.3}ms",
        cat_ms,
        exp_ms,
        ser_ms,
        raw_json.len() as f64 / (1024.0 * 1024.0),
        de_ms,
        search_ms,
    );
}

#[test]
fn test_localized_small_capsule_and_header_image_priority() {
    use steamfolio::local_reader::build_local_game_image_index_for_lang;

    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("steam");
    let lib_cache = steam_root.join("appcache").join("librarycache");
    let hashed = lib_cache.join("1145360").join("deadbeef01");
    fs::create_dir_all(&hashed).unwrap();

    // App 1145360: has localized schinese + english small_capsule & header_image (NO tchinese)
    fs::write(hashed.join("capsule_231x87.jpg"), b"en_cap").unwrap();
    fs::write(hashed.join("capsule_231x87_schinese.jpg"), b"zh_cap").unwrap();
    fs::write(hashed.join("header.jpg"), b"en_hdr").unwrap();
    fs::write(hashed.join("header_schinese.jpg"), b"zh_hdr").unwrap();

    // App 292030: ONLY has header_tchinese.jpg + header.jpg (NO small_capsule -> list falls back to header!)
    let app2 = lib_cache.join("292030");
    fs::create_dir_all(&app2).unwrap();
    fs::write(app2.join("header.jpg"), b"en_hdr2").unwrap();
    fs::write(app2.join("header_tchinese.jpg"), b"tw_hdr2").unwrap();

    // 1. Simplified Chinese: picks _schinese for both small_capsule & header_image
    let idx_cn = build_local_game_image_index_for_lang(&steam_root, None, "schinese");
    assert!(idx_cn[&1145360]
        .small_capsule
        .as_ref()
        .unwrap()
        .ends_with("capsule_231x87_schinese.jpg"));
    assert!(idx_cn[&1145360]
        .header_image
        .as_ref()
        .unwrap()
        .ends_with("header_schinese.jpg"));
    // App 292030 lacks _schinese -> falls back to English header.jpg (NOT _tchinese!)
    assert!(idx_cn[&292030]
        .header_image
        .as_ref()
        .unwrap()
        .ends_with("header.jpg"));

    // 2. Traditional Chinese: 1145360 lacks _tchinese -> falls back to English (NOT _schinese!);
    //    292030 has _tchinese -> picks header_tchinese.jpg!
    let idx_tw = build_local_game_image_index_for_lang(&steam_root, None, "tchinese");
    assert!(idx_tw[&1145360]
        .small_capsule
        .as_ref()
        .unwrap()
        .ends_with("capsule_231x87.jpg"));
    assert!(idx_tw[&1145360]
        .header_image
        .as_ref()
        .unwrap()
        .ends_with("header.jpg"));
    assert!(idx_tw[&292030]
        .header_image
        .as_ref()
        .unwrap()
        .ends_with("header_tchinese.jpg"));
    assert!(idx_tw[&292030]
        .small_capsule
        .as_ref()
        .unwrap()
        .ends_with("header_tchinese.jpg"));

    // 3. English: picks English default assets
    let idx_en = build_local_game_image_index_for_lang(&steam_root, None, "english");
    assert!(idx_en[&1145360]
        .small_capsule
        .as_ref()
        .unwrap()
        .ends_with("capsule_231x87.jpg"));
    assert!(idx_en[&1145360]
        .header_image
        .as_ref()
        .unwrap()
        .ends_with("header.jpg"));
    assert!(idx_en[&1145360].small_capsule_exact);
    assert!(idx_en[&1145360].header_image_exact);
    assert!(!idx_en[&292030].small_capsule_exact);
}

#[test]
fn test_store_browse_assets_extraction() {
    let mut rec = GameRecord::new(2358720);
    steamfolio::enricher::apply_store_browse_item(
        &mut rec,
        &json!({
            "appid": 2358720,
            "success": 1,
            "visible": true,
            "name": "黑神话：悟空",
            "assets": {
                "asset_url_format": "steam/apps/2358720/${FILENAME}?t=1724136154",
                "small_capsule": "a1b2c3/capsule_231x87_schinese.jpg",
                "header": "d4e5f6/header_schinese.jpg"
            }
        }),
    );
    assert_eq!(
        rec.small_capsule,
        "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/2358720/a1b2c3/capsule_231x87_schinese.jpg?t=1724136154"
    );
    assert_eq!(
        rec.header_image,
        "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/2358720/d4e5f6/header_schinese.jpg?t=1724136154"
    );
}

#[test]
fn test_single_instance_lock_blocks_second_and_releases_on_drop() {
    use steamfolio::single_instance::{
        acquire_gui_single_instance, notify_running_gui_mcp_sync, LocalIpcEvent,
        SingleInstanceAcquire,
    };

    let tmp = TempDir::new().unwrap();

    // 1. First instance acquires exclusive kernel lock
    let mut guard1 = match acquire_gui_single_instance(tmp.path()).unwrap() {
        SingleInstanceAcquire::Acquired(g) => g,
        SingleInstanceAcquire::AlreadyRunning => panic!("first instance must acquire lock"),
    };
    let ipc_rx = guard1.take_ipc_receiver();

    // 2. Second instance in the same data dir MUST be rejected as AlreadyRunning
    match acquire_gui_single_instance(tmp.path()).unwrap() {
        SingleInstanceAcquire::AlreadyRunning => {}
        SingleInstanceAcquire::Acquired(_) => {
            panic!("second instance must NOT acquire lock while first holds it")
        }
    }

    // If loopback IPC bound cleanly (not blocked by a strict network sandbox), first instance
    // receives ActivateWindow for second launch and McpDiskSync for headless Stdio MCP writes!
    if let Some(rx) = ipc_rx {
        if let Ok(ev) = rx.recv_timeout(std::time::Duration::from_millis(400)) {
            assert_eq!(ev, LocalIpcEvent::ActivateWindow);
            notify_running_gui_mcp_sync(tmp.path(), "manage_collections");
            let sync_ev = rx.recv_timeout(std::time::Duration::from_millis(400)).unwrap();
            assert_eq!(
                sync_ev,
                LocalIpcEvent::McpDiskSync("manage_collections".to_string())
            );
        }
    }

    // 3. Once first instance exits (drops guard), a new launch cleanly acquires the lock again
    drop(guard1);
    // Notifying when no GUI is running must safely no-op without panicking
    notify_running_gui_mcp_sync(tmp.path(), "scan_library");
    match acquire_gui_single_instance(tmp.path()).unwrap() {
        SingleInstanceAcquire::Acquired(_guard3) => {}
        SingleInstanceAcquire::AlreadyRunning => {
            panic!("lock must be released after first instance exits")
        }
    }
}

#[test]
fn test_backup_timestamp_format_and_safe_delete() {
    use steamfolio::steam_writer::{format_backup_timestamp, SteamCollectionWriter};

    assert_eq!(
        format_backup_timestamp("2026-12-24T15:30:12"),
        "2026-12-24 15:30:12"
    );
    assert_eq!(
        format_backup_timestamp("2026-12-24T15:30:12.456+08:00"),
        "2026-12-24 15:30:12"
    );
    assert_eq!(
        format_backup_timestamp("2026-12-24 15:30:12"),
        "2026-12-24 15:30:12"
    );

    let tmp = TempDir::new().unwrap();
    let ud = tmp.path().join("userdata/12345");
    let bak_root = tmp.path().join("backups");
    let writer = SteamCollectionWriter::new(&ud, &bak_root, 12345);

    // Create a legacy backup containing "T" in meta.json
    let legacy_dir = writer.backup_dir.join("20261224_120000_000");
    fs::create_dir_all(&legacy_dir).unwrap();
    fs::write(
        legacy_dir.join("meta.json"),
        json!({
            "backup_id": "20261224_120000_000",
            "created_at": "2026-12-24T12:00:00",
            "action": "apply"
        })
        .to_string(),
    )
    .unwrap();

    let list = writer.list_backups();
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].get("created_at").and_then(|v| v.as_str()),
        Some("2026-12-24 12:00:00")
    );

    // Reject path traversal
    assert!(writer.delete_backup("../12345").is_err());
    assert!(writer.delete_backup("..").is_err());

    // Valid delete removes backup cleanly
    writer.delete_backup("20261224_120000_000").unwrap();
    assert!(writer.list_backups().is_empty());
}

#[test]
fn test_dimension_numbering_skips_disabled_dimensions_and_mcp_copy() {
    use steamfolio::categorizer::{enabled_dimension_order, format_dimension_slot_badge};
    use steamfolio::mcp::mcp_tool_definitions;

    // 1. Verify MCP tool definitions use clean terminology (no "分类夹"/"小夹" or stale "Steam Cate")
    let mcp_str = mcp_tool_definitions().to_string();
    assert!(!mcp_str.contains("分类夹"), "MCP description must not use 分类夹");
    assert!(!mcp_str.contains("小夹"), "MCP description must not use 小夹");
    assert!(!mcp_str.contains("Steam Cate"), "MCP description must use SteamFolio");

    // 2. Simulate clean_large preset: disable reception, length, era, developer
    let mut cfg = AppConfig::default();
    cfg.naming_style = "pinned_hybrid".into();
    cfg.sub_item_logical_order = false;
    cfg.min_series_size = 2;
    for d in ["reception", "length", "era", "developer"] {
        cfg.dimensions.insert(d.into(), false);
    }

    let enabled = enabled_dimension_order(&cfg);
    assert_eq!(
        enabled,
        vec![
            "custom",
            "play_status",
            "genre",
            "multiplayer",
            "features",
            "series",
            "special"
        ]
    );
    // Disabled dimensions show "—" and enabled series cleanly gets "05" (no jump from 04 to 08!)
    assert_eq!(format_dimension_slot_badge("custom", "pinned_hybrid", &enabled), "#置顶");
    assert_eq!(format_dimension_slot_badge("play_status", "pinned_hybrid", &enabled), "01");
    assert_eq!(format_dimension_slot_badge("features", "pinned_hybrid", &enabled), "04");
    assert_eq!(format_dimension_slot_badge("reception", "pinned_hybrid", &enabled), "—");
    assert_eq!(format_dimension_slot_badge("series", "pinned_hybrid", &enabled), "05");
    assert_eq!(format_dimension_slot_badge("special", "pinned_hybrid", &enabled), "~沉底");

    // CategorizationEngine uses the same contiguous numbering
    let mut games = BTreeMap::new();
    for (id, name) in [(10, "Resident Evil 2"), (11, "Resident Evil 4")] {
        let mut r = GameRecord::new(id);
        r.name = name.into();
        r.playtime_minutes = 600;
        r.tags.insert("Horror".into(), 500);
        games.insert(id, r);
    }
    let plans = CategorizationEngine::new(cfg.clone()).categorize(&mut games);
    let names: Vec<String> = plans.into_iter().map(|p| p.name).collect();
    assert!(names.iter().any(|n| n.starts_with("01.[状态]")));
    assert!(names.iter().any(|n| n.starts_with("02.[题材]")));
    assert!(
        names.iter().any(|n| n == "05.[系列] 生化危机 / Resident Evil"),
        "expected contiguous 05.[系列], got: {:?}",
        names
    );

    // 3. Disabling `custom` in `numbered` starts enabled dims cleanly at 01 (never 00)
    cfg.naming_style = "numbered".into();
    cfg.dimensions.insert("custom".into(), false);
    let enabled_no_custom = enabled_dimension_order(&cfg);
    assert_eq!(format_dimension_slot_badge("custom", "numbered", &enabled_no_custom), "—");
    assert_eq!(format_dimension_slot_badge("play_status", "numbered", &enabled_no_custom), "01");
    assert_eq!(format_dimension_slot_badge("series", "numbered", &enabled_no_custom), "05");
    assert_eq!(format_dimension_slot_badge("special", "numbered", &enabled_no_custom), "06");
}

#[tokio::test]
async fn test_http_mcp_broadcasts_live_sync_only_for_mutating_tools() {
    use steamfolio::mcp::handle_mcp_jsonrpc;

    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("steam");
    let data_dir = tmp.path().join("data");
    let (sid64, _acc_id) = create_mock_steam_dir(&steam_root);

    let svc = Arc::new(SteamCateService::new(Some(&data_dir)).unwrap());
    svc.update_config_patch(&json!({
        "steam_path": steam_root.to_string_lossy(),
        "steam_id64": sid64,
    }))
    .unwrap();

    let mut rx = svc.subscribe_mcp_changes();

    // Read-only tool MUST NOT fire a live sync event
    let _ = handle_mcp_jsonrpc(
        &svc,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "get_library_summary", "arguments": {} }
        }),
    )
    .await;
    assert!(rx.try_recv().is_err(), "read-only tool should not emit sync event");

    // Mutating tool: scan_library -> MUST broadcast "scan_library"
    let _ = handle_mcp_jsonrpc(
        &svc,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "scan_library", "arguments": { "offline_only": true } }
        }),
    )
    .await;
    assert_eq!(rx.try_recv().ok().as_deref(), Some("scan_library"));

    // Mutating tool: update_categorization_config -> MUST broadcast "update_categorization_config"
    let _ = handle_mcp_jsonrpc(
        &svc,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "update_categorization_config",
                "arguments": { "naming_style": "numbered" }
            }
        }),
    )
    .await;
    assert_eq!(
        rx.try_recv().ok().as_deref(),
        Some("update_categorization_config")
    );

    // Mutating tool: manage_collections -> MUST broadcast "manage_collections"
    let _ = handle_mcp_jsonrpc(
        &svc,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "manage_collections",
                "arguments": {
                    "action": "add_custom_rule",
                    "name": "MCP 实时同步测试",
                    "tags_any": ["Action"]
                }
            }
        }),
    )
    .await;
    assert_eq!(rx.try_recv().ok().as_deref(), Some("manage_collections"));
}

#[test]
fn test_shareable_json_and_markdown_export_sanitize_and_import_roundtrip() {
    use steamfolio::models::CollectionPlan;
    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("steam");
    let data_dir_a = tmp.path().join("data_a");
    let data_dir_b = tmp.path().join("data_b");
    let (sid64, _acc_id) = create_mock_steam_dir(&steam_root);

    // User A scans library and exports both JSON and Markdown
    let svc_a = SteamCateService::new(Some(&data_dir_a)).unwrap();
    svc_a
        .update_config_patch(&json!({
            "steam_path": steam_root.to_string_lossy(),
            "steam_id64": sid64,
        }))
        .unwrap();
    {
        let mut st = svc_a.state.write().unwrap();
        let mut g1 = GameRecord::new(1001);
        // Inject unusual Unicode line/paragraph separators to ensure sanitization!
        g1.name = "Alpha\u{2028}Line\u{2029}Game".into();
        g1.playtime_minutes = 600;
        let mut g2 = GameRecord::new(1002);
        g2.name = "Beta Roguelike".into();
        let mut g3 = GameRecord::new(9999);
        g3.name = "Only Owned By A".into();
        st.games.insert(1001, g1);
        st.games.insert(1002, g2);
        st.games.insert(9999, g3);
        st.plans = vec![
            CollectionPlan {
                collection_id: "scate-status-deep".into(),
                name: "01.[状态] 4.深度沉迷 (20~100小时)".into(),
                dimension: "play_status".into(),
                app_ids: vec![1001, 1002],
                description: "test".into(),
            },
            CollectionPlan {
                collection_id: "scate-genre-onlya".into(),
                name: "02.[题材] A 专属分类".into(),
                dimension: "genre".into(),
                app_ids: vec![9999],
                description: "test".into(),
            },
        ];
    }

    let json_path = tmp.path().join("shared.json");
    let md_path = tmp.path().join("shared.md");
    svc_a.export_reports("json", Some(&json_path)).unwrap();
    svc_a.export_reports("markdown", Some(&md_path)).unwrap();

    // 1. Neither JSON nor Markdown may contain raw U+2028 / U+2029 (VSCode unusual line terminators)
    let json_raw = fs::read_to_string(&json_path).unwrap();
    assert!(!json_raw.contains('\u{2028}'));
    assert!(!json_raw.contains('\u{2029}'));
    assert!(json_raw.contains("\"schema\": \"steamfolio-collections-v1\""));
    assert!(!json_raw.contains("\"games\": ["), "compact share JSON must not dump bloated full GameRecords");

    let md_raw = fs::read_to_string(&md_path).unwrap();
    assert!(!md_raw.contains('\u{2028}'));
    assert!(!md_raw.contains('\u{2029}'));

    // 2. User B owns 1001 (in file) and 2002 (NOT in file), does NOT own 1002 or 9999
    let svc_b = SteamCateService::new(Some(&data_dir_b)).unwrap();
    {
        let mut st = svc_b.state.write().unwrap();
        let mut g1 = GameRecord::new(1001);
        g1.name = "Alpha Game".into();
        let mut g_unmatched = GameRecord::new(2002);
        g_unmatched.name = "Unmatched Game".into();
        st.games.insert(1001, g1);
        st.games.insert(2002, g_unmatched);
    }

    // Import JSON
    let res_json = svc_b.import_collections_from_file(&json_path).unwrap();
    assert_eq!(res_json["matched_games"], 1);
    assert_eq!(res_json["unmatched_games"], 1);
    assert_eq!(res_json["skipped_empty_collections"], 1);
    assert_eq!(res_json["imported_collections"], 2); // 1 matched collection + 1 待分类
    {
        let st = svc_b.state.read().unwrap();
        assert_eq!(
            st.games[&1001].assigned_categories,
            vec!["01.[状态] 4.深度沉迷 (20~100小时)".to_string()]
        );
        assert!(st.games[&2002]
            .assigned_categories
            .iter()
            .any(|c| c.contains("待分类")));
    }

    // Import Markdown (including heading with embedded parens `(20~100小时) (2)`!)
    let res_md = svc_b.import_collections_from_file(&md_path).unwrap();
    assert_eq!(res_md["format"], "markdown");
    assert_eq!(res_md["matched_games"], 1);
    assert_eq!(res_md["unmatched_games"], 1);
    {
        let st = svc_b.state.read().unwrap();
        assert_eq!(
            st.games[&1001].assigned_categories,
            vec!["01.[状态] 4.深度沉迷 (20~100小时)".to_string()]
        );
        assert!(st.games[&2002]
            .assigned_categories
            .iter()
            .any(|c| c.contains("待分类")));
    }
}

#[test]
fn test_updater_semver_changelog_and_bundle_detection() {
    use steamfolio::ui::{parse_inline_markdown, InlineSpanKind};
    use steamfolio::updater::{
        find_macos_app_bundle, is_newer_version, parse_latest_from_changelog,
        parse_release_tag_from_url, parse_section_from_changelog, parse_semver,
        parse_version_from_cargo_toml,
    };

    assert_eq!(parse_semver("v1.0.1"), Some((1, 0, 1)));
    assert_eq!(parse_semver("1.2.10-beta.1"), Some((1, 2, 10)));
    assert!(is_newer_version("1.0.1", "v1.0.2"));
    assert!(is_newer_version("1.0.2", "v1.0.10"));
    assert!(!is_newer_version("1.0.10", "v1.0.2"));
    assert!(!is_newer_version("1.0.1", "v1.0.1"));

    assert_eq!(
        parse_release_tag_from_url("https://github.com/oXnMe/steamfolio/releases/tag/v1.0.3"),
        Some("1.0.3".to_string())
    );
    assert_eq!(
        parse_release_tag_from_url("https://github.com/oXnMe/steamfolio/releases/tag/v1.2.4?foo=bar"),
        Some("1.2.4".to_string())
    );
    assert_eq!(
        parse_release_tag_from_url("https://github.com/oXnMe/steamfolio/releases"),
        None
    );

    let sample_cl = "# Changelog\n\n## [v1.2.0] - 2026-12-26\n\n### 新增\n- 自动更新功能\n\n## [v1.0.1] - 2026-12-25\n- 旧修复\n";
    let (ver, notes) = parse_latest_from_changelog(sample_cl).unwrap();
    assert_eq!(ver, "1.2.0");
    assert!(notes.contains("自动更新功能"));
    assert!(!notes.contains("旧修复"));

    let sec_101 = parse_section_from_changelog(sample_cl, "1.0.1").unwrap();
    assert!(sec_101.contains("旧修复"));
    assert!(!sec_101.contains("自动更新功能"));

    let (plain, spans) = parse_inline_markdown("**分类体检**：新增 `audit_collection_quality` 工具");
    assert_eq!(plain, "分类体检：新增 audit_collection_quality 工具");
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].1, InlineSpanKind::Bold);
    assert_eq!(&plain[spans[0].0.clone()], "分类体检");
    assert_eq!(spans[1].1, InlineSpanKind::Code);
    assert_eq!(&plain[spans[1].0.clone()], "audit_collection_quality");

    let sample_toml = "[package]\nname = \"steamfolio\"\nversion = \"1.2.0\"\n";
    assert_eq!(parse_version_from_cargo_toml(sample_toml).as_deref(), Some("1.2.0"));

    assert_eq!(
        find_macos_app_bundle(Path::new("/Applications/SteamFolio.app/Contents/MacOS/steamfolio")),
        Some(std::path::PathBuf::from("/Applications/SteamFolio.app"))
    );
    assert_eq!(
        find_macos_app_bundle(Path::new("/Users/dev/project/target/release/steamfolio")),
        None
    );
}

#[test]
fn test_cloud_writer_dynamic_collection_guard_and_plan_hash() {
    use steamfolio::models::CollectionPlan;
    use steamfolio::steam_writer::SteamCollectionWriter;

    let tmp = TempDir::new().unwrap();
    let userdata = tmp.path().join("userdata/12345");
    let backup_root = tmp.path().join("backups");
    let cloud_dir = userdata.join("config/cloudstorage");
    fs::create_dir_all(&cloud_dir).unwrap();

    // Seed an existing Steam dynamic collection (with `filterSpec`) using a managed-looking ID
    let dyn_val = json!({
        "id": "scate-dyn-clash",
        "name": "My Dynamic Deck Games",
        "added": [],
        "removed": [],
        "filterSpec": { "nFormatVersion": 2, "rgFilterGroups": [] }
    });
    let cloud_entries = json!([
        [
            "user-collections.scate-dyn-clash",
            {
                "key": "user-collections.scate-dyn-clash",
                "timestamp": 1700000000,
                "value": dyn_val.to_string(),
                "version": "1",
                "conflictResolutionMethod": "custom",
                "strMethodId": "union-collections"
            }
        ]
    ]);
    fs::write(
        cloud_dir.join("cloud-storage-namespace-1.json"),
        serde_json::to_string(&cloud_entries).unwrap(),
    )
    .unwrap();

    let writer = SteamCollectionWriter::new(&userdata, &backup_root, 12345);
    let colliding_plans = vec![CollectionPlan {
        collection_id: "scate-dyn-clash".into(),
        name: "Colliding Static Plan".into(),
        dimension: "custom".into(),
        app_ids: vec![100, 200],
        description: "test".into(),
    }];

    // 1. Writer MUST refuse to overwrite an existing dynamic collection (`filterSpec`)!
    let err = writer
        .apply_with_hash(&colliding_plans, false, true, None, "test")
        .unwrap_err();
    assert!(
        err.to_string().contains("动态收藏夹") || err.to_string().contains("filterSpec"),
        "Expected dynamic collection protection error, got: {}",
        err
    );

    // 2. Non-colliding plan produces a deterministic `plan_hash` in preview_diff()
    let safe_plans = vec![CollectionPlan {
        collection_id: "scate-genre-safe".into(),
        name: "02.[题材] 肉鸽".into(),
        dimension: "genre".into(),
        app_ids: vec![1145360, 646570],
        description: "test".into(),
    }];
    let diff1 = writer.preview_diff(&safe_plans, false).unwrap();
    let diff2 = writer.preview_diff(&safe_plans, false).unwrap();
    let hash1 = diff1["plan_hash"].as_str().unwrap();
    assert_eq!(hash1.len(), 40);
    assert_eq!(hash1, diff2["plan_hash"].as_str().unwrap());

    // 3. Passing a mismatched `plan_hash` MUST be rejected
    let mismatch_err = writer
        .apply_with_hash(&safe_plans, false, true, Some("0000deadbeef"), "test")
        .unwrap_err();
    assert!(mismatch_err.to_string().contains("plan_hash"));

    // 4. Passing the exact `plan_hash` succeeds and preserves the dynamic collection untouched!
    let res = writer
        .apply_with_hash(&safe_plans, false, true, Some(hash1), "test")
        .unwrap();
    assert_eq!(res["plan_hash"].as_str(), Some(hash1));
    let written = fs::read_to_string(cloud_dir.join("cloud-storage-namespace-1.json")).unwrap();
    assert!(written.contains("filterSpec"));
    assert!(written.contains("user-collections.scate-genre-safe"));
}

#[test]
fn test_steamcmd_pics_fallback_and_dynamic_populartags() {
    let pop_raw = r#"[
        {"tagid": 19, "name": "Action"},
        {"tagid": 999888, "name": "Mythic Sandbox"}
    ]"#;
    let extra = parse_populartags_json(pop_raw);
    assert_eq!(extra.get(&999888).map(String::as_str), Some("Mythic Sandbox"));

    let mut rec = GameRecord::new(17585);
    rec.is_delisted = true;
    rec.store_tag_ids.push(999888);

    // Backfill unresolved tag IDs from dynamic populartags
    backfill_unresolved_tag_ids(&mut rec, &extra);
    assert!(rec.tags.contains_key("Mythic Sandbox"));

    // Apply SteamCMD PICS payload for a delisted game
    let pics = json!({
        "status": "success",
        "data": {
            "17585": {
                "common": {
                    "name": "Archived Classic",
                    "type": "Game",
                    "developer": "Old Studio",
                    "publisher": "Classic Pub",
                    "steam_release_date": "1325376000",
                    "oslist": "windows,macos",
                    "store_tags": {
                        "0": "19",
                        "1": "29482",
                        "2": "999888"
                    },
                    "languages": {
                        "schinese": "1",
                        "english": "1"
                    }
                }
            }
        }
    });
    apply_steamcmd_payload(&mut rec, &pics, Some(&extra));
    assert_eq!(rec.name, "Archived Classic");
    assert_eq!(rec.app_type, "game");
    assert_eq!(rec.developers, vec!["Old Studio"]);
    assert_eq!(rec.publishers, vec!["Classic Pub"]);
    assert_eq!(rec.release_year, Some(2012));
    assert!(rec.tags.contains_key("Action"));
    assert!(rec.tags.contains_key("Souls-like"));
    assert!(rec.tags.contains_key("Mythic Sandbox"));
    assert!(rec.has_chinese());
    assert!(rec.os_list.contains(&"macos".to_string()));
}

#[test]
fn test_audit_collection_quality_jaccard_bloat_and_fragments() {
    use steamfolio::models::CollectionPlan;

    let mut games = BTreeMap::new();
    for id in 1u64..=12 {
        let mut g = GameRecord::new(id);
        g.name = format!("Game {}", id);
        g.app_type = "game".into();
        if id == 12 {
            g.assigned_categories.push("~ [特殊] 待分类 / 信息不足".into());
        }
        games.insert(id, g);
    }

    let plans = vec![
        CollectionPlan {
            collection_id: "g1".into(),
            name: "02.[题材] 动作肉鸽".into(),
            dimension: "genre".into(),
            app_ids: vec![1, 2, 3, 4, 5],
            description: "".into(),
        },
        CollectionPlan {
            collection_id: "g2".into(),
            name: "02.[题材] 动作冒险".into(),
            dimension: "genre".into(),
            app_ids: vec![1, 2, 3, 4, 6], // Jaccard = 4 / 6 = 0.667
            description: "".into(),
        },
        CollectionPlan {
            collection_id: "g3".into(),
            name: "02.[题材] 类魂".into(),
            dimension: "genre".into(),
            app_ids: vec![1, 7], // fragment (<=3)
            description: "".into(),
        },
        CollectionPlan {
            collection_id: "g4".into(),
            name: "02.[题材] 平台跳跃".into(),
            dimension: "genre".into(),
            app_ids: vec![1, 8, 9], // game #1 now has 4 genres -> bloated!
            description: "".into(),
        },
    ];

    let report = audit_collection_quality(&games, &plans, Some("genre"), 0.25, 3);
    assert_eq!(report.visible_games, 12);
    assert_eq!(report.bloated_games_count, 1);
    assert_eq!(report.uncategorized_count, 1);
    assert_eq!(report.fragment_collections.len(), 2);
    assert!(!report.overlap_pairs.is_empty());
    let top = &report.overlap_pairs[0];
    assert_eq!(top.intersection, 4);
    assert_eq!(top.union, 6);
    assert!((top.jaccard - 0.667).abs() < 0.01);
}

#[tokio::test]
async fn test_incremental_newly_added_and_mcp_audit_tool() {
    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("steam");
    let data_dir = tmp.path().join("data");
    let (sid64, _acc_id) = create_mock_steam_dir(&steam_root);

    let service = Arc::new(SteamCateService::new(Some(&data_dir)).unwrap());
    service
        .update_config_patch(&json!({
            "steam_path": steam_root.to_string_lossy(),
            "steam_id64": sid64,
        }))
        .unwrap();

    // First scan has no prior snapshot -> newly_added_count is 0
    let d1 = service.scan_and_enrich(true, None, None).await.unwrap();
    assert_eq!(d1["newly_added_count"], 0);

    // Add a brand-new installed app manifest on disk before second scan
    let steamapps = steam_root.join("steamapps");
    fs::write(
        steamapps.join("appmanifest_987654.acf"),
        r#""AppState" { "appid" "987654" "name" "Brand New Indie Gem" "StateFlags" "4" }"#,
    )
    .unwrap();

    let d2 = service.scan_and_enrich(true, None, None).await.unwrap();
    assert_eq!(d2["newly_added_count"], 1);

    // MCP `query_games(filter = "newly_added")` MUST return app 987654
    let q_resp = steamfolio::mcp::handle_mcp_jsonrpc(
        &service,
        json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "tools/call",
            "params": {
                "name": "query_games",
                "arguments": { "filter": "newly_added" }
            }
        }),
    )
    .await
    .unwrap();
    let q_text = q_resp["result"]["content"][0]["text"].as_str().unwrap();
    let q_json: Value = serde_json::from_str(q_text).unwrap();
    assert_eq!(q_json["total_matched"], 1);
    assert_eq!(q_json["games"][0]["app_id"], 987654);

    // MCP `audit_collection_quality` tool MUST succeed and return structured JSON
    let a_resp = steamfolio::mcp::handle_mcp_jsonrpc(
        &service,
        json!({
            "jsonrpc": "2.0",
            "id": 22,
            "method": "tools/call",
            "params": {
                "name": "audit_collection_quality",
                "arguments": { "dimension": "genre", "overlap_threshold": 0.25 }
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(a_resp["result"]["isError"], json!(false));
    let a_text = a_resp["result"]["content"][0]["text"].as_str().unwrap();
    let a_json: Value = serde_json::from_str(a_text).unwrap();
    assert!(a_json.get("avg_genres_per_game").is_some());
    assert!(a_json.get("overlap_pairs").is_some());
}

#[tokio::test]
async fn test_exclude_unowned_history_and_family_share_accuracy() {
    use steamfolio::ui::SearchHaystack;

    // 1. Verify tiered search matching ranks title hits above tag-only hits ("Great Soundtrack" vs "Soundtrack")
    let title_hit = SearchHaystack {
        primary: "arcade official soundtrack\x1f2021440".into(),
        secondary: "pavel repin".into(),
        tags: "free to play".into(),
        sort_name: "arcade official soundtrack".into(),
    };
    let tag_only_hit = SearchHaystack {
        primary: "bloons td 6\x1f960090".into(),
        secondary: "ninja kiwi".into(),
        tags: "tower defense\x1fgreat soundtrack".into(),
        sort_name: "bloons td 6".into(),
    };
    assert_eq!(title_hit.match_tier("sound"), Some(0));
    assert_eq!(tag_only_hit.match_tier("sound"), Some(2));
    assert!(title_hit.match_tier("sound") < tag_only_hit.match_tier("sound"));

    // 2. Verify `exclude_unowned_history` (default true) filters uninstalled localconfig-only
    //    trials/demos when `packageinfo.vdf` licenses exist, while keeping licensed & installed games!
    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("steam");
    let data_dir = tmp.path().join("data");
    let (sid64, acc_id) = create_mock_steam_dir(&steam_root);

    // Add a v28 packageinfo.vdf licensing AppID 1145360 (owned Hades) AND AppID 292030 (uninstalled Steam Family shared Witcher 3),
    // NOT 223670 (which is only in localconfig with playtime)
    let appcache = steam_root.join("appcache");
    fs::create_dir_all(&appcache).unwrap();
    let mut pkg_blob = Vec::new();
    pkg_blob.extend_from_slice(&0x06565528u32.to_le_bytes()); // v28
    pkg_blob.extend_from_slice(&1u32.to_le_bytes()); // universe
    pkg_blob.extend_from_slice(&42u32.to_le_bytes()); // pkg_id
    pkg_blob.extend_from_slice(&[0u8; 20]); // sha1
    pkg_blob.extend_from_slice(&1u32.to_le_bytes()); // change_number
    pkg_blob.extend_from_slice(&0u64.to_le_bytes()); // pics_token
    pkg_blob.extend_from_slice(&encode_bvdf(
        &[(
            "42",
            MockVal::Obj(vec![(
                "appids",
                MockVal::Obj(vec![("0", MockVal::Int(1145360)), ("1", MockVal::Int(292030))]),
            )]),
        )],
        None,
    ));
    pkg_blob.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    fs::write(appcache.join("packageinfo.vdf"), pkg_blob).unwrap();

    // Seed cached Web API ownership for this account: owns ONLY 1145360 (NOT 292030!)
    // so 292030 is an uninstalled Steam Family shared license in packageinfo.vdf!
    let service = Arc::new(SteamCateService::new(Some(&data_dir)).unwrap());
    service
        .cache
        .set_kv_raw(&format!("owned_app_ids_{}", sid64), "[1145360]")
        .unwrap();

    // Add an uninstalled free-weekend entry in localconfig (AppID 223670, playtime=1380)
    let lc_path = steam_root
        .join("userdata")
        .join(acc_id.to_string())
        .join("config")
        .join("localconfig.vdf");
    let old_lc = fs::read_to_string(&lc_path).unwrap();
    let patched_lc = old_lc.replace(
        "\"apps\"\n        {",
        "\"apps\"\n        {\n          \"223670\" { \"Playtime\" \"1380\" }",
    );
    assert!(patched_lc.contains("223670"));
    fs::write(&lc_path, patched_lc).unwrap();

    assert!(service.get_config().exclude_unowned_history);
    service
        .update_config_patch(&json!({
            "steam_path": steam_root.to_string_lossy(),
            "steam_id64": sid64,
        }))
        .unwrap();

    // Default (`exclude_unowned_history = true`):
    // - 223670 (localconfig-only free weekend) is pruned
    // - 1145360 (owned) is NOT family_shared
    // - 292030 (uninstalled Steam Family license in packageinfo.vdf, not in owned set) IS marked family_shared!
    let diag1 = service.scan_and_enrich(true, None, None).await.unwrap();
    assert!(diag1["unowned_history_filtered"].as_u64().unwrap_or(0) >= 1);
    {
        let st = service.state.read().unwrap();
        assert!(!st.games.contains_key(&223670));
        assert!(!st.games[&1145360].is_family_shared);
        assert!(
            st.games[&292030].is_family_shared,
            "uninstalled Steam Family game in packageinfo.vdf must be marked family_shared"
        );
    }

    // Opt-out (`exclude_unowned_history = false`): 223670 is retained, and STILL NOT falsely marked family_shared!
    service
        .update_config_patch(&json!({ "exclude_unowned_history": false }))
        .unwrap();
    let diag2 = service.scan_and_enrich(true, None, None).await.unwrap();
    assert_eq!(diag2["unowned_history_filtered"], 0);
    {
        let st = service.state.read().unwrap();
        let g = st.games.get(&223670).expect("223670 should be kept when option is disabled");
        assert!(!g.is_family_shared, "uninstalled localconfig trial must never be marked family_shared");
    }

    // 3. Verify `packageinfo.vdf` detailed classifier skips EA Play (`billingtype=9`/`licensetype=3`),
    //    expired Free Weekend (`expirytime` in past), and flags `FreeOnDemand` (`billingtype=12`) as non-paid!
    use steamfolio::vdf_parser::parse_packageinfo_vdf_detailed;
    let pkg2_path = tmp.path().join("pkg_detailed.vdf");
    let mut b2 = Vec::new();
    b2.extend_from_slice(&0x06565528u32.to_le_bytes());
    b2.extend_from_slice(&1u32.to_le_bytes());
    // Sub 100: EA Play recurring subscription (billingtype=9, licensetype=3)
    b2.extend_from_slice(&100u32.to_le_bytes());
    b2.extend_from_slice(&[0u8; 32]);
    b2.extend_from_slice(&encode_bvdf(
        &[(
            "100",
            MockVal::Obj(vec![
                ("billingtype", MockVal::Int(9)),
                ("licensetype", MockVal::Int(3)),
                ("appids", MockVal::Obj(vec![("0", MockVal::Int(1517290))])),
            ]),
        )],
        None,
    ));
    // Sub 101: Expired Free Weekend (Diablo IV, expirytime = 1700000000)
    b2.extend_from_slice(&101u32.to_le_bytes());
    b2.extend_from_slice(&[0u8; 32]);
    b2.extend_from_slice(&encode_bvdf(
        &[(
            "101",
            MockVal::Obj(vec![
                ("billingtype", MockVal::Int(7)),
                ("licensetype", MockVal::Int(1)),
                ("extended", MockVal::Obj(vec![("expirytime", MockVal::Int(1700000000))])),
                ("appids", MockVal::Obj(vec![("0", MockVal::Int(2344520))])),
            ]),
        )],
        None,
    ));
    // Sub 102: Free-on-Demand (+1 giveaway, billingtype=12)
    b2.extend_from_slice(&102u32.to_le_bytes());
    b2.extend_from_slice(&[0u8; 32]);
    b2.extend_from_slice(&encode_bvdf(
        &[(
            "102",
            MockVal::Obj(vec![
                ("billingtype", MockVal::Int(12)),
                ("licensetype", MockVal::Int(1)),
                ("appids", MockVal::Obj(vec![("0", MockVal::Int(555111))])),
            ]),
        )],
        None,
    ));
    // Sub 103: Standard paid permanent purchase (billingtype=10 BillOnceOrCDKey)
    b2.extend_from_slice(&103u32.to_le_bytes());
    b2.extend_from_slice(&[0u8; 32]);
    b2.extend_from_slice(&encode_bvdf(
        &[(
            "103",
            MockVal::Obj(vec![
                ("billingtype", MockVal::Int(10)),
                ("licensetype", MockVal::Int(1)),
                ("appids", MockVal::Obj(vec![("0", MockVal::Int(292030))])),
            ]),
        )],
        None,
    ));
    b2.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    fs::write(&pkg2_path, b2).unwrap();

    let detailed = parse_packageinfo_vdf_detailed(&pkg2_path).unwrap();
    let now = 1800000000i64;
    assert!(detailed[&100].is_temporary_or_subscription(now));
    assert!(detailed[&101].is_temporary_or_subscription(now));
    assert!(!detailed[&102].is_temporary_or_subscription(now));
    assert!(detailed[&102].is_free_or_promo());
    assert!(!detailed[&102].is_paid_permanent(now));
    assert!(detailed[&103].is_paid_permanent(now));

    // Sub 104: EA Play vault sub with BOTH boolean `mastersub=1` AND `mastersubscriptionappid=1289670`
    // Sub 105: RecurringOption license (licensetype = 6)
    // Sub 106: Timed trial (extended.timedtrialminutes = 600)
    // Sub 107: Paid permanent package with package-level extended.exfgls = 1
    // Sub 108: Normal paid game that grants a bonus guest pass (`onpurchasegrantguestpass1`) — MUST stay paid!
    let pkg3_path = tmp.path().join("packageinfo_mastersub.vdf");
    let mut b3 = Vec::new();
    b3.extend_from_slice(&0x0656_5528u32.to_le_bytes());
    b3.extend_from_slice(&1u32.to_le_bytes());
    b3.extend_from_slice(&104u32.to_le_bytes());
    b3.extend_from_slice(&[0u8; 32]);
    b3.extend_from_slice(&encode_bvdf(
        &[(
            "104",
            MockVal::Obj(vec![
                ("billingtype", MockVal::Int(1)),
                ("licensetype", MockVal::Int(1)),
                (
                    "extended",
                    MockVal::Obj(vec![
                        ("mastersub", MockVal::Int(1)),
                        ("mastersubscriptionappid", MockVal::Int(1289670)),
                    ]),
                ),
                ("appids", MockVal::Obj(vec![("0", MockVal::Int(17460))])),
            ]),
        )],
        None,
    ));
    b3.extend_from_slice(&105u32.to_le_bytes());
    b3.extend_from_slice(&[0u8; 32]);
    b3.extend_from_slice(&encode_bvdf(
        &[(
            "105",
            MockVal::Obj(vec![
                ("billingtype", MockVal::Int(1)),
                ("licensetype", MockVal::Int(6)),
                ("appids", MockVal::Obj(vec![("0", MockVal::Int(1233550))])),
            ]),
        )],
        None,
    ));
    b3.extend_from_slice(&106u32.to_le_bytes());
    b3.extend_from_slice(&[0u8; 32]);
    b3.extend_from_slice(&encode_bvdf(
        &[(
            "106",
            MockVal::Obj(vec![
                ("billingtype", MockVal::Int(1)),
                ("licensetype", MockVal::Int(1)),
                (
                    "extended",
                    MockVal::Obj(vec![("timedtrialminutes", MockVal::Int(600))]),
                ),
                ("appids", MockVal::Obj(vec![("0", MockVal::Int(17390))])),
            ]),
        )],
        None,
    ));
    b3.extend_from_slice(&107u32.to_le_bytes());
    b3.extend_from_slice(&[0u8; 32]);
    b3.extend_from_slice(&encode_bvdf(
        &[(
            "107",
            MockVal::Obj(vec![
                ("billingtype", MockVal::Int(10)),
                ("licensetype", MockVal::Int(1)),
                ("extended", MockVal::Obj(vec![("exfgls", MockVal::Int(1))])),
                ("appids", MockVal::Obj(vec![("0", MockVal::Int(47890))])),
            ]),
        )],
        None,
    ));
    b3.extend_from_slice(&108u32.to_le_bytes());
    b3.extend_from_slice(&[0u8; 32]);
    b3.extend_from_slice(&encode_bvdf(
        &[(
            "108",
            MockVal::Obj(vec![
                ("billingtype", MockVal::Int(10)),
                ("licensetype", MockVal::Int(1)),
                (
                    "extended",
                    MockVal::Obj(vec![("onpurchasegrantguestpass1", MockVal::Int(9999))]),
                ),
                ("appids", MockVal::Obj(vec![("0", MockVal::Int(240))])),
            ]),
        )],
        None,
    ));
    b3.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    fs::write(&pkg3_path, b3).unwrap();

    let det3 = parse_packageinfo_vdf_detailed(&pkg3_path).unwrap();
    assert!(det3[&104].is_temporary_or_subscription(now));
    assert_eq!(det3[&104].master_sub_app_id, Some(1289670));
    assert!(!det3[&104].is_paid_permanent(now));
    assert!(det3[&105].is_temporary_or_subscription(now));
    assert!(det3[&106].is_temporary_or_subscription(now));
    assert!(!det3[&107].is_temporary_or_subscription(now));
    assert!(det3[&107].is_exfgls);
    assert!(!det3[&107].is_paid_permanent(now));
    assert!(!det3[&108].is_temporary_or_subscription(now));
    assert!(det3[&108].is_paid_permanent(now));
}

#[test]
fn test_store_browse_preserves_tool_type_and_non_game_detection() {
    use steamfolio::categorizer::detect_non_game_kind;
    use steamfolio::enricher::{apply_steamcmd_payload, apply_store_browse_item, apply_store_payload};

    let mut rec = GameRecord::new(222860);
    rec.name = "Left 4 Dead 2 Dedicated Server".to_string();
    rec.app_type = "tool".to_string();

    // Valve's IStoreBrowseService returns type=0 (generic App) for Tools/Dedicated Servers
    let browse_item = serde_json::json!({
        "success": 1,
        "visible": true,
        "appid": 222860,
        "type": 0,
        "name": "Left 4 Dead 2 Dedicated Server"
    });
    apply_store_browse_item(&mut rec, &browse_item);
    assert_eq!(rec.app_type, "tool", "StoreBrowse type=0 must not overwrite tool app_type");

    let store_item = serde_json::json!({
        "type": "game",
        "name": "Left 4 Dead 2 Dedicated Server"
    });
    apply_store_payload(&mut rec, &store_item);
    assert_eq!(rec.app_type, "tool", "Store appdetails must not overwrite tool app_type");

    // SteamCMD PICS should extract mastersubs_granting_app and upgrade game->tool
    let mut ea_rec = GameRecord::new(17460);
    ea_rec.app_type = "game".to_string();
    let pics_ea = serde_json::json!({
        "common": {
            "name": "Mass Effect (2007)",
            "type": "game",
            "mastersubs_granting_app": "1289670"
        }
    });
    apply_steamcmd_payload(&mut ea_rec, &pics_ea, None);
    assert_eq!(ea_rec.master_sub_app_id, Some(1289670));

    let mut tool_rec = GameRecord::new(830640);
    tool_rec.app_type = "game".to_string();
    apply_steamcmd_payload(
        &mut tool_rec,
        &serde_json::json!({"common": {"name": "DayZ Tools", "type": "Tool"}}),
        None,
    );
    assert_eq!(tool_rec.app_type, "tool");

    // Non-game title patterns catch editors, modkits, development kits, tools, dedicated servers
    for title in [
        "DayZ Tools",
        "112 Operator - Call Editor",
        "POSTed: POSTAL 2 Development Kit",
        "Starsandisland Modkit",
        "Left 4 Dead 2 Dedicated Server",
    ] {
        let mut r = GameRecord::new(1);
        r.name = title.to_string();
        assert_eq!(
            detect_non_game_kind(&r),
            Some("tool_software"),
            "expected tool_software for {}",
            title
        );
    }

    // Real games should NOT be falsely matched
    for title in ["Tools Up!", "Hello Kitty Island Adventure", "Mass Effect (2007)"] {
        let mut r = GameRecord::new(2);
        r.name = title.to_string();
        assert_eq!(detect_non_game_kind(&r), None, "false positive on {}", title);
    }
}

#[tokio::test]
async fn test_hubless_co_owned_pack_and_retired_ea_play_filtering() {
    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("steam");
    let data_dir = tmp.path().join("data");
    let (sid64, _) = create_mock_steam_dir(&steam_root);

    // Replace appinfo.vdf with realistic entries:
    // - 252730 (YDKJ Vol. 1 XL): owned, community_hub_visible=1
    // - 260080 (YDKJ Vol. 6): co-packaged in same paid sub 33692, NO community_hub_visible -> omitted by GetOwnedGames
    // - 1233550 (Rocket Arena): retired EA game (app_retired_publisher_request=1, publisher=Electronic Arts)
    // - 942850 (I Walk Among Zombies Adult): retired non-EA real Family Shared game (community_hub_visible=1, Sekai Project)
    // - 1238840 (Battlefield 1): unowned exfgls=1 + mastersubs_granting_app=1289670 -> proves EA Play locally
    let appcache = steam_root.join("appcache");
    fs::create_dir_all(&appcache).unwrap();
    write_mock_appinfo_v29(&appcache.join("appinfo.vdf"), vec![
        (
            252730,
            vec![(
                "common",
                MockVal::Obj(vec![
                    ("name", MockVal::Str("YOU DON'T KNOW JACK Vol. 1 XL")),
                    ("type", MockVal::Str("Game")),
                    ("community_hub_visible", MockVal::Str("1")),
                ]),
            )],
        ),
        (
            260080,
            vec![(
                "common",
                MockVal::Obj(vec![
                    ("name", MockVal::Str("YOU DON'T KNOW JACK Vol. 6 The Lost Gold")),
                    ("type", MockVal::Str("Game")),
                ]),
            )],
        ),
        (
            1233550,
            vec![(
                "common",
                MockVal::Obj(vec![
                    ("name", MockVal::Str("Rocket Arena")),
                    ("type", MockVal::Str("Game")),
                    ("community_hub_visible", MockVal::Str("1")),
                    ("app_retired_publisher_request", MockVal::Str("1")),
                    (
                        "associations",
                        MockVal::Obj(vec![(
                            "0",
                            MockVal::Obj(vec![
                                ("type", MockVal::Str("publisher")),
                                ("name", MockVal::Str("Electronic Arts")),
                            ]),
                        )]),
                    ),
                ]),
            )],
        ),
        (
            942850,
            vec![(
                "common",
                MockVal::Obj(vec![
                    ("name", MockVal::Str("I Walk Among Zombies Vol. 1 (Adult Version)")),
                    ("type", MockVal::Str("Game")),
                    ("community_hub_visible", MockVal::Str("1")),
                    ("app_retired_publisher_request", MockVal::Str("1")),
                    (
                        "associations",
                        MockVal::Obj(vec![(
                            "0",
                            MockVal::Obj(vec![
                                ("type", MockVal::Str("publisher")),
                                ("name", MockVal::Str("Sekai Project")),
                            ]),
                        )]),
                    ),
                ]),
            )],
        ),
        (
            1238840,
            vec![(
                "common",
                MockVal::Obj(vec![
                    ("name", MockVal::Str("Battlefield 1")),
                    ("type", MockVal::Str("Game")),
                    ("community_hub_visible", MockVal::Str("1")),
                    ("exfgls", MockVal::Str("1")),
                    ("mastersubs_granting_app", MockVal::Str("1289670")),
                ]),
            )],
        ),
    ]);

    // Build packageinfo.vdf v28 with:
    // - Sub 33692: YDKJ Classic Pack (252730 + 260080)
    // - Sub 981963: Rocket Arena (1233550)
    // - Sub 306101: I Walk Among Zombies Adult (942850)
    // - Sub 436120: Battlefield 1 (1238840)
    let mut pkg_blob = Vec::new();
    pkg_blob.extend_from_slice(&0x0656_5528u32.to_le_bytes());
    pkg_blob.extend_from_slice(&1u32.to_le_bytes());
    for (sub_id, sub_key, app_refs) in [
        (33692u32, "33692", vec![("0", MockVal::Int(252730)), ("1", MockVal::Int(260080))]),
        (981963u32, "981963", vec![("0", MockVal::Int(1233550))]),
        (306101u32, "306101", vec![("0", MockVal::Int(942850))]),
        (436120u32, "436120", vec![("0", MockVal::Int(1238840))]),
    ] {
        pkg_blob.extend_from_slice(&sub_id.to_le_bytes());
        pkg_blob.extend_from_slice(&[0u8; 32]);
        pkg_blob.extend_from_slice(&encode_bvdf(
            &[(
                sub_key,
                MockVal::Obj(vec![
                    ("billingtype", MockVal::Int(10)),
                    ("licensetype", MockVal::Int(1)),
                    ("appids", MockVal::Obj(app_refs)),
                ]),
            )],
            None,
        ));
    }
    pkg_blob.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    fs::write(appcache.join("packageinfo.vdf"), pkg_blob).unwrap();

    // Seed GetOwnedGames cache: owns 1145360 and 252730 (GetOwnedGames omits hubless 260080)
    let service = Arc::new(SteamCateService::new(Some(&data_dir)).unwrap());
    service
        .cache
        .set_kv_raw(&format!("owned_app_ids_{}", sid64), "[1145360, 252730]")
        .unwrap();
    service
        .update_config_patch(&json!({
            "steam_path": steam_root.to_string_lossy(),
            "steam_id64": sid64,
        }))
        .unwrap();

    let _ = service.scan_and_enrich(true, None, None).await.unwrap();
    let st = service.state.read().unwrap();

    // 260080: promoted to owned via co-packaged 252730 + missing community_hub_visible, NOT family_shared!
    let ydkj6 = st.games.get(&260080).expect("260080 must stay in user's own library");
    assert!(ydkj6.is_owned, "260080 should be promoted to owned");
    assert!(!ydkj6.is_family_shared, "260080 must NOT be marked family_shared");

    // 1233550 (Rocket Arena): retired EA game with EA Play detected -> pruned from library & NOT family_shared!
    assert!(
        !st.games.contains_key(&1233550),
        "retired unowned EA Play game Rocket Arena must be pruned"
    );

    // 942850 (I Walk Among Zombies Adult): retired non-EA real Family Shared game -> preserved as family_shared!
    let zombie = st.games.get(&942850).expect("942850 must stay in library");
    assert!(zombie.is_family_shared, "942850 must remain family_shared");
}

#[test]
fn test_manual_add_joins_existing_collections_without_duplicate_custom_prefix() {
    let mut games = BTreeMap::new();

    // Game 100: RPG game (auto-classified into RPG genre)
    let mut g100 = GameRecord::new(100);
    g100.name = "Classic RPG".into();
    g100.tags.insert("RPG".into(), 90);
    g100.tags.insert("Story Rich".into(), 80);
    games.insert(100, g100);

    // Game 200: FPS game (auto-classified into FPS genre)
    let mut g200 = GameRecord::new(200);
    g200.name = "Fast Shooter".into();
    g200.tags.insert("FPS".into(), 95);
    g200.tags.insert("First-Person".into(), 80);
    games.insert(200, g200);

    // Game 50 (smaller AppID than 100!): Puzzle game
    let mut g50 = GameRecord::new(50);
    g50.name = "Brain Teaser".into();
    g50.tags.insert("Puzzle".into(), 90);
    games.insert(50, g50);

    let mut cfg = AppConfig::default();
    cfg.min_collection_size = 1;
    let engine0 = CategorizationEngine::new(cfg.clone());
    let base_plans = engine0.categorize(&mut games.clone());
    let rpg_col = base_plans
        .iter()
        .find(|p| p.app_ids.contains(&100) && p.dimension == "genre")
        .expect("expected RPG genre collection")
        .name
        .clone();
    let fps_col = base_plans
        .iter()
        .find(|p| p.app_ids.contains(&200) && p.dimension == "genre")
        .expect("expected FPS genre collection")
        .name
        .clone();

    // 1. Manually add Game 100 to a brand-new custom category "年度最爱"
    // 2. Manually add Game 50 (smaller AppID!) to BOTH existing auto collections (`rpg_col`, `fps_col`)
    //    AND to Game 100's already-formatted custom collection!
    cfg.manual_add.insert("100".into(), vec!["年度最爱".into()]);
    let engine1 = CategorizationEngine::new(cfg.clone());
    let plans1 = engine1.categorize(&mut games.clone());
    let custom_fav = plans1
        .iter()
        .find(|p| p.dimension == "custom" && p.name.contains("年度最爱"))
        .expect("expected formatted custom collection")
        .name
        .clone();

    cfg.manual_add.insert(
        "50".into(),
        vec![rpg_col.clone(), fps_col.clone(), custom_fav.clone()],
    );

    let engine2 = CategorizationEngine::new(cfg);
    let plans2 = engine2.categorize(&mut games);

    // Game 50 must be directly inside the EXISTING rpg_col, fps_col, and custom_fav — NO duplicate collections!
    let rpg_plan = plans2.iter().find(|p| p.name == rpg_col).unwrap();
    assert!(rpg_plan.app_ids.contains(&100));
    assert!(rpg_plan.app_ids.contains(&50));

    let fps_plan = plans2.iter().find(|p| p.name == fps_col).unwrap();
    assert!(fps_plan.app_ids.contains(&200));
    assert!(fps_plan.app_ids.contains(&50));

    let fav_plans: Vec<_> = plans2
        .iter()
        .filter(|p| p.name.contains("年度最爱"))
        .collect();
    assert_eq!(fav_plans.len(), 1, "must not duplicate or double-prefix custom collection");
    assert_eq!(fav_plans[0].name, custom_fav);
    assert!(fav_plans[0].app_ids.contains(&50));
    assert!(fav_plans[0].app_ids.contains(&100));

    // Zero duplicate custom collections containing the existing genre name!
    assert_eq!(
        plans2.iter().filter(|p| p.name.contains(&rpg_col)).count(),
        1,
        "must not create a duplicate custom-prefixed copy of existing collection"
    );
    assert!(games[&50].assigned_categories.contains(&rpg_col));
    assert!(games[&50].assigned_categories.contains(&fps_col));
    assert!(games[&50].assigned_categories.contains(&custom_fav));

    // Verify `update_config_patch` automatically prunes empty `manual_add` / `manual_exclude` keys
    let tmp = TempDir::new().unwrap();
    let svc = SteamCateService::new(Some(tmp.path())).unwrap();
    let cfg_patched = svc
        .update_config_patch(&json!({
            "manual_add": { "50": ["RPG"], "99": [] },
            "manual_exclude": { "100": [], "200": ["FPS"] }
        }))
        .unwrap();
    assert!(cfg_patched.manual_add.contains_key("50"));
    assert!(!cfg_patched.manual_add.contains_key("99"));
    assert!(!cfg_patched.manual_exclude.contains_key("100"));
    assert!(cfg_patched.manual_exclude.contains_key("200"));
}

#[tokio::test]
async fn test_mcp_v105_sort_tiered_search_move_and_manual_edits() {
    use steamfolio::mcp::handle_mcp_jsonrpc;

    let tmp = TempDir::new().unwrap();
    let steam_root = tmp.path().join("steam");
    let data_dir = tmp.path().join("data");
    let (sid64, _) = create_mock_steam_dir(&steam_root);

    let service = Arc::new(SteamCateService::new(Some(&data_dir)).unwrap());
    service
        .update_config_patch(&json!({
            "steam_path": steam_root.to_string_lossy(),
            "steam_id64": sid64,
            "min_collection_size": 1,
        }))
        .unwrap();
    service.scan_and_enrich(true, None, None).await.unwrap();

    // 1. Seed distinct `last_played` & review stats, verify `last_played` and `review` sorting + Positive/Mostly Positive tiers
    {
        let mut st = service.state.write().unwrap();
        if let Some(g) = st.games.get_mut(&1145360) {
            g.last_played = 1760000000; // newer
            g.review_positive_pct = Some(86.0);
            g.review_total = 25; // Positive (好评: >=80%, 10..49)
            g.review_score_desc = "Positive".into();
        }
        if let Some(g) = st.games.get_mut(&292030) {
            g.last_played = 1700000000; // older
            g.review_positive_pct = Some(74.0);
            g.review_total = 120; // Mostly Positive (多半好评: 70..79%, >=10)
            g.review_score_desc = "Mostly Positive".into();
        }
        // Add an unreviewed game to ensure `None` reviews always sink to the bottom in BOTH desc & asc!
        let mut unrev = GameRecord::new(999111);
        unrev.name = "Unreviewed Indie".into();
        unrev.review_positive_pct = None;
        unrev.review_total = 0;
        st.games.insert(unrev.app_id, unrev);
    }
    service
        .update_config_patch(&json!({ "dimensions": { "reception": true } }))
        .unwrap();
    {
        let st = service.state.read().unwrap();
        assert!(
            st.games[&1145360]
                .assigned_categories
                .iter()
                .any(|c| c.contains("4.好评")),
            "expected ordered Positive (4.好评) category, got: {:?}",
            st.games[&1145360].assigned_categories
        );
        assert!(
            st.games[&292030]
                .assigned_categories
                .iter()
                .any(|c| c.contains("5.多半好评")),
            "expected ordered Mostly Positive (5.多半好评) category, got: {:?}",
            st.games[&292030].assigned_categories
        );
    }
    let resp_sort = handle_mcp_jsonrpc(
        &service,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "query_games",
                "arguments": { "filter": "visible_games", "sort_by": "last_played", "sort_asc": false }
            }
        }),
    )
    .await
    .unwrap();
    let sort_data: Value =
        serde_json::from_str(resp_sort["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let games_arr = sort_data["games"].as_array().unwrap();
    assert_eq!(games_arr[0]["app_id"], 1145360);
    assert_eq!(games_arr[0]["last_played"], 1760000000);
    assert!(games_arr[0]["last_played_date"].as_str().unwrap().starts_with("2025-"));

    // Verify `sort_by="review"` desc & asc both keep unreviewed games at the bottom
    let resp_rev_desc = handle_mcp_jsonrpc(
        &service,
        json!({
            "jsonrpc": "2.0",
            "id": 101,
            "method": "tools/call",
            "params": {
                "name": "query_games",
                "arguments": { "filter": "visible_games", "sort_by": "review", "sort_asc": false }
            }
        }),
    )
    .await
    .unwrap();
    let rev_desc: Value =
        serde_json::from_str(resp_rev_desc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let desc_ids: Vec<u64> = rev_desc["games"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["app_id"].as_u64().unwrap())
        .collect();
    assert_eq!(desc_ids.first().copied(), Some(1145360));
    assert_eq!(desc_ids.last().copied(), Some(999111));

    let resp_rev_asc = handle_mcp_jsonrpc(
        &service,
        json!({
            "jsonrpc": "2.0",
            "id": 102,
            "method": "tools/call",
            "params": {
                "name": "query_games",
                "arguments": { "filter": "visible_games", "sort_by": "review", "sort_asc": true }
            }
        }),
    )
    .await
    .unwrap();
    let rev_asc: Value =
        serde_json::from_str(resp_rev_asc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let asc_ids: Vec<u64> = rev_asc["games"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["app_id"].as_u64().unwrap())
        .collect();
    assert_eq!(asc_ids.first().copied(), Some(292030));
    assert_eq!(asc_ids.last().copied(), Some(999111));

    // 2. Test `manage_collections` -> `override_game` with `move` (from existing collection to another existing collection)
    let (hades_orig_col, witcher_col) = {
        let st = service.state.read().unwrap();
        let h_col = st.games[&1145360]
            .assigned_categories
            .iter()
            .find(|c| !st.games[&292030].assigned_categories.contains(c))
            .cloned()
            .unwrap_or_else(|| st.games[&1145360].assigned_categories[0].clone());
        let w_col = st.games[&292030]
            .assigned_categories
            .iter()
            .find(|c| !st.games[&1145360].assigned_categories.contains(c))
            .cloned()
            .unwrap_or_else(|| st.games[&292030].assigned_categories[0].clone());
        (h_col, w_col)
    };

    let resp_move = handle_mcp_jsonrpc(
        &service,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "manage_collections",
                "arguments": {
                    "action": "override_game",
                    "app_id": 1145360,
                    "override_action": "move",
                    "source_collection": hades_orig_col,
                    "categories": [witcher_col]
                }
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(resp_move["result"]["isError"], false);
    {
        let st = service.state.read().unwrap();
        assert!(!st.games[&1145360].assigned_categories.contains(&hades_orig_col));
        assert!(st.games[&1145360].assigned_categories.contains(&witcher_col));
    }

    // 3. `get_library_summary` must expose `manual_edits` counts & maps
    let resp_sum = handle_mcp_jsonrpc(
        &service,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "get_library_summary", "arguments": {} }
        }),
    )
    .await
    .unwrap();
    let sum_data: Value =
        serde_json::from_str(resp_sum["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(sum_data["manual_edits"]["game_edits_count"].as_u64().unwrap() >= 2);
    assert!(sum_data["manual_edits"]["manual_add"]["1145360"].is_array());
    assert!(sum_data["manual_edits"]["manual_exclude"]["1145360"].is_array());

    // 4. `reset_manual_edits(scope="games")` clears per-game overrides cleanly
    let resp_reset = handle_mcp_jsonrpc(
        &service,
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "manage_collections",
                "arguments": { "action": "reset_manual_edits", "scope": "games" }
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(resp_reset["result"]["isError"], false);
    let cfg_after = service.get_config();
    assert!(cfg_after.manual_add.is_empty());
    assert!(cfg_after.manual_exclude.is_empty());

    // 5. Verify cross-version changelog aggregation (`1.0.4` -> `1.0.6` combines both `v1.0.6` & `v1.0.5`)
    use steamfolio::updater::parse_sections_since_from_changelog;
    let mock_cl = "\
# Changelog

## [v1.0.6] - 2026-12-26
### 新增
- MCP 能力对齐

## [v1.0.5] - 2026-12-26
### 修复
- 家庭共享精准识别

## [v1.0.4] - 2026-12-25
### 修复
- 多语言补全
";
    let (v_multi, notes_multi) =
        parse_sections_since_from_changelog(mock_cl, "1.0.4", Some("1.0.6")).unwrap();
    assert_eq!(v_multi, "1.0.6");
    assert!(notes_multi.contains("## [v1.0.6]"));
    assert!(notes_multi.contains("MCP 能力对齐"));
    assert!(notes_multi.contains("## [v1.0.5]"));
    assert!(notes_multi.contains("家庭共享精准识别"));
    assert!(!notes_multi.contains("多语言补全"));

    let (v_single, notes_single) =
        parse_sections_since_from_changelog(mock_cl, "1.0.5", Some("1.0.6")).unwrap();
    assert_eq!(v_single, "1.0.6");
    assert!(!notes_single.contains("## [v1.0.6]"));
    assert!(notes_single.contains("MCP 能力对齐"));
}

#[tokio::test]
async fn test_steam_native_sort_names_ns3_cleaning_whitelist_overrides_and_mcp() {
    use steamfolio::local_reader::parse_cloud_sort_names;
    use steamfolio::mcp::handle_mcp_jsonrpc;
    use steamfolio::models::SortNameConfig;
    use steamfolio::steam_writer::{clean_sort_name, compute_desired_sort_name, SteamCollectionWriter};

    // 1. Symbol & article cleaning
    assert_eq!(clean_sort_name("The Sims™ 3 (TM)", true, false), "The Sims 3");
    assert_eq!(clean_sort_name("The Witcher® 3: Wild Hunt", true, true), "Witcher 3: Wild Hunt");
    assert_eq!(clean_sort_name("黑神话：悟空™", true, false), "黑神话：悟空");
    assert_eq!(clean_sort_name("Medal of Honor(TM)  Airborne", true, false), "Medal of Honor Airborne");

    // 2. Default `enabled == false` skips automatic generation while still honoring explicit overrides
    let mut cfg = SortNameConfig::default();
    assert!(!cfg.enabled);
    cfg.whitelist_series = vec!["Tomb Raider".into(), "古墓丽影".into()];
    cfg.custom_overrides.insert("203160".into(), "Tomb Raider 01".into());

    let mut wukong = GameRecord::new(2358720);
    wukong.name = "Black Myth: Wukong".into();
    wukong.name_schinese = "黑神话：悟空".into();
    wukong.name_tchinese = "黑神話：悟空".into();
    wukong.localized_name = "黑神话：悟空".into();

    let mut tr1 = GameRecord::new(203160);
    tr1.name = "Tomb Raider".into();
    tr1.localized_name = "古墓丽影".into();

    let mut tr2 = GameRecord::new(391220);
    tr2.name = "Rise of the Tomb Raider™".into();
    tr2.localized_name = "古墓丽影：崛起".into();

    let mut sims3 = GameRecord::new(47890);
    sims3.name = "The Sims™ 3".into();

    let mut hades = GameRecord::new(1145360);
    hades.name = "Hades".into();

    // With default `enabled == false`: auto-generation is off, explicit override still works!
    assert_eq!(compute_desired_sort_name(&wukong, &cfg), None);
    assert_eq!(compute_desired_sort_name(&sims3, &cfg), None);
    assert_eq!(
        compute_desired_sort_name(&tr1, &cfg).map(|x| x.0),
        Some("Tomb Raider 01".to_string())
    );

    // Enable automatic batch unification
    cfg.enabled = true;

    // English mode: wukong -> Black Myth: Wukong, sims3 -> The Sims 3 (symbol cleaned), hades -> None (already clean English)
    assert_eq!(
        compute_desired_sort_name(&wukong, &cfg).map(|x| x.0),
        Some("Black Myth: Wukong".to_string())
    );
    assert_eq!(
        compute_desired_sort_name(&sims3, &cfg).map(|x| x.0),
        Some("The Sims 3".to_string())
    );
    assert_eq!(compute_desired_sort_name(&hades, &cfg), None);
    // tr1 has explicit custom override -> wins over series whitelist!
    assert_eq!(
        compute_desired_sort_name(&tr1, &cfg).map(|x| x.0),
        Some("Tomb Raider 01".to_string())
    );
    // tr2 is in whitelisted series without override -> skipped!
    assert_eq!(compute_desired_sort_name(&tr2, &cfg), None);

    // Simplified & Traditional Chinese modes
    let mut cfg_sc = SortNameConfig::default();
    cfg_sc.enabled = true;
    cfg_sc.mode = "schinese".into();
    assert_eq!(
        compute_desired_sort_name(&wukong, &cfg_sc).map(|x| x.0),
        Some("黑神话：悟空".to_string())
    );
    let mut cfg_tc = SortNameConfig::default();
    cfg_tc.enabled = true;
    cfg_tc.mode = "tchinese".into();
    assert_eq!(
        compute_desired_sort_name(&wukong, &cfg_tc).map(|x| x.0),
        Some("黑神話：悟空".to_string())
    );

    // 3. End-to-end namespace-3.json & `.modified.json` upload queue, manual protection, tombstone delete & rollback
    let tmp = TempDir::new().unwrap();
    let userdata = tmp.path().join("userdata/12345");
    let cs_dir = userdata.join("config/cloudstorage");
    let backup_root = tmp.path().join("backups");
    fs::create_dir_all(&cs_dir).unwrap();

    // Seed existing Steam cloud-storage-namespaces.json and an existing user-manual sort name for 999000
    fs::write(
        cs_dir.join("cloud-storage-namespaces.json"),
        r#"[[1,"9772"],[3,"1"],[4,"0"]]"#,
    )
    .unwrap();
    fs::write(
        cs_dir.join("cloud-storage-namespace-3.json"),
        r#"[["999000",{"key":"999000","timestamp":1700000000,"value":"{\"sa\":\"My Manual Sort\"}","version":"1"}]]"#,
    )
    .unwrap();
    fs::write(cs_dir.join("cloud-storage-namespace-1.json"), "[]").unwrap();

    let mut manual_game = GameRecord::new(999000);
    manual_game.name = "Manual Game".into();
    manual_game.localized_name = "手动排序游戏".into();

    let mut games = BTreeMap::new();
    games.insert(2358720, wukong);
    games.insert(203160, tr1);
    games.insert(391220, tr2);
    games.insert(47890, sims3);
    games.insert(999000, manual_game);

    let writer = SteamCollectionWriter::new(&userdata, &backup_root, 12345);

    // Verify Namespace 1 (collections): default `sync_to_cloud = false` writes locally without creating `.modified.json`,
    // while `sync_to_cloud = true` queues every written/deleted key into `cloud-storage-namespace-1.modified.json`
    // and leaves `cloud-storage-namespaces.json` untouched!
    let col_plan = steamfolio::models::CollectionPlan {
        collection_id: "scate-test-sync".into(),
        name: "01.[题材] 测试同步".into(),
        dimension: "genre".into(),
        app_ids: vec![2358720, 47890],
        description: "test".into(),
    };
    let ns1_local_res = writer.apply(&[col_plan.clone()], false, true, "test_local").unwrap();
    assert_eq!(ns1_local_res["sync_to_cloud"], false);
    assert_eq!(ns1_local_res["modified_queued"], 0);
    assert!(!writer.cloud_ns1_modified_path.exists());

    let ns1_sync_res = writer
        .apply_with_hash_and_sync(&[col_plan], false, true, true, None, "test_sync")
        .unwrap();
    assert_eq!(ns1_sync_res["sync_to_cloud"], true);
    assert_eq!(ns1_sync_res["modified_queued"], 1);
    let ns1_mod: Vec<String> =
        serde_json::from_str(&fs::read_to_string(&writer.cloud_ns1_modified_path).unwrap()).unwrap();
    assert_eq!(ns1_mod, vec!["user-collections.scate-test-sync".to_string()]);

    let preview = writer.preview_sort_names_diff(&games, &cfg, false).unwrap();
    assert_eq!(preview["summary"]["create"], 3); // 2358720, 203160, 47890
    assert_eq!(preview["summary"]["preserve_manual"], 1); // 999000 preserved!
    assert_eq!(preview["summary"]["whitelisted"], 1); // 391220 whitelisted!

    // Apply sort names with `sync_to_cloud = true` -> queues all 3 AppIDs in `.modified.json`
    let (res, managed_ids) = writer
        .apply_sort_names_with_sync(&games, &cfg, true, false, true)
        .unwrap();
    assert_eq!(res["success"], true);
    assert_eq!(res["sync_to_cloud"], true);
    assert_eq!(res["mutated_count"], 3);
    assert_eq!(res["modified_queued"], 3);
    assert_eq!(managed_ids, vec![47890, 203160, 2358720]);

    // Verify exact namespace-3.json entries, `.modified.json` upload queue, and untouched `cloud-storage-namespaces.json` watermark
    let (parsed_sa, _) = parse_cloud_sort_names(&writer.cloud_ns3_path).unwrap();
    assert_eq!(parsed_sa.get(&2358720).map(String::as_str), Some("Black Myth: Wukong"));
    assert_eq!(parsed_sa.get(&203160).map(String::as_str), Some("Tomb Raider 01"));
    assert_eq!(parsed_sa.get(&47890).map(String::as_str), Some("The Sims 3"));
    assert_eq!(parsed_sa.get(&999000).map(String::as_str), Some("My Manual Sort"));
    assert!(!parsed_sa.contains_key(&391220));

    let mut ns3_mod: Vec<String> =
        serde_json::from_str(&fs::read_to_string(&writer.cloud_ns3_modified_path).unwrap()).unwrap();
    ns3_mod.sort();
    assert_eq!(ns3_mod, vec!["203160", "2358720", "47890"]);

    let ns_idx: Value =
        serde_json::from_str(&fs::read_to_string(&writer.namespaces_path).unwrap()).unwrap();
    assert_eq!(ns_idx[0], json!([1, "9772"]));
    assert_eq!(ns_idx[1], json!([3, "1"]));
    assert_eq!(ns_idx[2], json!([4, "0"]));

    // Turning `enabled` OFF must NOT mark previously managed entries for deletion
    cfg.managed_app_ids = managed_ids.clone();
    let mut cfg_off = cfg.clone();
    cfg_off.enabled = false;
    cfg_off.custom_overrides.clear();
    let preview_off = writer.preview_sort_names_diff(&games, &cfg_off, false).unwrap();
    assert_eq!(preview_off["summary"]["create"], 0);
    assert_eq!(preview_off["summary"]["delete"], 0);

    // Clear ONLY SteamFolio-managed sort names with `sync_to_cloud = true` -> tombstones written & queued!
    fs::write(&writer.cloud_ns3_modified_path, "[]").unwrap();
    let (clr_res, managed_after_clr) = writer
        .apply_sort_names_with_sync(&games, &cfg, true, true, true)
        .unwrap();
    assert_eq!(clr_res["mutated_count"], 3);
    assert!(managed_after_clr.is_empty());

    let (parsed_after_clr, raw_after_clr) = parse_cloud_sort_names(&writer.cloud_ns3_path).unwrap();
    assert_eq!(parsed_after_clr.len(), 1);
    assert_eq!(parsed_after_clr.get(&999000).map(String::as_str), Some("My Manual Sort"));
    // Verify exact Valve tombstone `is_deleted: true`
    let tomb = raw_after_clr
        .iter()
        .find(|e| e[0].as_str() == Some("2358720"))
        .expect("tombstone entry for 2358720 must exist");
    assert_eq!(tomb[1]["is_deleted"], true);

    let mut ns3_mod_clr: Vec<String> =
        serde_json::from_str(&fs::read_to_string(&writer.cloud_ns3_modified_path).unwrap()).unwrap();
    ns3_mod_clr.sort();
    assert_eq!(ns3_mod_clr, vec!["203160", "2358720", "47890"]);

    // Rollback with `sync_to_cloud = true` restores all 3 sort names AND queues them into `.modified.json`!
    fs::write(&writer.cloud_ns3_modified_path, "[]").unwrap();
    let bak_id = clr_res["backup"]["backup_id"].as_str().unwrap();
    writer.rollback_with_sync(bak_id, true, true).unwrap();
    let (parsed_restored, _) = parse_cloud_sort_names(&writer.cloud_ns3_path).unwrap();
    assert_eq!(parsed_restored.get(&2358720).map(String::as_str), Some("Black Myth: Wukong"));
    let mut ns3_mod_rb: Vec<String> =
        serde_json::from_str(&fs::read_to_string(&writer.cloud_ns3_modified_path).unwrap()).unwrap();
    ns3_mod_rb.sort();
    assert_eq!(ns3_mod_rb, vec!["203160", "2358720", "47890"]);

    // 4. MCP `manage_sort_names` end-to-end test
    let steam_root = tmp.path().join("steam_mcp");
    let data_dir = tmp.path().join("data_mcp");
    let (sid64, _) = create_mock_steam_dir(&steam_root);
    let svc = Arc::new(SteamCateService::new(Some(&data_dir)).unwrap());
    svc.update_config_patch(&json!({
        "steam_path": steam_root.to_string_lossy(),
        "steam_id64": sid64,
    }))
    .unwrap();
    svc.scan_and_enrich(true, None, None).await.unwrap();

    let r_ov = handle_mcp_jsonrpc(
        &svc,
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "manage_sort_names",
                "arguments": {
                    "action": "set_override",
                    "overrides": { "292030": "Witcher 03" }
                }
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(r_ov["result"]["isError"], false);

    let r_apply = handle_mcp_jsonrpc(
        &svc,
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "manage_sort_names",
                "arguments": { "action": "apply", "force": true }
            }
        }),
    )
    .await
    .unwrap();
    assert_eq!(r_apply["result"]["isError"], false);
    assert_eq!(
        svc.state.read().unwrap().games[&292030].steam_sort_as,
        "Witcher 03"
    );
}

#[test]
fn test_series_precision_studio_crosscheck_and_no_false_positives() {
    let mut cfg = AppConfig::default();
    cfg.min_series_size = 2;
    cfg.min_collection_size = 2;
    for v in cfg.dimensions.values_mut() {
        *v = false;
    }
    cfg.dimensions.insert("series".into(), true);

    let mk = |id: u64, en: &str, zh: &str, dev: &str, pub_: &str| -> GameRecord {
        let mut r = GameRecord::new(id);
        r.name = en.into();
        r.localized_name = zh.into();
        if !dev.is_empty() {
            r.developers.push(dev.into());
        }
        if !pub_.is_empty() {
            r.publishers.push(pub_.into());
        }
        r
    };

    let mut games = BTreeMap::new();
    // True Tales of games (Bandai Namco)
    games.insert(740130, mk(740130, "Tales of Arise", "破晓传奇", "Bandai Namco Studios Inc.", "Bandai Namco Entertainment"));
    games.insert(429660, mk(429660, "Tales of Berseria", "绯夜传奇", "BANDAI NAMCO Studios Inc.", "BANDAI NAMCO Entertainment"));
    // False-positive Tales of lookalikes (different studios!)
    games.insert(20540, mk(20540, "Company of Heroes: Tales of Valor", "", "Relic Entertainment", "SEGA"));
    games.insert(4560, mk(4560, "Company of Heroes", "", "Relic Entertainment", "SEGA"));
    games.insert(227220, mk(227220, "Sang-Froid - Tales of Werewolves", "", "Artifice Studio", "Artifice Studio"));
    games.insert(3475020, mk(3475020, "Tales Of Miravia", "", "Miravia Studio", "Miravia Studio"));
    games.insert(1902880, mk(1902880, "Tales of Yore", "", "Coke and Code", "Coke and Code"));
    games.insert(3864100, mk(3864100, "Tales of a Traveler", "旅人日记", "Indie Dev", "Indie Dev"));

    // True The Witcher games (CD PROJEKT RED)
    games.insert(292030, mk(292030, "The Witcher 3: Wild Hunt", "巫师3：狂猎", "CD PROJEKT RED", "CD PROJEKT RED"));
    games.insert(973760, mk(973760, "Thronebreaker: The Witcher Tales", "巫师之昆特牌：王权的陨落", "CD PROJEKT RED", "CD PROJEKT RED"));
    games.insert(1284410, mk(1284410, "GWENT: The Witcher Card Game", "巫师之昆特牌", "CD PROJEKT RED", "CD PROJEKT RED"));
    // False-positive Witcher lookalikes: Necrosmith (亡灵巫师 / 亡灵巫师2 by Alawar) -> must form own Necrosmith series, NEVER Witcher!
    games.insert(1949190, mk(1949190, "Necrosmith", "亡灵巫师", "Alawar", "Alawar"));
    games.insert(2277320, mk(2277320, "Necrosmith 2", "亡灵巫师2", "Alawar", "Alawar"));

    // Other previously risky false positives: Portal Knights, Hades' Star, Oriental Empires (东方帝国), 密室逃生
    games.insert(400, mk(400, "Portal", "传送门", "Valve", "Valve"));
    games.insert(620, mk(620, "Portal 2", "传送门 2", "Valve", "Valve"));
    games.insert(374040, mk(374040, "Portal Knights", "传送门骑士", "Keen Games", "505 Games"));
    games.insert(1145360, mk(1145360, "Hades", "哈迪斯", "Supergiant Games", "Supergiant Games"));
    games.insert(1145350, mk(1145350, "Hades II", "哈迪斯 II", "Supergiant Games", "Supergiant Games"));
    games.insert(428480, mk(428480, "Hades' Star", "", "Parallel Space Inc.", "Parallel Space Inc."));
    games.insert(1043230, mk(1043230, "Touhou Luna Nights", "东方月神夜", "Team Ladybug", "PLAYISM"));
    games.insert(1584090, mk(1584090, "Touhou Mystia's Izakaya", "东方夜雀食堂", "二色幽紫蝶", "二色幽紫蝶"));
    games.insert(357310, mk(357310, "Oriental Empires", "东方帝国", "Shining Pixel Studios", "Iceberg Interactive"));
    games.insert(238320, mk(238320, "Outlast", "逃生", "Red Barrels", "Red Barrels"));
    games.insert(414700, mk(414700, "Outlast 2", "逃生 2", "Red Barrels", "Red Barrels"));
    games.insert(999200, mk(999200, "Escape Room Simulator", "密室逃生模拟", "Some Indie", "Some Indie"));

    let engine = CategorizationEngine::new(cfg);
    let plans = engine.categorize(&mut games);
    let by_name: BTreeMap<String, Vec<u64>> = plans
        .into_iter()
        .map(|p| (p.name, p.app_ids))
        .collect();

    let find_series = |needle: &str| -> Vec<u64> {
        by_name
            .iter()
            .find(|(k, _)| k.contains(needle))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };

    // 1. Tales of: ONLY Bandai Namco entries!
    assert_eq!(find_series("传说系列 / Tales of"), vec![429660, 740130]);
    // 2. Company of Heroes: Tales of Valor properly grouped with Company of Heroes!
    assert_eq!(find_series("英雄连 / Company of Heroes"), vec![4560, 20540]);
    // 3. The Witcher: ONLY CD PROJEKT RED entries; Necrosmith 1 & 2 excluded (and grouped as their own Necrosmith series!)
    assert_eq!(find_series("巫师 / The Witcher"), vec![292030, 973760, 1284410]);
    assert_eq!(find_series("Necrosmith"), vec![1949190, 2277320]);
    // 4. Portal: Valve Portal 1 & 2 ONLY; Portal Knights excluded!
    assert_eq!(find_series("传送门 / Portal"), vec![400, 620]);
    // 5. Hades: Supergiant Hades 1 & 2 ONLY; Hades' Star excluded!
    assert_eq!(find_series("哈迪斯 / Hades"), vec![1145350, 1145360]);
    // 6. Touhou: Touhou games ONLY; Oriental Empires (东方帝国) excluded!
    assert_eq!(find_series("东方Project / Touhou"), vec![1043230, 1584090]);
    // 7. Outlast: Red Barrels Outlast 1 & 2 ONLY; 密室逃生模拟 excluded!
    assert_eq!(find_series("逃生 / Outlast"), vec![238320, 414700]);
}

#[test]
fn test_series_phase2_normalization_html_entities_and_publisher_hub_filtering() {
    let mut cfg = AppConfig::default();
    cfg.min_series_size = 2;
    cfg.min_collection_size = 2;
    for v in cfg.dimensions.values_mut() {
        *v = false;
    }
    cfg.dimensions.insert("series".into(), true);

    let mk = |id: u64, en: &str, zh: &str, dev: &str, pub_: &str| -> GameRecord {
        let mut r = GameRecord::new(id);
        r.name = en.into();
        r.localized_name = zh.into();
        if !dev.is_empty() {
            r.developers.push(dev.into());
        }
        if !pub_.is_empty() {
            r.publishers.push(pub_.into());
        }
        r
    };

    let mut games = BTreeMap::new();

    // 1. Hyphenated studio ("Io-Interactive A/S") + Traditional Chinese Wikidata label ("刺客任務 / Hitman")
    //    must merge with "IO Interactive A/S" + "HITMAN 2" into "杀手 / Hitman".
    let mut h1 = mk(203140, "Hitman: Absolution", "", "Io-Interactive A/S", "Io-Interactive A/S");
    h1.wiki_series.push("刺客任務 / Hitman".into());
    games.insert(203140, h1);
    let mut h2 = mk(863550, "HITMAN™ 2", "", "IO Interactive A/S", "Warner Bros. Interactive Entertainment");
    h2.wiki_series.push("杀手 / Hitman".into());
    games.insert(863550, h2);

    // 2. Traditional Chinese Wikidata labels & bare authoritative labels unify into canonical bilingual names
    let mut cod1 = mk(42700, "Call of Duty: Black Ops", "", "Treyarch", "Activision");
    cod1.wiki_series.push("決勝時刻".into());
    games.insert(42700, cod1);
    let mut cod2 = mk(1938090, "Call of Duty", "使命召唤", "Infinity Ward", "Activision");
    cod2.steam_franchises.push("Call of Duty".into());
    games.insert(1938090, cod2);

    let mut m1 = mk(286690, "Metro 2033 Redux", "", "4A Games", "Deep Silver");
    m1.steam_franchises.push("Metro".into());
    games.insert(286690, m1);
    let mut m2 = mk(412020, "Metro Exodus", "地铁：离去", "4A Games", "Deep Silver");
    m2.wiki_series.push("Metro".into());
    games.insert(412020, m2);

    let mut s1 = mk(4500, "S.T.A.L.K.E.R.: Shadow of Chernobyl", "", "GSC Game World", "GSC Game World");
    s1.wiki_series.push("潜行者".into());
    games.insert(4500, s1);
    let mut s2 = mk(1643320, "S.T.A.L.K.E.R. 2: Heart of Chornobyl", "", "GSC Game World", "GSC Game World");
    s2.wiki_series.push("潜行者 / S.T.A.L.K.E.R.".into());
    games.insert(1643320, s2);

    // 3. Unambiguous authoritative Steam franchise ("Half-Life") on VR mod unifies with main Half-Life
    let mut hl1 = mk(220, "Half-Life 2", "半衰期 2", "Valve", "Valve");
    hl1.steam_franchises.push("Half-Life".into());
    games.insert(220, hl1);
    let mut hl_vr = mk(658920, "Half-Life 2: VR Mod", "", "Source VR Mod Team", "Source VR Mod Team");
    hl_vr.steam_franchises.push("Half-Life".into());
    games.insert(658920, hl_vr);

    // 4. HTML entities in Steam franchises ("Dungeons &amp; Dragons") are decoded cleanly
    let mut dnd1 = mk(228280, "Baldur's Gate: Enhanced Edition", "", "Beamdog", "Beamdog");
    dnd1.steam_franchises.push("Dungeons &amp; Dragons".into());
    games.insert(228280, dnd1);
    let mut dnd2 = mk(321800, "Icewind Dale: Enhanced Edition", "", "Beamdog", "Beamdog");
    dnd2.steam_franchises.push("Dungeons &amp; Dragons".into());
    games.insert(321800, dnd2);

    // 5. Publisher-hub & generic Steam franchises ("505 Games Official", "Fulqrum", "Simulation Games")
    //    must be filtered out, while real studio-named series in game title ("Rusty Lake") are preserved!
    let mut pub1 = mk(100001, "Control Ultimate Edition", "", "Remedy Entertainment", "505 Games");
    pub1.steam_franchises.push("505 Games Official".into());
    games.insert(100001, pub1);
    let mut pub2 = mk(100002, "Ghostrunner", "", "One More Level", "505 Games");
    pub2.steam_franchises.push("505 Games Official".into());
    games.insert(100002, pub2);

    let mut fulq1 = mk(100003, "Forgive Me Father", "", "Byte Barrel", "Fulqrum Publishing");
    fulq1.steam_franchises.push("Fulqrum".into());
    games.insert(100003, fulq1);
    let mut fulq2 = mk(100004, "Dread Templar", "", "T19 Games", "Fulqrum Publishing");
    fulq2.steam_franchises.push("Fulqrum".into());
    games.insert(100004, fulq2);

    let mut sim1 = mk(100005, "PowerWash Simulator", "", "FuturLab", "Square Enix");
    sim1.steam_franchises.push("Simulation Games".into());
    games.insert(100005, sim1);
    let mut sim2 = mk(100006, "Lawn Mowing Simulator", "", "Skyhook Games", "Curve Games");
    sim2.steam_franchises.push("Simulation Games".into());
    games.insert(100006, sim2);

    let mut rl1 = mk(435120, "Rusty Lake Hotel", "", "Rusty Lake", "Rusty Lake");
    rl1.steam_franchises.push("Rusty Lake".into());
    games.insert(435120, rl1);
    let mut rl2 = mk(532110, "Rusty Lake: Roots", "", "Rusty Lake", "Rusty Lake");
    rl2.steam_franchises.push("Rusty Lake".into());
    games.insert(532110, rl2);

    let engine = CategorizationEngine::new(cfg);
    let plans = engine.categorize(&mut games);
    let by_name: BTreeMap<String, Vec<u64>> = plans
        .into_iter()
        .map(|p| (p.name, p.app_ids))
        .collect();

    let find_series = |needle: &str| -> Vec<u64> {
        by_name
            .iter()
            .find(|(k, _)| k.contains(needle))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };

    assert_eq!(find_series("杀手 / Hitman"), vec![203140, 863550]);
    assert!(find_series("刺客任務").is_empty());
    assert_eq!(find_series("使命召唤 / Call of Duty"), vec![42700, 1938090]);
    assert!(find_series("決勝時刻").is_empty());
    assert_eq!(find_series("地铁 / Metro"), vec![286690, 412020]);
    assert_eq!(find_series("潜行者 / S.T.A.L.K.E.R."), vec![4500, 1643320]);
    assert_eq!(find_series("半衰期 / Half-Life"), vec![220, 658920]);
    assert_eq!(find_series("Dungeons & Dragons"), vec![228280, 321800]);
    assert!(find_series("&amp;").is_empty());
    assert!(find_series("505 Games").is_empty());
    assert!(find_series("Fulqrum").is_empty());
    assert!(find_series("Simulation Games").is_empty());
    assert_eq!(find_series("Rusty Lake"), vec![435120, 532110]);
}

#[test]
fn test_series_parent_appid_inheritance_for_mods_and_rtx_remasters() {
    let mut cfg = AppConfig::default();
    cfg.min_series_size = 3; // Realistic default where Portal 1 + 2 alone (2 games) wouldn't qualify
    cfg.min_collection_size = 2;
    for v in cfg.dimensions.values_mut() {
        *v = false;
    }
    cfg.dimensions.insert("series".into(), true);

    let mk = |id: u64, en: &str, dev: &str, pub_: &str| -> GameRecord {
        let mut r = GameRecord::new(id);
        r.name = en.into();
        if !dev.is_empty() {
            r.developers.push(dev.into());
        }
        if !pub_.is_empty() {
            r.publishers.push(pub_.into());
        }
        r
    };

    let mut games = BTreeMap::new();

    // Base Valve games with Traditional Chinese Wikidata label ("傳送門 / Portal")
    let mut p1 = mk(400, "Portal", "Valve", "Valve");
    p1.wiki_series.push("傳送門 / Portal".into());
    games.insert(400, p1);

    let mut p2 = mk(620, "Portal 2", "Valve", "Valve");
    p2.wiki_series.push("傳送門 / Portal".into());
    games.insert(620, p2);

    // Official third-party NVIDIA RTX remaster (via parent_app_id = 400 + curated studios)
    let mut rtx = mk(2012840, "Portal with RTX", "Lightspeed Studios", "NVIDIA");
    rtx.parent_app_id = Some(400);
    games.insert(2012840, rtx);

    // Community mods & licensed pack linked via parent_app_id = 620
    let mut rev = mk(601360, "Portal: Revolution", "Second Face Software", "Second Face Software");
    rev.app_type = "mod".into();
    rev.parent_app_id = Some(620);
    games.insert(601360, rev);

    let mut rel = mk(1255980, "Portal Reloaded", "PORTANIS", "PORTANIS");
    rel.app_type = "mod".into();
    rel.steam_franchises.push("Portal 2".into());
    rel.parent_app_id = Some(620);
    games.insert(1255980, rel);

    let mut six = mk(247120, "Portal 2 Sixense Perceptual Pack", "Sixense Entertainment", "Sixense Entertainment");
    six.parent_app_id = Some(620);
    games.insert(247120, six);

    let mut ftt = mk(1636310, "Portal: Forbidden Testing Tracks", "Community Author", "Community Author");
    ftt.app_type = "mod".into();
    ftt.parent_app_id = Some(620);
    games.insert(1636310, ftt);

    // Non-games with parent_app_id = 620 must STAY excluded from series
    let mut tool = mk(629, "Portal 2 Authoring Tools", "Valve", "Valve");
    tool.app_type = "tool".into();
    tool.parent_app_id = Some(620);
    games.insert(629, tool);

    let mut ost = mk(323180, "Portal 2 Soundtrack", "Valve", "Valve");
    ost.app_type = "music".into();
    ost.parent_app_id = Some(620);
    games.insert(323180, ost);

    // Unrelated games sharing the word "Portal" (no parent_app_id) must STAY excluded
    let mut pk = mk(374040, "Portal Knights", "Keen Games", "505 Games");
    pk.steam_franchises.push("505 Games Official".into());
    games.insert(374040, pk);

    games.insert(2879030, mk(2879030, "AX : PORTAL SLAYERS", "Indie", "Indie"));

    // Verify store browse parser extracts related_items.parent_appid and ignores EA Play (1289670)
    let mut mod_browse = GameRecord::new(999100);
    apply_store_browse_item(
        &mut mod_browse,
        &serde_json::json!({
            "id": 999100,
            "name": "Half-Life 2: VR Mod",
            "related_items": { "parent_appid": 220 }
        }),
    );
    assert_eq!(mod_browse.parent_app_id, Some(220));

    let mut ea_browse = GameRecord::new(999101);
    apply_store_browse_item(
        &mut ea_browse,
        &serde_json::json!({
            "id": 999101,
            "name": "EA Vault Game",
            "related_items": { "parent_appid": 1289670 }
        }),
    );
    assert_eq!(ea_browse.parent_app_id, None);

    let engine = CategorizationEngine::new(cfg);
    let plans = engine.categorize(&mut games);
    let by_name: BTreeMap<String, Vec<u64>> = plans
        .into_iter()
        .map(|p| (p.name, p.app_ids))
        .collect();

    let find_series = |needle: &str| -> Vec<u64> {
        by_name
            .iter()
            .find(|(k, _)| k.contains(needle))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };

    assert_eq!(
        find_series("传送门 / Portal"),
        vec![400, 620, 247120, 601360, 1255980, 1636310, 2012840]
    );
    assert!(find_series("Portal 2").is_empty());
    assert!(find_series("505 Games").is_empty());
}

#[test]
fn test_series_global_traditional_simplified_chinese_consolidation() {
    let mk = |id: u64, en: &str, zh: &str, dev: &str| -> GameRecord {
        let mut r = GameRecord::new(id);
        r.name = en.into();
        r.localized_name = zh.into();
        if !dev.is_empty() {
            r.developers.push(dev.into());
        }
        r
    };

    let build_games = || {
        let mut games = BTreeMap::new();
        // 1. Exact user scenario: 風色幻想 (2, Traditional) + 风色幻想 (6, Simplified) -> 8 unified!
        let mut wf1 = mk(1985010, "風色幻想SP", "風色幻想SP", "弘煜科技");
        wf1.steam_franchises.push("風色幻想".into());
        games.insert(1985010, wf1);
        let mut wf2 = mk(1985020, "風色幻想XX", "風色幻想XX", "弘煜科技");
        wf2.steam_franchises.push("風色幻想".into());
        games.insert(1985020, wf2);
        for (idx, id) in [1985030u64, 1985040, 1985050, 1985060, 1985070, 1985080]
            .into_iter()
            .enumerate()
        {
            let title = format!("风色幻想{}", idx + 1);
            games.insert(id, mk(id, &title, &title, "弘煜科技"));
        }

        // 2. Bilingual + monolingual T2S merge: 幻想三國誌 / Fantasia Sango + 幻想三国志
        let mut fs1 = mk(2000101, "Fantasia Sango 1", "幻想三国志1", "UserJoy");
        fs1.wiki_series.push("幻想三國誌 / Fantasia Sango".into());
        games.insert(2000101, fs1);
        let mut fs2 = mk(2000102, "Fantasia Sango 2", "幻想三国志2", "UserJoy");
        fs2.wiki_series.push("幻想三国志".into());
        games.insert(2000102, fs2);

        // 3. Standalone Traditional Chinese series (no Kana) auto-converts to Simplified under zh-CN,
        //    while Japanese title with Kana (`龍が如く`) is preserved untouched!
        let mut xys1 = mk(2000151, "Xuan-Yuan Sword 1", "轩辕剑1", "DOMO");
        xys1.wiki_series.push("軒轅劍 / Xuan-Yuan Sword".into());
        games.insert(2000151, xys1);
        let mut xys2 = mk(2000152, "Xuan-Yuan Sword 2", "轩辕剑2", "DOMO");
        xys2.wiki_series.push("軒轅劍 / Xuan-Yuan Sword".into());
        games.insert(2000152, xys2);

        // 4. Taiwanese regional Wikidata series labels (`戰慄時空`, `戰慄突擊`) normalize to canonical series
        let mut hl1 = mk(220, "Half-Life 2", "", "Valve");
        hl1.wiki_series.push("戰慄時空".into());
        games.insert(220, hl1);
        let mut hl2 = mk(320, "Half-Life 2: Deathmatch", "", "Valve");
        hl2.wiki_series.push("戰慄時空".into());
        games.insert(320, hl2);

        let mut fear1 = mk(21090, "F.E.A.R.", "", "Monolith Productions");
        fear1.wiki_series.push("戰慄突擊".into());
        games.insert(21090, fear1);
        let mut fear2 = mk(16450, "F.E.A.R. 2: Project Origin", "", "Monolith Productions");
        fear2.wiki_series.push("戰慄突擊".into());
        games.insert(16450, fear2);

        // 5. Standalone pure-Traditional / Japanese title with Kana must NOT be mutated
        let mut jp1 = mk(2000201, "龍が如く 極", "", "RGG Studio");
        jp1.steam_franchises.push("龍が如く".into());
        games.insert(2000201, jp1);
        let mut jp2 = mk(2000202, "龍が如く 極2", "", "RGG Studio");
        jp2.steam_franchises.push("龍が如く".into());
        games.insert(2000202, jp2);

        games
    };

    // Case A: zh-CN prefers Simplified display name ("风色幻想") and merges all 8 games
    let mut cfg_cn = AppConfig::default();
    cfg_cn.language = "zh-CN".into();
    cfg_cn.min_series_size = 2;
    cfg_cn.min_collection_size = 2;
    for v in cfg_cn.dimensions.values_mut() {
        *v = false;
    }
    cfg_cn.dimensions.insert("series".into(), true);

    let mut games_cn = build_games();
    let plans_cn = CategorizationEngine::new(cfg_cn).categorize(&mut games_cn);
    let by_name_cn: BTreeMap<String, Vec<u64>> =
        plans_cn.into_iter().map(|p| (p.name, p.app_ids)).collect();
    let find_cn = |needle: &str| -> Vec<u64> {
        by_name_cn
            .iter()
            .find(|(k, _)| k.contains(needle))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    assert_eq!(find_cn("风色幻想").len(), 8);
    assert!(find_cn("風色幻想").is_empty());
    // Bilingual bucket upgrades left side to Simplified under zh-CN when absorbing Simplified sibling!
    assert_eq!(find_cn("幻想三国志 / Fantasia Sango"), vec![2000101, 2000102]);
    assert!(find_cn("幻想三國誌").is_empty());
    // Standalone Traditional Chinese series converts cleanly under zh-CN; Taiwanese labels canonicalize!
    assert_eq!(find_cn("轩辕剑 / Xuan-Yuan Sword"), vec![2000151, 2000152]);
    assert!(find_cn("軒轅劍").is_empty());
    assert_eq!(find_cn("半衰期 / Half-Life"), vec![220, 320]);
    assert!(find_cn("戰慄時空").is_empty());
    assert_eq!(find_cn("极度恐慌 / F.E.A.R."), vec![16450, 21090]);
    assert!(find_cn("戰慄突擊").is_empty());
    // Pure Japanese Kanji+Kana title preserved untouched!
    assert_eq!(find_cn("龍が如く"), vec![2000201, 2000202]);

    // Case B: zh-TW prefers Traditional display name ("風色幻想") and keeps Traditional bilingual side
    let mut cfg_tw = AppConfig::default();
    cfg_tw.language = "zh-TW".into();
    cfg_tw.min_series_size = 2;
    cfg_tw.min_collection_size = 2;
    for v in cfg_tw.dimensions.values_mut() {
        *v = false;
    }
    cfg_tw.dimensions.insert("series".into(), true);

    let mut games_tw = build_games();
    let plans_tw = CategorizationEngine::new(cfg_tw).categorize(&mut games_tw);
    let by_name_tw: BTreeMap<String, Vec<u64>> =
        plans_tw.into_iter().map(|p| (p.name, p.app_ids)).collect();
    let find_tw = |needle: &str| -> Vec<u64> {
        by_name_tw
            .iter()
            .find(|(k, _)| k.contains(needle))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    assert_eq!(find_tw("風色幻想").len(), 8);
    assert!(find_tw("风色幻想").is_empty());
    assert_eq!(find_tw("幻想三國誌 / Fantasia Sango"), vec![2000101, 2000102]);

    // Case C: apply_wiki_payload prefers Simplified label over Traditional regardless of order
    let mut wiki_rec = GameRecord::new(2000301);
    apply_wiki_payload(
        &mut wiki_rec,
        &serde_json::json!({
            "providers": ["wikidata"],
            "series": ["Wind Fantasy"],
            "series_zh": ["風色幻想", "风色幻想"]
        }),
    );
    assert_eq!(
        wiki_rec.wiki_series.first().map(|s| s.as_str()),
        Some("风色幻想 / Wind Fantasy")
    );
}

#[tokio::test]
async fn test_developer_dedup_t2s_rules_and_bidirectional_search() {
    use steamfolio::mcp::handle_mcp_jsonrpc;

    let mut cfg = AppConfig::default();
    cfg.language = "zh-CN".into();
    cfg.min_series_size = 2;
    cfg.min_developer_games = 2;
    cfg.developer_aggregation_mode = "all".into();
    cfg.min_collection_size = 2;
    for v in cfg.dimensions.values_mut() {
        *v = false;
    }
    cfg.dimensions.insert("series".into(), true);
    cfg.dimensions.insert("developer".into(), true);
    cfg.dimensions.insert("custom".into(), true);
    // Simplified alias keyword must match Traditional title
    cfg.series_aliases.push(SeriesAliasRule {
        id: "alias_jinyong".into(),
        series_name: "经典武侠自定义".into(),
        keywords: vec!["金庸群侠".into()],
    });
    // Simplified custom rule developer + regex must match Traditional developer + title
    cfg.custom_rules.push(CustomRule {
        id: "r_softstar".into(),
        name: "大宇收藏".into(),
        dimension: "custom".into(),
        enabled: true,
        exclude_non_games: true,
        developers_any: vec!["大宇资讯".into()],
        name_regex: "轩辕".into(),
        ..Default::default()
    });

    let mk = |id: u64, en: &str, zh: &str, dev: &str, pub_: &str| -> GameRecord {
        let mut r = GameRecord::new(id);
        r.name = en.into();
        r.localized_name = zh.into();
        if !dev.is_empty() {
            r.developers.push(dev.into());
        }
        if !pub_.is_empty() {
            r.publishers.push(pub_.into());
        }
        r
    };

    let mut games = BTreeMap::new();
    // 1. Developer case + T2S + hyphen + HTML entity + platform-tag + middle-word preservation
    games.insert(3001, mk(3001, "Beholder 1", "", "ALAWAR", "ALAWAR"));
    games.insert(3002, mk(3002, "Beholder 2", "", "Alawar", "Alawar"));
    games.insert(3003, mk(3003, "軒轅劍外傳1", "軒轅劍外傳1", "大宇資訊", "大宇資訊"));
    games.insert(3004, mk(3004, "轩辕剑外传2", "轩辕剑外传2", "大宇资讯", "大宇资讯"));
    games.insert(3023, mk(3023, "Paladin A", "", "SOFTSTAR", "SOFTSTAR"));
    games.insert(3024, mk(3024, "Paladin B", "", "软星科技(SoftStarlight)", "SOFTSTAR"));
    games.insert(3005, mk(3005, "Alpha", "", "Io-Interactive A/S", "Io-Interactive A/S"));
    games.insert(3006, mk(3006, "Beta", "", "IO Interactive A/S", "IO Interactive A/S"));
    games.insert(3007, mk(3007, "Gamma", "", "Sun &amp; Moon", "Sun &amp; Moon"));
    games.insert(3008, mk(3008, "Delta", "", "Sun & Moon", "Sun & Moon"));
    games.insert(3013, mk(3013, "Port A", "", "Feral Interactive (Mac)", "Feral Interactive (Mac)"));
    games.insert(3014, mk(3014, "Port B", "", "Feral Interactive (Linux)", "Feral Interactive (Linux)"));
    games.insert(3015, mk(3015, "Lego A", "", "TT Games", "WB Games"));
    games.insert(3016, mk(3016, "Lego B", "", "Traveller's Tales", "WB Games"));
    games.insert(3017, mk(3017, "Zone A", "", "GSC Game World", "GSC Game World"));
    games.insert(3018, mk(3018, "Zone B", "", "GSC Game World", "GSC Game World"));
    games.insert(3019, mk(3019, "Penitent 1", "", "The Game Kitchen", "Team17"));
    games.insert(3020, mk(3020, "Penitent 2", "", "The Game Kitchen", "Team17"));
    games.insert(3021, mk(3021, "YOU DON'T KNOW JACK Vol. 1", "", "Jackbox Games", "Jackbox Games"));
    games.insert(3022, mk(3022, "YOU DON'T KNOW JACK Vol. 2", "", "Jackbox Games", "Jackbox Games"));

    // 2. Traditional publisher-hub Steam franchise (`熱脈遊戲`) must be rejected
    let mut tpub1 = mk(3009, "Random Indie A", "", "Studio A", "熱脈遊戲");
    tpub1.steam_franchises.push("熱脈遊戲".into());
    games.insert(3009, tpub1);
    let mut tpub2 = mk(3010, "Random Indie B", "", "Studio B", "熱脈遊戲");
    tpub2.steam_franchises.push("熱脈遊戲".into());
    games.insert(3010, tpub2);

    // 3. Traditional titles matched by Simplified series_aliases ("金庸群侠")
    games.insert(3011, mk(3011, "金庸群俠傳1", "金庸群俠傳1", "河洛", "河洛"));
    games.insert(3012, mk(3012, "金庸群俠傳2", "金庸群俠傳2", "河洛", "河洛"));

    let engine = CategorizationEngine::new(cfg.clone());
    let plans = engine.categorize(&mut games);
    let by_name: BTreeMap<String, Vec<u64>> = plans.iter().map(|p| (p.name.clone(), p.app_ids.clone())).collect();
    let find_col = |needle: &str| -> Vec<u64> {
        by_name
            .iter()
            .find(|(k, _)| k.contains(needle))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };

    // Developer buckets unified cleanly (no ALL-CAPS/Traditional/Softstar/platform-tag/middle-word bugs)
    assert_eq!(find_col("[厂商] Alawar"), vec![3001, 3002]);
    assert!(find_col("[厂商] ALAWAR").is_empty());
    assert_eq!(find_col("[厂商] 大宇资讯 / Softstar"), vec![3003, 3004, 3023, 3024]);
    assert!(find_col("[厂商] SOFTSTAR").is_empty());
    assert!(find_col("SoftStarlight").is_empty());
    assert_eq!(find_col("[厂商] IO Interactive"), vec![3005, 3006]);
    assert_eq!(find_col("[厂商] Sun & Moon"), vec![3007, 3008]);
    assert!(find_col("&amp;").is_empty());
    assert_eq!(find_col("[厂商] Feral Interactive"), vec![3013, 3014]);
    assert!(find_col("(Mac)").is_empty());
    assert!(find_col("(Linux)").is_empty());
    // Default `separate_subsidiary_studios = false` rolls TT Games / Traveller's Tales up into Warner Bros. / 华纳
    assert_eq!(find_col("[厂商] Warner Bros. / 华纳"), vec![3015, 3016]);
    assert!(find_col("TT Games").is_empty());
    assert_eq!(find_col("[厂商] GSC Game World"), vec![3017, 3018]);
    assert_eq!(find_col("[厂商] The Game Kitchen"), vec![3019, 3020]);
    assert_eq!(find_col("[系列] YOU DON'T KNOW JACK"), vec![3021, 3022]);

    // shared_creator stem clusters NOT dropped despite ALAWAR/Alawar and 大宇資訊/大宇资讯 variance!
    assert_eq!(find_col("[系列] Beholder"), vec![3001, 3002]);
    assert_eq!(find_col("[系列] 轩辕剑外传"), vec![3003, 3004]);

    // Traditional publisher-hub Steam franchise filtered out of `[系列]`, while properly grouped under `[厂商]` in Simplified!
    assert!(find_col("[系列] 熱脈").is_empty());
    assert!(find_col("[系列] 热脉").is_empty());
    assert_eq!(find_col("[厂商] 热脉游戏"), vec![3009, 3010]);

    // Simplified series_aliases & custom_rules matched Traditional games
    assert_eq!(find_col("经典武侠自定义"), vec![3011, 3012]);
    assert_eq!(find_col("大宇收藏"), vec![3003, 3004]);

    // MCP bidirectional Simplified <-> Traditional search (`query_games` & `list_collections`)
    let tmp = tempfile::tempdir().unwrap();
    let svc = Arc::new(SteamCateService::new(Some(tmp.path())).unwrap());
    {
        let mut st = svc.state.write().unwrap();
        st.config = cfg;
        st.games = games;
        st.plans = plans;
    }

    // Simplified query "金庸群侠" finds Traditional "金庸群俠傳1" & "金庸群俠傳2"
    let r_games = handle_mcp_jsonrpc(
        &svc,
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "query_games", "arguments": { "search": "金庸群侠" } }
        }),
    )
    .await
    .unwrap();
    let txt = r_games["result"]["content"][0]["text"].as_str().unwrap();
    let payload: serde_json::Value = serde_json::from_str(txt).unwrap();
    assert_eq!(payload["total_matched"], 2);

    // Traditional query "軒轅劍" finds Simplified collection "[系列] 轩辕剑外传"
    let r_cols = handle_mcp_jsonrpc(
        &svc,
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "list_collections", "arguments": { "search": "軒轅劍" } }
        }),
    )
    .await
    .unwrap();
    let ctxt = r_cols["result"]["content"][0]["text"].as_str().unwrap();
    let cpayload: serde_json::Value = serde_json::from_str(ctxt).unwrap();
    assert_eq!(cpayload["total"], 1);
}

#[test]
fn test_developer_publisher_aggregation_subsidiary_rollup_and_port_filter() {
    let mk = |id: u64, name: &str, devs: &[&str], pubs: &[&str]| -> GameRecord {
        let mut r = GameRecord::new(id);
        r.name = name.into();
        r.developers = devs.iter().map(|s| s.to_string()).collect();
        r.publishers = pubs.iter().map(|s| s.to_string()).collect();
        r
    };

    let build_games = || {
        let mut games = BTreeMap::new();
        // 2K games across Firaxis (subsidiary), Hangar 13 (subsidiary), Gearbox (independent),
        // Visual Concepts (subsidiary), Irrational (subsidiary), plus Mac/Linux port-house noise!
        games.insert(
            289070,
            mk(
                289070,
                "Sid Meier's Civilization VI",
                &["Firaxis Games", "Aspyr (Mac)", "Aspyr (Linux)"],
                &["2K", "Aspyr (Mac)", "Aspyr (Linux)"],
            ),
        );
        games.insert(
            268500,
            mk(
                268500,
                "XCOM 2",
                &["Firaxis Games", "Feral Interactive (Mac)", "Feral Interactive (Linux)"],
                &["2K", "Feral Interactive (Mac)"],
            ),
        );
        games.insert(
            397540,
            mk(397540, "Borderlands 3", &["Gearbox Software"], &["2K"]),
        );
        games.insert(
            49520,
            mk(
                49520,
                "Borderlands 2",
                &["Gearbox Software", "Aspyr (Mac)", "Aspyr (Linux)"],
                &["2K", "Aspyr (Mac)"],
            ),
        );
        games.insert(
            1030840,
            mk(1030840, "Mafia: Definitive Edition", &["Hangar 13"], &["2K"]),
        );
        games.insert(
            8870,
            mk(
                8870,
                "BioShock Infinite",
                &["Irrational Games", "Virtual Programming (Linux)"],
                &["2K"],
            ),
        );
        games.insert(
            1942660,
            mk(1942660, "WWE 2K23", &["Visual Concepts"], &["2K"]),
        );

        // Bethesda subsidiaries: id Software + Arkane Studios
        games.insert(
            782330,
            mk(782330, "DOOM Eternal", &["id Software"], &["Bethesda Softworks"]),
        );
        games.insert(
            379720,
            mk(379720, "DOOM", &["id Software"], &["Bethesda Softworks"]),
        );
        games.insert(
            403640,
            mk(403640, "Dishonored 2", &["Arkane Studios"], &["Bethesda Softworks"]),
        );

        // Contextual subsidiary (Codemasters): pre-EA DiRT stays Codemasters; EA-published F1 rolls up to EA!
        games.insert(
            421020,
            mk(
                421020,
                "DiRT 4",
                &["Codemasters", "Feral Interactive (Mac)", "Feral Interactive (Linux)"],
                &["Codemasters", "Feral Interactive (Mac)"],
            ),
        );
        games.insert(
            310560,
            mk(
                310560,
                "DiRT Rally",
                &["Codemasters", "Feral Interactive (Mac)"],
                &["Codemasters"],
            ),
        );
        games.insert(
            2488620,
            mk(2488620, "F1 24", &["Codemasters"], &["Electronic Arts"]),
        );
        games.insert(
            1238810,
            mk(1238810, "Battlefield V", &["DICE"], &["Electronic Arts"]),
        );
        // Sony / PlayStation & Microsoft / Xbox (including legacy publisher names & first-party studios)
        games.insert(
            1593500,
            mk(1593500, "God of War", &["Santa Monica Studio"], &["PlayStation Publishing LLC"]),
        );
        games.insert(
            1151640,
            mk(1151640, "Horizon Zero Dawn", &["Guerrilla"], &["PlayStation PC LLC"]),
        );
        games.insert(
            1817070,
            mk(1817070, "Marvel's Spider-Man Remastered", &["Insomniac Games", "Nixxes Software"], &["Sony Interactive Entertainment"]),
        );
        games.insert(
            261570,
            mk(261570, "Ori and the Blind Forest", &["Moon Studios"], &["Microsoft Studios"]),
        );
        games.insert(
            1551360,
            mk(1551360, "Forza Horizon 5", &["Playground Games"], &["Xbox Game Studios"]),
        );
        // Shovelware / unknown personal developer + publisher (must be filtered in `curated` mode!)
        games.insert(
            1473050,
            mk(1473050, "100 hidden birds", &["Аlexandr Telminov"], &["Anatoliy Loginovskikh"]),
        );
        games.insert(
            1766790,
            mk(1766790, "100 hidden birds 2", &["Аlexandr Telminov"], &["Anatoliy Loginovskikh"]),
        );
        games
    };

    let run = |mode: &str, separate: bool| -> BTreeMap<String, Vec<u64>> {
        let mut cfg = AppConfig::default();
        cfg.min_developer_games = 2;
        cfg.min_collection_size = 2;
        cfg.developer_aggregation_mode = mode.into();
        cfg.separate_subsidiary_studios = separate;
        for v in cfg.dimensions.values_mut() {
            *v = false;
        }
        cfg.dimensions.insert("developer".into(), true);
        let mut g = build_games();
        CategorizationEngine::new(cfg)
            .categorize(&mut g)
            .into_iter()
            .map(|p| (p.name, p.app_ids))
            .collect()
    };

    // Mode 1: Default (`curated` + `separate_subsidiary_studios = false`)
    // — subsidiaries roll up into parent, AND shovelware/unknown personal devs are excluded!
    let collapsed = run("curated", false);
    let find = |map: &BTreeMap<String, Vec<u64>>, needle: &str| -> Vec<u64> {
        map.iter()
            .find(|(k, _)| k.contains(needle))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };

    // ALL 7 2K games (including Borderlands 2/3, Mafia DE, BioShock Infinite, WWE 2K23, Civ VI, XCOM 2) are in `2K`!
    assert_eq!(
        find(&collapsed, "[厂商] 2K"),
        vec![8870, 49520, 268500, 289070, 397540, 1030840, 1942660]
    );
    // Firaxis Games rolled up into 2K by default (not a separate collection)
    assert!(find(&collapsed, "Firaxis").is_empty());
    // Independent curated Gearbox Software STILL gets its own collection alongside 2K!
    assert_eq!(find(&collapsed, "[厂商] Gearbox Software"), vec![49520, 397540]);
    // Bethesda collects id Software + Arkane Studios cleanly
    assert_eq!(
        find(&collapsed, "[厂商] Bethesda / B社"),
        vec![379720, 403640, 782330]
    );
    assert!(find(&collapsed, "id Software").is_empty());
    // Codemasters: pre-EA DiRT stays Codemasters, EA-published F1 24 + Battlefield V roll up to EA!
    assert_eq!(find(&collapsed, "[厂商] Codemasters"), vec![310560, 421020]);
    assert_eq!(find(&collapsed, "[厂商] EA"), vec![1238810, 2488620]);
    // Sony PlayStation & Xbox / Microsoft unify all current + legacy publisher names and first-party studios!
    assert_eq!(
        find(&collapsed, "[厂商] Sony PlayStation / 索尼"),
        vec![1151640, 1593500, 1817070]
    );
    assert!(find(&collapsed, "Guerrilla").is_empty());
    assert_eq!(find(&collapsed, "[厂商] Xbox / 微软"), vec![261570, 1551360]);
    assert!(find(&collapsed, "Playground Games").is_empty());
    // Platform-port noise AND non-curated personal devs filtered out in `curated` mode!
    assert!(find(&collapsed, "Feral").is_empty());
    assert!(find(&collapsed, "Aspyr").is_empty());
    assert!(find(&collapsed, "Virtual Programming").is_empty());
    assert!(find(&collapsed, "Telminov").is_empty());
    assert!(find(&collapsed, "Loginovskikh").is_empty());

    // Mode 2: `curated` + `separate_subsidiary_studios = true` — subsidiaries ALSO listed separately!
    let separated = run("curated", true);
    assert_eq!(
        find(&separated, "[厂商] 2K"),
        vec![8870, 49520, 268500, 289070, 397540, 1030840, 1942660]
    );
    assert_eq!(find(&separated, "[厂商] Firaxis Games"), vec![268500, 289070]);
    assert_eq!(find(&separated, "[厂商] id Software"), vec![379720, 782330]);
    assert_eq!(find(&separated, "[厂商] Codemasters"), vec![310560, 421020, 2488620]);
    assert_eq!(find(&separated, "[厂商] EA"), vec![1238810, 2488620]);
    assert!(find(&separated, "Telminov").is_empty());

    // Mode 3: `developers_only` — all developers included, publishers excluded (so Telminov appears, Loginovskikh doesn't!)
    let devs_only = run("developers_only", false);
    assert_eq!(find(&devs_only, "Telminov"), vec![1473050, 1766790]);
    assert!(find(&devs_only, "Loginovskikh").is_empty());

    // Mode 4: `all` — both developers & publishers included for everything!
    let all_mode = run("all", false);
    assert_eq!(find(&all_mode, "Telminov"), vec![1473050, 1766790]);
    assert_eq!(find(&all_mode, "Loginovskikh"), vec![1473050, 1766790]);
}

#[test]
fn test_catalog_decoupling_yuzusoft_death_stranding_lego_batman_and_hot_reload() {
    use steamfolio::catalog::{
        active_catalog, is_version_newer, reload_catalog_from_json, EMBEDDED_CATALOG_JSON,
    };
    use steamfolio::categorizer::extract_title_stem;

    // 1. Space-separated edition stripping (Director's Cut / Special Edition / Chinese editions)
    assert_eq!(
        extract_title_stem("DEATH STRANDING DIRECTOR'S CUT"),
        "DEATH STRANDING"
    );
    assert_eq!(
        extract_title_stem("Ghost of Tsushima DIRECTOR'S CUT"),
        "Ghost of Tsushima"
    );
    assert_eq!(
        extract_title_stem("The Elder Scrolls V: Skyrim Special Edition"),
        "The Elder Scrolls"
    );
    assert_eq!(extract_title_stem("Skyrim Special Edition"), "Skyrim");
    assert_eq!(extract_title_stem("死亡搁浅 导演剪辑版"), "死亡搁浅");

    let mut cfg = AppConfig::default();
    cfg.min_series_size = 2;
    cfg.min_developer_games = 2;
    cfg.min_collection_size = 2;
    cfg.developer_aggregation_mode = "curated".into();
    cfg.exclude_nsfw_from_general = true;
    for v in cfg.dimensions.values_mut() {
        *v = false;
    }
    cfg.dimensions.insert("series".into(), true);
    cfg.dimensions.insert("developer".into(), true);

    let mut games = BTreeMap::new();

    // 2. Five all-ages Steam Yuzusoft games: 3 have Wikidata `eroge` (but NO Steam sexual descriptors!),
    //    2 have `steam_franchises = ["柚子社"]`. ALL 5 must stay non-NSFW, ALL 5 must appear in
    //    `[厂商] Yuzusoft / 柚子社`, and ZERO should leak into `[系列]`.
    let yuzu_titles = [
        (1144400u64, "Senren*Banka", "千恋＊万花", true, true),
        (888790, "Sabbat of the Witch", "魔女的夜宴", true, true),
        (1277930, "RIDDLE JOKER", "RIDDLE JOKER", true, false),
        (1829980, "Café Stella and the Reaper's Butterflies", "星光咖啡馆与死神之蝶", false, false),
        (2644150, "Angelic Chaos RE-BOOT!", "天使☆嚣嚣 RE-BOOT!", false, false),
    ];
    for (aid, en, zh, has_wiki_eroge, has_yuzu_franchise) in yuzu_titles {
        let mut r = GameRecord::new(aid);
        r.name = en.into();
        r.localized_name = zh.into();
        r.developers.push("Yuzusoft".into());
        r.publishers.push("NekoNyan Ltd.".into());
        r.add_source("steam_store_batch");
        if has_wiki_eroge {
            r.wiki_genres.push("eroge".into());
        }
        if has_yuzu_franchise {
            r.steam_franchises.push("柚子社".into());
        }
        assert!(
            !detect_nsfw(&r),
            "Steam all-ages Yuzusoft game {} must not be isolated solely by Wikidata eroge",
            en
        );
        games.insert(aid, r);
    }

    // 3. Death Stranding + Death Stranding Director's Cut -> BOTH in `死亡搁浅 / Death Stranding`
    let mut ds1 = GameRecord::new(1190460);
    ds1.name = "DEATH STRANDING".into();
    ds1.localized_name = "死亡搁浅".into();
    ds1.developers.push("KOJIMA PRODUCTIONS".into());
    ds1.publishers.push("505 Games".into());
    games.insert(1190460, ds1);

    let mut ds_dc = GameRecord::new(1850570);
    ds_dc.name = "DEATH STRANDING DIRECTOR'S CUT".into();
    ds_dc.localized_name = "死亡搁浅 导演剪辑版".into();
    ds_dc.developers.push("KOJIMA PRODUCTIONS".into());
    ds_dc.publishers.push("505 Games".into());
    ds_dc.steam_franchises.push("505 Games Official".into());
    games.insert(1850570, ds_dc);

    // 4. LEGO Batman (even when Wikidata/Steam says "Batman") -> `乐高 / LEGO`,
    //    while Batman: Arkham stays in `蝙蝠侠 / Batman`!
    let mut lb1 = GameRecord::new(21000);
    lb1.name = "LEGO® Batman™: The Videogame".into();
    lb1.wiki_series.push("Batman".into());
    lb1.steam_franchises.push("Batman".into());
    lb1.developers.push("Traveller's Tales".into());
    lb1.publishers.push("Warner Bros. Interactive Entertainment".into());
    games.insert(21000, lb1);

    let mut lb2 = GameRecord::new(213330);
    lb2.name = "LEGO® Batman™ 2: DC Super Heroes".into();
    lb2.wiki_series.push("Batman".into());
    lb2.developers.push("Traveller's Tales".into());
    lb2.publishers.push("Warner Bros. Interactive Entertainment".into());
    games.insert(213330, lb2);

    let mut ba1 = GameRecord::new(35140);
    ba1.name = "Batman: Arkham Asylum Game of the Year Edition".into();
    ba1.wiki_series.push("Batman".into());
    ba1.developers.push("Rocksteady Studios".into());
    ba1.publishers.push("Warner Bros. Interactive Entertainment".into());
    games.insert(35140, ba1);

    let mut ba2 = GameRecord::new(200260);
    ba2.name = "Batman: Arkham City - Game of the Year Edition".into();
    ba2.wiki_series.push("Batman".into());
    ba2.developers.push("Rocksteady Studios".into());
    ba2.publishers.push("Warner Bros. Interactive Entertainment".into());
    games.insert(200260, ba2);

    let plans = CategorizationEngine::new(cfg.clone()).categorize(&mut games);
    let by_name: BTreeMap<String, Vec<u64>> =
        plans.into_iter().map(|p| (p.name, p.app_ids)).collect();
    let find = |needle: &str| -> Vec<u64> {
        by_name
            .iter()
            .find(|(k, _)| k.contains(needle))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };

    // Yuzusoft: ALL 5 in `[厂商] Yuzusoft / 柚子社`, ZERO leaked into `[系列]`!
    assert_eq!(find("[厂商] Yuzusoft / 柚子社").len(), 5);
    assert!(find("[系列] 柚子社").is_empty());
    assert!(find("[系列] Yuzusoft").is_empty());

    // Death Stranding: BOTH original and Director's Cut grouped cleanly!
    assert_eq!(find("[系列] 死亡搁浅 / Death Stranding"), vec![1190460, 1850570]);

    // LEGO Batman in LEGO, Arkham in Batman!
    assert_eq!(find("[系列] 乐高 / LEGO"), vec![21000, 213330]);
    assert_eq!(find("[系列] 蝙蝠侠 / Batman"), vec![35140, 200260]);

    // 5. Catalog version comparison & safety guard on invalid hot-reload payload
    assert!(is_version_newer("2026.12.30.2", "2026.12.30.1"));
    assert!(!is_version_newer("2026.12.30.1", "2026.12.30.1"));
    assert!(reload_catalog_from_json(r#"{"schema_version":99,"version":"9.9.9"}"#, "test").is_err());
    assert!(reload_catalog_from_json(r#"{"schema_version":1,"version":"2026.12.31.1","series":[],"studios":[]}"#, "test").is_err());
    // Active catalog remains valid after rejected reloads!
    assert!(active_catalog().status.series_count >= 130);
    assert!(active_catalog().status.studios_count >= 180);

    // Hot-reload with an AppID override works cleanly and restores cleanly
    let mut patched: serde_json::Value = serde_json::from_str(EMBEDDED_CATALOG_JSON).unwrap();
    patched["version"] = serde_json::json!("2026.12.30.99");
    patched["appid_overrides"] = serde_json::json!({
        "999888": { "series": "测试纠偏系列", "is_nsfw": false }
    });
    let st = reload_catalog_from_json(&patched.to_string(), "remote").unwrap();
    assert_eq!(st.overrides_count, 1);
    assert_eq!(
        active_catalog()
            .appid_override(999888)
            .and_then(|o| o.series.as_deref()),
        Some("测试纠偏系列")
    );
    // Restore embedded baseline for subsequent tests
    reload_catalog_from_json(EMBEDDED_CATALOG_JSON, "embedded").unwrap();
}

#[test]
fn test_vndb_release_parsing_and_studio_enrichment() {
    use std::collections::HashSet;
    use steamfolio::enricher::{apply_vndb_payload, parse_vndb_releases, should_query_vndb};

    let sample = serde_json::json!({
        "more": false,
        "results": [{
            "id": "r52360",
            "title": "Senren * Banka",
            "minage": null,
            "extlinks": [
                {"name": "website", "id": "http://senren.nekonyansoft.com/"},
                {"name": "steam", "id": "1144400"},
                {"name": "steamdb", "id": "1144400"}
            ],
            "producers": [
                {"id": "p6347", "name": "HIKARI FIELD", "developer": false}
            ],
            "vns": [{
                "id": "v19073",
                "title": "Senren * Banka",
                "developers": [
                    {"id": "p98", "name": "Yuzusoft", "original": "ゆずソフト"}
                ]
            }]
        }]
    });

    let allowed: HashSet<u64> = [1144400, 620].into_iter().collect();
    let parsed = parse_vndb_releases(&sample, &allowed);
    assert_eq!(parsed.len(), 1);
    let payload = parsed.get(&1144400).expect("should parse steam extlink 1144400");

    // Simulate a Steam game whose Steam metadata only listed publisher "HIKARI FIELD"
    let mut rec = GameRecord::new(1144400);
    rec.name = "千恋＊万花".into();
    rec.developers.push("HIKARI FIELD".into());
    rec.genres.push("Adventure".into());
    assert!(should_query_vndb(&rec));

    // A pure FPS/Racing OR ordinary non-VN indie game should be skipped by VNDB filter
    let mut fps = GameRecord::new(730);
    fps.name = "Counter-Strike 2".into();
    fps.tags.insert("FPS".into(), 9000);
    assert!(!should_query_vndb(&fps));

    let mut indie = GameRecord::new(367520);
    indie.name = "Hollow Knight".into();
    indie.genres.push("Indie".into());
    indie.genres.push("Adventure".into());
    indie.developers.push("Team Cherry".into());
    assert!(!should_query_vndb(&indie));

    apply_vndb_payload(&mut rec, payload);
    assert!(rec.developers.iter().any(|d| d == "Yuzusoft"));
    assert!(rec.wiki_genres.iter().any(|g| g == "Visual Novel"));
    assert!(rec.sources.iter().any(|s| s == "vndb"));
}

#[test]
fn test_catalog_i18n_trilingual_series_and_studio_display() {
    let mut games = BTreeMap::new();
    for (aid, name) in [(418370u64, "Resident Evil 7 Biohazard"), (883710, "Resident Evil 2")] {
        let mut r = GameRecord::new(aid);
        r.name = name.into();
        r.developers.push("CAPCOM Co., Ltd.".into());
        r.publishers.push("CAPCOM Co., Ltd.".into());
        games.insert(aid, r);
    }

    let run_with_lang = |lang_code: &str| -> Vec<String> {
        let mut cfg = AppConfig::default();
        cfg.language = lang_code.into();
        cfg.naming_style = "clean".into();
        cfg.min_developer_games = 2;
        for v in cfg.dimensions.values_mut() {
            *v = false;
        }
        cfg.dimensions.insert("series".into(), true);
        cfg.dimensions.insert("developer".into(), true);
        let mut g = games.clone();
        CategorizationEngine::new(cfg)
            .categorize(&mut g)
            .into_iter()
            .map(|p| p.name)
            .collect()
    };

    let cn = run_with_lang("schinese");
    assert!(cn.iter().any(|n| n.contains("生化危机 / Resident Evil")), "cn={:?}", cn);
    assert!(cn.iter().any(|n| n.contains("Capcom / 卡普空")), "cn={:?}", cn);

    let tw = run_with_lang("tchinese");
    assert!(tw.iter().any(|n| n.contains("惡靈古堡 / Resident Evil")), "tw={:?}", tw);
    assert!(tw.iter().any(|n| n.contains("Capcom / 卡普空")), "tw={:?}", tw);

    let en = run_with_lang("english");
    assert!(en.iter().any(|n| n.ends_with("Resident Evil") && !n.contains("生化危机")), "en={:?}", en);
    assert!(en.iter().any(|n| n.ends_with("Capcom") && !n.contains("卡普空")), "en={:?}", en);
}

#[test]
fn test_utf8_safe_truncation_and_backup_timestamp_cjk() {
    use steamfolio::enricher::truncate_utf8;
    use steamfolio::steam_writer::format_backup_timestamp;

    // 300 bytes of 3-byte Chinese chars (byte index 200 falls mid-char and would panic with byte slicing)
    let cjk = "请求失败请稍后再试".repeat(25);
    assert!(cjk.len() > 200);
    let cut = truncate_utf8(&cjk, 120);
    assert_eq!(cut.chars().count(), 120);

    // Non-ASCII timestamp string with space at byte 10 must not panic
    let weird = "中文测试 1234567890中文";
    let ts = format_backup_timestamp(weird);
    assert_eq!(ts, weird);
    assert_eq!(
        format_backup_timestamp("2026-12-30T15:30:12+08:00"),
        "2026-12-30 15:30:12"
    );
}

#[test]
fn test_corrupted_cloud_json_fails_instead_of_overwriting() {
    use steamfolio::local_reader::parse_cloud_sort_names;
    use steamfolio::steam_writer::SteamCollectionWriter;

    let tmp = tempfile::tempdir().unwrap();
    let userdata_dir = tmp.path().join("userdata").join("123456");
    let cloud_dir = userdata_dir.join("config").join("cloudstorage");
    std::fs::create_dir_all(&cloud_dir).unwrap();

    let ns1 = cloud_dir.join("cloud-storage-namespace-1.json");
    let ns3 = cloud_dir.join("cloud-storage-namespace-3.json");
    let corrupted = r#"[["user-collections.uc-keep", {"key": "user-collections.uc-keep", "val"#;
    std::fs::write(&ns1, corrupted).unwrap();
    std::fs::write(&ns3, corrupted).unwrap();

    assert!(parse_cloud_collections(&ns1).is_err());
    assert!(parse_cloud_sort_names(&ns3).is_err());

    let writer = SteamCollectionWriter::new(&userdata_dir, &tmp.path().join("backups"), 123456);
    assert!(writer.preview_diff(&[], false).is_err());
    assert!(writer.apply_with_hash_and_sync(&[], false, true, false, None, "test").is_err());

    let cfg = AppConfig::default();
    let games = BTreeMap::new();
    assert!(writer.preview_sort_names_diff(&games, &cfg.sort_names, false).is_err());
    assert!(writer.apply_sort_names_with_sync(&games, &cfg.sort_names, true, false, false).is_err());

    // Corrupted files must remain untouched (never wiped to `[]`)
    assert_eq!(std::fs::read_to_string(&ns1).unwrap(), corrupted);
    assert_eq!(std::fs::read_to_string(&ns3).unwrap(), corrupted);
}

#[test]
fn test_config_atomic_write_and_unix_permissions() {
    use steamfolio::config::{load_config, save_config};

    let tmp = tempfile::tempdir().unwrap();
    let cfg_path = tmp.path().join("config.json");
    let mut cfg = AppConfig::default();
    cfg.steam_api_key = "SECRET_TEST_KEY".into();
    save_config(&cfg, &cfg_path).unwrap();

    assert!(!cfg_path.with_extension("json.tmp").exists());
    let loaded = load_config(&cfg_path);
    assert_eq!(loaded.steam_api_key, "SECRET_TEST_KEY");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&cfg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config.json must be 0600, got {:o}", mode);
    }
}

#[test]
fn test_rollback_rejects_path_traversal_backup_id() {
    use steamfolio::steam_writer::SteamCollectionWriter;

    let tmp = tempfile::tempdir().unwrap();
    let writer = SteamCollectionWriter::new(tmp.path(), &tmp.path().join("backups"), 123456);
    assert!(writer.rollback("../escape", true).is_err());
    assert!(writer.rollback("a/b", true).is_err());
    assert!(writer.rollback("a\\b", true).is_err());
    assert!(writer.rollback("", true).is_err());
}

#[test]
fn test_updater_sha256_parsing_and_computation() {
    use steamfolio::updater::{compute_file_sha256, parse_sha256sums};

    let dmg_sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let exe_sha = "FEDCBA9876543210FEDCBA9876543210FEDCBA9876543210FEDCBA9876543210";
    let manifest = format!(
        "# comment\n{}  SteamFolio-macOS-arm64.dmg\n{} *./SteamFolio-x64.exe\ninvalid  bad.bin\n",
        dmg_sha, exe_sha
    );

    assert_eq!(
        parse_sha256sums(&manifest, "SteamFolio-macOS-arm64.dmg").as_deref(),
        Some(dmg_sha)
    );
    assert_eq!(
        parse_sha256sums(&manifest, "steamfolio-x64.exe").as_deref(),
        Some(exe_sha.to_ascii_lowercase().as_str())
    );
    assert_eq!(parse_sha256sums(&manifest, "bad.bin"), None);

    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("hello.txt");
    std::fs::write(&p, b"hello").unwrap();
    assert_eq!(
        compute_file_sha256(&p).unwrap(),
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
}

#[tokio::test]
async fn test_http_mcp_host_origin_guard_and_default_disabled() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use steamfolio::service::SteamCateService;
    use steamfolio::web::{build_mcp_router, is_loopback_host, is_loopback_origin};
    use tower::ServiceExt;

    // HTTP MCP must default to disabled
    assert!(!AppConfig::default().mcp.http_enabled);

    assert!(is_loopback_host("127.0.0.1:27918"));
    assert!(is_loopback_host("localhost:27918"));
    assert!(is_loopback_host("[::1]:27918"));
    assert!(!is_loopback_host("evil.example:27918"));
    assert!(!is_loopback_host("127.0.0.1.evil.com:27918"));

    assert!(is_loopback_origin("http://127.0.0.1:27918"));
    assert!(is_loopback_origin("http://localhost:5173"));
    assert!(!is_loopback_origin("https://evil.example"));
    assert!(!is_loopback_origin("http://localhost@evil.example"));

    let tmp = tempfile::tempdir().unwrap();
    let svc = Arc::new(SteamCateService::new(Some(tmp.path())).unwrap());
    let router = build_mcp_router(svc);
    let ping_body = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string();

    // 1. Valid loopback Host without Origin -> 200 OK
    let req_ok = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "127.0.0.1:27918")
        .header("content-type", "application/json")
        .body(Body::from(ping_body.clone()))
        .unwrap();
    let resp_ok = router.clone().oneshot(req_ok).await.unwrap();
    assert_eq!(resp_ok.status(), StatusCode::OK);

    // 2. DNS rebinding Host -> 403 Forbidden
    let req_bad_host = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "rebind.evil.com:27918")
        .header("content-type", "application/json")
        .body(Body::from(ping_body.clone()))
        .unwrap();
    let resp_bad_host = router.clone().oneshot(req_bad_host).await.unwrap();
    assert_eq!(resp_bad_host.status(), StatusCode::FORBIDDEN);

    // 3. Cross-origin browser request -> 403 Forbidden
    let req_bad_origin = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "127.0.0.1:27918")
        .header("origin", "https://evil.com")
        .header("content-type", "application/json")
        .body(Body::from(ping_body))
        .unwrap();
    let resp_bad_origin = router.oneshot(req_bad_origin).await.unwrap();
    assert_eq!(resp_bad_origin.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_mcp_rejects_invalid_enum_config_values() {
    use std::sync::Arc;
    use steamfolio::mcp::handle_mcp_jsonrpc;
    use steamfolio::service::SteamCateService;

    let tmp = tempfile::tempdir().unwrap();
    let svc = Arc::new(SteamCateService::new(Some(tmp.path())).unwrap());

    for req in [
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "update_categorization_config",
                "arguments": { "naming_style": "not_a_real_style" }
            }
        }),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "update_categorization_config",
                "arguments": { "developer_aggregation_mode": "invalid_mode" }
            }
        }),
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "manage_sort_names",
                "arguments": { "action": "configure", "mode": "klingon" }
            }
        }),
    ] {
        let resp = handle_mcp_jsonrpc(&svc, req).await.unwrap();
        let is_err = resp
            .pointer("/result/isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || resp.get("error").is_some();
        assert!(is_err, "Expected MCP error for invalid enum, got: {}", resp);
    }
}

#[test]
fn test_subsidiary_rollup_case_insensitive() {
    let mut cfg = AppConfig::default();
    cfg.developer_aggregation_mode = "developers_only".into();
    cfg.separate_subsidiary_studios = false;
    cfg.min_developer_games = 2;
    cfg.min_collection_size = 2;
    for v in cfg.dimensions.values_mut() {
        *v = false;
    }
    cfg.dimensions.insert("developer".into(), true);

    let mk = |id: u64, name: &str, dev: &str, pub_: &str| -> GameRecord {
        let mut r = GameRecord::new(id);
        r.name = name.into();
        r.developers.push(dev.into());
        if !pub_.is_empty() {
            r.publishers.push(pub_.into());
        }
        r
    };

    let mut games = BTreeMap::new();
    // Unconditional subsidiary in mixed/upper case ("MOTIVE" + "motive") -> EA
    games.insert(910001, mk(910001, "Dead Space Remake", "MOTIVE", "Electronic Arts"));
    games.insert(910002, mk(910002, "Star Wars Squadrons", "motive", "Electronic Arts"));
    // Contextual subsidiary in ALL CAPS ("AMPLITUDE STUDIOS") with SEGA publisher -> SEGA,
    // while same studio with non-SEGA publisher (Hooded Horse) stays independent!
    games.insert(910003, mk(910003, "HUMANKIND", "AMPLITUDE STUDIOS", "SEGA"));
    games.insert(910004, mk(910004, "Endless Space 2", "amplitude studios", "SEGA"));
    games.insert(910005, mk(910005, "Endless Legend 2", "AMPLITUDE Studios", "Hooded Horse"));

    let plans = CategorizationEngine::new(cfg).categorize(&mut games);
    let ea_ids = plans
        .iter()
        .find(|p| p.name.contains("EA"))
        .map(|p| p.app_ids.clone())
        .unwrap_or_default();
    let sega_ids = plans
        .iter()
        .find(|p| p.name.contains("SEGA"))
        .map(|p| p.app_ids.clone())
        .unwrap_or_default();

    assert_eq!(ea_ids, vec![910001, 910002]);
    assert_eq!(sega_ids, vec![910003, 910004]);
}
