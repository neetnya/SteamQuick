#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bkv;
mod config;
mod idle;
mod saves;
mod shortcut;
mod steam;
mod steam_api;
mod vdf;

use bkv::{read_all_appinfo, AppInfoEntry};
use config::{app_data_dir, load_config, save_config, AppConfig, SavedIdleGame};
use idle::{IdleManager, RunningIdleInfo};
use saves::BackupResult;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use steam::SteamAccountInfo;
use steam_api::{invoke_steam_op, AchievementItem, CloudSnapshot, SteamOpRequest};
use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, BOOL, ERROR_ALREADY_EXISTS, HWND};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
};

struct AppState {
    config: Mutex<AppConfig>,
    idle: Mutex<IdleManager>,
    appinfo_cache: Mutex<HashMap<u32, AppInfoEntry>>,
}

#[derive(Serialize)]
struct SavedIdleGamePayload {
    app_id: u32,
    name: String,
    cover_data_url: Option<String>,
}

#[derive(Serialize)]
struct StatusPayload {
    steam_dir: Option<String>,
    steam_running: bool,
    accounts: Vec<SteamAccountInfo>,
    accounts_error: Option<String>,
    saved_idle_games: Vec<SavedIdleGamePayload>,
    running_idle: Vec<RunningIdleInfo>,
}

#[derive(Debug, Clone, Serialize)]
struct LibraryGameItem {
    app_id: u32,
    name: String,
    installed: bool,
    install_path: Option<String>,
    has_cloud: bool,
    app_type: String,
    cover_data_url: Option<String>,
}

#[derive(Serialize)]
struct LibraryPayload {
    games: Vec<LibraryGameItem>,
    includes_uninstalled: bool,
    note: Option<String>,
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Ensures only one GUI instance runs; if another instance exists, brings its window to front.
fn acquire_single_instance_or_activate() -> bool {
    unsafe {
        let name = to_wide("Local\\SteamQuick.SingleInstance");
        let Ok(_handle) = CreateMutexW(None, false, PCWSTR(name.as_ptr())) else {
            return true;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let title = to_wide("SteamQuick");
            if let Ok(hwnd) = FindWindowW(None, PCWSTR(title.as_ptr())) {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
            }
            return false;
        }
        // Intentionally leak mutex handle for process lifetime so OS releases it on exit.
        true
    }
}

fn apply_light_titlebar(win: &tauri::WebviewWindow) {
    if let Ok(raw_hwnd) = win.hwnd() {
        let hwnd = HWND(raw_hwnd.0);
        unsafe {
            let dark = BOOL(0);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark as *const _ as *const _,
                std::mem::size_of::<BOOL>() as u32,
            );
            // Windows COLORREF is 0x00BBGGRR: white caption (#FFFFFF) + dark slate text (#18202C)
            let caption_color: u32 = 0x00FFFFFF;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CAPTION_COLOR,
                &caption_color as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );
            let text_color: u32 = 0x002C2018;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TEXT_COLOR,
                &text_color as *const _ as *const _,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
}

fn restore_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn build_tray_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let show_item = MenuItemBuilder::with_id("tray_show", "打开 SteamQuick").build(app)?;
    let stop_idle = MenuItemBuilder::with_id("tray_stop_idle", "停止全部挂机").build(app)?;
    let quit_item = MenuItemBuilder::with_id("tray_quit", "退出程序").build(app)?;

    let mut switch_sub = SubmenuBuilder::new(app, "快捷切换 Steam 账号");
    let cfg = load_config();
    let mut added_acc = false;
    if let Some(dir) = steam::resolve_steam_dir(cfg.steam_dir.as_deref()) {
        if let Ok(accounts) = steam::list_accounts(&dir, &cfg.remarks) {
            for acc in accounts {
                let label = if !acc.remark.is_empty() {
                    format!("{} ({})", acc.remark, acc.account_name)
                } else if !acc.persona_name.is_empty() && acc.persona_name != acc.account_name {
                    format!("{} ({})", acc.persona_name, acc.account_name)
                } else {
                    acc.account_name.clone()
                };
                let id = format!("switch::{}", acc.account_name);
                let item = MenuItemBuilder::with_id(id, label).build(app)?;
                switch_sub = switch_sub.item(&item);
                added_acc = true;
            }
        }
    }
    if !added_acc {
        let empty = MenuItemBuilder::with_id("tray_no_acc", "（未检测到已保存账号）")
            .enabled(false)
            .build(app)?;
        switch_sub = switch_sub.item(&empty);
    }
    let switch_menu = switch_sub.build()?;

    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;

    MenuBuilder::new(app)
        .item(&show_item)
        .item(&sep1)
        .item(&switch_menu)
        .item(&stop_idle)
        .item(&sep2)
        .item(&quit_item)
        .build()
}

#[tauri::command]
fn get_status(state: State<AppState>) -> StatusPayload {
    let cfg = state.config.lock().unwrap().clone();
    let steam_dir = steam::resolve_steam_dir(cfg.steam_dir.as_deref());
    let steam_running = steam::is_steam_running();

    let (accounts, accounts_error) = match &steam_dir {
        Some(dir) => match steam::list_accounts(dir, &cfg.remarks) {
            Ok(list) => (list, None),
            Err(e) => (Vec::new(), Some(e)),
        },
        None => (
            Vec::new(),
            Some("未检测到 Steam 安装路径，请点击右上角手动设置 Steam 目录".to_string()),
        ),
    };

    let running_idle = state.idle.lock().unwrap().list_running();
    let saved_idle_games: Vec<SavedIdleGamePayload> = cfg
        .idle_games
        .into_iter()
        .map(|g| SavedIdleGamePayload {
            cover_data_url: steam_dir
                .as_deref()
                .and_then(|d| steam::load_game_cover_data_url(d, g.app_id)),
            app_id: g.app_id,
            name: g.name,
        })
        .collect();

    StatusPayload {
        steam_dir: steam_dir.map(|p| p.to_string_lossy().to_string()),
        steam_running,
        accounts,
        accounts_error,
        saved_idle_games,
        running_idle,
    }
}

#[tauri::command]
fn set_steam_dir(path: String, state: State<AppState>, app: AppHandle) -> Result<String, String> {
    let resolved = steam::normalize_steam_dir(&path)
        .ok_or_else(|| "所选目录无效（未找到 steam.exe 或 config/loginusers.vdf）".to_string())?;
    let resolved_str = resolved.to_string_lossy().to_string();
    {
        let mut cfg = state.config.lock().unwrap();
        cfg.steam_dir = Some(resolved_str.clone());
        save_config(&cfg)?;
    }
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Ok(menu) = build_tray_menu(&app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    Ok(resolved_str)
}

#[tauri::command]
fn switch_steam_account(account_name: String, state: State<AppState>) -> Result<(), String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    steam::switch_account(&account_name, custom_dir.as_deref())
}

#[tauri::command]
fn delete_steam_account(
    steam_id: String,
    state: State<AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    let steam_dir = steam::resolve_steam_dir(custom_dir.as_deref())
        .ok_or_else(|| "未检测到 Steam 安装路径".to_string())?;
    steam::delete_account_from_vdf(&steam_dir, &steam_id)?;
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Ok(menu) = build_tray_menu(&app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    Ok(())
}

#[tauri::command]
fn set_account_remark(
    steam_id: String,
    remark: String,
    state: State<AppState>,
    app: AppHandle,
) -> Result<(), String> {
    {
        let mut cfg = state.config.lock().unwrap();
        let trimmed = remark.trim().to_string();
        if trimmed.is_empty() {
            cfg.remarks.remove(&steam_id);
        } else {
            cfg.remarks.insert(steam_id, trimmed);
        }
        save_config(&cfg)?;
    }
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Ok(menu) = build_tray_menu(&app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    Ok(())
}

#[tauri::command]
fn create_account_shortcut(
    steam_id: String,
    account_name: String,
    display_name: String,
    state: State<AppState>,
) -> Result<String, String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    let steam_dir = steam::resolve_steam_dir(custom_dir.as_deref())
        .ok_or_else(|| "未检测到 Steam 安装路径".to_string())?;
    shortcut::create_desktop_switch_shortcut(&steam_dir, &steam_id, &account_name, &display_name)
}

#[tauri::command]
fn get_library_games(state: State<AppState>) -> Result<LibraryPayload, String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    let steam_dir = steam::resolve_steam_dir(custom_dir.as_deref())
        .ok_or_else(|| "未检测到 Steam 安装路径".to_string())?;

    let installed = steam::list_installed_games(&steam_dir).unwrap_or_default();
    let installed_map: HashMap<u32, steam::InstalledGame> = installed
        .iter()
        .map(|g| (g.app_id, g.clone()))
        .collect();

    let appinfo = read_all_appinfo(&steam_dir).unwrap_or_default();
    {
        let mut cache = state.appinfo_cache.lock().unwrap();
        *cache = appinfo.clone();
    }

    let mut owned_set: Option<HashSet<u32>> = None;
    let mut note: Option<String> = None;

    if !appinfo.is_empty() && steam::is_steam_running() {
        let all_ids: Vec<u32> = appinfo.keys().copied().collect();
        match invoke_steam_op::<Vec<u32>>(
            &SteamOpRequest::FilterOwned { app_ids: all_ids },
            custom_dir.as_deref(),
        ) {
            Ok(owned_ids) => {
                owned_set = Some(owned_ids.into_iter().collect());
            }
            Err(err) => {
                note = Some(format!("当前仅显示已安装游戏（读取完整库失败: {err}）"));
            }
        }
    } else if !steam::is_steam_running() {
        note = Some("Steam 未运行：当前仅显示本机已安装游戏；启动并登录 Steam 后可扫描账号全部已拥有游戏（含未安装）".to_string());
    }

    let mut games: Vec<LibraryGameItem> = Vec::new();
    let mut seen = HashSet::new();

    if let Some(owned) = &owned_set {
        for &id in owned {
            if let Some(entry) = appinfo.get(&id) {
                let inst = installed_map.get(&id);
                let install_path = inst.and_then(|i| {
                    if i.install_dir.is_empty() {
                        None
                    } else {
                        Some(
                            steam_dir
                                .join("steamapps")
                                .join("common")
                                .join(&i.install_dir)
                                .to_string_lossy()
                                .to_string(),
                        )
                    }
                });
                seen.insert(id);
                games.push(LibraryGameItem {
                    app_id: id,
                    name: entry.name.clone(),
                    installed: inst.is_some(),
                    install_path,
                    has_cloud: entry.has_cloud,
                    app_type: entry.app_type.clone(),
                    cover_data_url: steam::load_game_cover_data_url(&steam_dir, id),
                });
            }
        }
    }

    // Always include locally installed games even if not in appinfo or Steam offline
    for g in installed {
        if seen.insert(g.app_id) {
            let info = appinfo.get(&g.app_id);
            games.push(LibraryGameItem {
                app_id: g.app_id,
                name: info.map(|i| i.name.clone()).unwrap_or(g.name),
                installed: true,
                install_path: if g.install_dir.is_empty() {
                    None
                } else {
                    Some(
                        steam_dir
                            .join("steamapps")
                            .join("common")
                            .join(&g.install_dir)
                            .to_string_lossy()
                            .to_string(),
                    )
                },
                has_cloud: info.map(|i| i.has_cloud).unwrap_or(false),
                app_type: info
                    .map(|i| i.app_type.clone())
                    .unwrap_or_else(|| "game".to_string()),
                cover_data_url: steam::load_game_cover_data_url(&steam_dir, g.app_id),
            });
        }
    }

    games.sort_by(|a, b| {
        b.installed
            .cmp(&a.installed)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(LibraryPayload {
        games,
        includes_uninstalled: owned_set.is_some(),
        note,
    })
}

#[tauri::command]
fn get_achievements(app_id: u32, state: State<AppState>) -> Result<Vec<AchievementItem>, String> {
    if !steam::is_steam_running() {
        return Err("Steam 未运行，请先启动并登录 Steam".to_string());
    }
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    invoke_steam_op(&SteamOpRequest::ListAchievements { app_id }, custom_dir.as_deref())
}

#[tauri::command]
fn apply_achievements(
    app_id: u32,
    unlock: Vec<String>,
    lock: Vec<String>,
    state: State<AppState>,
) -> Result<(), String> {
    if !steam::is_steam_running() {
        return Err("Steam 未运行，请先启动并登录 Steam".to_string());
    }
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    let _: serde_json::Value = invoke_steam_op(
        &SteamOpRequest::ApplyAchievements {
            app_id,
            unlock,
            lock,
        },
        custom_dir.as_deref(),
    )?;
    Ok(())
}

#[tauri::command]
fn get_cloud_files(app_id: u32, state: State<AppState>) -> Result<CloudSnapshot, String> {
    if !steam::is_steam_running() {
        return Err("Steam 未运行，请先启动并登录 Steam".to_string());
    }
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    invoke_steam_op(&SteamOpRequest::ListCloud { app_id }, custom_dir.as_deref())
}

#[tauri::command]
fn download_cloud_file(
    app_id: u32,
    file_name: String,
    state: State<AppState>,
) -> Result<String, String> {
    if !steam::is_steam_running() {
        return Err("Steam 未运行".to_string());
    }
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    let safe_rel = file_name
        .replace("..", "_")
        .replace(':', "_")
        .replace('/', "\\")
        .trim_start_matches('\\')
        .to_string();
    let dest = app_data_dir()
        .join("cloud_exports")
        .join(app_id.to_string())
        .join(safe_rel);
    let dest_str = dest.to_string_lossy().to_string();
    let _: serde_json::Value = invoke_steam_op(
        &SteamOpRequest::DownloadCloud {
            app_id,
            file_name,
            dest_path: dest_str.clone(),
        },
        custom_dir.as_deref(),
    )?;
    Ok(dest_str)
}

#[tauri::command]
fn upload_cloud_file(
    app_id: u32,
    file_name: String,
    src_path: String,
    state: State<AppState>,
) -> Result<(), String> {
    if !steam::is_steam_running() {
        return Err("Steam 未运行".to_string());
    }
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    let _: serde_json::Value = invoke_steam_op(
        &SteamOpRequest::UploadCloud {
            app_id,
            file_name,
            src_path,
        },
        custom_dir.as_deref(),
    )?;
    Ok(())
}

#[tauri::command]
fn delete_cloud_file(
    app_id: u32,
    file_name: String,
    state: State<AppState>,
) -> Result<(), String> {
    if !steam::is_steam_running() {
        return Err("Steam 未运行".to_string());
    }
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    let _: serde_json::Value = invoke_steam_op(
        &SteamOpRequest::DeleteCloud { app_id, file_name },
        custom_dir.as_deref(),
    )?;
    Ok(())
}

#[tauri::command]
fn backup_local_saves(
    app_id: u32,
    install_path: Option<String>,
    state: State<AppState>,
) -> Result<BackupResult, String> {
    let cfg = state.config.lock().unwrap().clone();
    let steam_dir = steam::resolve_steam_dir(cfg.steam_dir.as_deref())
        .ok_or_else(|| "未检测到 Steam 安装路径".to_string())?;
    let recent_steam_id = steam::list_accounts(&steam_dir, &cfg.remarks)
        .ok()
        .and_then(|list| list.into_iter().find(|a| a.most_recent))
        .map(|a| a.steam_id);

    let rules = state
        .appinfo_cache
        .lock()
        .unwrap()
        .get(&app_id)
        .map(|e| e.save_rules.clone())
        .unwrap_or_default();

    let inst_buf = install_path.map(PathBuf::from);
    saves::backup_game_saves(
        &steam_dir,
        recent_steam_id.as_deref(),
        app_id,
        inst_buf.as_deref(),
        &rules,
    )
}

#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    let target = if p.is_file() {
        p.parent().unwrap_or(&p).to_path_buf()
    } else {
        p
    };
    if !target.exists() {
        return Err(format!("路径不存在: {}", target.display()));
    }
    Command::new("explorer.exe")
        .arg(&target)
        .spawn()
        .map_err(|e| format!("打开文件夹失败: {e}"))?;
    Ok(())
}

#[tauri::command]
fn open_app_data_dir() -> Result<(), String> {
    open_folder(app_data_dir().to_string_lossy().to_string())
}

#[tauri::command]
fn launch_steam_game(app_id: u32) -> Result<(), String> {
    Command::new("cmd")
        .args(["/C", "start", "", &format!("steam://rungameid/{app_id}")])
        .spawn()
        .map_err(|e| format!("拉起游戏失败: {e}"))?;
    Ok(())
}

#[tauri::command]
fn add_idle_game(
    app_id: u32,
    name: String,
    state: State<AppState>,
) -> Result<Vec<SavedIdleGame>, String> {
    if app_id == 0 {
        return Err("请输入有效的 Steam AppID".to_string());
    }
    let mut cfg = state.config.lock().unwrap();
    let clean_name = if name.trim().is_empty() {
        format!("App {app_id}")
    } else {
        name.trim().to_string()
    };
    if let Some(existing) = cfg.idle_games.iter_mut().find(|g| g.app_id == app_id) {
        existing.name = clean_name;
    } else {
        cfg.idle_games.push(SavedIdleGame {
            app_id,
            name: clean_name,
        });
    }
    save_config(&cfg)?;
    Ok(cfg.idle_games.clone())
}

#[tauri::command]
fn remove_idle_game(app_id: u32, state: State<AppState>) -> Result<Vec<SavedIdleGame>, String> {
    state.idle.lock().unwrap().stop(app_id);
    let mut cfg = state.config.lock().unwrap();
    cfg.idle_games.retain(|g| g.app_id != app_id);
    save_config(&cfg)?;
    Ok(cfg.idle_games.clone())
}

#[tauri::command]
fn start_idle_game(
    app_id: u32,
    name: String,
    state: State<AppState>,
) -> Result<Vec<RunningIdleInfo>, String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    let mut mgr = state.idle.lock().unwrap();
    mgr.start(app_id, name, custom_dir.as_deref())?;
    Ok(mgr.list_running())
}

#[tauri::command]
fn stop_idle_game(app_id: u32, state: State<AppState>) -> Vec<RunningIdleInfo> {
    let mut mgr = state.idle.lock().unwrap();
    mgr.stop(app_id);
    mgr.list_running()
}

#[tauri::command]
fn stop_all_idle_games(state: State<AppState>) -> Vec<RunningIdleInfo> {
    let mut mgr = state.idle.lock().unwrap();
    mgr.stop_all();
    mgr.list_running()
}

fn parse_cli_flag(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0].eq_ignore_ascii_case(flag))
        .map(|w| w[1].clone())
}

fn has_cli_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a.eq_ignore_ascii_case(flag))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Fast path 1: Desktop shortcut instant account switch (graceful Steam shutdown, zero GUI!)
    if let Some(account) = parse_cli_flag(&args, "--switch") {
        let cfg = load_config();
        let steam_dir = parse_cli_flag(&args, "--steam-dir").or(cfg.steam_dir);
        if let Err(err) = steam::switch_account(&account, steam_dir.as_deref()) {
            eprintln!("切换账号失败: {err}");
            std::process::exit(1);
        }
        return;
    }

    // Fast path 2: Headless playtime idle worker
    if let Some(app_id_str) = parse_cli_flag(&args, "--idle") {
        let app_id = app_id_str.parse::<u32>().unwrap_or(0);
        let cfg = load_config();
        let steam_dir = parse_cli_flag(&args, "--steam-dir").or(cfg.steam_dir);
        let code = idle::run_idle_worker(app_id, steam_dir.as_deref());
        std::process::exit(code);
    }

    // Fast path 3: Isolated short-lived Steam API helper (owned check / achievements / cloud saves)
    if has_cli_flag(&args, "--steam-op") {
        let cfg = load_config();
        let steam_dir = parse_cli_flag(&args, "--steam-dir").or(cfg.steam_dir);
        let code = steam_api::run_steam_op_worker(steam_dir.as_deref());
        std::process::exit(code);
    }

    // Single-instance check for GUI mode
    if !acquire_single_instance_or_activate() {
        return;
    }

    let app_state = AppState {
        config: Mutex::new(load_config()),
        idle: Mutex::new(IdleManager::default()),
        appinfo_cache: Mutex::new(HashMap::new()),
    };

    let app = tauri::Builder::default()
        .manage(app_state)
        .setup(|app| {
            if let Some(win) = app.get_webview_window("main") {
                apply_light_titlebar(&win);
                let _ = win.center();
            }
            let menu = build_tray_menu(app.handle())?;
            let mut builder = TrayIconBuilder::with_id("main-tray")
                .menu(&menu)
                .tooltip("SteamQuick - 切号 / 挂时长 / 成就 / 云存档")
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        restore_main_window(tray.app_handle());
                    }
                })
                .on_menu_event(|app, event| {
                    let id = event.id().as_ref();
                    if id == "tray_show" {
                        restore_main_window(app);
                    } else if id == "tray_stop_idle" {
                        if let Some(state) = app.try_state::<AppState>() {
                            if let Ok(mut mgr) = state.idle.lock() {
                                mgr.stop_all();
                            }
                        }
                    } else if id == "tray_quit" {
                        if let Some(state) = app.try_state::<AppState>() {
                            if let Ok(mut mgr) = state.idle.lock() {
                                mgr.stop_all();
                            }
                        }
                        app.exit(0);
                    } else if let Some(account) = id.strip_prefix("switch::") {
                        let account = account.to_string();
                        let custom_dir = app
                            .try_state::<AppState>()
                            .and_then(|s| s.config.lock().ok().and_then(|c| c.steam_dir.clone()));
                        std::thread::spawn(move || {
                            let _ = steam::switch_account(&account, custom_dir.as_deref());
                        });
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                builder = builder.icon(icon.clone());
            }
            builder.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Minimize to system tray instead of exiting so idle games keep running
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            set_steam_dir,
            switch_steam_account,
            delete_steam_account,
            set_account_remark,
            create_account_shortcut,
            get_library_games,
            get_achievements,
            apply_achievements,
            get_cloud_files,
            download_cloud_file,
            upload_cloud_file,
            delete_cloud_file,
            backup_local_saves,
            open_folder,
            open_app_data_dir,
            launch_steam_game,
            add_idle_game,
            remove_idle_game,
            start_idle_game,
            stop_idle_game,
            stop_all_idle_games,
        ])
        .build(tauri::generate_context!())
        .expect("启动 SteamQuick 失败");

    app.run(|app_handle, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            if let Some(state) = app_handle.try_state::<AppState>() {
                if let Ok(mut mgr) = state.idle.lock() {
                    mgr.stop_all();
                }
            }
        }
    });
}
