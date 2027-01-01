//! Automatic update checker & self-replacing installer for SteamFolio.
//!
//! Check order (fast, zero-blocking background check on startup):
//! 1. Direct GitHub Releases API (`api.github.com/repos/oXnMe/steamfolio/releases/latest`)
//! 2. `gh-proxy.com` mirror (`gh-proxy.com/https://raw.githubusercontent.com/...`)
//! 3. `fastly.jsdelivr.net` CDN (`fastly.jsdelivr.net/gh/oXnMe/steamfolio@main/...`)
//!
//! Download order:
//! - Direct GitHub Release asset when direct check succeeded (with automatic `gh-proxy.com` retry)
//! - `gh-proxy.com` Release asset first when direct check failed (with automatic direct retry)

use anyhow::{anyhow, Result};
use reqwest::Client;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const REPO_OWNER: &str = "oXnMe";
pub const REPO_NAME: &str = "steamfolio";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateSource {
    Direct,
    GhProxy,
    JsDelivr,
}

impl UpdateSource {
    pub fn label(self) -> &'static str {
        match self {
            UpdateSource::Direct => "GitHub",
            UpdateSource::GhProxy => "gh-proxy.com",
            UpdateSource::JsDelivr => "fastly.jsdelivr.net",
        }
    }
}

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub tag: String,
    pub version: String,
    pub notes: String,
    pub release_url: String,
    pub asset_name: String,
    pub direct_download_url: String,
    pub mirror_download_url: String,
    pub expected_sha256: Option<String>,
    pub source: UpdateSource,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateInstallProgress {
    pub active: bool,
    pub downloaded: u64,
    pub total: u64,
    pub stage: String,
    pub error: Option<String>,
    pub ready_to_quit: bool,
}

pub fn platform_asset_name() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "SteamFolio-macOS-arm64.dmg"
    }
    #[cfg(target_os = "windows")]
    {
        "SteamFolio-x64.exe"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "SteamFolio-linux"
    }
}

/// Parse a SemVer string such as `"v1.0.2"`, `"1.0.2"`, or `"1.2.0-beta.1"` into `(major, minor, patch)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let s = raw.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?.trim();
    if core.is_empty() {
        return None;
    }
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

/// Returns `true` strictly when `candidate` is a newer SemVer release than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

/// Extract the release tag version (e.g. `"1.0.3"`) from a GitHub release redirect URL
/// such as `"https://github.com/oXnMe/steamfolio/releases/tag/v1.0.3"`.
pub fn parse_release_tag_from_url(url: &str) -> Option<String> {
    let (_, tail) = url.split_once("/releases/tag/")?;
    let raw_tag = tail
        .split(['/', '?', '#'])
        .next()?
        .trim();
    let (maj, min, pat) = parse_semver(raw_tag)?;
    Some(format!("{}.{}.{}", maj, min, pat))
}

/// Extract the markdown notes body for a specific `target_version` (e.g. `"1.0.3"`) from `CHANGELOG.md`.
pub fn parse_section_from_changelog(md: &str, target_version: &str) -> Option<String> {
    let want = parse_semver(target_version)?;
    let mut capturing = false;
    let mut body_lines: Vec<&str> = Vec::new();

    for line in md.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            if capturing {
                break;
            }
            let token = rest
                .trim()
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c| c == '[' || c == ']');
            if parse_semver(token) == Some(want) {
                capturing = true;
            }
            continue;
        }
        if capturing {
            body_lines.push(line);
        }
    }

    if capturing {
        Some(body_lines.join("\n").trim().to_string())
    } else {
        None
    }
}

/// Extract all released sections strictly newer than `current_version` (and `<= max_version` if given)
/// from `CHANGELOG.md`, ordered newest-first.
/// - Single version ahead: returns `(latest_ver, single_section_body)` cleanly without a redundant heading.
/// - Multi-version jump (e.g. `1.0.4` -> `1.0.6`): joins every intermediate version with its `## ` heading.
pub fn parse_sections_since_from_changelog(
    md: &str,
    current_version: &str,
    max_version: Option<&str>,
) -> Option<(String, String)> {
    let cur_sem = parse_semver(current_version)?;
    let max_sem = max_version.and_then(parse_semver);

    let mut sections: Vec<(String, String, Vec<&str>)> = Vec::new();
    let mut active_idx: Option<usize> = None;

    for line in md.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            let heading = rest.trim();
            let token = heading
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c| c == '[' || c == ']');
            if let Some(sem) = parse_semver(token) {
                let in_range = sem > cur_sem && max_sem.map(|m| sem <= m).unwrap_or(true);
                if in_range {
                    let ver_str = format!("{}.{}.{}", sem.0, sem.1, sem.2);
                    sections.push((ver_str, heading.to_string(), Vec::new()));
                    active_idx = Some(sections.len() - 1);
                } else {
                    active_idx = None;
                }
            } else {
                active_idx = None;
            }
            continue;
        }
        if let Some(idx) = active_idx {
            sections[idx].2.push(line);
        }
    }

    if sections.is_empty() {
        return None;
    }

    let latest_ver = sections[0].0.clone();
    let combined = if sections.len() == 1 {
        sections[0].2.join("\n").trim().to_string()
    } else {
        sections
            .into_iter()
            .filter_map(|(_, heading, lines)| {
                let body = lines.join("\n").trim().to_string();
                if body.is_empty() {
                    None
                } else {
                    Some(format!("## {}\n{}", heading, body))
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    };

    Some((latest_ver, combined))
}

/// Extract the topmost released `(version, notes)` section from `CHANGELOG.md`.
pub fn parse_latest_from_changelog(md: &str) -> Option<(String, String)> {
    let mut found_ver: Option<String> = None;
    let mut body_lines: Vec<&str> = Vec::new();

    for line in md.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            if found_ver.is_some() {
                break;
            }
            let token = rest
                .trim()
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c| c == '[' || c == ']');
            if let Some((maj, min, pat)) = parse_semver(token) {
                found_ver = Some(format!("{}.{}.{}", maj, min, pat));
            }
            continue;
        }
        if found_ver.is_some() {
            body_lines.push(line);
        }
    }

    found_ver.map(|ver| (ver, body_lines.join("\n").trim().to_string()))
}

/// Extract `[package] version = "X.Y.Z"` from `Cargo.toml`.
pub fn parse_version_from_cargo_toml(toml: &str) -> Option<String> {
    let mut in_pkg = false;
    for line in toml.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_pkg = t == "[package]";
            continue;
        }
        if in_pkg {
            if let Some(rest) = t.strip_prefix("version") {
                let rest = rest.trim();
                if let Some(val) = rest.strip_prefix('=') {
                    let v = val.trim().trim_matches('"').trim_matches('\'');
                    if let Some((maj, min, pat)) = parse_semver(v) {
                        return Some(format!("{}.{}.{}", maj, min, pat));
                    }
                }
            }
        }
    }
    None
}

fn build_http_client(proxy_url: &str, timeout_secs: u64) -> Result<Client> {
    let mut b = Client::builder()
        .user_agent(format!("SteamFolio/{}", CURRENT_VERSION))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(timeout_secs));
    let p = proxy_url.trim();
    if !p.is_empty() {
        b = b.proxy(reqwest::Proxy::all(p)?);
    }
    Ok(b.build()?)
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Parse a `SHA256SUMS.txt` file (standard `sha256sum` output: `<64-hex>  <filename>` or `*<filename>`)
/// and return the expected lowercase SHA-256 hex digest for `asset_name`.
pub fn parse_sha256sums(text: &str, asset_name: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let file = parts
            .next()?
            .trim()
            .trim_start_matches('*')
            .trim_start_matches("./");
        let basename = file.rsplit(['/', '\\']).next().unwrap_or(file);
        if basename.eq_ignore_ascii_case(asset_name) && is_valid_sha256_hex(hash) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Compute lowercase hex SHA-256 digest of a file on disk using streaming reads.
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut f = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{:02x}", b));
    }
    Ok(out)
}

fn make_update_info(
    version: String,
    notes: String,
    direct_asset_override: Option<String>,
    expected_sha256: Option<String>,
    source: UpdateSource,
) -> UpdateInfo {
    let tag = format!("v{}", version.trim_start_matches(['v', 'V']));
    let asset_name = platform_asset_name().to_string();
    let trusted_prefix = format!(
        "https://github.com/{}/{}/releases/download/",
        REPO_OWNER, REPO_NAME
    );
    let direct_download_url = direct_asset_override
        .filter(|u| u.starts_with(&trusted_prefix))
        .unwrap_or_else(|| {
            format!(
                "https://github.com/{}/{}/releases/download/{}/{}",
                REPO_OWNER, REPO_NAME, tag, asset_name
            )
        });
    let mirror_download_url = format!("https://gh-proxy.com/{}", direct_download_url);
    let release_url = format!(
        "https://github.com/{}/{}/releases/tag/{}",
        REPO_OWNER, REPO_NAME, tag
    );
    UpdateInfo {
        tag,
        version: version.trim_start_matches(['v', 'V']).to_string(),
        notes,
        release_url,
        asset_name,
        direct_download_url,
        mirror_download_url,
        expected_sha256: expected_sha256.filter(|s| is_valid_sha256_hex(s)),
        source,
    }
}

async fn try_check_direct_github(
    client: &Client,
    current_version: &str,
) -> Result<(String, String, Option<String>, Option<String>)> {
    let url = format!(
        "https://api.github.com/repos/{}/{}/releases/latest",
        REPO_OWNER, REPO_NAME
    );
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(anyhow!("GitHub API HTTP {}", resp.status()));
    }
    let json: Value = resp.json().await?;
    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing tag_name"))?;
    let (maj, min, pat) = parse_semver(tag).ok_or_else(|| anyhow!("invalid semver: {}", tag))?;
    let version = format!("{}.{}.{}", maj, min, pat);
    let mut notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    // When jumping across multiple versions (e.g. 1.0.6 -> 1.0.8), aggregate all intermediate
    // release notes from CHANGELOG.md so users don't miss changes from skipped versions.
    if is_newer_version(current_version, &version) {
        let raw_cl = format!(
            "https://raw.githubusercontent.com/{}/{}/main/CHANGELOG.md",
            REPO_OWNER, REPO_NAME
        );
        if let Ok(r) = client.get(&raw_cl).timeout(Duration::from_secs(4)).send().await {
            if r.status().is_success() {
                if let Ok(text) = r.text().await {
                    if let Some((_, combined)) =
                        parse_sections_since_from_changelog(&text, current_version, Some(&version))
                    {
                        if !combined.is_empty() {
                            notes = combined;
                        }
                    }
                }
            }
        }
    }
    let want_asset = platform_asset_name();
    let (asset_url, asset_sha256) = json
        .get("assets")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter().find_map(|a| {
                let name = a.get("name")?.as_str()?;
                if name.eq_ignore_ascii_case(want_asset) {
                    let dl = a
                        .get("browser_download_url")
                        .and_then(|u| u.as_str())
                        .map(|s| s.to_string());
                    let sha = a
                        .get("digest")
                        .and_then(|d| d.as_str())
                        .and_then(|s| s.strip_prefix("sha256:"))
                        .filter(|s| is_valid_sha256_hex(s))
                        .map(|s| s.to_ascii_lowercase());
                    Some((dl, sha))
                } else {
                    None
                }
            })
        })
        .unwrap_or((None, None));
    Ok((version, notes, asset_url, asset_sha256))
}

/// Rate-limit-free direct GitHub fallback: resolves `github.com/.../releases/latest` redirect
/// (never subject to the 60 req/hr unauthenticated `api.github.com` IP quota) and pulls matching
/// release notes directly from `raw.githubusercontent.com/.../CHANGELOG.md`.
async fn try_check_direct_github_web(
    client: &Client,
    current_version: &str,
) -> Result<(String, String, Option<String>)> {
    let latest_url = format!(
        "https://github.com/{}/{}/releases/latest",
        REPO_OWNER, REPO_NAME
    );

    let mut version_opt: Option<String> = None;
    if let Ok(resp) = client.head(&latest_url).send().await {
        if resp.status().is_success() {
            version_opt = parse_release_tag_from_url(resp.url().as_str());
        }
    }
    if version_opt.is_none() {
        let resp = client.get(&latest_url).send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!("GitHub Web HTTP {}", resp.status()));
        }
        version_opt = parse_release_tag_from_url(resp.url().as_str());
    }

    let version = version_opt
        .ok_or_else(|| anyhow!("GitHub /releases/latest did not resolve to a semver tag"))?;

    let raw_cl = format!(
        "https://raw.githubusercontent.com/{}/{}/main/CHANGELOG.md",
        REPO_OWNER, REPO_NAME
    );
    let notes = match client.get(&raw_cl).send().await {
        Ok(r) if r.status().is_success() => {
            let text = r.text().await.unwrap_or_default();
            parse_sections_since_from_changelog(&text, current_version, Some(&version))
                .map(|(_, n)| n)
                .or_else(|| parse_section_from_changelog(&text, &version))
                .or_else(|| {
                    parse_latest_from_changelog(&text)
                        .filter(|(v, _)| v == &version)
                        .map(|(_, n)| n)
                })
                .unwrap_or_default()
        }
        _ => String::new(),
    };

    Ok((version, notes, None))
}

async fn try_check_via_raw_base(
    client: &Client,
    current_version: &str,
    changelog_url: &str,
    cargo_url: &str,
) -> Result<(String, String)> {
    if let Ok(resp) = client.get(changelog_url).send().await {
        if resp.status().is_success() {
            if let Ok(text) = resp.text().await {
                if let Some((ver, notes)) =
                    parse_sections_since_from_changelog(&text, current_version, None)
                {
                    return Ok((ver, notes));
                }
                if let Some((ver, notes)) = parse_latest_from_changelog(&text) {
                    return Ok((ver, notes));
                }
            }
        }
    }
    let resp = client.get(cargo_url).send().await?;
    if !resp.status().is_success() {
        return Err(anyhow!("HTTP {}", resp.status()));
    }
    let text = resp.text().await?;
    let ver = parse_version_from_cargo_toml(&text)
        .ok_or_else(|| anyhow!("failed to parse version from Cargo.toml"))?;
    Ok((ver, String::new()))
}

/// Check for a newer SteamFolio release using a 3-tier fallback chain:
/// 1. Direct GitHub Releases API
/// 2. `gh-proxy.com` mirror
/// 3. `fastly.jsdelivr.net` CDN
///
/// Returns `Ok(Some(info))` if a newer version exists, `Ok(None)` if already up-to-date.
pub async fn check_for_update(current_version: &str, proxy_url: &str) -> Result<Option<UpdateInfo>> {
    let client = build_http_client(proxy_url, 12)?;
    let mut errors = Vec::new();

    // 1a. Direct GitHub Releases API
    match try_check_direct_github(&client, current_version).await {
        Ok((ver, notes, asset_url, asset_sha256)) => {
            if is_newer_version(current_version, &ver) {
                return Ok(Some(make_update_info(
                    ver,
                    notes,
                    asset_url,
                    asset_sha256,
                    UpdateSource::Direct,
                )));
            }
            return Ok(None);
        }
        Err(e) => errors.push(format!("GitHub API: {}", e)),
    }

    // 1b. Direct GitHub Web (/releases/latest redirect + raw CHANGELOG.md — immune to 60/hr API rate limits!)
    match try_check_direct_github_web(&client, current_version).await {
        Ok((ver, notes, asset_url)) => {
            if is_newer_version(current_version, &ver) {
                return Ok(Some(make_update_info(
                    ver,
                    notes,
                    asset_url,
                    None,
                    UpdateSource::Direct,
                )));
            }
            return Ok(None);
        }
        Err(e) => errors.push(format!("GitHub Web: {}", e)),
    }

    // 2. gh-proxy.com fallback
    let gh_proxy_cl = format!(
        "https://gh-proxy.com/https://raw.githubusercontent.com/{}/{}/main/CHANGELOG.md",
        REPO_OWNER, REPO_NAME
    );
    let gh_proxy_cargo = format!(
        "https://gh-proxy.com/https://raw.githubusercontent.com/{}/{}/main/Cargo.toml",
        REPO_OWNER, REPO_NAME
    );
    match try_check_via_raw_base(&client, current_version, &gh_proxy_cl, &gh_proxy_cargo).await {
        Ok((ver, notes)) => {
            if is_newer_version(current_version, &ver) {
                return Ok(Some(make_update_info(
                    ver,
                    notes,
                    None,
                    None,
                    UpdateSource::GhProxy,
                )));
            }
            return Ok(None);
        }
        Err(e) => errors.push(format!("gh-proxy.com: {}", e)),
    }

    // 3. fastly.jsdelivr.net fallback
    let jsd_cl = format!(
        "https://fastly.jsdelivr.net/gh/{}/{}@main/CHANGELOG.md",
        REPO_OWNER, REPO_NAME
    );
    let jsd_cargo = format!(
        "https://fastly.jsdelivr.net/gh/{}/{}@main/Cargo.toml",
        REPO_OWNER, REPO_NAME
    );
    match try_check_via_raw_base(&client, current_version, &jsd_cl, &jsd_cargo).await {
        Ok((ver, notes)) => {
            if is_newer_version(current_version, &ver) {
                return Ok(Some(make_update_info(
                    ver,
                    notes,
                    None,
                    None,
                    UpdateSource::JsDelivr,
                )));
            }
            return Ok(None);
        }
        Err(e) => errors.push(format!("fastly.jsdelivr.net: {}", e)),
    }

    Err(anyhow!("检查更新失败（{}）", errors.join(" | ")))
}

async fn resolve_expected_sha256(client: &Client, info: &UpdateInfo) -> Option<String> {
    if let Some(ref sha) = info.expected_sha256 {
        if is_valid_sha256_hex(sha) {
            return Some(sha.to_ascii_lowercase());
        }
    }
    let direct_sums = format!(
        "https://github.com/{}/{}/releases/download/{}/SHA256SUMS.txt",
        REPO_OWNER, REPO_NAME, info.tag
    );
    let mirror_sums = format!("https://gh-proxy.com/{}", direct_sums);
    let mut urls = vec![direct_sums];
    if info.source != UpdateSource::Direct {
        urls.push(mirror_sums);
    }
    for url in urls {
        if let Ok(resp) = client
            .get(&url)
            .timeout(Duration::from_secs(12))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(text) = resp.text().await {
                    if let Some(sha) = parse_sha256sums(&text, &info.asset_name) {
                        return Some(sha);
                    }
                }
            }
        }
    }
    None
}

/// Download the platform release binary with streaming progress, SHA-256 verification, and
/// automatic Direct <-> gh-proxy.com fallback.
pub async fn download_update_asset<F>(
    info: &UpdateInfo,
    data_dir: &Path,
    proxy_url: &str,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(u64, u64, &str),
{
    let updates_dir = data_dir.join("updates");
    fs::create_dir_all(&updates_dir)?;
    let target_file = updates_dir.join(format!("{}-{}", info.tag, info.asset_name));
    let tmp_file = updates_dir.join(format!("{}-{}.part", info.tag, info.asset_name));

    let client = build_http_client(proxy_url, 300)?;
    let expected_sha256 = resolve_expected_sha256(&client, info).await;
    // Releases >= 1.1.2 always publish SHA256SUMS.txt; require digest verification for them.
    let require_sha256 = parse_semver(&info.version)
        .map(|v| v >= (1, 1, 2))
        .unwrap_or(true);
    if require_sha256 && expected_sha256.is_none() {
        return Err(anyhow!(
            "未能获取官方 SHA256SUMS.txt 校验清单，为保障安装安全已中止更新，请稍后重试或前往 GitHub Releases 手动下载。"
        ));
    }

    let urls: Vec<(&str, &str)> = match info.source {
        UpdateSource::Direct => vec![
            (info.direct_download_url.as_str(), "GitHub"),
            (info.mirror_download_url.as_str(), "gh-proxy.com"),
        ],
        UpdateSource::GhProxy | UpdateSource::JsDelivr => vec![
            (info.mirror_download_url.as_str(), "gh-proxy.com"),
            (info.direct_download_url.as_str(), "GitHub"),
        ],
    };

    let mut last_err = anyhow!("下载失败");
    for (url, label) in urls {
        on_progress(0, 0, label);
        let resp = match client.get(url).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                last_err = anyhow!("{} 返回 HTTP {}", label, r.status());
                continue;
            }
            Err(e) => {
                last_err = anyhow!("{} 连接失败: {}", label, e);
                continue;
            }
        };

        let total = resp.content_length().unwrap_or(0);
        let mut downloaded: u64 = 0;
        let mut file = fs::File::create(&tmp_file)?;
        let mut resp = resp;
        let mut stream_ok = true;

        loop {
            match resp.chunk().await {
                Ok(Some(chunk)) => {
                    file.write_all(&chunk)?;
                    downloaded += chunk.len() as u64;
                    on_progress(downloaded, total, label);
                }
                Ok(None) => break,
                Err(e) => {
                    last_err = anyhow!("{} 下载中断: {}", label, e);
                    stream_ok = false;
                    break;
                }
            }
        }
        drop(file);

        if !stream_ok {
            let _ = fs::remove_file(&tmp_file);
            continue;
        }

        // Validate downloaded binary (size, OS header, and SHA-256 checksum)
        if let Err(v_err) = validate_downloaded_asset(&tmp_file, expected_sha256.as_deref()) {
            let _ = fs::remove_file(&tmp_file);
            last_err = anyhow!("{} 下载文件校验未通过: {}", label, v_err);
            continue;
        }

        let _ = fs::remove_file(&target_file);
        fs::rename(&tmp_file, &target_file)?;
        return Ok(target_file);
    }

    Err(last_err)
}

fn validate_downloaded_asset(path: &Path, expected_sha256: Option<&str>) -> Result<()> {
    let meta = fs::metadata(path)?;
    if meta.len() < 1_000_000 {
        return Err(anyhow!("文件体积过小（{} 字节）", meta.len()));
    }
    #[cfg(target_os = "windows")]
    {
        let mut f = fs::File::open(path)?;
        let mut magic = [0u8; 2];
        f.read_exact(&mut magic)?;
        if &magic != b"MZ" {
            return Err(anyhow!("非有效的 Windows 可执行文件（缺少 MZ 头）"));
        }
    }
    if let Some(expected) = expected_sha256 {
        let actual = compute_file_sha256(path)?;
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(anyhow!(
                "SHA-256 校验不一致（期望 {}，实际 {}）",
                expected,
                actual
            ));
        }
    }
    Ok(())
}

/// Find the enclosing `*.app` bundle path when running from inside a macOS application bundle.
pub fn find_macos_app_bundle(exe_path: &Path) -> Option<PathBuf> {
    // Standard bundle layout: <dir>/<Name>.app/Contents/MacOS/<bin>
    let macos_dir = exe_path.parent()?;
    if macos_dir.file_name().and_then(|s| s.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|s| s.to_str()) != Some("Contents") {
        return None;
    }
    let app_dir = contents_dir.parent()?;
    if app_dir.extension().and_then(|s| s.to_str()) == Some("app") {
        Some(app_dir.to_path_buf())
    } else {
        None
    }
}

/// Prepare and spawn the detached self-replacement helper for the current OS.
/// Caller should quit the app immediately after this returns `Ok(())` so the helper can
/// atomically swap the app bundle/binary and relaunch the new version.
pub fn apply_downloaded_update_and_relaunch(staged_asset: &Path, data_dir: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        apply_update_macos(staged_asset, data_dir)
    }
    #[cfg(target_os = "windows")]
    {
        apply_update_windows(staged_asset, data_dir)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = data_dir;
        let _ = open::that(staged_asset);
        Err(anyhow!("当前平台暂不支持自动原地替换，已打开下载文件"))
    }
}

#[cfg(target_os = "macos")]
fn apply_update_macos(dmg_path: &Path, data_dir: &Path) -> Result<()> {
    use std::process::{Command, Stdio};

    let current_exe = std::env::current_exe()?;
    let Some(target_app) = find_macos_app_bundle(&current_exe) else {
        let _ = open::that(dmg_path);
        return Err(anyhow!(
            "当前以开发二进制运行（非 .app 包），已为您打开下载的安装镜像：{}",
            dmg_path.display()
        ));
    };

    let updates_dir = data_dir.join("updates");
    fs::create_dir_all(&updates_dir)?;
    let mount_point = updates_dir.join(format!("mnt_{}", std::process::id()));
    let _ = fs::remove_dir_all(&mount_point);
    fs::create_dir_all(&mount_point)?;

    // 1. Mount DMG read-only without showing Finder window
    let attach = Command::new("hdiutil")
        .args([
            "attach",
            "-nobrowse",
            "-readonly",
            "-mountpoint",
            &mount_point.to_string_lossy(),
            &dmg_path.to_string_lossy(),
        ])
        .output()?;
    if !attach.status.success() {
        let _ = fs::remove_dir_all(&mount_point);
        return Err(anyhow!(
            "挂载 DMG 失败: {}",
            String::from_utf8_lossy(&attach.stderr).trim()
        ));
    }

    // 2. Locate SteamFolio.app inside the mounted DMG and copy to sibling staging path
    let src_app = mount_point.join("SteamFolio.app");
    if !src_app.join("Contents/MacOS/steamfolio").is_file() {
        let _ = Command::new("hdiutil")
            .args(["detach", &mount_point.to_string_lossy(), "-force"])
            .output();
        let _ = fs::remove_dir_all(&mount_point);
        return Err(anyhow!("DMG 镜像中未找到有效的 SteamFolio.app"));
    }

    let parent_dir = target_app
        .parent()
        .ok_or_else(|| anyhow!("无法定位应用所在目录"))?;
    let staging_app = parent_dir.join(".SteamFolio.app.update_new");
    let _ = fs::remove_dir_all(&staging_app);

    let copy_res = Command::new("ditto").arg(&src_app).arg(&staging_app).output()?;
    let _ = Command::new("hdiutil")
        .args(["detach", &mount_point.to_string_lossy(), "-force"])
        .output();
    let _ = fs::remove_dir_all(&mount_point);

    if !copy_res.status.success() {
        let _ = fs::remove_dir_all(&staging_app);
        return Err(anyhow!(
            "解压新版本应用失败（请确认对 {} 有写权限）: {}",
            parent_dir.display(),
            String::from_utf8_lossy(&copy_res.stderr).trim()
        ));
    }

    // Strip quarantine attribute so relaunched updated app passes Gatekeeper smoothly
    let _ = Command::new("xattr")
        .args(["-rd", "com.apple.quarantine"])
        .arg(&staging_app)
        .output();

    // 3. Spawn detached swap & relaunch helper script
    let script_path = updates_dir.join("apply_update.sh");
    let script = r#"#!/bin/sh
PID="$1"
TARGET="$2"
NEW_APP="$3"
DMG_FILE="$4"
SELF_SCRIPT="$5"
BAK="${TARGET}.update_bak"

i=0
while kill -0 "$PID" 2>/dev/null; do
  sleep 0.1
  i=$((i + 1))
  if [ "$i" -ge 150 ]; then
    break
  fi
done

rm -rf "$BAK"
if mv "$TARGET" "$BAK"; then
  if mv "$NEW_APP" "$TARGET"; then
    rm -rf "$BAK"
  else
    mv "$BAK" "$TARGET"
    exit 1
  fi
else
  exit 1
fi

open -n "$TARGET"
rm -f "$DMG_FILE" "$SELF_SCRIPT"
"#;
    fs::write(&script_path, script)?;

    Command::new("/bin/sh")
        .arg(&script_path)
        .arg(std::process::id().to_string())
        .arg(&target_app)
        .arg(&staging_app)
        .arg(dmg_path)
        .arg(&script_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    Ok(())
}

#[cfg(target_os = "windows")]
fn apply_update_windows(exe_path: &Path, data_dir: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let current_exe = crate::local_reader::clean_path(&std::env::current_exe()?);
    let dl_clean = crate::local_reader::clean_path(exe_path);
    let parent_dir = current_exe
        .parent()
        .ok_or_else(|| anyhow!("无法定位程序所在目录"))?;
    let staging_exe = parent_dir.join(format!(
        "{}.update_new",
        current_exe
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("SteamFolio-x64.exe")
    ));
    let _ = fs::remove_file(&staging_exe);
    fs::copy(&dl_clean, &staging_exe).map_err(|e| {
        anyhow!(
            "准备替换文件失败（请确认对 {} 有写权限）: {}",
            parent_dir.display(),
            e
        )
    })?;

    let updates_dir = crate::local_reader::clean_path(&data_dir.join("updates"));
    fs::create_dir_all(&updates_dir)?;
    let script_path = updates_dir.join("apply_update.cmd");

    let esc = |p: &Path| p.to_string_lossy().replace('%', "%%");
    let script = format!(
        "@echo off\r\n\
chcp 65001 >NUL\r\n\
setlocal\r\n\
set \"PID={pid}\"\r\n\
set \"TARGET={target}\"\r\n\
set \"NEWEXE={newexe}\"\r\n\
set \"DLFILE={dlfile}\"\r\n\
set \"BAK=%TARGET%.update_bak\"\r\n\
set /a tries=0\r\n\
:wait_loop\r\n\
tasklist /FI \"PID eq %PID%\" 2>NUL | find /I \"%PID%\" >NUL\r\n\
if errorlevel 1 goto do_swap\r\n\
set /a tries+=1\r\n\
if %tries% GEQ 60 goto do_swap\r\n\
ping -n 2 127.0.0.1 >NUL\r\n\
goto wait_loop\r\n\
:do_swap\r\n\
if exist \"%BAK%\" del /F /Q \"%BAK%\" >NUL 2>&1\r\n\
move /Y \"%TARGET%\" \"%BAK%\" >NUL 2>&1\r\n\
if errorlevel 1 exit /b 1\r\n\
move /Y \"%NEWEXE%\" \"%TARGET%\" >NUL 2>&1\r\n\
if errorlevel 1 (\r\n\
  move /Y \"%BAK%\" \"%TARGET%\" >NUL 2>&1\r\n\
  exit /b 1\r\n\
)\r\n\
del /F /Q \"%BAK%\" >NUL 2>&1\r\n\
del /F /Q \"%DLFILE%\" >NUL 2>&1\r\n\
start \"\" \"%TARGET%\"\r\n\
del /F /Q \"%~f0\" >NUL 2>&1\r\n",
        pid = std::process::id(),
        target = esc(&current_exe),
        newexe = esc(&staging_exe),
        dlfile = esc(&dl_clean),
    );
    fs::write(&script_path, script)?;

    Command::new("cmd")
        .args(["/C", &script_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    Ok(())
}
