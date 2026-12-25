use serde::Serialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const MAGIC_V1: u32 = 0x0756_4427;
const MAGIC_V2: u32 = 0x0756_4428;
const MAGIC_V3: u32 = 0x0756_4429;
const MAGIC_V4: u32 = 0x0756_442A;

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum BkvValue {
    Table(Vec<(String, BkvValue)>),
    Str(String),
    Int32(i32),
    Float32(f32),
    UInt64(u64),
}

impl BkvValue {
    pub fn as_table(&self) -> Option<&[(String, BkvValue)]> {
        match self {
            BkvValue::Table(v) => Some(v),
            _ => None,
        }
    }

    pub fn get_ci(&self, key: &str) -> Option<&BkvValue> {
        self.as_table()?
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            BkvValue::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_i32(&self) -> Option<i32> {
        match self {
            BkvValue::Int32(v) => Some(*v),
            BkvValue::Str(s) => s.parse::<i32>().ok(),
            BkvValue::UInt64(v) => Some(*v as i32),
            _ => None,
        }
    }
}

fn read_u8<R: Read>(r: &mut R) -> Option<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b).ok()?;
    Some(b[0])
}

fn read_u32<R: Read>(r: &mut R) -> Option<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).ok()?;
    Some(u32::from_le_bytes(b))
}

fn read_i32<R: Read>(r: &mut R) -> Option<i32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).ok()?;
    Some(i32::from_le_bytes(b))
}

fn read_i64<R: Read>(r: &mut R) -> Option<i64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b).ok()?;
    Some(i64::from_le_bytes(b))
}

fn read_u64<R: Read>(r: &mut R) -> Option<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b).ok()?;
    Some(u64::from_le_bytes(b))
}

fn read_f32<R: Read>(r: &mut R) -> Option<f32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).ok()?;
    Some(f32::from_le_bytes(b))
}

fn read_cstr<R: Read>(r: &mut R) -> Option<String> {
    let mut buf = Vec::with_capacity(32);
    loop {
        let b = read_u8(r)?;
        if b == 0 {
            break;
        }
        buf.push(b);
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn read_wide_cstr<R: Read>(r: &mut R) -> Option<String> {
    let mut buf = Vec::new();
    loop {
        let mut b = [0u8; 2];
        r.read_exact(&mut b).ok()?;
        let ch = u16::from_le_bytes(b);
        if ch == 0 {
            break;
        }
        buf.push(ch);
    }
    Some(String::from_utf16_lossy(&buf))
}

fn read_key<R: Read>(r: &mut R, string_pool: Option<&[String]>) -> Option<String> {
    if let Some(pool) = string_pool {
        let idx = read_u32(r)? as usize;
        pool.get(idx).cloned()
    } else {
        read_cstr(r)
    }
}

pub fn read_bkv_table<R: Read>(
    r: &mut R,
    string_pool: Option<&[String]>,
    depth: usize,
) -> Option<BkvValue> {
    if depth > 64 {
        return None;
    }
    let mut entries = Vec::new();
    loop {
        let typ = match read_u8(r) {
            Some(t) => t,
            None => break,
        };
        if typ == 8 || typ == 11 {
            break;
        }
        let key = read_key(r, string_pool)?;
        let val = match typ {
            0 => read_bkv_table(r, string_pool, depth + 1)?,
            1 => BkvValue::Str(read_cstr(r)?),
            2 => BkvValue::Int32(read_i32(r)?),
            3 => BkvValue::Float32(read_f32(r)?),
            4 => BkvValue::Int32(read_i32(r)?),
            5 => BkvValue::Str(read_wide_cstr(r)?),
            6 => BkvValue::Int32(read_i32(r)?),
            7 => BkvValue::UInt64(read_u64(r)?),
            10 => BkvValue::UInt64(read_u64(r)?),
            _ => return None,
        };
        entries.push((key, val));
    }
    Some(BkvValue::Table(entries))
}

pub fn load_binary_kv_file(path: &Path) -> Result<BkvValue, String> {
    let file = File::open(path).map_err(|e| format!("无法打开 {}: {e}", path.display()))?;
    let mut reader = BufReader::new(file);
    read_bkv_table(&mut reader, None, 0).ok_or_else(|| format!("解析二进制 VDF 失败: {}", path.display()))
}

#[derive(Debug, Clone, Serialize)]
pub struct AppInfoEntry {
    pub app_id: u32,
    pub name: String,
    pub base_name: String,
    pub app_type: String,
    pub cover_path: Option<String>,
}

fn pick_localized_asset(node: &BkvValue) -> Option<String> {
    for lang in ["schinese", "sc_schinese", "tchinese", "english"] {
        if let Some(s) = node.get_ci(lang).and_then(|v| v.as_str()) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    if let Some(tbl) = node.as_table() {
        for (_, v) in tbl {
            if let Some(s) = v.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

fn extract_cover_path(common: &BkvValue) -> Option<String> {
    if let Some(assets) = common.get_ci("library_assets_full") {
        for section in ["library_capsule", "library_header"] {
            if let Some(img) = assets.get_ci(section).and_then(|s| s.get_ci("image")) {
                if let Some(p) = pick_localized_asset(img) {
                    return Some(p);
                }
            }
        }
    }
    if let Some(header_img) = common.get_ci("header_image") {
        if let Some(p) = pick_localized_asset(header_img) {
            return Some(p);
        }
    }
    None
}

fn extract_app_entry(app_id: u32, root: &BkvValue) -> Option<AppInfoEntry> {
    let appinfo = root.get_ci("appinfo").unwrap_or(root);
    let common = appinfo.get_ci("common")?;
    let app_type = common
        .get_ci("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // Only keep games / applications / demos (skip DLC, music, videos, configs, and dedicated server/SDK tools)
    if !matches!(app_type.as_str(), "game" | "application" | "demo") {
        return None;
    }

    let base_name = common
        .get_ci("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if base_name.is_empty() {
        return None;
    }

    // Prefer Simplified Chinese localized name if available
    let localized = common.get_ci("name_localized").and_then(|loc| {
        loc.get_ci("schinese")
            .or_else(|| loc.get_ci("sc_schinese"))
            .or_else(|| loc.get_ci("tchinese"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    });
    let name = localized.unwrap_or_else(|| base_name.clone());
    let cover_path = extract_cover_path(common);

    Some(AppInfoEntry {
        app_id,
        name,
        base_name,
        app_type,
        cover_path,
    })
}

fn read_appinfo_v4<R: Read>(
    r: &mut R,
    out: &mut HashMap<u32, AppInfoEntry>,
) -> Result<(), String> {
    let _shard_index = read_u32(r).ok_or("appinfo v4 头部损坏 (shard_index)")?;
    let _shard_count = read_u32(r).ok_or("appinfo v4 头部损坏 (shard_count)")?;
    let entry_count = read_u32(r).ok_or("appinfo v4 头部损坏 (entry_count)")? as usize;
    let index_size = read_u32(r).ok_or("appinfo v4 头部损坏 (index_size)")? as usize;
    let string_count = read_u32(r).ok_or("appinfo v4 头部损坏 (string_count)")? as usize;
    let string_table_size = read_u32(r).ok_or("appinfo v4 头部损坏 (string_table_size)")? as usize;
    let data_size = read_u32(r).ok_or("appinfo v4 头部损坏 (data_size)")? as usize;
    let _checksum = read_u64(r).ok_or("appinfo v4 头部损坏 (checksum)")?;

    if entry_count == 0 {
        return Ok(());
    }
    const MAX_SECTION_SIZE: usize = 256 * 1024 * 1024;
    if index_size > MAX_SECTION_SIZE
        || string_table_size > MAX_SECTION_SIZE
        || data_size > MAX_SECTION_SIZE
    {
        return Err("appinfo v4 分片大小异常".to_string());
    }
    let entry_stride = index_size / entry_count;
    if entry_stride < 12 || index_size % entry_count != 0 {
        return Err("appinfo v4 索引表步长异常".to_string());
    }

    let mut index_buf = vec![0u8; index_size];
    r.read_exact(&mut index_buf)
        .map_err(|e| format!("读取 appinfo v4 索引表失败: {e}"))?;

    let mut string_buf = vec![0u8; string_table_size];
    r.read_exact(&mut string_buf)
        .map_err(|e| format!("读取 appinfo v4 字符串表失败: {e}"))?;

    let mut data_buf = vec![0u8; data_size];
    r.read_exact(&mut data_buf)
        .map_err(|e| format!("读取 appinfo v4 数据区失败: {e}"))?;

    let mut str_slice = &string_buf[..];
    let mut pool = Vec::with_capacity(string_count);
    for _ in 0..string_count {
        match read_cstr(&mut str_slice) {
            Some(s) => pool.push(s),
            None => break,
        }
    }

    for i in 0..entry_count {
        let rec = &index_buf[i * entry_stride..(i + 1) * entry_stride];
        let app_id = u32::from_le_bytes([rec[0], rec[1], rec[2], rec[3]]);
        let data_offset = u32::from_le_bytes([rec[4], rec[5], rec[6], rec[7]]) as usize;
        let data_len = u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize;
        if app_id == 0 || data_len <= 20 {
            continue;
        }
        let Some(end) = data_offset.checked_add(data_len) else {
            continue;
        };
        if end > data_buf.len() {
            continue;
        }
        let mut slice = &data_buf[data_offset + 20..end];
        if let Some(table) = read_bkv_table(&mut slice, Some(&pool), 0) {
            if let Some(entry) = extract_app_entry(app_id, &table) {
                out.insert(app_id, entry);
            }
        }
    }

    Ok(())
}

fn read_appinfo_file(path: &Path, out: &mut HashMap<u32, AppInfoEntry>) -> Result<(), String> {
    let file = File::open(path).map_err(|e| format!("无法打开 {}: {e}", path.display()))?;
    let mut r = BufReader::with_capacity(256 * 1024, file);

    let Some(magic) = read_u32(&mut r) else {
        return Ok(());
    };
    if magic != MAGIC_V1 && magic != MAGIC_V2 && magic != MAGIC_V3 && magic != MAGIC_V4 {
        return Err(format!("不支持的 appinfo.vdf 格式: 0x{magic:08X}"));
    }
    let _universe = read_u32(&mut r).ok_or("appinfo.vdf 头部损坏")?;

    if magic == MAGIC_V4 {
        return read_appinfo_v4(&mut r, out);
    }

    let mut string_pool: Option<Vec<String>> = None;
    if magic == MAGIC_V3 {
        let table_offset = read_i64(&mut r).ok_or("appinfo.vdf 缺少字符串表偏移")?;
        let resume_pos = r.stream_position().map_err(|e| e.to_string())?;
        r.seek(SeekFrom::Start(table_offset as u64))
            .map_err(|e| format!("定位 appinfo 字符串表失败: {e}"))?;
        let count = read_u32(&mut r).ok_or("读取字符串表数量失败")? as usize;
        let mut pool = Vec::with_capacity(count);
        for _ in 0..count {
            pool.push(read_cstr(&mut r).ok_or("读取字符串表条目失败")?);
        }
        string_pool = Some(pool);
        r.seek(SeekFrom::Start(resume_pos))
            .map_err(|e| e.to_string())?;
    }

    let skip_header: usize = if magic == MAGIC_V2 || magic == MAGIC_V3 {
        16 + 20 + 4 + 20
    } else {
        16 + 20 + 4
    };

    const MAX_ENTRY_SIZE: usize = 64 * 1024 * 1024;
    let mut entry_buf: Vec<u8> = Vec::with_capacity(16 * 1024);

    loop {
        let Some(app_id) = read_u32(&mut r) else {
            break;
        };
        if app_id == 0 {
            break;
        }
        let Some(size) = read_u32(&mut r) else {
            break;
        };
        let size = size as usize;
        if size > MAX_ENTRY_SIZE {
            if r.seek_relative(size as i64).is_err() {
                break;
            }
            continue;
        }
        entry_buf.resize(size, 0);
        if r.read_exact(&mut entry_buf).is_err() {
            break;
        }
        if size > skip_header {
            let mut slice = &entry_buf[skip_header..];
            if let Some(table) = read_bkv_table(&mut slice, string_pool.as_deref(), 0) {
                if let Some(entry) = extract_app_entry(app_id, &table) {
                    out.insert(app_id, entry);
                }
            }
        }
    }

    Ok(())
}

/// Reads Steam's `appcache/appinfo.vdf` (and/or sharded `appcache/appinfo/*.vdf`).
pub fn read_all_appinfo(steam_dir: &Path) -> Result<HashMap<u32, AppInfoEntry>, String> {
    let mut map = HashMap::new();
    let appcache = steam_dir.join("appcache");

    // Check sharded appinfo directory first (newer Steam beta/clients)
    let shard_dir = appcache.join("appinfo");
    let mut found_shards = false;
    if shard_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&shard_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().and_then(|x| x.to_str()) == Some("vdf") {
                    found_shards = true;
                    let _ = read_appinfo_file(&p, &mut map);
                }
            }
        }
    }

    if !found_shards {
        let legacy = appcache.join("appinfo.vdf");
        if legacy.exists() {
            read_appinfo_file(&legacy, &mut map)?;
        }
    }

    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_read_local_appinfo_if_present() {
        let Some(steam_dir) = crate::steam::resolve_steam_dir(None) else {
            return;
        };
        let map = read_all_appinfo(&steam_dir).expect("read_all_appinfo failed");
        println!("Loaded {} appinfo entries", map.len());
        assert!(!map.is_empty(), "expected non-empty appinfo entries");
        if let Some(e) = map.get(&3575980) {
            println!("App 3575980: {:?}", e);
        }
    }
}
