use serde::Serialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const MAGIC_V1: u32 = 0x0756_4427;
const MAGIC_V2: u32 = 0x0756_4428;
const MAGIC_V3: u32 = 0x0756_4429;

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
pub struct SaveFileRule {
    pub root: String,
    pub path: String,
    pub pattern: String,
    pub recursive: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppInfoEntry {
    pub app_id: u32,
    pub name: String,
    pub app_type: String,
    pub has_cloud: bool,
    pub cloud_quota: i64,
    pub save_rules: Vec<SaveFileRule>,
}

fn extract_app_entry(app_id: u32, root: &BkvValue) -> Option<AppInfoEntry> {
    let appinfo = root.get_ci("appinfo").unwrap_or(root);
    let common = appinfo.get_ci("common")?;
    let app_type = common
        .get_ci("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // Only keep actual games / applications / demos / tools (skip DLC, music, videos, configs)
    if !matches!(app_type.as_str(), "game" | "application" | "tool" | "demo") {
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
    let name = localized.unwrap_or(base_name);

    let ufs = appinfo.get_ci("ufs");
    let cloud_quota = ufs
        .and_then(|u| u.get_ci("quota"))
        .and_then(|v| v.as_i32())
        .unwrap_or(0) as i64;
    let has_cloud = cloud_quota > 0;

    let mut save_rules = Vec::new();
    if let Some(savefiles) = ufs.and_then(|u| u.get_ci("savefiles")).and_then(|s| s.as_table()) {
        for (_, rule_val) in savefiles {
            if let Some(root_name) = rule_val.get_ci("root").and_then(|v| v.as_str()) {
                let path = rule_val
                    .get_ci("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let pattern = rule_val
                    .get_ci("pattern")
                    .and_then(|v| v.as_str())
                    .unwrap_or("*")
                    .to_string();
                let recursive = rule_val
                    .get_ci("recursive")
                    .and_then(|v| v.as_i32())
                    .unwrap_or(0)
                    != 0;
                save_rules.push(SaveFileRule {
                    root: root_name.to_string(),
                    path,
                    pattern,
                    recursive,
                });
            }
        }
    }

    Some(AppInfoEntry {
        app_id,
        name,
        app_type,
        has_cloud,
        cloud_quota,
        save_rules,
    })
}

fn read_appinfo_file(path: &Path, out: &mut HashMap<u32, AppInfoEntry>) -> Result<(), String> {
    let file = File::open(path).map_err(|e| format!("无法打开 {}: {e}", path.display()))?;
    let mut r = BufReader::with_capacity(256 * 1024, file);

    let Some(magic) = read_u32(&mut r) else {
        return Ok(());
    };
    if magic != MAGIC_V1 && magic != MAGIC_V2 && magic != MAGIC_V3 {
        return Err(format!("不支持的 appinfo.vdf 格式: 0x{magic:08X}"));
    }
    let _universe = read_u32(&mut r).ok_or("appinfo.vdf 头部损坏")?;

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

    let skip_header: i64 = if magic == MAGIC_V2 || magic == MAGIC_V3 {
        16 + 20 + 4 + 20
    } else {
        16 + 20 + 4
    };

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
        let entry_start = r.stream_position().map_err(|e| e.to_string())?;
        let next_entry = entry_start + size as u64;

        if r.seek(SeekFrom::Current(skip_header)).is_ok() {
            if let Some(table) = read_bkv_table(&mut r, string_pool.as_deref(), 0) {
                if let Some(entry) = extract_app_entry(app_id, &table) {
                    out.insert(app_id, entry);
                }
            }
        }

        if r.seek(SeekFrom::Start(next_entry)).is_err() {
            break;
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
