#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bkv;
mod config;
mod idle;
mod shortcut;
mod steam;
mod steam_api;
mod vdf;

use bkv::read_all_appinfo;
use config::{app_data_dir, load_config, save_config, AppConfig, SavedIdleGame};
use idle::{IdleManager, RunningIdleInfo};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use steam::SteamAccountInfo;
use steam_api::{invoke_steam_op, AchievementItem, SteamOpRequest};
use tauri::menu::{MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, BOOL, ERROR_ALREADY_EXISTS, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, MessageBoxW, SetForegroundWindow,
    ShowWindow, MB_ICONERROR, MB_OK, SW_RESTORE,
};

struct AppState {
    config: Arc<Mutex<AppConfig>>,
    idle: Arc<Mutex<IdleManager>>,
    last_tray_sig: Arc<Mutex<String>>,
}

async fn run_blocking<F, R>(f: F) -> Result<R, String>
where
    F: FnOnce() -> Result<R, String> + Send + 'static,
    R: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("后台任务执行失败: {e}"))?
}

#[derive(Serialize)]
struct StatusPayload {
    steam_dir: Option<String>,
    steam_running: bool,
    accounts: Vec<SteamAccountInfo>,
    accounts_error: Option<String>,
    saved_idle_games: Vec<SavedIdleGame>,
    running_idle: Vec<RunningIdleInfo>,
}

#[derive(Debug, Clone, Serialize)]
struct LibraryGameItem {
    app_id: u32,
    name: String,
    english_name: Option<String>,
    installed: bool,
    install_path: Option<String>,
    app_type: String,
    cover_path: Option<String>,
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

fn show_error_dialog(title: &str, message: &str) {
    unsafe {
        let title_w = to_wide(title);
        let msg_w = to_wide(message);
        MessageBoxW(
            None,
            PCWSTR(msg_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

struct EnumActivateCtx {
    pids: HashSet<u32>,
    found: Option<HWND>,
}

unsafe extern "system" fn enum_find_own_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumActivateCtx);
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if !ctx.pids.contains(&pid) {
        return BOOL(1);
    }
    let mut buf = [0u16; 64];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len > 0 {
        let title = String::from_utf16_lossy(&buf[..len as usize]);
        if title == "SteamQuick" {
            ctx.found = Some(hwnd);
            return BOOL(0);
        }
    }
    BOOL(1)
}

/// Ensures only one GUI instance runs; if another instance exists, brings its window to front.
fn acquire_single_instance_or_activate() -> bool {
    unsafe {
        let name = to_wide("Local\\SteamQuick.SingleInstance");
        let Ok(_handle) = CreateMutexW(None, false, PCWSTR(name.as_ptr())) else {
            return true;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let my_pid = std::process::id();
            let exe_name = std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
            if let Some(exe) = exe_name {
                let pids: HashSet<u32> = steam::find_pids_by_name(&exe)
                    .into_iter()
                    .filter(|&p| p != my_pid)
                    .collect();
                if !pids.is_empty() {
                    let mut ctx = EnumActivateCtx { pids, found: None };
                    let _ = EnumWindows(
                        Some(enum_find_own_window),
                        LPARAM(&mut ctx as *mut EnumActivateCtx as isize),
                    );
                    if let Some(hwnd) = ctx.found {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                        let _ = SetForegroundWindow(hwnd);
                    }
                }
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

fn accounts_tray_signature(accounts: &[SteamAccountInfo]) -> String {
    let mut sig = String::new();
    for acc in accounts {
        sig.push_str(&acc.steam_id);
        sig.push('|');
        sig.push_str(&acc.account_name);
        sig.push('|');
        sig.push_str(&acc.persona_name);
        sig.push('|');
        sig.push_str(&acc.remark);
        sig.push('\n');
    }
    sig
}

#[tauri::command]
async fn get_status(
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<StatusPayload, String> {
    let config = Arc::clone(&state.config);
    let idle = Arc::clone(&state.idle);
    let last_tray_sig = Arc::clone(&state.last_tray_sig);
    let (payload, should_rebuild_tray) = run_blocking(move || {
        let cfg = config.lock().unwrap().clone();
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

        let new_sig = accounts_tray_signature(&accounts);
        let should_rebuild_tray = {
            let mut prev = last_tray_sig.lock().unwrap();
            if *prev != new_sig {
                *prev = new_sig;
                true
            } else {
                false
            }
        };

        let running_idle = idle.lock().unwrap().list_running();

        Ok((
            StatusPayload {
                steam_dir: steam_dir.map(|p| p.to_string_lossy().to_string()),
                steam_running,
                accounts,
                accounts_error,
                saved_idle_games: cfg.idle_games,
                running_idle,
            },
            should_rebuild_tray,
        ))
    })
    .await?;

    if should_rebuild_tray {
        if let Some(tray) = app.tray_by_id("main-tray") {
            if let Ok(menu) = build_tray_menu(&app) {
                let _ = tray.set_menu(Some(menu));
            }
        }
    }

    Ok(payload)
}

#[tauri::command]
async fn set_steam_dir(
    path: String,
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<String, String> {
    let config = Arc::clone(&state.config);
    let resolved_str = run_blocking(move || {
        let resolved = steam::normalize_steam_dir(&path)
            .ok_or_else(|| "所选目录无效（未找到 steam.exe 或 config/loginusers.vdf）".to_string())?;
        let resolved_str = resolved.to_string_lossy().to_string();
        let mut cfg = config.lock().unwrap();
        cfg.steam_dir = Some(resolved_str.clone());
        save_config(&cfg)?;
        Ok(resolved_str)
    })
    .await?;
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Ok(menu) = build_tray_menu(&app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    Ok(resolved_str)
}

#[tauri::command]
async fn switch_steam_account(
    account_name: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    let idle = Arc::clone(&state.idle);
    run_blocking(move || {
        // Stop running idle processes before shutting down Steam so they don't become zombies
        let detached = idle.lock().unwrap().detach_all();
        idle::terminate_entries(detached);
        steam::switch_account(&account_name, custom_dir.as_deref())
    })
    .await
}

#[tauri::command]
async fn delete_steam_account(
    steam_id: String,
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let config = Arc::clone(&state.config);
    run_blocking(move || {
        let custom_dir = config.lock().unwrap().steam_dir.clone();
        let steam_dir = steam::resolve_steam_dir(custom_dir.as_deref())
            .ok_or_else(|| "未检测到 Steam 安装路径".to_string())?;
        steam::delete_account_from_vdf(&steam_dir, &steam_id)?;
        let mut cfg = config.lock().unwrap();
        if cfg.remarks.remove(&steam_id).is_some() {
            let _ = save_config(&cfg);
        }
        Ok(())
    })
    .await?;
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Ok(menu) = build_tray_menu(&app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    Ok(())
}

#[tauri::command]
async fn set_account_remark(
    steam_id: String,
    remark: String,
    state: State<'_, AppState>,
    app: AppHandle,
) -> Result<(), String> {
    let config = Arc::clone(&state.config);
    run_blocking(move || {
        let mut cfg = config.lock().unwrap();
        let trimmed = remark.trim().to_string();
        if trimmed.is_empty() {
            cfg.remarks.remove(&steam_id);
        } else {
            cfg.remarks.insert(steam_id, trimmed);
        }
        save_config(&cfg)
    })
    .await?;
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Ok(menu) = build_tray_menu(&app) {
            let _ = tray.set_menu(Some(menu));
        }
    }
    Ok(())
}

#[tauri::command]
async fn create_account_shortcut(
    steam_id: String,
    account_name: String,
    display_name: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    run_blocking(move || {
        let steam_dir = steam::resolve_steam_dir(custom_dir.as_deref())
            .ok_or_else(|| "未检测到 Steam 安装路径".to_string())?;
        shortcut::create_desktop_switch_shortcut(&steam_dir, &steam_id, &account_name, &display_name)
    })
    .await
}

#[tauri::command]
async fn sync_animated_avatars(steam_ids: Vec<String>) -> Result<Vec<String>, String> {
    run_blocking(move || Ok(steam::sync_animated_avatars(&steam_ids))).await
}

#[tauri::command]
async fn get_library_games(state: State<'_, AppState>) -> Result<LibraryPayload, String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    run_blocking(move || {
        let steam_dir = steam::resolve_steam_dir(custom_dir.as_deref())
            .ok_or_else(|| "未检测到 Steam 安装路径".to_string())?;

        let installed = steam::list_installed_games(&steam_dir).unwrap_or_default();
        let installed_map: HashMap<u32, steam::InstalledGame> = installed
            .iter()
            .map(|g| (g.app_id, g.clone()))
            .collect();

        let appinfo = read_all_appinfo(&steam_dir).unwrap_or_default();

        let mut owned_set: Option<HashSet<u32>> = None;
        let mut note: Option<String> = None;

        let steam_running = steam::is_steam_running();
        if !appinfo.is_empty() && steam_running {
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
        } else if !steam_running {
            note = Some("Steam 未运行：当前仅显示本机已安装游戏；启动并登录 Steam 后可扫描账号全部已拥有游戏（含未安装）".to_string());
        }

        let mut games: Vec<LibraryGameItem> = Vec::new();
        let mut seen = HashSet::new();

        if let Some(owned) = &owned_set {
            for &id in owned {
                if let Some(entry) = appinfo.get(&id) {
                    let inst = installed_map.get(&id);
                    let install_path = inst.and_then(|i| i.install_path.clone());
                    seen.insert(id);
                    let english_name = if entry.base_name != entry.name {
                        Some(entry.base_name.clone())
                    } else {
                        None
                    };
                    games.push(LibraryGameItem {
                        app_id: id,
                        name: entry.name.clone(),
                        english_name,
                        installed: inst.is_some(),
                        install_path,
                        app_type: entry.app_type.clone(),
                        cover_path: entry.cover_path.clone(),
                    });
                }
            }
        }

        // Always include locally installed games even if not in appinfo or Steam offline
        for g in installed {
            if seen.insert(g.app_id) {
                let info = appinfo.get(&g.app_id);
                let name = info.map(|i| i.name.clone()).unwrap_or(g.name);
                let english_name = info
                    .map(|i| i.base_name.clone())
                    .filter(|bn| bn != &name);
                games.push(LibraryGameItem {
                    app_id: g.app_id,
                    name,
                    english_name,
                    installed: true,
                    install_path: g.install_path,
                    app_type: info
                        .map(|i| i.app_type.clone())
                        .unwrap_or_else(|| "game".to_string()),
                    cover_path: info.and_then(|i| i.cover_path.clone()),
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
    })
    .await
}

#[tauri::command]
async fn get_achievements(
    app_id: u32,
    state: State<'_, AppState>,
) -> Result<Vec<AchievementItem>, String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    run_blocking(move || {
        if !steam::is_steam_running() {
            return Err("Steam 未运行，请先启动并登录 Steam".to_string());
        }
        invoke_steam_op(&SteamOpRequest::ListAchievements { app_id }, custom_dir.as_deref())
    })
    .await
}

#[tauri::command]
async fn apply_achievements(
    app_id: u32,
    unlock: Vec<String>,
    lock: Vec<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    run_blocking(move || {
        if !steam::is_steam_running() {
            return Err("Steam 未运行，请先启动并登录 Steam".to_string());
        }
        let _: serde_json::Value = invoke_steam_op(
            &SteamOpRequest::ApplyAchievements {
                app_id,
                unlock,
                lock,
            },
            custom_dir.as_deref(),
        )?;
        Ok(())
    })
    .await
}

fn open_folder_sync(path: String) -> Result<(), String> {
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
async fn open_folder(path: String) -> Result<(), String> {
    run_blocking(move || open_folder_sync(path)).await
}

#[tauri::command]
async fn open_app_data_dir() -> Result<(), String> {
    run_blocking(move || open_folder_sync(app_data_dir().to_string_lossy().to_string())).await
}

#[tauri::command]
async fn add_idle_game(
    app_id: u32,
    name: String,
    state: State<'_, AppState>,
) -> Result<Vec<SavedIdleGame>, String> {
    let config = Arc::clone(&state.config);
    run_blocking(move || {
        if app_id == 0 {
            return Err("请输入有效的 Steam AppID".to_string());
        }
        let mut cfg = config.lock().unwrap();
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
    })
    .await
}

#[tauri::command]
async fn remove_idle_game(
    app_id: u32,
    state: State<'_, AppState>,
) -> Result<Vec<SavedIdleGame>, String> {
    let config = Arc::clone(&state.config);
    let idle = Arc::clone(&state.idle);
    run_blocking(move || {
        let detached = idle.lock().unwrap().detach(app_id);
        if let Some(entry) = detached {
            idle::terminate_entries(vec![entry]);
        }
        let mut cfg = config.lock().unwrap();
        cfg.idle_games.retain(|g| g.app_id != app_id);
        save_config(&cfg)?;
        Ok(cfg.idle_games.clone())
    })
    .await
}

#[tauri::command]
async fn start_idle_game(
    app_id: u32,
    name: String,
    state: State<'_, AppState>,
) -> Result<Vec<RunningIdleInfo>, String> {
    let custom_dir = state.config.lock().unwrap().steam_dir.clone();
    let idle = Arc::clone(&state.idle);
    run_blocking(move || {
        let gen = {
            let mut mgr = idle.lock().unwrap();
            match mgr.prepare_start(app_id)? {
                Some(g) => g,
                None => return Ok(mgr.list_running()),
            }
        };

        // Spawn and wait for READY outside the lock so get_status / other ops never block
        let spawn_res = idle::spawn_idle_process(app_id, name, custom_dir.as_deref());

        let (cancelled_entry, list) = {
            let mut mgr = idle.lock().unwrap();
            let cancelled = mgr.finish_start(app_id, gen, spawn_res)?;
            (cancelled, mgr.list_running())
        };
        if let Some(entry) = cancelled_entry {
            idle::terminate_entries(vec![entry]);
        }
        Ok(list)
    })
    .await
}

#[tauri::command]
async fn stop_idle_game(
    app_id: u32,
    state: State<'_, AppState>,
) -> Result<Vec<RunningIdleInfo>, String> {
    let idle = Arc::clone(&state.idle);
    run_blocking(move || {
        let detached = idle.lock().unwrap().detach(app_id);
        if let Some(entry) = detached {
            idle::terminate_entries(vec![entry]);
        }
        Ok(idle.lock().unwrap().list_running())
    })
    .await
}

#[tauri::command]
async fn stop_all_idle_games(state: State<'_, AppState>) -> Result<Vec<RunningIdleInfo>, String> {
    let idle = Arc::clone(&state.idle);
    run_blocking(move || {
        let detached = idle.lock().unwrap().detach_all();
        idle::terminate_entries(detached);
        Ok(idle.lock().unwrap().list_running())
    })
    .await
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
            show_error_dialog("SteamQuick 切换账号失败", &err);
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

    // Fast path 3: Isolated short-lived Steam API helper (owned check / achievements)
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
        config: Arc::new(Mutex::new(load_config())),
        idle: Arc::new(Mutex::new(IdleManager::default())),
        last_tray_sig: Arc::new(Mutex::new(String::new())),
    };

    let app = tauri::Builder::default()
        .manage(app_state)
        .register_asynchronous_uri_scheme_protocol("steammedia", |ctx, request, responder| {
            let path = request.uri().path().to_string();
            let custom_dir = ctx
                .app_handle()
                .try_state::<AppState>()
                .and_then(|s| s.config.lock().ok().and_then(|c| c.steam_dir.clone()));

            tauri::async_runtime::spawn_blocking(move || {
                let media = steam::resolve_steam_dir(custom_dir.as_deref()).and_then(|dir| {
                    if let Some(id_str) = path.strip_prefix("/cover/") {
                        let app_id = id_str.trim_matches('/').parse::<u32>().ok()?;
                        steam::read_game_cover_bytes(&dir, app_id)
                    } else if let Some(steam_id) = path.strip_prefix("/avatar/") {
                        steam::read_avatar_bytes(&dir, steam_id.trim_matches('/'))
                    } else {
                        None
                    }
                });

                let is_avatar = path.starts_with("/avatar/");
                let cache_control = if is_avatar {
                    "no-cache"
                } else {
                    "public, max-age=3600"
                };

                let resp = match media {
                    Some((bytes, mime)) => tauri::http::Response::builder()
                        .status(200)
                        .header("Content-Type", mime)
                        .header("Cache-Control", cache_control)
                        .body(bytes)
                        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new())),
                    None => tauri::http::Response::builder()
                        .status(404)
                        .body(Vec::new())
                        .unwrap_or_else(|_| tauri::http::Response::new(Vec::new())),
                };
                responder.respond(resp);
            });
        })
        .setup(|app| {
            if let Some(win) = app.get_webview_window("main") {
                apply_light_titlebar(&win);
            }
            let menu = build_tray_menu(app.handle())?;
            let mut builder = TrayIconBuilder::with_id("main-tray")
                .menu(&menu)
                .tooltip("SteamQuick - 切号 / 挂时长 / 成就")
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
                            let detached = state
                                .idle
                                .lock()
                                .map(|mut mgr| mgr.detach_all())
                                .unwrap_or_default();
                            if !detached.is_empty() {
                                std::thread::spawn(move || idle::terminate_entries(detached));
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
                        let state = app.try_state::<AppState>();
                        let custom_dir = state
                            .as_ref()
                            .and_then(|s| s.config.lock().ok().and_then(|c| c.steam_dir.clone()));
                        let idle = state.as_ref().map(|s| Arc::clone(&s.idle));
                        std::thread::spawn(move || {
                            if let Some(idle_mgr) = idle {
                                let detached = idle_mgr
                                    .lock()
                                    .map(|mut m| m.detach_all())
                                    .unwrap_or_default();
                                idle::terminate_entries(detached);
                            }
                            if let Err(err) = steam::switch_account(&account, custom_dir.as_deref()) {
                                show_error_dialog("SteamQuick 切换账号失败", &err);
                            }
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
            sync_animated_avatars,
            get_library_games,
            get_achievements,
            apply_achievements,
            open_folder,
            open_app_data_dir,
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
