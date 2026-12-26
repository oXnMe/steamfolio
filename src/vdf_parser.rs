//! Pure-Rust parsers for Steam text VDF/ACF and binary VDF (shortcuts.vdf, appinfo.vdf v27-v29).

use anyhow::{Context, Result};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone)]
pub enum VdfValue {
    Obj(BTreeMap<String, VdfValue>),
    Str(String),
    Int(i64),
    UInt(u64),
    Float(f32),
}

impl VdfValue {
    pub fn as_obj(&self) -> Option<&BTreeMap<String, VdfValue>> {
        match self {
            VdfValue::Obj(m) => Some(m),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<String> {
        match self {
            VdfValue::Str(s) => Some(s.clone()),
            VdfValue::Int(i) => Some(i.to_string()),
            VdfValue::UInt(u) => Some(u.to_string()),
            VdfValue::Float(f) => Some(f.to_string()),
            VdfValue::Obj(_) => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            VdfValue::Int(i) => Some(*i),
            VdfValue::UInt(u) => Some(*u as i64),
            VdfValue::Str(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            VdfValue::UInt(u) => Some(*u),
            VdfValue::Int(i) => Some(*i as u32 as u64),
            VdfValue::Str(s) => s.trim().parse::<u64>().ok(),
            _ => None,
        }
    }
}

/// Case-insensitive nested lookup for VDF trees.
pub fn ci_get<'a>(mut cur: &'a VdfValue, keys: &[&str]) -> Option<&'a VdfValue> {
    for &key in keys {
        let map = cur.as_obj()?;
        if let Some(v) = map.get(key) {
            cur = v;
            continue;
        }
        let low = key.to_lowercase();
        let found = map.iter().find(|(k, _)| k.to_lowercase() == low).map(|(_, v)| v)?;
        cur = found;
    }
    Some(cur)
}

pub fn ci_get_str(cur: &VdfValue, keys: &[&str]) -> String {
    ci_get(cur, keys)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
}

pub fn ci_get_i64(cur: &VdfValue, keys: &[&str]) -> Option<i64> {
    ci_get(cur, keys).and_then(|v| v.as_i64())
}

pub fn ci_get_u64(cur: &VdfValue, keys: &[&str]) -> Option<u64> {
    ci_get(cur, keys).and_then(|v| v.as_u64())
}

// ---------------------------------------------------------------------------
// Text VDF / ACF parser
// ---------------------------------------------------------------------------

struct TextParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> TextParser<'a> {
    fn new(text: &'a str) -> Self {
        let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
        Self {
            bytes: stripped.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws_and_comments(&mut self) {
        let n = self.bytes.len();
        while self.pos < n {
            let b = self.bytes[self.pos];
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else if b == b'/' && self.pos + 1 < n && self.bytes[self.pos + 1] == b'/' {
                self.pos += 2;
                while self.pos < n && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else if b == b'/' && self.pos + 1 < n && self.bytes[self.pos + 1] == b'*' {
                self.pos += 2;
                while self.pos + 1 < n {
                    if self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/' {
                        self.pos += 2;
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn read_token(&mut self) -> Option<String> {
        self.skip_ws_and_comments();
        let n = self.bytes.len();
        if self.pos >= n {
            return None;
        }
        let b = self.bytes[self.pos];
        if b == b'{' || b == b'}' {
            self.pos += 1;
            return Some((b as char).to_string());
        }
        if b == b'"' {
            self.pos += 1;
            let mut buf = Vec::new();
            while self.pos < n {
                let c = self.bytes[self.pos];
                if c == b'\\' && self.pos + 1 < n {
                    let nxt = self.bytes[self.pos + 1];
                    match nxt {
                        b'n' => buf.push(b'\n'),
                        b't' => buf.push(b'\t'),
                        b'r' => buf.push(b'\r'),
                        other => buf.push(other),
                    }
                    self.pos += 2;
                } else if c == b'"' {
                    self.pos += 1;
                    break;
                } else {
                    buf.push(c);
                    self.pos += 1;
                }
            }
            return Some(String::from_utf8_lossy(&buf).into_owned());
        }

        let start = self.pos;
        while self.pos < n {
            let c = self.bytes[self.pos];
            if matches!(c, b' ' | b'\t' | b'\r' | b'\n' | b'{' | b'}' | b'"') {
                break;
            }
            if c == b'/' && self.pos + 1 < n && self.bytes[self.pos + 1] == b'/' {
                break;
            }
            self.pos += 1;
        }
        Some(String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned())
    }

    fn skip_conditional(&mut self) {
        self.skip_ws_and_comments();
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'[' {
            while self.pos < self.bytes.len() {
                let c = self.bytes[self.pos];
                self.pos += 1;
                if c == b']' {
                    break;
                }
            }
        }
    }

    fn merge_key(target: &mut BTreeMap<String, VdfValue>, key: String, val: VdfValue) {
        if let (Some(VdfValue::Obj(existing)), VdfValue::Obj(incoming)) = (target.get_mut(&key), &val)
        {
            for (k, v) in incoming.clone() {
                Self::merge_key(existing, k, v);
            }
            return;
        }
        target.insert(key, val);
    }

    fn parse_object(&mut self) -> BTreeMap<String, VdfValue> {
        let mut obj = BTreeMap::new();
        while let Some(tok) = self.read_token() {
            if tok == "}" {
                break;
            }
            if tok == "{" {
                let _ = self.parse_object();
                continue;
            }
            if tok.starts_with('#') {
                let _ = self.read_token();
                continue;
            }
            let key = tok;
            self.skip_conditional();
            let Some(val) = self.read_token() else {
                break;
            };
            if val == "{" {
                let nested = self.parse_object();
                Self::merge_key(&mut obj, key, VdfValue::Obj(nested));
            } else if val == "}" {
                break;
            } else {
                self.skip_conditional();
                Self::merge_key(&mut obj, key, VdfValue::Str(val));
            }
        }
        obj
    }
}

pub fn parse_text_vdf(text: &str) -> VdfValue {
    let mut parser = TextParser::new(text);
    VdfValue::Obj(parser.parse_object())
}

pub fn parse_text_vdf_file(path: &Path) -> Result<VdfValue> {
    let raw = std::fs::read(path).with_context(|| format!("读取 VDF 文件失败: {}", path.display()))?;
    let text = String::from_utf8_lossy(&raw);
    Ok(parse_text_vdf(&text))
}

// ---------------------------------------------------------------------------
// Binary VDF parser (shortcuts.vdf & appinfo.vdf v27 / v28 / v29)
// ---------------------------------------------------------------------------

fn read_cstring(buf: &[u8], offset: usize) -> (String, usize) {
    if offset >= buf.len() {
        return (String::new(), buf.len());
    }
    match buf[offset..].iter().position(|&b| b == 0) {
        Some(rel) => (
            String::from_utf8_lossy(&buf[offset..offset + rel]).into_owned(),
            offset + rel + 1,
        ),
        None => (
            String::from_utf8_lossy(&buf[offset..]).into_owned(),
            buf.len(),
        ),
    }
}

fn read_wstring(buf: &[u8], offset: usize) -> (String, usize) {
    let mut pos = offset;
    let mut units = Vec::new();
    while pos + 1 < buf.len() {
        let u = u16::from_le_bytes([buf[pos], buf[pos + 1]]);
        pos += 2;
        if u == 0 {
            break;
        }
        units.push(u);
    }
    (String::from_utf16_lossy(&units), pos)
}

fn skip_cstring(buf: &[u8], offset: usize) -> usize {
    match buf[offset..].iter().position(|&b| b == 0) {
        Some(rel) => offset + rel + 1,
        None => buf.len(),
    }
}

fn skip_wstring(buf: &[u8], mut offset: usize) -> usize {
    while offset + 1 < buf.len() {
        let u = u16::from_le_bytes([buf[offset], buf[offset + 1]]);
        offset += 2;
        if u == 0 {
            break;
        }
    }
    offset
}

/// Skip a binary VDF object subtree without allocating any `BTreeMap` or `String`s.
fn skip_binary_vdf_object(buf: &[u8], mut offset: usize, has_string_table: bool) -> usize {
    let n = buf.len();
    while offset < n {
        let type_byte = buf[offset];
        offset += 1;
        if type_byte == 0x08 {
            break;
        }
        if has_string_table {
            if offset + 4 > n {
                return n;
            }
            offset += 4;
        } else {
            offset = skip_cstring(buf, offset);
        }
        match type_byte {
            0x00 => offset = skip_binary_vdf_object(buf, offset, has_string_table),
            0x01 => offset = skip_cstring(buf, offset),
            0x02 | 0x03 | 0x04 | 0x06 => offset = (offset + 4).min(n),
            0x05 => offset = skip_wstring(buf, offset),
            0x07 | 0x0A => offset = (offset + 8).min(n),
            _ => return n,
        }
    }
    offset
}

/// Selective appinfo binary VDF parser that skips huge unused subtrees (`depots`, `launch`, `ufs`,
/// `install`, `config`, `branches`, `localization`) directly under `"appinfo"` in zero allocations,
/// keeping only `common` & `extended`.
fn parse_appinfo_vdf_selective<'a>(
    buf: &[u8],
    mut offset: usize,
    string_table: Option<&[std::borrow::Cow<'a, str>]>,
    in_appinfo_root: bool,
) -> (BTreeMap<String, VdfValue>, usize) {
    let mut result = BTreeMap::new();
    let n = buf.len();
    let has_table = string_table.is_some();

    while offset < n {
        let type_byte = buf[offset];
        offset += 1;
        if type_byte == 0x08 {
            break;
        }

        let key_cow: std::borrow::Cow<'_, str> = if let Some(table) = string_table {
            if offset + 4 > n {
                break;
            }
            let idx = u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap()) as usize;
            offset += 4;
            match table.get(idx) {
                Some(s) => std::borrow::Cow::Borrowed(s.as_ref()),
                None => std::borrow::Cow::Owned(idx.to_string()),
            }
        } else {
            let (k, next_off) = read_cstring(buf, offset);
            offset = next_off;
            std::borrow::Cow::Owned(k)
        };

        // Direct children of "appinfo": skip heavy unused subtrees (depots, launch, ufs, config, etc.)
        if type_byte == 0x00 && in_appinfo_root {
            let keep = key_cow.eq_ignore_ascii_case("common")
                || key_cow.eq_ignore_ascii_case("extended");
            if !keep {
                offset = skip_binary_vdf_object(buf, offset, has_table);
                continue;
            }
        }

        let val = match type_byte {
            0x00 => {
                let next_is_appinfo = !in_appinfo_root && key_cow.eq_ignore_ascii_case("appinfo");
                let (nested, next_off) =
                    parse_appinfo_vdf_selective(buf, offset, string_table, next_is_appinfo);
                offset = next_off;
                VdfValue::Obj(nested)
            }
            0x01 => {
                let (s, next_off) = read_cstring(buf, offset);
                offset = next_off;
                VdfValue::Str(s)
            }
            0x02 => {
                if offset + 4 > n {
                    break;
                }
                let i = i32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap());
                offset += 4;
                VdfValue::Int(i as i64)
            }
            0x03 => {
                if offset + 4 > n {
                    break;
                }
                let f = f32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap());
                offset += 4;
                VdfValue::Float(f)
            }
            0x04 | 0x06 => {
                if offset + 4 > n {
                    break;
                }
                let u = u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap());
                offset += 4;
                VdfValue::UInt(u as u64)
            }
            0x05 => {
                let (s, next_off) = read_wstring(buf, offset);
                offset = next_off;
                VdfValue::Str(s)
            }
            0x07 => {
                if offset + 8 > n {
                    break;
                }
                let u = u64::from_le_bytes(buf[offset..offset + 8].try_into().unwrap());
                offset += 8;
                VdfValue::UInt(u)
            }
            0x0A => {
                if offset + 8 > n {
                    break;
                }
                let i = i64::from_le_bytes(buf[offset..offset + 8].try_into().unwrap());
                offset += 8;
                VdfValue::Int(i)
            }
            _ => break,
        };

        result.insert(key_cow.into_owned(), val);
    }

    (result, offset)
}

pub fn parse_binary_vdf_bytes(
    buf: &[u8],
    mut offset: usize,
    string_table: Option<&[String]>,
) -> (BTreeMap<String, VdfValue>, usize) {
    let mut result = BTreeMap::new();
    let n = buf.len();

    while offset < n {
        let type_byte = buf[offset];
        offset += 1;

        if type_byte == 0x08 {
            break;
        }

        let key = if let Some(table) = string_table {
            if offset + 4 > n {
                break;
            }
            let idx = u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap()) as usize;
            offset += 4;
            table
                .get(idx)
                .cloned()
                .unwrap_or_else(|| idx.to_string())
        } else {
            let (k, next_off) = read_cstring(buf, offset);
            offset = next_off;
            k
        };

        let val = match type_byte {
            0x00 => {
                let (nested, next_off) = parse_binary_vdf_bytes(buf, offset, string_table);
                offset = next_off;
                VdfValue::Obj(nested)
            }
            0x01 => {
                let (s, next_off) = read_cstring(buf, offset);
                offset = next_off;
                VdfValue::Str(s)
            }
            0x02 => {
                if offset + 4 > n {
                    break;
                }
                let i = i32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap());
                offset += 4;
                VdfValue::Int(i as i64)
            }
            0x03 => {
                if offset + 4 > n {
                    break;
                }
                let f = f32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap());
                offset += 4;
                VdfValue::Float(f)
            }
            0x04 | 0x06 => {
                if offset + 4 > n {
                    break;
                }
                let u = u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap());
                offset += 4;
                VdfValue::UInt(u as u64)
            }
            0x05 => {
                let (s, next_off) = read_wstring(buf, offset);
                offset = next_off;
                VdfValue::Str(s)
            }
            0x07 => {
                if offset + 8 > n {
                    break;
                }
                let u = u64::from_le_bytes(buf[offset..offset + 8].try_into().unwrap());
                offset += 8;
                VdfValue::UInt(u)
            }
            0x0A => {
                if offset + 8 > n {
                    break;
                }
                let i = i64::from_le_bytes(buf[offset..offset + 8].try_into().unwrap());
                offset += 8;
                VdfValue::Int(i)
            }
            _ => break,
        };

        result.insert(key, val);
    }

    (result, offset)
}

pub fn parse_shortcuts_vdf(path: &Path) -> Result<Vec<VdfValue>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let data = std::fs::read(path)?;
    if data.is_empty() {
        return Ok(Vec::new());
    }
    let (root_map, _) = parse_binary_vdf_bytes(&data, 0, None);
    let root = VdfValue::Obj(root_map);
    let shortcuts = ci_get(&root, &["shortcuts"]).unwrap_or(&root);
    let mut items = Vec::new();
    if let Some(map) = shortcuts.as_obj() {
        for v in map.values() {
            if v.as_obj().is_some() {
                items.push(v.clone());
            }
        }
    }
    Ok(items)
}

/// Parse Steam `appcache/appinfo.vdf` (supports v27, v28, and v29 with string table).
/// Skips non-matching app IDs in O(1) via `seek`, parsing 50MB+ files in milliseconds.
pub fn parse_appinfo_vdf(
    path: &Path,
    target_app_ids: Option<&HashSet<u64>>,
) -> Result<BTreeMap<u64, VdfValue>> {
    let mut apps = BTreeMap::new();
    if !path.exists() {
        return Ok(apps);
    }

    let mut file = File::open(path)?;
    let mut header = [0u8; 8];
    if file.read_exact(&mut header).is_err() {
        return Ok(apps);
    }
    let magic = u32::from_le_bytes(header[0..4].try_into().unwrap());

    let (version, string_table): (u32, Option<Vec<String>>) = match magic {
        0x07564427 => (27, None),
        0x07564428 => (28, None),
        0x07564429 => {
            let mut off_buf = [0u8; 8];
            if file.read_exact(&mut off_buf).is_err() {
                return Ok(apps);
            }
            let table_offset = i64::from_le_bytes(off_buf);
            let table = read_appinfo_string_table(&mut file, table_offset)?;
            (29, Some(table))
        }
        _ => return Ok(apps),
    };

    let meta_header_size: usize = if version >= 28 { 60 } else { 40 };

    loop {
        let mut aid_buf = [0u8; 4];
        if file.read_exact(&mut aid_buf).is_err() {
            break;
        }
        let app_id = u32::from_le_bytes(aid_buf) as u64;
        if app_id == 0 {
            break;
        }

        let mut sz_buf = [0u8; 4];
        if file.read_exact(&mut sz_buf).is_err() {
            break;
        }
        let entry_size = u32::from_le_bytes(sz_buf) as usize;
        if entry_size < meta_header_size {
            break;
        }

        if let Some(targets) = target_app_ids {
            if !targets.contains(&app_id) {
                file.seek(SeekFrom::Current(entry_size as i64))?;
                continue;
            }
        }

        let mut entry_buf = vec![0u8; entry_size];
        if file.read_exact(&mut entry_buf).is_err() {
            break;
        }

        let vdf_payload = &entry_buf[meta_header_size..];
        let table_cows: Option<Vec<std::borrow::Cow<'_, str>>> = string_table
            .as_ref()
            .map(|t| t.iter().map(|s| std::borrow::Cow::Borrowed(s.as_str())).collect());
        let (parsed_map, _) =
            parse_appinfo_vdf_selective(vdf_payload, 0, table_cows.as_deref(), false);
        let parsed = VdfValue::Obj(parsed_map);
        let root_val = ci_get(&parsed, &["appinfo"]).cloned().unwrap_or(parsed);
        apps.insert(app_id, root_val);

        if let Some(targets) = target_app_ids {
            if apps.len() >= targets.len() {
                break;
            }
        }
    }

    Ok(apps)
}

fn read_appinfo_string_table(file: &mut File, table_offset: i64) -> Result<Vec<String>> {
    let saved = file.stream_position()?;
    file.seek(SeekFrom::Start(table_offset as u64))?;
    let mut cnt_buf = [0u8; 4];
    file.read_exact(&mut cnt_buf)?;
    let count = u32::from_le_bytes(cnt_buf) as usize;

    let mut rest = Vec::new();
    file.read_to_end(&mut rest)?;

    let mut strings = Vec::with_capacity(count.min(200_000));
    let mut pos = 0usize;
    for _ in 0..count {
        if pos >= rest.len() {
            break;
        }
        match rest[pos..].iter().position(|&b| b == 0) {
            Some(rel) => {
                strings.push(String::from_utf8_lossy(&rest[pos..pos + rel]).into_owned());
                pos += rel + 1;
            }
            None => {
                strings.push(String::from_utf8_lossy(&rest[pos..]).into_owned());
                break;
            }
        }
    }

    file.seek(SeekFrom::Start(saved))?;
    Ok(strings)
}

/// MurmurHash3 finalizer used by Steam v42 (`0x0756442A`) to map an AppID to its shard index (`0x00..=0xFF`).
pub fn appinfo_v42_shard_index(app_id: u32) -> u8 {
    let mut h = app_id;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    (h & 0xFF) as u8
}

/// Parse a single Steam v42 (`0x0756442A`) sharded appinfo file (`appcache/appinfo/appinfo_XX.vdf`).
pub fn parse_appinfo_v42_shard(
    path: &Path,
    target_app_ids: Option<&HashSet<u64>>,
) -> Result<BTreeMap<u64, VdfValue>> {
    let mut apps = BTreeMap::new();
    if !path.exists() {
        return Ok(apps);
    }
    let data = std::fs::read(path)?;
    if data.len() < 44 {
        return Ok(apps);
    }

    let magic = u32::from_le_bytes(data[0..4].try_into().unwrap());
    if magic != 0x0756_442A {
        return Ok(apps);
    }

    let app_count = u32::from_le_bytes(data[16..20].try_into().unwrap()) as usize;
    let index_size = u32::from_le_bytes(data[20..24].try_into().unwrap()) as usize;
    let string_count = u32::from_le_bytes(data[24..28].try_into().unwrap()) as usize;
    let string_table_size = u32::from_le_bytes(data[28..32].try_into().unwrap()) as usize;
    let data_size = u32::from_le_bytes(data[32..36].try_into().unwrap()) as usize;

    let index_start = 44usize;
    let str_table_start = index_start.saturating_add(index_size);
    let data_start = str_table_start.saturating_add(string_table_size);
    if str_table_start > data.len() || data_start > data.len() {
        return Ok(apps);
    }
    let data_end = data_start.saturating_add(data_size).min(data.len());

    // First scan index entries to collect only matching (app_id, data_offset, data_size)
    let mut matched: Vec<(u64, usize, usize)> = Vec::new();
    let mut pos = index_start;
    for _ in 0..app_count {
        if pos + 16 > str_table_start {
            break;
        }
        let app_id = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()) as u64;
        let entry_offset = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let entry_size = u32::from_le_bytes(data[pos + 8..pos + 12].try_into().unwrap()) as usize;
        let summary_size = u32::from_le_bytes(data[pos + 12..pos + 16].try_into().unwrap()) as usize;
        pos = pos.saturating_add(16).saturating_add(summary_size);

        if let Some(targets) = target_app_ids {
            if !targets.contains(&app_id) {
                continue;
            }
        }
        if entry_size > 20 {
            matched.push((app_id, entry_offset, entry_size));
        }
    }

    if matched.is_empty() {
        return Ok(apps);
    }

    // Zero-copy shard string table (borrows `&str` straight from `&data` when valid UTF-8!)
    let str_slice = &data[str_table_start..data_start];
    let mut string_table: Vec<std::borrow::Cow<'_, str>> =
        Vec::with_capacity(string_count.min(200_000));
    let mut spos = 0usize;
    while string_table.len() < string_count && spos < str_slice.len() {
        match str_slice[spos..].iter().position(|&b| b == 0) {
            Some(rel) => {
                string_table.push(String::from_utf8_lossy(&str_slice[spos..spos + rel]));
                spos += rel + 1;
            }
            None => {
                string_table.push(String::from_utf8_lossy(&str_slice[spos..]));
                break;
            }
        }
    }

    // Parse matching Data Entries (20-byte binary SHA-1 + selective Binary VDF skipping depots/launch/ufs)
    for (app_id, entry_offset, entry_size) in matched {
        let abs_start = data_start.saturating_add(entry_offset);
        let abs_end = abs_start.saturating_add(entry_size);
        if abs_start + 20 >= data_end || abs_end > data_end {
            continue;
        }
        let vdf_payload = &data[abs_start + 20..abs_end];
        let (parsed_map, _) =
            parse_appinfo_vdf_selective(vdf_payload, 0, Some(&string_table), false);
        let parsed = VdfValue::Obj(parsed_map);
        let root_val = ci_get(&parsed, &["appinfo"]).cloned().unwrap_or(parsed);
        apps.insert(app_id, root_val);
    }

    Ok(apps)
}

/// Unified Steam AppInfo loader supporting BOTH:
/// - Late 2026 Steam v42 sharded directory (`<steam>/appcache/appinfo/appinfo_XX.vdf`, magic `0x0756442A`)
/// - Legacy monolithic `<steam>/appcache/appinfo.vdf` (v39/v40/v41, magic `0x07564427..=0x07564429`)
pub fn parse_appinfo_from_steam_dir(
    steam_path: &Path,
    target_app_ids: Option<&HashSet<u64>>,
) -> Result<BTreeMap<u64, VdfValue>> {
    let shard_dir = steam_path.join("appcache").join("appinfo");
    if shard_dir.is_dir() {
        let mut all_apps = BTreeMap::new();
        if let Some(targets) = target_app_ids {
            // Group target AppIDs by MurmurHash3 shard so we only open relevant shard files!
            let mut by_shard: BTreeMap<u8, HashSet<u64>> = BTreeMap::new();
            for &aid in targets {
                if aid <= u32::MAX as u64 {
                    by_shard
                        .entry(appinfo_v42_shard_index(aid as u32))
                        .or_default()
                        .insert(aid);
                }
            }
            for (shard_idx, shard_targets) in by_shard {
                let lower = shard_dir.join(format!("appinfo_{:02x}.vdf", shard_idx));
                let upper = shard_dir.join(format!("appinfo_{:02X}.vdf", shard_idx));
                let shard_path = if lower.exists() { lower } else { upper };
                if shard_path.exists() {
                    if let Ok(parsed) = parse_appinfo_v42_shard(&shard_path, Some(&shard_targets)) {
                        all_apps.extend(parsed);
                    }
                }
            }
            if !all_apps.is_empty() {
                return Ok(all_apps);
            }
        } else {
            if let Ok(entries) = std::fs::read_dir(&shard_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                    if fname.starts_with("appinfo_") && fname.ends_with(".vdf") {
                        if let Ok(parsed) = parse_appinfo_v42_shard(&p, None) {
                            all_apps.extend(parsed);
                        }
                    }
                }
            }
            if !all_apps.is_empty() {
                return Ok(all_apps);
            }
        }
    }

    // Fallback to legacy monolithic appcache/appinfo.vdf
    let mono_path = steam_path.join("appcache").join("appinfo.vdf");
    parse_appinfo_vdf(&mono_path, target_app_ids)
}

/// Metadata for a single package entry in Steam's `appcache/packageinfo.vdf`.
#[derive(Debug, Clone)]
pub struct PackageEntryInfo {
    pub app_ids: Vec<u64>,
    pub billing_type: i64,
    pub license_type: i64,
    pub status: i64,
    pub expiry_time: i64,
    pub is_free_weekend: bool,
    pub is_free_promotion: bool,
    pub is_beta: bool,
    pub is_master_subscription: bool,
    pub is_timed_trial: bool,
    pub is_exfgls: bool,
    pub master_sub_app_id: Option<u64>,
}

impl PackageEntryInfo {
    /// True for expired trials/free weekends, open betas, rentals, guest passes, commercial/cafe,
    /// limited-use licenses, or master/recurring subscriptions (e.g. EA Play `1289670`).
    pub fn is_temporary_or_subscription(&self, now_ts: i64) -> bool {
        (self.expiry_time > 0 && self.expiry_time < now_ts)
            || self.is_free_weekend
            || self.is_beta
            || self.is_master_subscription
            || self.is_timed_trial
            || self.status == 3
            || matches!(self.billing_type, 2 | 4 | 9 | 13 | 14 | 15)
            || self.billing_type >= 16
            || matches!(self.license_type, 2 | 3 | 4 | 5 | 6 | 7)
    }

    /// True for zero-cost, free-on-demand, auto-granted, or free-to-keep promotional packages
    /// (which Steam Families never shares, and `GetOwnedGames` often omits when unplayed).
    pub fn is_free_or_promo(&self) -> bool {
        matches!(self.billing_type, 0 | 7 | 12 | 15) || self.is_free_promotion
    }

    /// True strictly for active, permanent, family-shareable paid packages
    /// (`SinglePurchase` license with `BillOnceOnly`, CD Key, Gift, Store/CDKey, etc., without `exfgls`).
    pub fn is_paid_permanent(&self, now_ts: i64) -> bool {
        !self.is_temporary_or_subscription(now_ts)
            && !self.is_free_or_promo()
            && !self.is_exfgls
            && self.license_type == 1
            && matches!(self.billing_type, 1 | 3 | 5 | 6 | 8 | 10 | 11)
    }
}

/// Parse Steam `appcache/packageinfo.vdf` (supports v27 `0x06565527` and v28 `0x06565528`).
/// Returns a map of `package_id -> PackageEntryInfo` (skipping package_id 0 global free bucket).
pub fn parse_packageinfo_vdf_detailed(path: &Path) -> Result<BTreeMap<u32, PackageEntryInfo>> {
    let mut packages = BTreeMap::new();
    if !path.exists() {
        return Ok(packages);
    }

    let data = std::fs::read(path)?;
    let n = data.len();
    if n < 8 {
        return Ok(packages);
    }

    let magic = u32::from_le_bytes(data[0..4].try_into().unwrap());
    let version = match magic {
        0x06565527 => 27u32,
        0x06565528 => 28u32,
        _ => return Ok(packages),
    };

    let mut pos = 8usize; // magic(4) + universe(4)
    // Per entry header after package_id(4): sha1(20) + change_number(4) + [v28: pics_token(8)]
    let meta_len = if version >= 28 { 32usize } else { 24usize };

    let flag_is_true = |root: &VdfValue, path: &[&str]| -> bool {
        ci_get_i64(root, path).map(|v| v != 0).unwrap_or(false)
            || matches!(ci_get_str(root, path).trim().to_lowercase().as_str(), "1" | "true")
    };

    while pos + 4 <= n {
        let pkg_id = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap());
        pos += 4;
        if pkg_id == 0xFFFF_FFFF {
            break;
        }
        if pos + meta_len > n {
            break;
        }
        pos += meta_len;

        let (parsed_map, next_pos) = parse_binary_vdf_bytes(&data, pos, None);
        if next_pos <= pos {
            break;
        }
        pos = next_pos;

        // Skip package 0 (Steam's global default free/redist bucket)
        if pkg_id == 0 {
            continue;
        }

        let root = VdfValue::Obj(parsed_map);
        let pkg_key = pkg_id.to_string();
        let pkg_obj = ci_get(&root, &[pkg_key.as_str()]).unwrap_or(&root);

        if let Some(appids_map) = ci_get(pkg_obj, &["appids"]).and_then(|v| v.as_obj()) {
            let mut app_ids = Vec::new();
            for v in appids_map.values() {
                if let Some(aid) = v.as_u64() {
                    if aid > 0 {
                        app_ids.push(aid);
                    }
                }
            }
            if !app_ids.is_empty() {
                let billing_type = ci_get_i64(pkg_obj, &["billingtype"]).unwrap_or(1);
                let license_type = ci_get_i64(pkg_obj, &["licensetype"]).unwrap_or(1);
                let status = ci_get_i64(pkg_obj, &["status"]).unwrap_or(0);
                let expiry_time = ci_get_i64(pkg_obj, &["extended", "expirytime"]).unwrap_or(0);
                let is_free_weekend = flag_is_true(pkg_obj, &["extended", "freeweekend"]);
                let is_free_promotion = flag_is_true(pkg_obj, &["extended", "freepromotion"]);
                let is_beta = flag_is_true(pkg_obj, &["extended", "beta"]);
                let is_exfgls = flag_is_true(pkg_obj, &["extended", "exfgls"]);

                let mut is_master_subscription =
                    app_ids.contains(&1289670) || matches!(pkg_id, 540237 | 474129);
                let mut is_timed_trial = false;
                let mut master_sub_app_id = if is_master_subscription {
                    Some(1289670)
                } else {
                    None
                };

                let mut inspect_sub_fields = |obj: &BTreeMap<String, VdfValue>| {
                    for (k, v) in obj {
                        let kl = k.to_lowercase();
                        let val_u64 = v.as_u64().filter(|&n| n > 0);
                        let nonzero = val_u64.is_some()
                            || v.as_i64().map(|n| n != 0).unwrap_or(false)
                            || v.as_str()
                                .map(|s| {
                                    let t = s.trim().to_lowercase();
                                    !t.is_empty() && t != "0" && t != "false"
                                })
                                .unwrap_or(false);
                        if !nonzero {
                            continue;
                        }
                        if kl.contains("mastersub") || kl.contains("master_sub") {
                            is_master_subscription = true;
                            if let Some(ms) = val_u64.filter(|&n| n > 1) {
                                if master_sub_app_id.is_none() || kl.contains("appid") {
                                    master_sub_app_id = Some(ms);
                                }
                            }
                        } else if kl == "is_recurring_subscription"
                            || kl == "subscription"
                            || kl == "guestpass"
                            || kl == "isguestpass"
                        {
                            is_master_subscription = true;
                        } else if kl.contains("timedtrial") || kl == "trial" || kl == "istrial" {
                            is_timed_trial = true;
                        } else if kl == "mustownapptopurchase" && val_u64 == Some(1289670) {
                            is_master_subscription = true;
                            master_sub_app_id = Some(1289670);
                        }
                    }
                };
                if let Some(root_obj) = pkg_obj.as_obj() {
                    inspect_sub_fields(root_obj);
                }
                if let Some(ext_obj) = ci_get(pkg_obj, &["extended"]).and_then(|v| v.as_obj()) {
                    inspect_sub_fields(ext_obj);
                }

                packages.insert(
                    pkg_id,
                    PackageEntryInfo {
                        app_ids,
                        billing_type,
                        license_type,
                        status,
                        expiry_time,
                        is_free_weekend,
                        is_free_promotion,
                        is_beta,
                        is_master_subscription,
                        is_timed_trial,
                        is_exfgls,
                        master_sub_app_id,
                    },
                );
            }
        }
    }

    Ok(packages)
}

/// Parse Steam `appcache/packageinfo.vdf` (supports v27 `0x06565527` and v28 `0x06565528`).
/// Returns a map of `package_id -> list of app_ids` (skipping package_id 0 global free bucket).
pub fn parse_packageinfo_vdf(path: &Path) -> Result<BTreeMap<u32, Vec<u64>>> {
    Ok(parse_packageinfo_vdf_detailed(path)?
        .into_iter()
        .map(|(k, v)| (k, v.app_ids))
        .collect())
}
