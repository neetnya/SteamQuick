use crate::vdf::{parse_vdf, serialize_vdf, VdfValue};
use base64::Engine;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE,
    REG_SZ,
};
use windows::Win32::System::Threading::{
    OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

#[derive(Debug, Clone, Serialize)]
pub struct SteamAccountInfo {
    pub steam_id: String,
    pub account_name: String,
    pub persona_name: String,
    pub remark: String,
    pub most_recent: bool,
    pub allow_auto_login: bool,
    pub timestamp: u64,
    pub avatar_data_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InstalledGame {
    pub app_id: u32,
    pub name: String,
    pub install_path: Option<String>,
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn read_reg_sz(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey_w = to_wide(subkey);
        if RegOpenKeyExW(root, PCWSTR(subkey_w.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let val_w = to_wide(value_name);
        let mut size: u32 = 0;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            None,
            None,
            Some(&mut size),
        )
        .is_ok();
        if !ok || size < 2 {
            let _ = RegCloseKey(hkey);
            return None;
        }
        let mut buf = vec![0u16; (size as usize + 1) / 2];
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            None,
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if res.is_err() {
            return None;
        }
        while buf.last() == Some(&0) {
            buf.pop();
        }
        let s = String::from_utf16_lossy(&buf);
        if s.trim().is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

pub fn normalize_steam_dir(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let p = PathBuf::from(trimmed);
    let dir = if p.is_file() {
        p.parent()?.to_path_buf()
    } else {
        p
    };
    if dir.join("steam.exe").exists() || dir.join("config").join("loginusers.vdf").exists() {
        Some(dir)
    } else {
        None
    }
}

pub fn resolve_steam_dir(custom: Option<&str>) -> Option<PathBuf> {
    if let Some(c) = custom {
        if let Some(d) = normalize_steam_dir(c) {
            return Some(d);
        }
    }
    if let Some(p) = read_reg_sz(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath") {
        if let Some(d) = normalize_steam_dir(&p) {
            return Some(d);
        }
    }
    if let Some(p) = read_reg_sz(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\Valve\Steam",
        "InstallPath",
    ) {
        if let Some(d) = normalize_steam_dir(&p) {
            return Some(d);
        }
    }
    if let Some(p) = read_reg_sz(HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam", "InstallPath") {
        if let Some(d) = normalize_steam_dir(&p) {
            return Some(d);
        }
    }
    for candidate in [
        r"C:\Program Files (x86)\Steam",
        r"C:\Program Files\Steam",
        r"D:\Steam",
        r"D:\Program Files (x86)\Steam",
    ] {
        if let Some(d) = normalize_steam_dir(candidate) {
            return Some(d);
        }
    }
    None
}

pub fn find_pids_by_name(target_lower: &str) -> Vec<u32> {
    let mut pids = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return pids;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
                if name == target_lower {
                    pids.push(entry.th32ProcessID);
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    pids
}

pub fn is_steam_running() -> bool {
    !find_pids_by_name("steam.exe").is_empty()
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Gracefully asks Steam to shut down (`steam.exe -shutdown`) so cloud saves finish syncing,
/// waits up to 10s, and only force-terminates as a fallback.
pub fn shutdown_steam_gracefully(steam_dir: Option<&Path>) {
    if !is_steam_running() {
        return;
    }

    if let Some(dir) = steam_dir {
        let exe = dir.join("steam.exe");
        if exe.exists() {
            let _ = Command::new(&exe)
                .arg("-shutdown")
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if !is_steam_running() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(150));
            }
        }
    }

    // Fallback: terminate all matching processes first, then wait with a shared deadline
    let mut handles = Vec::new();
    for target in ["steam.exe", "steamwebhelper.exe"] {
        for pid in find_pids_by_name(target) {
            unsafe {
                if let Ok(handle) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid)
                {
                    let _ = TerminateProcess(handle, 0);
                    handles.push(handle);
                }
            }
        }
    }
    let wait_deadline = Instant::now() + Duration::from_secs(3);
    for handle in handles {
        unsafe {
            let remaining_ms = wait_deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u32;
            if remaining_ms > 0 {
                let _ = WaitForSingleObject(handle, remaining_ms);
            }
            let _ = CloseHandle(handle);
        }
    }
}

fn write_vdf_safely(vdf_path: &Path, content: &str) -> Result<(), String> {
    let bak = vdf_path.with_extension("vdf.bak");
    if !bak.exists() && vdf_path.exists() {
        let _ = fs::copy(vdf_path, &bak);
    }
    crate::config::atomic_write(vdf_path, content.as_bytes())
        .map_err(|e| format!("写回 loginusers.vdf 失败: {e}"))
}

pub fn delete_account_from_vdf(steam_dir: &Path, target_steam_id: &str) -> Result<(), String> {
    if is_steam_running() {
        return Err("请先关闭 Steam 后再删除本地账号记录（否则 Steam 退出时会自动写回）".to_string());
    }
    let vdf_path = steam_dir.join("config").join("loginusers.vdf");
    if !vdf_path.exists() {
        return Err("未找到 loginusers.vdf".to_string());
    }
    let text = fs::read_to_string(&vdf_path)
        .map_err(|e| format!("读取 loginusers.vdf 失败: {e}"))?;
    let mut root = parse_vdf(&text)?;
    if let Some(users_obj) = root.get_obj_ci_mut("users") {
        users_obj.entries.retain(|(id, _)| id != target_steam_id);
    }
    write_vdf_safely(&vdf_path, &serialize_vdf(&root))
}

pub fn set_auto_login_user(account_name: &str) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey_w = to_wide(r"Software\Valve\Steam");
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| format!("无法打开 Steam 注册表键: {e}"))?;

        let user_key = to_wide("AutoLoginUser");
        let user_val = to_wide(account_name);
        let user_bytes =
            std::slice::from_raw_parts(user_val.as_ptr() as *const u8, user_val.len() * 2);
        let r1 = RegSetValueExW(
            hkey,
            PCWSTR(user_key.as_ptr()),
            0,
            REG_SZ,
            Some(user_bytes),
        );

        let rem_key = to_wide("RememberPassword");
        let rem_val: u32 = if account_name.is_empty() { 0 } else { 1 };
        let rem_bytes = rem_val.to_le_bytes();
        let r2 = RegSetValueExW(
            hkey,
            PCWSTR(rem_key.as_ptr()),
            0,
            REG_DWORD,
            Some(&rem_bytes),
        );

        let _ = RegCloseKey(hkey);
        r1.ok()
            .map_err(|e| format!("写入 AutoLoginUser 失败: {e}"))?;
        r2.ok()
            .map_err(|e| format!("写入 RememberPassword 失败: {e}"))?;
    }
    Ok(())
}

pub fn update_loginusers_vdf(steam_dir: &Path, target_account: &str) -> Result<(), String> {
    let vdf_path = steam_dir.join("config").join("loginusers.vdf");
    if !vdf_path.exists() {
        return Ok(());
    }
    let text = fs::read_to_string(&vdf_path)
        .map_err(|e| format!("读取 loginusers.vdf 失败: {e}"))?;
    let mut root = parse_vdf(&text)?;
    if let Some(users_obj) = root.get_obj_ci_mut("users") {
        for (_, val) in &mut users_obj.entries {
            if let VdfValue::Obj(user_obj) = val {
                let is_target = !target_account.is_empty()
                    && user_obj
                        .get_str_ci("AccountName")
                        .map(|a| a.eq_ignore_ascii_case(target_account))
                        .unwrap_or(false);
                user_obj.set_str_ci("MostRecent", if is_target { "1" } else { "0" }.to_string());
                user_obj.set_str_ci(
                    "AllowAutoLogin",
                    if is_target { "1" } else { "0" }.to_string(),
                );
            }
        }
    }
    let updated = serialize_vdf(&root);
    write_vdf_safely(&vdf_path, &updated)
}

pub fn launch_steam(steam_dir: &Path) -> Result<(), String> {
    let exe = steam_dir.join("steam.exe");
    if !exe.exists() {
        return Err(format!("找不到 steam.exe: {}", exe.display()));
    }
    Command::new(&exe)
        .current_dir(steam_dir)
        .spawn()
        .map_err(|e| format!("启动 Steam 失败: {e}"))?;
    Ok(())
}

pub fn switch_account(account_name: &str, custom_steam_dir: Option<&str>) -> Result<(), String> {
    let steam_dir = resolve_steam_dir(custom_steam_dir)
        .ok_or_else(|| "未检测到 Steam 安装目录，请先在界面中指定 Steam 路径".to_string())?;
    shutdown_steam_gracefully(Some(&steam_dir));
    set_auto_login_user(account_name)?;
    let _ = update_loginusers_vdf(&steam_dir, account_name);
    launch_steam(&steam_dir)?;
    Ok(())
}

pub fn find_avatar_path(steam_dir: &Path, steam_id: &str) -> Option<PathBuf> {
    let cache = steam_dir.join("config").join("avatarcache");
    for ext in ["png", "jpg", "jpeg"] {
        let p = cache.join(format!("{steam_id}.{ext}"));
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn load_avatar_data_url(steam_dir: &Path, steam_id: &str) -> Option<String> {
    let path = find_avatar_path(steam_dir, steam_id)?;
    let bytes = fs::read(&path).ok()?;
    let mime = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => "image/jpeg",
        _ => "image/png",
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Some(format!("data:{mime};base64,{b64}"))
}

pub fn load_game_cover_data_url(steam_dir: &Path, app_id: u32) -> Option<String> {
    let cache = steam_dir.join("appcache").join("librarycache");
    let candidates = [
        cache.join(format!("{app_id}_library_600x900.jpg")),
        cache.join(app_id.to_string()).join("library_600x900.jpg"),
        cache.join(app_id.to_string()).join("library_capsule.jpg"),
        cache.join(format!("{app_id}_header.jpg")),
        cache.join(app_id.to_string()).join("header.jpg"),
    ];
    for p in candidates {
        if p.exists() {
            if let Ok(bytes) = fs::read(&p) {
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                return Some(format!("data:image/jpeg;base64,{b64}"));
            }
        }
    }
    None
}

pub fn list_accounts(
    steam_dir: &Path,
    remarks: &HashMap<String, String>,
) -> Result<Vec<SteamAccountInfo>, String> {
    let vdf_path = steam_dir.join("config").join("loginusers.vdf");
    if !vdf_path.exists() {
        return Err(format!("未找到 {}", vdf_path.display()));
    }
    let text = fs::read_to_string(&vdf_path)
        .map_err(|e| format!("读取 loginusers.vdf 失败: {e}"))?;
    let root = parse_vdf(&text)?;
    let Some(users_obj) = root.get_obj_ci("users") else {
        return Ok(Vec::new());
    };

    let mut accounts = Vec::new();
    for (steam_id, val) in &users_obj.entries {
        if let VdfValue::Obj(u) = val {
            let account_name = u.get_str_ci("AccountName").unwrap_or("").to_string();
            if account_name.is_empty() {
                continue;
            }
            let persona_name = u
                .get_str_ci("PersonaName")
                .unwrap_or(&account_name)
                .to_string();
            let most_recent = u.get_str_ci("MostRecent").unwrap_or("0") == "1";
            let allow_auto_login = u.get_str_ci("AllowAutoLogin").unwrap_or("0") == "1";
            let timestamp = u
                .get_str_ci("Timestamp")
                .and_then(|t| t.parse::<u64>().ok())
                .unwrap_or(0);
            let remark = remarks
                .get(steam_id)
                .or_else(|| remarks.get(&account_name))
                .cloned()
                .unwrap_or_default();
            let avatar_data_url = load_avatar_data_url(steam_dir, steam_id);

            accounts.push(SteamAccountInfo {
                steam_id: steam_id.clone(),
                account_name,
                persona_name,
                remark,
                most_recent,
                allow_auto_login,
                timestamp,
                avatar_data_url,
            });
        }
    }

    accounts.sort_by(|a, b| {
        b.most_recent
            .cmp(&a.most_recent)
            .then_with(|| b.timestamp.cmp(&a.timestamp))
            .then_with(|| a.account_name.cmp(&b.account_name))
    });

    Ok(accounts)
}

pub fn list_installed_games(steam_dir: &Path) -> Result<Vec<InstalledGame>, String> {
    let mut library_roots = Vec::new();
    let mut seen_roots = HashSet::new();

    let push_root = |p: PathBuf, roots: &mut Vec<PathBuf>, seen: &mut HashSet<String>| {
        let key = p.to_string_lossy().to_lowercase();
        if seen.insert(key) {
            roots.push(p);
        }
    };

    push_root(steam_dir.to_path_buf(), &mut library_roots, &mut seen_roots);

    let lib_vdf = steam_dir.join("steamapps").join("libraryfolders.vdf");
    if let Ok(text) = fs::read_to_string(&lib_vdf) {
        if let Ok(root) = parse_vdf(&text) {
            if let Some(libs) = root.get_obj_ci("libraryfolders") {
                for (_, val) in &libs.entries {
                    match val {
                        VdfValue::Str(path_str) => {
                            push_root(PathBuf::from(path_str), &mut library_roots, &mut seen_roots);
                        }
                        VdfValue::Obj(entry) => {
                            if let Some(path_str) = entry.get_str_ci("path") {
                                push_root(
                                    PathBuf::from(path_str),
                                    &mut library_roots,
                                    &mut seen_roots,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    let mut games = Vec::new();
    let mut seen_ids = HashSet::new();

    for lib in library_roots {
        let steamapps = lib.join("steamapps");
        let Ok(entries) = fs::read_dir(&steamapps) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !fname.starts_with("appmanifest_") || !fname.ends_with(".acf") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(root) = parse_vdf(&text) else {
                continue;
            };
            let Some(app_state) = root.get_obj_ci("AppState") else {
                continue;
            };
            let Some(app_id) = app_state
                .get_str_ci("appid")
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            // Skip Steamworks Common Redistributables (228980)
            if app_id == 228980 || !seen_ids.insert(app_id) {
                continue;
            }
            let name = app_state
                .get_str_ci("name")
                .unwrap_or("Unknown")
                .to_string();
            let install_dir = app_state
                .get_str_ci("installdir")
                .unwrap_or("")
                .trim();
            let install_path = if install_dir.is_empty() {
                None
            } else {
                Some(
                    steamapps
                        .join("common")
                        .join(install_dir)
                        .to_string_lossy()
                        .to_string(),
                )
            };
            games.push(InstalledGame {
                app_id,
                name,
                install_path,
            });
        }
    }

    games.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(games)
}
