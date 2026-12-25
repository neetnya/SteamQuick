use crate::bkv::SaveFileRule;
use crate::config::app_data_dir;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize)]
pub struct BackupResult {
    pub backup_dir: String,
    pub files_copied: usize,
    pub total_bytes: u64,
}

fn resolve_save_root(root: &str, steam_dir: &Path, steam_id32: Option<u32>, app_id: u32, install_dir: Option<&Path>) -> Option<PathBuf> {
    let lower = root.to_ascii_lowercase();
    match lower.as_str() {
        "steamclouddocuments" | "userdata" | "default" | "" => {
            let id32 = steam_id32?;
            Some(
                steam_dir
                    .join("userdata")
                    .join(id32.to_string())
                    .join(app_id.to_string())
                    .join("remote"),
            )
        }
        "gameinstall" => install_dir.map(|p| p.to_path_buf()),
        "winmydocuments" => std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Documents")),
        "winappdatalocal" => std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        "winappdatalocallow" => {
            std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("AppData").join("LocalLow"))
        }
        "winappdataroaming" => std::env::var_os("APPDATA").map(PathBuf::from),
        "winsavedgames" => std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Saved Games")),
        _ => None,
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path, files: &mut usize, bytes: &mut u64) {
    let Ok(entries) = fs::read_dir(src) else {
        return;
    };
    let _ = fs::create_dir_all(dst);
    for entry in entries.flatten() {
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_recursive(&path, &target, files, bytes);
        } else if path.is_file() {
            if let Ok(len) = fs::copy(&path, &target) {
                *files += 1;
                *bytes += len;
            }
        }
    }
}

/// Backs up local save files (Steam userdata/<id32>/<appid>/remote + UFS savefile directories)
/// into `%APPDATA%\SteamQuick\backups\<appid>_<timestamp>\`.
pub fn backup_game_saves(
    steam_dir: &Path,
    steam_id64: Option<&str>,
    app_id: u32,
    install_dir: Option<&Path>,
    rules: &[SaveFileRule],
) -> Result<BackupResult, String> {
    let steam_id32 = steam_id64
        .and_then(|s| s.parse::<u64>().ok())
        .and_then(|id64| id64.checked_sub(76561197960265728))
        .map(|v| v as u32);

    let mut source_dirs: Vec<(String, PathBuf)> = Vec::new();

    // Always check Steam userdata remote folder for all userdata accounts if steam_id32 unknown, or target account
    let userdata_root = steam_dir.join("userdata");
    if let Some(id32) = steam_id32 {
        let remote = userdata_root
            .join(id32.to_string())
            .join(app_id.to_string())
            .join("remote");
        if remote.is_dir() {
            source_dirs.push(("steam_remote".to_string(), remote));
        }
    } else if let Ok(entries) = fs::read_dir(&userdata_root) {
        for e in entries.flatten() {
            let remote = e.path().join(app_id.to_string()).join("remote");
            if remote.is_dir() {
                let tag = format!("userdata_{}", e.file_name().to_string_lossy());
                source_dirs.push((tag, remote));
            }
        }
    }

    // Also include UFS savefile rules from appinfo.vdf
    for (idx, rule) in rules.iter().enumerate() {
        if let Some(base) = resolve_save_root(&rule.root, steam_dir, steam_id32, app_id, install_dir) {
            let clean_rel = rule
                .path
                .replace('/', "\\")
                .trim_start_matches('\\')
                .to_string();
            let candidate = if clean_rel.is_empty() {
                base
            } else {
                base.join(&clean_rel)
            };
            if candidate.is_dir() && !source_dirs.iter().any(|(_, p)| p == &candidate) {
                source_dirs.push((format!("rule_{idx}_{}", rule.root), candidate));
            }
        }
    }

    if source_dirs.is_empty() {
        return Err("未在本机找到该游戏的本地存档目录（可能尚未运行过或存档位于自定义路径）".to_string());
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let backup_dir = app_data_dir()
        .join("backups")
        .join(format!("{app_id}_{ts}"));
    fs::create_dir_all(&backup_dir).map_err(|e| format!("创建备份目录失败: {e}"))?;

    let mut files_copied = 0usize;
    let mut total_bytes = 0u64;
    for (label, src) in source_dirs {
        let dst = backup_dir.join(label);
        copy_dir_recursive(&src, &dst, &mut files_copied, &mut total_bytes);
    }

    if files_copied == 0 {
        let _ = fs::remove_dir_all(&backup_dir);
        return Err("找到存档目录，但里面没有任何文件可备份".to_string());
    }

    Ok(BackupResult {
        backup_dir: backup_dir.to_string_lossy().to_string(),
        files_copied,
        total_bytes,
    })
}
