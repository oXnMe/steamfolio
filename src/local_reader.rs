//! Cross-platform Steam filesystem reader (macOS, Windows, Linux).

use crate::models::{ExistingCollection, GameRecord, SteamAccount};
use crate::steam_tags::resolve_tag_id;
use crate::vdf_parser::{
    ci_get, ci_get_i64, ci_get_str, ci_get_u64, parse_appinfo_from_steam_dir,
    parse_packageinfo_vdf_detailed, parse_shortcuts_vdf, parse_text_vdf_file, VdfValue,
};
use anyhow::Result;
use chrono::{DateTime, Datelike};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "windows")]
use std::process::Command;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const STEAM_ID64_BASE: u64 = 76561197960265728;

/// Strip Windows extended-length verbatim path prefixes (`\\?\` and `\\?\UNC\`)
/// produced by `std::fs::canonicalize()` so paths display cleanly (e.g. `C:\Program Files (x86)\Steam`).
pub fn strip_windows_verbatim_prefix(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{}", rest)
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.to_string()
    }
}

pub fn clean_path(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    PathBuf::from(strip_windows_verbatim_prefix(&resolved.to_string_lossy()))
}

pub fn steam_id64_to_account_id(steam_id64: &str) -> Option<u64> {
    let val = steam_id64.trim().parse::<u64>().ok()?;
    if val >= STEAM_ID64_BASE {
        Some(val - STEAM_ID64_BASE)
    } else {
        Some(val)
    }
}

pub fn account_id_to_steam_id64(account_id: u64) -> String {
    if account_id >= STEAM_ID64_BASE {
        account_id.to_string()
    } else {
        (STEAM_ID64_BASE + account_id).to_string()
    }
}

pub fn compute_shortcut_appid(exe: &str, app_name: &str) -> u64 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(exe.as_bytes());
    hasher.update(app_name.as_bytes());
    let crc = hasher.finalize();
    (crc | 0x8000_0000) as u64
}

pub fn detect_steam_paths() -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(not(target_os = "windows"))]
    let home = dirs::home_dir().unwrap_or_default();

    #[cfg(target_os = "macos")]
    {
        candidates.push(home.join("Library/Application Support/Steam"));
    }

    #[cfg(target_os = "windows")]
    {
        // Query HKCU\Software\Valve\Steam\SteamPath silently (CREATE_NO_WINDOW prevents console flash)
        if let Ok(out) = Command::new("reg")
            .args(["query", r"HKCU\Software\Valve\Steam", "/v", "SteamPath"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    if let Some(idx) = line.find("REG_SZ") {
                        let val = line[idx + 6..].trim().replace('/', r"\");
                        if !val.is_empty() {
                            candidates.push(PathBuf::from(val));
                        }
                    }
                }
            }
        }
        if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
            candidates.push(PathBuf::from(pf86).join("Steam"));
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            candidates.push(PathBuf::from(pf).join("Steam"));
        }
        candidates.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
        candidates.push(PathBuf::from(r"D:\Steam"));
        candidates.push(PathBuf::from(r"E:\Steam"));
    }

    #[cfg(target_os = "linux")]
    {
        candidates.push(home.join(".local/share/Steam"));
        candidates.push(home.join(".steam/steam"));
        candidates.push(home.join(".steam/root"));
        candidates.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
    }

    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for p in candidates {
        if p.exists() {
            let cleaned = clean_path(&p);
            let key = cleaned.to_string_lossy().to_lowercase();
            if seen.insert(key) {
                found.push(cleaned);
            }
        }
    }
    found
}

pub fn expand_tilde(path_str: &str) -> PathBuf {
    if let Some(rest) = path_str.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(path_str)
}

pub fn detect_default_steam_path(override_path: &str) -> Option<PathBuf> {
    if !override_path.trim().is_empty() {
        let p = expand_tilde(override_path.trim());
        return if p.exists() { Some(clean_path(&p)) } else { None };
    }
    detect_steam_paths().into_iter().next()
}

/// Ultra-low-overhead, zero-subprocess Steam process check (~0.2ms on macOS/Windows/Linux).
/// Never spawns `pgrep` or `tasklist.exe` so it can be called reactively on window focus or
/// on a gentle watchdog timer with effectively 0.00% CPU overhead and zero console flashes.
pub fn is_steam_running() -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CStr;
        use std::os::raw::{c_char, c_int, c_void};

        extern "C" {
            fn proc_listallpids(buffer: *mut c_void, buffersize: c_int) -> c_int;
            fn proc_name(pid: c_int, buffer: *mut c_void, buffersize: u32) -> c_int;
        }

        unsafe {
            let count = proc_listallpids(std::ptr::null_mut(), 0);
            if count <= 0 {
                return false;
            }
            let cap = (count as usize).saturating_add(64);
            let mut pids = vec![0i32; cap];
            let bytes = (pids.len() * std::mem::size_of::<c_int>()) as c_int;
            let actual = proc_listallpids(pids.as_mut_ptr() as *mut c_void, bytes);
            if actual <= 0 {
                return false;
            }
            let n = (actual as usize).min(pids.len());
            let mut name_buf = [0u8; 64];
            for &pid in &pids[..n] {
                if pid <= 0 {
                    continue;
                }
                let len = proc_name(
                    pid,
                    name_buf.as_mut_ptr() as *mut c_void,
                    name_buf.len() as u32,
                );
                if len > 0 {
                    name_buf[63] = 0;
                    if let Ok(name) = CStr::from_ptr(name_buf.as_ptr() as *const c_char).to_str() {
                        if name == "steam_osx" || name == "steamwebhelper" {
                            return true;
                        }
                    }
                }
            }
            false
        }
    }

    #[cfg(target_os = "windows")]
    {
        const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
        const INVALID_HANDLE_VALUE: isize = -1;

        #[repr(C)]
        struct ProcessEntry32W {
            dw_size: u32,
            cnt_usage: u32,
            th32_process_id: u32,
            th32_default_heap_id: usize,
            th32_module_id: u32,
            cnt_threads: u32,
            th32_parent_process_id: u32,
            pc_pri_class_base: i32,
            dw_flags: u32,
            sz_exe_file: [u16; 260],
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> isize;
            fn Process32FirstW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
            fn Process32NextW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
            fn CloseHandle(h_object: isize) -> i32;
        }

        #[link(name = "advapi32")]
        extern "system" {
            fn RegOpenKeyExW(
                hkey: isize,
                lp_sub_key: *const u16,
                ul_options: u32,
                sam_desired: u32,
                phk_result: *mut isize,
            ) -> i32;
            fn RegQueryValueExW(
                hkey: isize,
                lp_value_name: *const u16,
                lp_reserved: *const u32,
                lp_type: *mut u32,
                lp_data: *mut u8,
                lpcb_data: *mut u32,
            ) -> i32;
            fn RegCloseKey(hkey: isize) -> i32;
        }

        unsafe {
            // 1. Check active Steam session via HKCU\Software\Valve\Steam\ActiveProcess\ActiveUser
            // Win64 HKEY_CURRENT_USER = ((HKEY)(ULONG_PTR)((LONG)0x80000001)) = sign-extended -2147483647
            const HKEY_CURRENT_USER: isize = (-2147483647_i32) as isize;
            const KEY_READ: u32 = 0x20019;
            let subkey: Vec<u16> = "Software\\Valve\\Steam\\ActiveProcess\0"
                .encode_utf16()
                .collect();
            let valname: Vec<u16> = "ActiveUser\0".encode_utf16().collect();
            let mut hkey: isize = 0;
            if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) == 0 {
                let mut reg_type: u32 = 0;
                let mut active_user: u32 = 0;
                let mut data_len: u32 = std::mem::size_of::<u32>() as u32;
                let q = RegQueryValueExW(
                    hkey,
                    valname.as_ptr(),
                    std::ptr::null(),
                    &mut reg_type,
                    (&mut active_user as *mut u32) as *mut u8,
                    &mut data_len,
                );
                RegCloseKey(hkey);
                if q == 0 && active_user != 0 {
                    return true;
                }
            }

            // 2. Check running Steam processes (steam.exe + tray helper steamwebhelper.exe + steamservice.exe)
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE || snap == 0 {
                return false;
            }
            let mut entry: ProcessEntry32W = std::mem::zeroed();
            entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            let mut found = false;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    let end = entry
                        .sz_exe_file
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.sz_exe_file.len());
                    let exe = String::from_utf16_lossy(&entry.sz_exe_file[..end]);
                    if exe.eq_ignore_ascii_case("steam.exe")
                        || exe.eq_ignore_ascii_case("steamwebhelper.exe")
                        || exe.eq_ignore_ascii_case("steamservice.exe")
                    {
                        found = true;
                        break;
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            found
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(entries) = fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name
                    .to_str()
                    .map(|s| s.bytes().all(|b| b.is_ascii_digit()))
                    .unwrap_or(false)
                {
                    if let Ok(comm) = fs::read_to_string(entry.path().join("comm")) {
                        if comm.trim() == "steam" {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

pub fn discover_accounts(steam_path: &Path) -> Vec<SteamAccount> {
    let mut by_id: BTreeMap<u64, SteamAccount> = BTreeMap::new();

    let loginusers = steam_path.join("config").join("loginusers.vdf");
    if loginusers.exists() {
        if let Ok(parsed) = parse_text_vdf_file(&loginusers) {
            if let Some(users_map) = ci_get(&parsed, &["users"]).and_then(|v| v.as_obj()) {
                for (sid64, info) in users_map {
                    if let Some(acc_id) = steam_id64_to_account_id(sid64) {
                        let has_avatar = find_local_avatar_path(steam_path, sid64).is_some();
                        by_id.insert(
                            acc_id,
                            SteamAccount {
                                steam_id64: sid64.clone(),
                                account_id: acc_id,
                                account_name: ci_get_str(info, &["AccountName"]),
                                persona_name: ci_get_str(info, &["PersonaName"]),
                                most_recent: ci_get_str(info, &["MostRecent"]) == "1",
                                timestamp: ci_get_i64(info, &["Timestamp"]).unwrap_or(0),
                                userdata_path: String::new(),
                                has_cloudstorage: false,
                                has_localconfig: false,
                                avatar_url: format!("/api/avatar/{}", sid64),
                                has_local_avatar: has_avatar,
                            },
                        );
                    }
                }
            }
        }
    }

    let userdata_dir = steam_path.join("userdata");
    if let Ok(entries) = std::fs::read_dir(&userdata_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Ok(acc_id) = name.parse::<u64>() else {
                continue;
            };
            if acc_id == 0 {
                continue;
            }
            let acc = by_id.entry(acc_id).or_insert_with(|| {
                let sid = account_id_to_steam_id64(acc_id);
                let has_avatar = find_local_avatar_path(steam_path, &sid).is_some();
                SteamAccount {
                    avatar_url: format!("/api/avatar/{}", sid),
                    has_local_avatar: has_avatar,
                    steam_id64: sid,
                    account_id: acc_id,
                    ..Default::default()
                }
            });
            acc.userdata_path = path.to_string_lossy().to_string();
            acc.has_cloudstorage = path
                .join("config")
                .join("cloudstorage")
                .join("cloud-storage-namespace-1.json")
                .exists();
            acc.has_localconfig = path.join("config").join("localconfig.vdf").exists();
        }
    }

    let mut accounts: Vec<SteamAccount> = by_id.into_values().collect();
    accounts.sort_by(|a, b| {
        b.most_recent
            .cmp(&a.most_recent)
            .then_with(|| b.timestamp.cmp(&a.timestamp))
            .then_with(|| a.account_id.cmp(&b.account_id))
    });
    accounts
}

/// Locate locally cached Steam account avatar (`<steam>/config/avatarcache/<steamid64>.png|jpg`).
pub fn find_local_avatar_path(steam_path: &Path, steam_id64: &str) -> Option<PathBuf> {
    let dir = steam_path.join("config").join("avatarcache");
    for ext in ["png", "jpg", "jpeg"] {
        let candidate = dir.join(format!("{}.{}", steam_id64, ext));
        if candidate.exists() && candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Two-slot localized artwork paths resolved from Steam's local `appcache/librarycache`
/// and `userdata/<id>/config/grid`:
/// - `small_capsule`: preferred for compact game list rows (`capsule_231x87` / `small_capsule`, 231×87)
/// - `header_image`: preferred for Inspector detail hero banner (`header`, 460×215)
/// Both slots prioritize the active UI language (`schinese` / `tchinese` / `english`),
/// falling back to English / un-suffixed assets before any non-primary artwork type.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalGameImages {
    pub small_capsule: Option<PathBuf>,
    pub header_image: Option<PathBuf>,
    pub small_capsule_exact: bool,
    pub header_image_exact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssetKind {
    SmallCapsule,
    Header,
    LibraryHero,
    LibraryCapsule,
    CustomGrid,
    Icon,
    Other,
}

/// Classify a Steam `librarycache` asset filename (without `<appid>_` prefix, lowercased)
/// into `(AssetKind, Option<steam_lang_suffix>)`.
fn classify_librarycache_filename(lower: &str) -> Option<(AssetKind, Option<&str>)> {
    let stem = lower
        .strip_suffix(".jpg")
        .or_else(|| lower.strip_suffix(".jpeg"))
        .or_else(|| lower.strip_suffix(".png"))
        .or_else(|| lower.strip_suffix(".webp"))?;

    let split_lang = |prefix: &str| -> Option<Option<&str>> {
        if stem == prefix {
            Some(None)
        } else if let Some(rest) = stem.strip_prefix(prefix).and_then(|r| r.strip_prefix('_')) {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphabetic()) {
                Some(Some(rest))
            } else {
                None
            }
        } else {
            None
        }
    };

    if let Some(lang) = split_lang("capsule_231x87")
        .or_else(|| split_lang("small_capsule"))
        .or_else(|| split_lang("capsule_231x87_2x"))
    {
        return Some((AssetKind::SmallCapsule, lang));
    }
    if let Some(lang) = split_lang("header").or_else(|| split_lang("header_2x")) {
        return Some((AssetKind::Header, lang));
    }
    if let Some(lang) = split_lang("library_hero").or_else(|| split_lang("library_hero_2x")) {
        return Some((AssetKind::LibraryHero, lang));
    }
    if let Some(lang) = split_lang("library_capsule")
        .or_else(|| split_lang("library_600x900"))
        .or_else(|| split_lang("library_capsule_2x"))
        .or_else(|| split_lang("library_600x900_2x"))
    {
        return Some((AssetKind::LibraryCapsule, lang));
    }
    if stem == "icon" {
        return Some((AssetKind::Icon, None));
    }
    // Skip blurred backgrounds / logos unless nothing else exists
    if stem.contains("blur") || stem.contains("logo") {
        return None;
    }
    Some((AssetKind::Other, None))
}

fn lang_priority(file_lang: Option<&str>, target_lang: &str) -> u8 {
    match file_lang {
        Some(l) if l == target_lang => 0,
        None => {
            if target_lang == "english" {
                0
            } else {
                1
            }
        }
        Some("english") => 1,
        Some(_) => 2,
    }
}

/// Fast single-pass language-aware directory index of local Steam `small_capsule` & `header_image`
/// artwork (`appcache/librarycache` flat + `<appid>/` + `<appid>/<hash>/` + `userdata/<id>/config/grid`).
/// Runs in O(existing_files) (~20ms) on a background thread without ever blocking the UI!
pub fn build_local_game_image_index_for_lang(
    steam_path: &Path,
    userdata_dir: Option<&Path>,
    language: &str,
) -> HashMap<u64, LocalGameImages> {
    let target_lang = crate::i18n::UiLang::from_code(language).steam_code();
    let mut best_small: HashMap<u64, ((u8, u8), PathBuf)> = HashMap::new();
    let mut best_header: HashMap<u64, ((u8, u8), PathBuf)> = HashMap::new();

    let mut consider = |aid: u64, kind: AssetKind, file_lang: Option<&str>, path: PathBuf| {
        let lp = lang_priority(file_lang, target_lang);
        let small_tier: u8 = match kind {
            AssetKind::SmallCapsule => 0,
            AssetKind::Header => 1,
            AssetKind::LibraryCapsule | AssetKind::CustomGrid => 2,
            AssetKind::LibraryHero => 3,
            AssetKind::Icon => 4,
            AssetKind::Other => 5,
        };
        let header_tier: u8 = match kind {
            AssetKind::Header => 0,
            AssetKind::SmallCapsule => 1,
            AssetKind::LibraryHero => 2,
            AssetKind::LibraryCapsule | AssetKind::CustomGrid => 3,
            AssetKind::Icon => 4,
            AssetKind::Other => 5,
        };

        let small_rank = (small_tier, lp);
        if best_small
            .get(&aid)
            .map(|(cur, _)| small_rank < *cur)
            .unwrap_or(true)
        {
            best_small.insert(aid, (small_rank, path.clone()));
        }

        let header_rank = (header_tier, lp);
        if best_header
            .get(&aid)
            .map(|(cur, _)| header_rank < *cur)
            .unwrap_or(true)
        {
            best_header.insert(aid, (header_rank, path));
        }
    };

    let lib_cache = steam_path.join("appcache").join("librarycache");
    if let Ok(entries) = fs::read_dir(&lib_cache) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(fname) = entry.file_name().to_str().map(|s| s.to_string()) else {
                continue;
            };
            let Ok(ft) = entry.file_type() else {
                continue;
            };

            if ft.is_file() {
                // Classic flat layout: `<appid>_capsule_231x87_schinese.jpg`, `<appid>_header.jpg`, etc.
                if let Some((prefix, rest)) = fname.split_once('_') {
                    if let Ok(aid) = prefix.parse::<u64>() {
                        let low = rest.to_lowercase();
                        if let Some((kind, flang)) = classify_librarycache_filename(&low) {
                            consider(aid, kind, flang, path);
                        }
                    }
                }
            } else if ft.is_dir() {
                // 2024+ per-app directory layout: `librarycache/<appid>/<file>` and `<appid>/<hash>/<file>`
                if let Ok(aid) = fname.parse::<u64>() {
                    if let Ok(sub_entries) = fs::read_dir(&path) {
                        for sub in sub_entries.flatten() {
                            let spath = sub.path();
                            let Ok(sft) = sub.file_type() else {
                                continue;
                            };
                            if sft.is_file() {
                                let sfname = sub.file_name().to_string_lossy().to_lowercase();
                                if let Some((kind, flang)) = classify_librarycache_filename(&sfname) {
                                    consider(aid, kind, flang, spath);
                                }
                            } else if sft.is_dir() {
                                // Scan hashed subdir (`librarycache/<appid>/<hash>/*`) so localized
                                // files like `capsule_231x87_schinese.jpg` & `header_tchinese.jpg` are found!
                                if let Ok(hash_entries) = fs::read_dir(&spath) {
                                    for he in hash_entries.flatten() {
                                        if he.file_type().map(|t| t.is_file()).unwrap_or(false) {
                                            let hname = he.file_name().to_string_lossy().to_lowercase();
                                            if let Some((kind, flang)) =
                                                classify_librarycache_filename(&hname)
                                            {
                                                consider(aid, kind, flang, he.path());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Custom / Non-Steam grid art in `userdata/<id>/config/grid`
    if let Some(ud) = userdata_dir {
        let grid = ud.join("config").join("grid");
        if let Ok(entries) = fs::read_dir(&grid) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                    continue;
                }
                let fname = entry.file_name().to_string_lossy().to_lowercase();
                let stem = fname
                    .strip_suffix(".png")
                    .or_else(|| fname.strip_suffix(".jpg"))
                    .or_else(|| fname.strip_suffix(".jpeg"));
                if let Some(st) = stem {
                    let is_hero = st.ends_with("_hero");
                    let num_part = st
                        .strip_suffix("_hero")
                        .or_else(|| st.strip_suffix('p'))
                        .unwrap_or(st);
                    if let Ok(aid) = num_part.parse::<u64>() {
                        let kind = if is_hero {
                            AssetKind::LibraryHero
                        } else {
                            AssetKind::CustomGrid
                        };
                        consider(aid, kind, None, path);
                    }
                }
            }
        }
    }

    let mut out: HashMap<u64, LocalGameImages> = HashMap::with_capacity(best_small.len());
    for (aid, ((tier, lp), p)) in best_small {
        let entry = out.entry(aid).or_default();
        entry.small_capsule = Some(p);
        entry.small_capsule_exact = tier == 0 && lp == 0;
    }
    for (aid, ((tier, lp), p)) in best_header {
        let entry = out.entry(aid).or_default();
        entry.header_image = Some(p);
        entry.header_image_exact = tier == 0 && lp == 0;
    }
    out
}

/// Overlay SteamFolio's per-language downloaded artwork disk cache
/// (`<data_dir>/artwork_cache/<lang>/<appid>_small.jpg` & `<appid>_header.jpg`) on top of
/// the local Steam `librarycache` index so fetched localized `small_capsule` & `header_image`
/// load in 0ms across restarts and language switches.
pub fn overlay_artwork_disk_cache(
    index: &mut HashMap<u64, LocalGameImages>,
    data_dir: &Path,
    language: &str,
) {
    let lang_code = crate::i18n::UiLang::from_code(language).steam_code();
    let dir = data_dir.join("artwork_cache").join(lang_code);
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().to_lowercase();
        if let Some(num) = fname
            .strip_suffix("_small.jpg")
            .or_else(|| fname.strip_suffix("_small.png"))
            .or_else(|| fname.strip_suffix("_small.webp"))
        {
            if let Ok(aid) = num.parse::<u64>() {
                let item = index.entry(aid).or_default();
                if !item.small_capsule_exact {
                    item.small_capsule = Some(path);
                    item.small_capsule_exact = true;
                }
            }
        } else if let Some(num) = fname
            .strip_suffix("_header.jpg")
            .or_else(|| fname.strip_suffix("_header.png"))
            .or_else(|| fname.strip_suffix("_header.webp"))
        {
            if let Ok(aid) = num.parse::<u64>() {
                let item = index.entry(aid).or_default();
                if !item.header_image_exact {
                    item.header_image = Some(path);
                    item.header_image_exact = true;
                }
            }
        }
    }
}

/// Legacy compatibility wrapper returning one preferred cover path per AppID.
pub fn build_local_game_image_index(
    steam_path: &Path,
    userdata_dir: Option<&Path>,
) -> HashMap<u64, PathBuf> {
    build_local_game_image_index_for_lang(steam_path, userdata_dir, "english")
        .into_iter()
        .filter_map(|(k, v)| v.header_image.or(v.small_capsule).map(|p| (k, p)))
        .collect()
}

pub fn find_local_game_image(
    steam_path: &Path,
    userdata_dir: Option<&Path>,
    app_id: u64,
) -> Option<PathBuf> {
    let lib_cache = steam_path.join("appcache").join("librarycache");
    if lib_cache.exists() {
        // Classic flat layout & 2024+ per-app subdirectory layout
        let direct_candidates = [
            lib_cache.join(format!("{}_header.jpg", app_id)),
            lib_cache.join(format!("{}_capsule_231x87.jpg", app_id)),
            lib_cache.join(format!("{}_library_600x900.jpg", app_id)),
            lib_cache.join(format!("{}_icon.jpg", app_id)),
            lib_cache.join(app_id.to_string()).join("header.jpg"),
            lib_cache.join(app_id.to_string()).join("capsule_231x87.jpg"),
            lib_cache.join(app_id.to_string()).join("library_capsule.jpg"),
            lib_cache.join(app_id.to_string()).join("library_600x900.jpg"),
        ];
        for p in &direct_candidates {
            if p.exists() && p.is_file() {
                return Some(p.clone());
            }
        }
        // Check 2024+ hashed subfolder inside librarycache/<appid>/<hash>/header.jpg
        let app_dir = lib_cache.join(app_id.to_string());
        if app_dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&app_dir) {
                for entry in entries.flatten() {
                    let sub = entry.path();
                    if sub.is_dir() {
                        for name in ["header.jpg", "capsule_231x87.jpg", "library_capsule.jpg"] {
                            let p = sub.join(name);
                            if p.exists() && p.is_file() {
                                return Some(p);
                            }
                        }
                    } else if let Some(fname) = sub.file_name().and_then(|s| s.to_str()) {
                        if fname.ends_with(".jpg") || fname.ends_with(".png") {
                            return Some(sub);
                        }
                    }
                }
            }
        }
    }

    // Non-Steam / custom grid art
    if let Some(ud) = userdata_dir {
        let grid = ud.join("config").join("grid");
        if grid.exists() {
            for name in [
                format!("{}.png", app_id),
                format!("{}.jpg", app_id),
                format!("{}p.png", app_id),
                format!("{}p.jpg", app_id),
                format!("{}_hero.png", app_id),
                format!("{}_hero.jpg", app_id),
            ] {
                let p = grid.join(name);
                if p.exists() && p.is_file() {
                    return Some(p);
                }
            }
        }
    }

    None
}

/// Parse Steam's native Custom Sort Names (`cloud-storage-namespace-3.json`).
/// Returns `app_id -> custom_sort_as` for active (non-deleted) entries containing `{"sa": "..."}`.
pub fn parse_cloud_sort_names(cloud_ns3_path: &Path) -> Result<(BTreeMap<u64, String>, Vec<Value>)> {
    if !cloud_ns3_path.exists() {
        return Ok((BTreeMap::new(), Vec::new()));
    }
    let raw_text = std::fs::read_to_string(cloud_ns3_path)?;
    let raw_entries: Vec<Value> = serde_json::from_str(&raw_text).unwrap_or_default();
    let mut sort_names = BTreeMap::new();

    for item in &raw_entries {
        let Some(arr) = item.as_array() else {
            continue;
        };
        if arr.len() < 2 {
            continue;
        }
        let Some(key) = arr[0].as_str() else {
            continue;
        };
        let Ok(app_id) = key.trim().parse::<u64>() else {
            continue;
        };
        if app_id == 0 {
            continue;
        }
        let Some(entry) = arr[1].as_object() else {
            continue;
        };
        if entry
            .get("is_deleted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        let Some(val_str) = entry.get("value").and_then(|v| v.as_str()) else {
            continue;
        };
        let Ok(val_obj) = serde_json::from_str::<Value>(val_str) else {
            continue;
        };
        if let Some(sa) = val_obj.get("sa").and_then(|v| v.as_str()) {
            let trimmed = sa.trim();
            if !trimmed.is_empty() {
                sort_names.insert(app_id, trimmed.to_string());
            }
        }
    }

    Ok((sort_names, raw_entries))
}

pub fn parse_cloud_collections(
    cloud_path: &Path,
) -> Result<(BTreeMap<String, ExistingCollection>, HashSet<u64>, Vec<Value>)> {
    if !cloud_path.exists() {
        return Ok((BTreeMap::new(), HashSet::new(), Vec::new()));
    }
    let raw_text = std::fs::read_to_string(cloud_path)?;
    let raw_entries: Vec<Value> = serde_json::from_str(&raw_text).unwrap_or_default();

    let mut collections = BTreeMap::new();
    let mut hidden_ids = HashSet::new();

    for item in &raw_entries {
        let Some(arr) = item.as_array() else {
            continue;
        };
        if arr.len() < 2 {
            continue;
        }
        let Some(key) = arr[0].as_str() else {
            continue;
        };
        if !key.starts_with("user-collections.") {
            continue;
        }
        let Some(entry) = arr[1].as_object() else {
            continue;
        };
        if entry
            .get("is_deleted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        let Some(val_str) = entry.get("value").and_then(|v| v.as_str()) else {
            continue;
        };
        let Ok(val_obj) = serde_json::from_str::<Value>(val_str) else {
            continue;
        };
        let Some(val_map) = val_obj.as_object() else {
            continue;
        };

        let cid = val_map
            .get("id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| key.trim_start_matches("user-collections.").to_string());

        let parse_id_arr = |field: &str| -> Vec<u64> {
            val_map
                .get(field)
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| {
                            x.as_u64()
                                .or_else(|| x.as_str().and_then(|s| s.parse::<u64>().ok()))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };

        let added = parse_id_arr("added");
        let removed = parse_id_arr("removed");
        let removed_set: HashSet<u64> = removed.iter().copied().collect();

        if key == "user-collections.hidden" || cid == "hidden" {
            for id in added {
                if !removed_set.contains(&id) {
                    hidden_ids.insert(id);
                }
            }
            continue;
        }

        let name = val_map
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(&cid)
            .to_string();

        let is_dynamic = val_map
            .get("filterSpec")
            .map(|v| !v.is_null())
            .unwrap_or(false);

        let timestamp = entry
            .get("timestamp")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let version = entry
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("1")
            .to_string();

        collections.insert(
            cid.clone(),
            ExistingCollection {
                id: cid,
                key: key.to_string(),
                name,
                added,
                removed,
                timestamp,
                version,
                is_dynamic,
            },
        );
    }

    Ok((collections, hidden_ids, raw_entries))
}

pub struct LocalSteamReader {
    pub steam_path: PathBuf,
    pub account: SteamAccount,
    pub userdata_dir: PathBuf,
}

impl LocalSteamReader {
    pub fn new(steam_path: PathBuf, account: SteamAccount) -> Self {
        let userdata_dir = if !account.userdata_path.is_empty() {
            PathBuf::from(&account.userdata_path)
        } else {
            steam_path.join("userdata").join(account.account_id.to_string())
        };
        Self {
            steam_path,
            account,
            userdata_dir,
        }
    }

    pub fn read_all(
        &self,
    ) -> (
        BTreeMap<u64, GameRecord>,
        BTreeMap<String, ExistingCollection>,
        Value,
    ) {
        let mut games: BTreeMap<u64, GameRecord> = BTreeMap::new();
        let mut library_folders: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();

        let installed_count =
            self.read_installed_libraries(&mut games, &mut library_folders, &mut warnings);
        let localcfg_count = self.read_localconfig(&mut games, &mut warnings);
        let (existing_cols, cloud_count) = self.read_cloud_collections(&mut games, &mut warnings);
        let shared_count = self.read_sharedconfig(&mut games);
        let shortcut_count = self.read_shortcuts(&mut games, &mut warnings);
        let (pkg_count, detected_master_sub_apps, paid_package_groups) =
            self.read_packageinfo_licenses(&mut games, &mut warnings);
        let appinfo_count = self.enrich_from_appinfo(&mut games, &mut warnings);

        // Load existing Steam native Custom Sort Names (`cloud-storage-namespace-3.json`)
        let ns3_path = self
            .userdata_dir
            .join("config")
            .join("cloudstorage")
            .join("cloud-storage-namespace-3.json");
        if let Ok((sort_map, _)) = parse_cloud_sort_names(&ns3_path) {
            for (aid, sa) in sort_map {
                if let Some(rec) = games.get_mut(&aid) {
                    rec.steam_sort_as = sa;
                }
            }
        }

        let diag = json!({
            "steam_path": self.steam_path.to_string_lossy(),
            "userdata_path": self.userdata_dir.to_string_lossy(),
            "library_folders": library_folders,
            "detected_master_sub_apps": detected_master_sub_apps,
            "paid_package_groups": paid_package_groups,
            "source_counts": {
                "installed_manifests": installed_count,
                "localconfig": localcfg_count,
                "cloud_collections": cloud_count,
                "sharedconfig": shared_count,
                "shortcuts": shortcut_count,
                "packageinfo_licenses": pkg_count,
                "appinfo_enriched": appinfo_count,
            },
            "warnings": warnings,
        });

        (games, existing_cols, diag)
    }

    fn read_installed_libraries(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        library_folders: &mut Vec<String>,
        warnings: &mut Vec<String>,
    ) -> usize {
        let mut roots: Vec<PathBuf> = Vec::new();
        let default_steamapps = self.steam_path.join("steamapps");
        if default_steamapps.exists() {
            roots.push(self.steam_path.clone());
        }

        let mut lib_vdf = default_steamapps.join("libraryfolders.vdf");
        if !lib_vdf.exists() {
            lib_vdf = self.steam_path.join("config").join("libraryfolders.vdf");
        }

        if lib_vdf.exists() {
            match parse_text_vdf_file(&lib_vdf) {
                Ok(parsed) => {
                    let folders = ci_get(&parsed, &["libraryfolders"]).unwrap_or(&parsed);
                    if let Some(map) = folders.as_obj() {
                        for (k, val) in map {
                            if let Some(_) = val.as_obj() {
                                let p = ci_get_str(val, &["path"]);
                                if !p.is_empty() {
                                    roots.push(PathBuf::from(p));
                                }
                                if let Some(apps_map) =
                                    ci_get(val, &["apps"]).and_then(|v| v.as_obj())
                                {
                                    for aid_str in apps_map.keys() {
                                        if let Ok(aid) = aid_str.parse::<u64>() {
                                            let rec = games
                                                .entry(aid)
                                                .or_insert_with(|| GameRecord::new(aid));
                                            rec.is_installed = true;
                                            rec.add_source("libraryfolders");
                                        }
                                    }
                                }
                            } else if k.chars().all(|c| c.is_ascii_digit()) {
                                if let Some(p) = val.as_str() {
                                    if !p.is_empty() {
                                        roots.push(PathBuf::from(p));
                                    }
                                }
                            }
                        }
                    }
                }
                Err(e) => warnings.push(format!("解析 libraryfolders.vdf 失败: {}", e)),
            }
        }

        let mut seen = HashSet::new();
        let mut count = 0usize;

        for root in roots {
            let resolved = clean_path(&root);
            let rkey = resolved.to_string_lossy().to_string();
            if !seen.insert(rkey.to_lowercase()) {
                continue;
            }
            let steamapps = resolved.join("steamapps");
            if !steamapps.exists() {
                continue;
            }
            library_folders.push(rkey);

            if let Ok(entries) = std::fs::read_dir(&steamapps) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
                        continue;
                    }
                    let Ok(parsed) = parse_text_vdf_file(&path) else {
                        continue;
                    };
                    let state = ci_get(&parsed, &["AppState"]).unwrap_or(&parsed);
                    let Some(aid) = ci_get_u64(state, &["appid"]) else {
                        continue;
                    };
                    let rec = games.entry(aid).or_insert_with(|| GameRecord::new(aid));
                    rec.is_installed = true;
                    rec.add_source("appmanifest");
                    let name = ci_get_str(state, &["name"]);
                    if !name.is_empty() && rec.name.is_empty() {
                        rec.name = name;
                    }
                    rec.install_dir = ci_get_str(state, &["installdir"]);
                    if let Some(sz) = ci_get_u64(state, &["SizeOnDisk"]) {
                        rec.size_on_disk = sz;
                    }
                    let last_owner = ci_get_str(state, &["LastOwner"]);
                    if !last_owner.is_empty() && last_owner != "0" {
                        rec.last_owner = last_owner.clone();
                        if !self.account.steam_id64.is_empty()
                            && last_owner != self.account.steam_id64
                        {
                            rec.is_family_shared = true;
                        }
                    }
                    count += 1;
                }
            }
        }
        count
    }

    fn read_localconfig(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        warnings: &mut Vec<String>,
    ) -> usize {
        let localcfg = self.userdata_dir.join("config").join("localconfig.vdf");
        if !localcfg.exists() {
            warnings.push(format!("未找到 localconfig.vdf: {}", localcfg.display()));
            return 0;
        }
        let parsed = match parse_text_vdf_file(&localcfg) {
            Ok(p) => p,
            Err(e) => {
                warnings.push(format!("解析 localconfig.vdf 失败: {}", e));
                return 0;
            }
        };
        let Some(apps_map) = ci_get(
            &parsed,
            &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"],
        )
        .and_then(|v| v.as_obj()) else {
            return 0;
        };

        let mut count = 0usize;
        for (aid_str, info) in apps_map {
            let Ok(aid) = aid_str.parse::<u64>() else {
                continue;
            };
            if info.as_obj().is_none() {
                continue;
            }
            let rec = games.entry(aid).or_insert_with(|| GameRecord::new(aid));
            rec.add_source("localconfig");
            if let Some(lp) = ci_get_i64(info, &["LastPlayed"]) {
                rec.last_played = rec.last_played.max(lp);
            }
            if let Some(pt) = ci_get_u64(info, &["Playtime"]) {
                rec.playtime_minutes = rec.playtime_minutes.max(pt);
            }
            if let Some(pt2w) = ci_get_u64(info, &["Playtime2wks"]) {
                rec.playtime_2weeks_minutes = rec.playtime_2weeks_minutes.max(pt2w);
            }
            if ci_get_str(info, &["Hidden"]) == "1" {
                rec.is_hidden = true;
            }
            count += 1;
        }
        count
    }

    fn read_cloud_collections(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        warnings: &mut Vec<String>,
    ) -> (BTreeMap<String, ExistingCollection>, usize) {
        let cloud_path = self
            .userdata_dir
            .join("config")
            .join("cloudstorage")
            .join("cloud-storage-namespace-1.json");
        if !cloud_path.exists() {
            warnings.push(format!(
                "未找到 cloud-storage-namespace-1.json: {}",
                cloud_path.display()
            ));
            return (BTreeMap::new(), 0);
        }
        let (collections, hidden_ids, _) = match parse_cloud_collections(&cloud_path) {
            Ok(v) => v,
            Err(e) => {
                warnings.push(format!("解析 cloud-storage-namespace-1.json 失败: {}", e));
                return (BTreeMap::new(), 0);
            }
        };

        let mut touched = HashSet::new();
        for aid in hidden_ids {
            let rec = games.entry(aid).or_insert_with(|| GameRecord::new(aid));
            rec.is_hidden = true;
            rec.add_source("cloud_hidden");
            touched.insert(aid);
        }
        for col in collections.values() {
            for &aid in &col.added {
                let rec = games.entry(aid).or_insert_with(|| GameRecord::new(aid));
                if !rec.existing_collections.contains(&col.name) {
                    rec.existing_collections.push(col.name.clone());
                }
                rec.add_source("cloud_collection");
                touched.insert(aid);
            }
        }
        (collections, touched.len())
    }

    fn read_sharedconfig(&self, games: &mut BTreeMap<u64, GameRecord>) -> usize {
        let shared = self
            .userdata_dir
            .join("7")
            .join("remote")
            .join("sharedconfig.vdf");
        if !shared.exists() {
            return 0;
        }
        let Ok(parsed) = parse_text_vdf_file(&shared) else {
            return 0;
        };
        let Some(apps_map) = ci_get(
            &parsed,
            &["UserRoamingConfigStore", "Software", "Valve", "Steam", "apps"],
        )
        .and_then(|v| v.as_obj()) else {
            return 0;
        };

        let mut count = 0usize;
        for (aid_str, info) in apps_map {
            let Ok(aid) = aid_str.parse::<u64>() else {
                continue;
            };
            let rec = games.entry(aid).or_insert_with(|| GameRecord::new(aid));
            rec.add_source("sharedconfig");
            if ci_get_str(info, &["Hidden"]) == "1" {
                rec.is_hidden = true;
            }
            if let Some(tags) = ci_get(info, &["tags"]).and_then(|v| v.as_obj()) {
                for tv in tags.values() {
                    if let Some(tname) = tv.as_str() {
                        if !tname.is_empty() && !rec.existing_collections.contains(&tname) {
                            rec.existing_collections.push(tname);
                        }
                    }
                }
            }
            count += 1;
        }
        count
    }

    fn read_shortcuts(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        warnings: &mut Vec<String>,
    ) -> usize {
        let shortcuts_path = self.userdata_dir.join("config").join("shortcuts.vdf");
        if !shortcuts_path.exists() {
            return 0;
        }
        let items = match parse_shortcuts_vdf(&shortcuts_path) {
            Ok(v) => v,
            Err(e) => {
                warnings.push(format!("解析 shortcuts.vdf 失败: {}", e));
                return 0;
            }
        };

        let mut count = 0usize;
        for item in items {
            let app_name = ci_get_str(&item, &["AppName"]).trim().to_string();
            let exe = ci_get_str(&item, &["Exe"]).trim().to_string();
            let aid = ci_get_u64(&item, &["appid"])
                .map(|v| v & 0xFFFF_FFFF)
                .unwrap_or_else(|| compute_shortcut_appid(&exe, &app_name));

            let rec = games.entry(aid).or_insert_with(|| GameRecord::new(aid));
            rec.name = if !app_name.is_empty() {
                app_name
            } else {
                Path::new(exe.trim_matches('"'))
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("Shortcut {}", aid))
            };
            rec.app_type = "shortcut".to_string();
            rec.is_non_steam = true;
            rec.is_installed = true;
            rec.shortcut_exe = exe;
            rec.add_source("shortcuts.vdf");

            if ci_get_i64(&item, &["IsHidden"]).unwrap_or(0) == 1 {
                rec.is_hidden = true;
            }
            if let Some(lp) = ci_get_i64(&item, &["LastPlayTime"]) {
                if lp > 0 {
                    rec.last_played = rec.last_played.max(lp);
                }
            }
            if let Some(tags) = ci_get(&item, &["tags"]).and_then(|v| v.as_obj()) {
                for tv in tags.values() {
                    if let Some(tname) = tv.as_str() {
                        if !tname.is_empty() && !rec.existing_collections.contains(&tname) {
                            rec.existing_collections.push(tname);
                        }
                    }
                }
            }
            count += 1;
        }
        count
    }

    /// Read licensed apps from `appcache/packageinfo.vdf` cross-filtered by `appinfo` (v42 shards or legacy monolithic).
    /// Discovers ALL unplayed owned games, Steam Family shared games, soundtracks, software, and tools
    /// while excluding DLC / config / guide / redistributable clutter!
    fn read_packageinfo_licenses(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        warnings: &mut Vec<String>,
    ) -> (usize, Vec<u64>, Vec<Vec<u64>>) {
        let pkg_path = self.steam_path.join("appcache").join("packageinfo.vdf");
        if !pkg_path.exists() {
            return (0, Vec::new(), Vec::new());
        }
        let pkgs = match parse_packageinfo_vdf_detailed(&pkg_path) {
            Ok(p) => p,
            Err(e) => {
                warnings.push(format!("解析 packageinfo.vdf 失败: {}", e));
                return (0, Vec::new(), Vec::new());
            }
        };
        let now_ts = chrono::Utc::now().timestamp();
        let mut licensed_ids: HashSet<u64> = HashSet::new();
        let mut paid_app_ids: HashSet<u64> = HashSet::new();
        let mut master_sub_apps: HashSet<u64> = HashSet::new();
        let mut raw_paid_groups: Vec<Vec<u64>> = Vec::new();
        for pkg in pkgs.values() {
            // Record any master subscription AppIDs (e.g. EA Play 1289670) present in packageinfo.vdf
            // BEFORE skipping subscription packages so we can also recognize leftover vault items.
            if let Some(ms) = pkg.master_sub_app_id {
                master_sub_apps.insert(ms);
            }
            if pkg.app_ids.contains(&1289670) {
                master_sub_apps.insert(1289670);
            }
            // Skip expired free weekends (e.g. Diablo IV trial), open betas, rentals, guest passes,
            // timed trials, and master/recurring subscriptions (e.g. EA Play) cached in packageinfo.vdf.
            if pkg.is_temporary_or_subscription(now_ts) {
                continue;
            }
            let is_paid = pkg.is_paid_permanent(now_ts);
            if is_paid && pkg.app_ids.len() >= 2 && pkg.app_ids.len() <= 50 {
                raw_paid_groups.push(pkg.app_ids.clone());
            }
            for &aid in &pkg.app_ids {
                licensed_ids.insert(aid);
                if is_paid {
                    paid_app_ids.insert(aid);
                }
            }
        }
        let mut detected_master_subs: Vec<u64> = master_sub_apps.into_iter().collect();
        detected_master_subs.sort_unstable();
        if licensed_ids.is_empty() {
            return (0, detected_master_subs, Vec::new());
        }

        // Cross-check against appinfo (supports BOTH late-2026 v42 shards & legacy appinfo.vdf)
        // so we ONLY keep actual library items (game, application, tool, music, video, demo, beta)
        // and skip thousands of DLC/config IDs.
        let appinfo_map = match parse_appinfo_from_steam_dir(&self.steam_path, Some(&licensed_ids)) {
            Ok(m) => m,
            Err(e) => {
                warnings.push(format!("解析 appinfo 失败: {}", e));
                return (0, detected_master_subs, Vec::new());
            }
        };

        let mut added = 0usize;
        let mut valid_game_ids: HashSet<u64> = HashSet::new();
        for (aid, info) in appinfo_map {
            let Some(common) = ci_get(&info, &["common"]) else {
                continue;
            };
            let app_type = ci_get_str(common, &["type"]).trim().to_lowercase();
            // Skip DLCs, configs, guides, advertising, hardware, etc.
            if !matches!(
                app_type.as_str(),
                "game" | "application" | "tool" | "music" | "video" | "demo" | "beta"
            ) {
                continue;
            }
            if app_type == "game" {
                valid_game_ids.insert(aid);
            }
            let rec = games.entry(aid).or_insert_with(|| GameRecord::new(aid));
            rec.add_source("packageinfo.vdf");
            if paid_app_ids.contains(&aid) {
                rec.has_paid_package = true;
            } else {
                rec.add_source("packageinfo_free");
            }
            apply_appinfo_to_record(rec, &info);
            added += 1;
        }
        let paid_package_groups: Vec<Vec<u64>> = raw_paid_groups
            .into_iter()
            .map(|g| {
                g.into_iter()
                    .filter(|aid| valid_game_ids.contains(aid))
                    .collect::<Vec<u64>>()
            })
            .filter(|g| g.len() >= 2)
            .collect();
        (added, detected_master_subs, paid_package_groups)
    }

    pub fn enrich_from_appinfo(
        &self,
        games: &mut BTreeMap<u64, GameRecord>,
        warnings: &mut Vec<String>,
    ) -> usize {
        let target_ids: HashSet<u64> = games
            .values()
            .filter(|r| !r.is_non_steam && r.app_id < 0x8000_0000)
            .map(|r| r.app_id)
            .collect();
        if target_ids.is_empty() {
            return 0;
        }
        let parsed_map = match parse_appinfo_from_steam_dir(&self.steam_path, Some(&target_ids)) {
            Ok(m) => m,
            Err(e) => {
                warnings.push(format!("解析 appinfo 失败: {}", e));
                return 0;
            }
        };

        let mut enriched = 0usize;
        for (aid, info) in parsed_map {
            if let Some(rec) = games.get_mut(&aid) {
                apply_appinfo_to_record(rec, &info);
                enriched += 1;
            }
        }
        enriched
    }
}

pub fn apply_appinfo_to_record(rec: &mut GameRecord, info: &VdfValue) {
    let Some(common) = ci_get(info, &["common"]) else {
        return;
    };
    rec.add_source("appinfo.vdf");

    let name = ci_get_str(common, &["name"]);
    if !name.is_empty() && rec.name.is_empty() {
        rec.name = name;
    }

    let zh = ci_get_str(common, &["name_localized", "schinese"]);
    let tw = ci_get_str(common, &["name_localized", "tchinese"]);
    if !zh.is_empty() && rec.name_schinese.is_empty() {
        rec.name_schinese = zh.clone();
    }
    if !tw.is_empty() && rec.name_tchinese.is_empty() {
        rec.name_tchinese = tw.clone();
    }
    if rec.localized_name.is_empty() {
        if !zh.is_empty() {
            rec.localized_name = zh;
        } else if !tw.is_empty() {
            rec.localized_name = tw;
        }
    }

    // Extract localized small_capsule & header_image asset paths from appinfo.vdf (`common.small_capsule` / `common.header_image`)
    let extract_appinfo_asset = |field: &str| -> Option<String> {
        let map = ci_get(common, &[field])?;
        for k in ["schinese", "tchinese", "english"] {
            let v = ci_get_str(map, &[k]);
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                    return Some(trimmed.to_string());
                }
                return Some(format!(
                    "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{}/{}",
                    rec.app_id,
                    trimmed.trim_start_matches('/')
                ));
            }
        }
        None
    };
    if rec.small_capsule.is_empty() {
        if let Some(u) = extract_appinfo_asset("small_capsule") {
            rec.small_capsule = u;
        }
    }
    if rec.header_image.is_empty() {
        if let Some(u) = extract_appinfo_asset("header_image") {
            rec.header_image = u;
        }
    }

    let atype = ci_get_str(common, &["type"]).trim().to_lowercase();
    if !atype.is_empty() {
        rec.app_type = atype;
    }

    // Valve's official "EXcluded From Game Library Sharing" flag (`common.exfgls == 1`):
    // blocks Family Sharing for 3rd-party launcher / subscription / trial / beta titles (EA, Blizzard, Ubisoft, etc.)
    if ci_get_i64(common, &["exfgls"]).map(|v| v != 0).unwrap_or(false)
        || ci_get_str(common, &["exfgls"]).trim() == "1"
    {
        rec.exclude_from_family_sharing = true;
    }

    // Valve's `GetOwnedGames` Web API omits unplayed apps that lack `common.community_hub_visible == 1`
    // (e.g. YOU DON'T KNOW JACK Vol. 6 #260080). Record it so we don't misclassify owned apps as Family Shared.
    rec.has_community_hub = ci_get_i64(common, &["community_hub_visible"])
        .map(|v| v != 0)
        .unwrap_or(false)
        || ci_get_str(common, &["community_hub_visible"]).trim() == "1";

    // Publisher-requested retirement flag (e.g. shut-down online titles like Rocket Arena #1233550)
    if ci_get_i64(common, &["app_retired_publisher_request"])
        .map(|v| v != 0)
        .unwrap_or(false)
        || ci_get_str(common, &["app_retired_publisher_request"]).trim() == "1"
    {
        rec.is_retired_by_publisher = true;
    }

    // Master subscription parent AppID (e.g. `1289670` for EA Play vault games; handles int,
    // comma-separated string, or nested VDF map).
    if let Some(ms_val) = ci_get(common, &["mastersubs_granting_app"]) {
        let parsed_ms = ms_val
            .as_u64()
            .filter(|&n| n > 1)
            .or_else(|| {
                ms_val.as_str().and_then(|s| {
                    s.split(|c: char| !c.is_ascii_digit())
                        .filter_map(|p| p.parse::<u64>().ok())
                        .find(|&n| n > 1)
                })
            })
            .or_else(|| {
                ms_val.as_obj().and_then(|m| {
                    m.values()
                        .filter_map(|v| v.as_u64())
                        .find(|&n| n > 1)
                })
            });
        if let Some(ms) = parsed_ms {
            rec.master_sub_app_id = Some(ms);
        }
    }

    if let Some(parent) = ci_get_u64(common, &["parent"]) {
        rec.parent_app_id = Some(parent);
    }

    let oslist = ci_get_str(common, &["oslist"]);
    for part in oslist.split(',').map(|s| s.trim().to_lowercase()) {
        if !part.is_empty() && !rec.os_list.contains(&part) {
            rec.os_list.push(part);
        }
    }

    let ctrl = ci_get_str(common, &["controller_support"]).to_lowercase();
    if !ctrl.is_empty() {
        rec.controller_support = ctrl;
    }

    if ci_get_str(common, &["onlyvrsupport"]) == "1" {
        rec.vr_support = "only".to_string();
    } else if ci_get(common, &["openvr_action_manifest_path"]).is_some()
        || ci_get_str(common, &["openvrsupport"]) == "1"
    {
        if rec.vr_support.is_empty() {
            rec.vr_support = "supported".to_string();
        }
    }

    if let Some(deck_cat) = ci_get_u64(common, &["steam_deck_compatibility", "category"]) {
        rec.steam_deck_category = rec.steam_deck_category.max(deck_cat as u8);
    }

    if let Some(langs) = ci_get(common, &["supported_languages"]).and_then(|v| v.as_obj()) {
        for (lname, linfo) in langs {
            let sup = ci_get_str(linfo, &["supported"]).to_lowercase();
            if (sup == "1" || sup == "true") && !rec.supported_languages.contains(lname) {
                rec.supported_languages.push(lname.clone());
            }
        }
    }

    if let Some(assocs) = ci_get(common, &["associations"]).and_then(|v| v.as_obj()) {
        for assoc in assocs.values() {
            let atype = ci_get_str(assoc, &["type"]).to_lowercase();
            let aname = ci_get_str(assoc, &["name"]).trim().to_string();
            if aname.is_empty() {
                continue;
            }
            if atype == "developer" && !rec.developers.contains(&aname) {
                rec.developers.push(aname);
            } else if atype == "publisher" && !rec.publishers.contains(&aname) {
                rec.publishers.push(aname);
            } else if atype == "franchise" && !rec.steam_franchises.contains(&aname) {
                rec.steam_franchises.push(aname);
            }
        }
    }

    if let Some(ext) = ci_get(info, &["extended"]) {
        // Only fall back to legacy single-string `extended.developer` / `extended.publisher` when
        // `common.associations` didn't already populate them (avoids mixing stale pre-transfer
        // publishers like old `Gearbox Publishing` with updated `2K`).
        let dev = ci_get_str(ext, &["developer"]).trim().to_string();
        let pub_name = ci_get_str(ext, &["publisher"]).trim().to_string();
        if rec.developers.is_empty() && !dev.is_empty() {
            rec.developers.push(dev);
        }
        if rec.publishers.is_empty() && !pub_name.is_empty() {
            rec.publishers.push(pub_name);
        }
        if ci_get_str(ext, &["isfreeapp"]) == "1" {
            rec.is_free = true;
        }
        // Standalone mods / RTX remasters / licensed packs often declare required base game here
        // (e.g. Portal with RTX -> 400, Portal 2 mods/packs -> 620). Exclude subscription vaults like EA Play (1289670).
        if rec.parent_app_id.is_none() {
            for key in ["mustownapptopurchase", "dlcforappid"] {
                if let Some(pid) = ci_get_u64(ext, &[key]) {
                    if pid > 0
                        && pid != rec.app_id
                        && pid != 1289670
                        && rec.master_sub_app_id != Some(pid)
                    {
                        rec.parent_app_id = Some(pid);
                        break;
                    }
                }
            }
        }
    }

    if let Some(tags_map) = ci_get(common, &["store_tags"]).and_then(|v| v.as_obj()) {
        let mut ordered: Vec<(usize, u32)> = tags_map
            .iter()
            .filter_map(|(k, v)| {
                let rank = k.parse::<usize>().unwrap_or(999);
                let tid = v.as_u64()? as u32;
                Some((rank, tid))
            })
            .collect();
        ordered.sort_by_key(|&(rank, _)| rank);
        for (idx, (_rank, tid)) in ordered.into_iter().enumerate() {
            if !rec.store_tag_ids.contains(&tid) {
                rec.store_tag_ids.push(tid);
            }
            if let Some(tname) = resolve_tag_id(tid) {
                let weight = (200i64 - (idx as i64) * 10).max(10);
                let cur = rec.tags.entry(tname.to_string()).or_insert(0);
                *cur = (*cur).max(weight);
            }
        }
    }

    if let Some(descs) = ci_get(common, &["content_descriptors"]).and_then(|v| v.as_obj()) {
        for v in descs.values() {
            if let Some(did) = v.as_u64() {
                let did32 = did as u32;
                if !rec.content_descriptors.contains(&did32) {
                    rec.content_descriptors.push(did32);
                }
            }
        }
    }

    if rec.review_positive_pct.is_none() {
        let pct_str = ci_get_str(common, &["review_percentage"]);
        if let Ok(pct) = pct_str.parse::<f64>() {
            rec.review_positive_pct = Some(pct);
        }
    }

    if rec.metacritic_score.is_none() {
        if let Some(meta) = ci_get_u64(common, &["metacritic_score"]) {
            if meta > 0 {
                rec.metacritic_score = Some(meta as u32);
            }
        }
    }

    if rec.release_year.is_none() {
        if let Some(ts) = ci_get_i64(common, &["steam_release_date"]) {
            if ts > 0 {
                if let Some(dt) = DateTime::from_timestamp(ts, 0) {
                    rec.release_year = Some(dt.year());
                    rec.release_date_str = dt.format("%Y-%m-%d").to_string();
                }
            }
        }
    }

    if let Some(cats) = ci_get(common, &["category"]).and_then(|v| v.as_obj()) {
        for (ckey, cval) in cats {
            if cval.as_str().as_deref() != Some("1") {
                continue;
            }
            let mapped = match ckey.as_str() {
                "category_1" => Some("Multi-player"),
                "category_2" => Some("Single-player"),
                "category_9" => Some("Co-op"),
                "category_18" => Some("Partial Controller Support"),
                "category_22" => Some("Steam Achievements"),
                "category_23" => Some("Steam Cloud"),
                "category_24" => Some("Shared/Split Screen"),
                "category_28" => Some("Full controller support"),
                "category_30" => Some("Steam Workshop"),
                "category_36" => Some("Online PvP"),
                "category_37" => Some("Shared/Split Screen PvP"),
                "category_38" => Some("Online Co-op"),
                "category_39" => Some("Shared/Split Screen Co-op"),
                "category_44" => Some("Remote Play Together"),
                "category_49" => Some("PvP"),
                "category_53" => Some("VR Supported"),
                "category_54" => Some("VR Only"),
                "category_62" => Some("Family Sharing"),
                _ => None,
            };
            if let Some(cname) = mapped {
                let s = cname.to_string();
                if !rec.categories.contains(&s) {
                    rec.categories.push(s);
                }
            }
            match ckey.as_str() {
                "category_54" => rec.vr_support = "only".to_string(),
                "category_53" if rec.vr_support.is_empty() => {
                    rec.vr_support = "supported".to_string()
                }
                "category_28" => rec.controller_support = "full".to_string(),
                "category_18" if rec.controller_support.is_empty() => {
                    rec.controller_support = "partial".to_string()
                }
                _ => {}
            }
        }
    }
}
