use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedIdleGame {
    pub app_id: u32,
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppConfig {
    pub steam_dir: Option<String>,
    #[serde(default)]
    pub remarks: HashMap<String, String>,
    #[serde(default)]
    pub idle_games: Vec<SavedIdleGame>,
}

fn is_dir_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".write_probe_{}", std::process::id()));
    if fs::write(&probe, b"").is_ok() {
        let _ = fs::remove_file(&probe);
        true
    } else {
        false
    }
}

pub fn app_data_dir() -> PathBuf {
    static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
    DATA_DIR
        .get_or_init(|| {
            let portable = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("data")));
            if let Some(dir) = portable {
                if is_dir_writable(&dir) {
                    return dir;
                }
            }
            if let Some(appdata) = std::env::var_os("APPDATA") {
                let fallback = PathBuf::from(appdata).join("SteamQuick");
                if is_dir_writable(&fallback) {
                    return fallback;
                }
            }
            let tmp = std::env::temp_dir().join("SteamQuick");
            let _ = fs::create_dir_all(&tmp);
            tmp
        })
        .clone()
}

pub fn icons_dir() -> PathBuf {
    let dir = app_data_dir().join("icons");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn avatars_dir() -> PathBuf {
    let dir = app_data_dir().join("avatars");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp_path = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&tmp_path, data).map_err(|e| format!("写入临时文件失败: {e}"))?;
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("替换目标文件失败: {e}"));
    }
    Ok(())
}

fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    match fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(cfg) => cfg,
            Err(_) => {
                // Preserve corrupted config before falling back to defaults
                if !text.trim().is_empty() {
                    let bak = path.with_extension("json.bak");
                    let _ = fs::copy(&path, &bak);
                }
                AppConfig::default()
            }
        },
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let path = config_path();
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("序列化配置失败: {e}"))?;
    atomic_write(&path, json.as_bytes()).map_err(|e| format!("写入配置文件失败: {e}"))
}
