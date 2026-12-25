use crate::bkv::load_binary_kv_file;
use crate::steam::resolve_steam_dir;
use serde::{Deserialize, Serialize};
use std::ffi::{c_char, c_int, c_void, CStr, CString, OsStr};
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CB_USER_STATS_RECEIVED: c_int = 1101;
const CB_USER_STATS_STORED: c_int = 1102;

// Matches Steam's CallbackMsg_t (#pragma pack(8) on Win64: 24 bytes)
#[repr(C)]
struct CallbackMessage {
    user: c_int,
    id: c_int,
    param_ptr: *const c_void,
    param_size: c_int,
}

#[repr(C, packed)]
struct UserStatsReceived {
    game_id: u64,
    result: c_int,
}

#[repr(C, packed)]
struct UserStatsStored {
    game_id: u64,
    result: c_int,
}

#[repr(C)]
struct ISteamClient018VTable {
    create_steam_pipe: unsafe extern "C" fn(this: *mut c_void) -> c_int,
    release_steam_pipe: unsafe extern "C" fn(this: *mut c_void, pipe: c_int) -> bool,
    connect_to_global_user: unsafe extern "C" fn(this: *mut c_void, pipe: c_int) -> c_int,
    _create_local_user: *const c_void,
    release_user: unsafe extern "C" fn(this: *mut c_void, pipe: c_int, user: c_int),
    _get_i_steam_user: *const c_void,
    _get_i_steam_game_server: *const c_void,
    _set_local_ip_binding: *const c_void,
    _get_i_steam_friends: *const c_void,
    _get_i_steam_utils: *const c_void,
    _get_i_steam_matchmaking: *const c_void,
    _get_i_steam_matchmaking_servers: *const c_void,
    _get_i_steam_generic_interface: *const c_void,
    get_i_steam_user_stats:
        unsafe extern "C" fn(this: *mut c_void, user: c_int, pipe: c_int, ver: *const c_char) -> *mut c_void,
    _get_i_steam_game_server_stats: *const c_void,
    get_i_steam_apps:
        unsafe extern "C" fn(this: *mut c_void, user: c_int, pipe: c_int, ver: *const c_char) -> *mut c_void,
}

#[repr(C)]
struct ISteamApps008VTable {
    _0: *const c_void,
    _1: *const c_void,
    _2: *const c_void,
    _3: *const c_void,
    _4: *const c_void,
    _5: *const c_void,
    is_subscribed_app: unsafe extern "C" fn(this: *mut c_void, app_id: u32) -> bool,
}

#[repr(C)]
struct ISteamUserStats011VTable {
    request_current_stats: unsafe extern "C" fn(this: *mut c_void) -> bool,
    _get_stat_float: *const c_void,
    _get_stat_int: *const c_void,
    _set_stat_float: *const c_void,
    _set_stat_int: *const c_void,
    _update_avg_rate: *const c_void,
    get_achievement: unsafe extern "C" fn(this: *mut c_void, name: *const c_char, achieved: *mut bool) -> bool,
    set_achievement: unsafe extern "C" fn(this: *mut c_void, name: *const c_char) -> bool,
    clear_achievement: unsafe extern "C" fn(this: *mut c_void, name: *const c_char) -> bool,
    get_achievement_and_unlock_time: unsafe extern "C" fn(
        this: *mut c_void,
        name: *const c_char,
        achieved: *mut bool,
        unlock_time: *mut u32,
    ) -> bool,
    store_stats: unsafe extern "C" fn(this: *mut c_void) -> bool,
    _get_achievement_icon: *const c_void,
    get_achievement_display_attribute:
        unsafe extern "C" fn(this: *mut c_void, name: *const c_char, key: *const c_char) -> *const c_char,
    _indicate_achievement_progress: *const c_void,
    get_num_achievements: unsafe extern "C" fn(this: *mut c_void) -> u32,
    get_achievement_name: unsafe extern "C" fn(this: *mut c_void, index: u32) -> *const c_char,
}

type CreateInterfaceFn =
    unsafe extern "C" fn(name: *const c_char, return_code: *mut c_int) -> *mut c_void;
type SteamGetCallbackFn =
    unsafe extern "C" fn(pipe: c_int, message: *mut CallbackMessage, call: *mut c_int) -> bool;
type SteamFreeLastCallbackFn = unsafe extern "C" fn(pipe: c_int) -> bool;

struct SteamSession {
    steam_dir: PathBuf,
    client_ptr: *mut c_void,
    client_vt: &'static ISteamClient018VTable,
    pipe: c_int,
    user: c_int,
    get_cb: Option<SteamGetCallbackFn>,
    free_cb: Option<SteamFreeLastCallbackFn>,
}

impl SteamSession {
    fn open(app_id: u32, custom_steam_dir: Option<&str>) -> Result<Self, String> {
        let steam_dir = resolve_steam_dir(custom_steam_dir)
            .ok_or_else(|| "未找到 Steam 安装目录".to_string())?;
        let dll_path = steam_dir.join("steamclient64.dll");
        if !dll_path.exists() {
            return Err(format!("未找到 steamclient64.dll: {}", dll_path.display()));
        }

        if app_id > 0 {
            std::env::set_var("SteamAppId", app_id.to_string());
            std::env::set_var("SteamGameId", app_id.to_string());
        } else {
            std::env::remove_var("SteamAppId");
            std::env::remove_var("SteamGameId");
        }

        unsafe {
            let wide: Vec<u16> = OsStr::new(&dll_path).encode_wide().chain(Some(0)).collect();
            let module = LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH)
                .map_err(|e| format!("加载 steamclient64.dll 失败: {e}"))?;

            let proc_ci = GetProcAddress(module, PCSTR(b"CreateInterface\0".as_ptr()))
                .ok_or("缺少 CreateInterface")?;
            let create_interface: CreateInterfaceFn = std::mem::transmute(proc_ci);

            let get_cb = GetProcAddress(module, PCSTR(b"Steam_BGetCallback\0".as_ptr()))
                .map(|p| std::mem::transmute::<_, SteamGetCallbackFn>(p));
            let free_cb = GetProcAddress(module, PCSTR(b"Steam_FreeLastCallback\0".as_ptr()))
                .map(|p| std::mem::transmute::<_, SteamFreeLastCallbackFn>(p));

            let client_ptr = create_interface(
                CStr::from_bytes_with_nul(b"SteamClient018\0").unwrap().as_ptr(),
                std::ptr::null_mut(),
            );
            if client_ptr.is_null() {
                return Err("创建 SteamClient018 失败".to_string());
            }
            let vt_ptr = *(client_ptr as *const *const ISteamClient018VTable);
            if vt_ptr.is_null() {
                return Err("SteamClient018 vtable 为空".to_string());
            }
            let client_vt = &*vt_ptr;

            let pipe = (client_vt.create_steam_pipe)(client_ptr);
            if pipe == 0 {
                return Err("连接 Steam 失败（请确认 Steam 客户端已启动并登录）".to_string());
            }
            let user = (client_vt.connect_to_global_user)(client_ptr, pipe);
            if user == 0 {
                let _ = (client_vt.release_steam_pipe)(client_ptr, pipe);
                return Err("无法连接到当前 Steam 登录用户".to_string());
            }

            Ok(Self {
                steam_dir,
                client_ptr,
                client_vt,
                pipe,
                user,
                get_cb,
                free_cb,
            })
        }
    }

    fn wait_callback(&self, target_id: c_int, expected_app: u64, timeout: Duration) -> Result<c_int, String> {
        let (Some(get_cb), Some(free_cb)) = (self.get_cb, self.free_cb) else {
            return Err("steamclient64.dll 缺少回调导出".to_string());
        };
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let mut msg = CallbackMessage {
                user: 0,
                id: 0,
                param_ptr: std::ptr::null(),
                param_size: 0,
            };
            let mut call: c_int = 0;
            unsafe {
                while get_cb(self.pipe, &mut msg, &mut call) {
                    let mut matched: Option<c_int> = None;
                    if msg.id == target_id && !msg.param_ptr.is_null() {
                        if target_id == CB_USER_STATS_RECEIVED
                            && msg.param_size as usize >= std::mem::size_of::<UserStatsReceived>()
                        {
                            let data = &*(msg.param_ptr as *const UserStatsReceived);
                            let gid = data.game_id;
                            let res = data.result;
                            if expected_app == 0 || (gid & 0x00FF_FFFF) == expected_app || gid == expected_app {
                                matched = Some(res);
                            }
                        } else if target_id == CB_USER_STATS_STORED
                            && msg.param_size as usize >= std::mem::size_of::<UserStatsStored>()
                        {
                            let data = &*(msg.param_ptr as *const UserStatsStored);
                            let gid = data.game_id;
                            let res = data.result;
                            if expected_app == 0 || (gid & 0x00FF_FFFF) == expected_app || gid == expected_app {
                                matched = Some(res);
                            }
                        }
                    }
                    let _ = free_cb(self.pipe);
                    if let Some(res) = matched {
                        return Ok(res);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err("等待 Steam 回调超时".to_string())
    }
}

impl Drop for SteamSession {
    fn drop(&mut self) {
        unsafe {
            (self.client_vt.release_user)(self.client_ptr, self.pipe, self.user);
            let _ = (self.client_vt.release_steam_pipe)(self.client_ptr, self.pipe);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AchievementItem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub unlocked: bool,
    pub unlock_time: u32,
    pub protected: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum SteamOpRequest {
    FilterOwned {
        app_ids: Vec<u32>,
    },
    ListAchievements {
        app_id: u32,
    },
    ApplyAchievements {
        app_id: u32,
        unlock: Vec<String>,
        lock: Vec<String>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct SteamOpResponse {
    ok: bool,
    error: Option<String>,
    data: serde_json::Value,
}

fn read_schema_achievements(steam_dir: &Path, app_id: u32) -> Vec<(String, String, String, bool)> {
    let schema_path = steam_dir
        .join("appcache")
        .join("stats")
        .join(format!("UserGameStatsSchema_{app_id}.bin"));
    let Ok(root) = load_binary_kv_file(&schema_path) else {
        return Vec::new();
    };
    let app_key = app_id.to_string();
    let Some(game) = root.get_ci(&app_key) else {
        return Vec::new();
    };
    let Some(stats) = game.get_ci("stats").and_then(|s| s.as_table()) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (_, stat_val) in stats {
        let typ_int = stat_val
            .get_ci("type_int")
            .and_then(|v| v.as_i32())
            .or_else(|| stat_val.get_ci("type").and_then(|v| v.as_i32()));
        let typ_str = stat_val
            .get_ci("type")
            .and_then(|v| v.as_str())
            .map(|s| s.to_ascii_lowercase());
        // 4 = Achievements, 5 = GroupAchievements; newer/older schemas may also store string "ACHIEVEMENTS"
        let is_ach = matches!(typ_int, Some(4 | 5))
            || matches!(typ_str.as_deref(), Some("achievements" | "groupachievements"))
            || (typ_int.is_none() && typ_str.is_none() && stat_val.get_ci("bits").is_some());
        if !is_ach {
            continue;
        }
        let Some(bits) = stat_val.get_ci("bits").and_then(|b| b.as_table()) else {
            continue;
        };
        for (_, bit_val) in bits {
            let Some(id) = bit_val.get_ci("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let display = bit_val.get_ci("display");
            let pick_lang = |node: Option<&crate::bkv::BkvValue>| -> String {
                let Some(n) = node else {
                    return String::new();
                };
                if let Some(s) = n.as_str() {
                    return s.to_string();
                }
                for lang in ["schinese", "sc_schinese", "tchinese", "english"] {
                    if let Some(s) = n.get_ci(lang).and_then(|v| v.as_str()) {
                        if !s.is_empty() {
                            return s.to_string();
                        }
                    }
                }
                if let Some(tbl) = n.as_table() {
                    for (_, v) in tbl {
                        if let Some(s) = v.as_str() {
                            if !s.is_empty() {
                                return s.to_string();
                            }
                        }
                    }
                }
                String::new()
            };
            let name = pick_lang(display.and_then(|d| d.get_ci("name")));
            let desc = pick_lang(display.and_then(|d| d.get_ci("desc")));
            let permission = bit_val
                .get_ci("permission")
                .and_then(|v| v.as_i32())
                .unwrap_or(0);
            let protected = (permission & 3) != 0;
            out.push((
                id.to_string(),
                if name.is_empty() { id.to_string() } else { name },
                desc,
                protected,
            ));
        }
    }
    out
}

fn execute_op(req: SteamOpRequest, custom_steam_dir: Option<&str>) -> Result<serde_json::Value, String> {
    match req {
        SteamOpRequest::FilterOwned { app_ids } => {
            let sess = SteamSession::open(0, custom_steam_dir)?;
            unsafe {
                let apps_ptr = (sess.client_vt.get_i_steam_apps)(
                    sess.client_ptr,
                    sess.user,
                    sess.pipe,
                    CStr::from_bytes_with_nul(b"STEAMAPPS_INTERFACE_VERSION008\0")
                        .unwrap()
                        .as_ptr(),
                );
                if apps_ptr.is_null() {
                    return Err("获取 ISteamApps008 失败".to_string());
                }
                let apps_vt = &**(apps_ptr as *const *const ISteamApps008VTable);
                let owned: Vec<u32> = app_ids
                    .into_iter()
                    .filter(|&id| (apps_vt.is_subscribed_app)(apps_ptr, id))
                    .collect();
                Ok(serde_json::to_value(owned).unwrap())
            }
        }
        SteamOpRequest::ListAchievements { app_id } => {
            let sess = SteamSession::open(app_id, custom_steam_dir)?;
            unsafe {
                let stats_ptr = (sess.client_vt.get_i_steam_user_stats)(
                    sess.client_ptr,
                    sess.user,
                    sess.pipe,
                    CStr::from_bytes_with_nul(b"STEAMUSERSTATS_INTERFACE_VERSION011\0")
                        .unwrap()
                        .as_ptr(),
                );
                if stats_ptr.is_null() {
                    return Err("获取 ISteamUserStats011 失败".to_string());
                }
                let vt = &**(stats_ptr as *const *const ISteamUserStats011VTable);
                if !(vt.request_current_stats)(stats_ptr) {
                    return Err("请求游戏成就数据失败（请确认已登录 Steam 且拥有此游戏）".to_string());
                }
                let eresult = sess.wait_callback(CB_USER_STATS_RECEIVED, app_id as u64, Duration::from_secs(12))?;
                if eresult != 1 {
                    return Err(format!("Steam 返回成就数据错误 (EResult={eresult})"));
                }

                let mut defs = read_schema_achievements(&sess.steam_dir, app_id);
                if defs.is_empty() {
                    // Fallback: enumerate directly from ISteamUserStats when local schema file is absent
                    let count = (vt.get_num_achievements)(stats_ptr);
                    for i in 0..count {
                        let name_ptr = (vt.get_achievement_name)(stats_ptr, i);
                        if name_ptr.is_null() {
                            continue;
                        }
                        let id = CStr::from_ptr(name_ptr).to_string_lossy().trim().to_string();
                        if !id.is_empty() {
                            defs.push((id.clone(), id, String::new(), false));
                        }
                    }
                }
                if defs.is_empty() {
                    return Ok(serde_json::to_value(Vec::<AchievementItem>::new()).unwrap());
                }

                let mut items = Vec::with_capacity(defs.len());
                for (id, mut name, mut desc, protected) in defs {
                    let Ok(c_id) = CString::new(id.as_str()) else {
                        continue;
                    };
                    let mut achieved = false;
                    let mut unlock_time: u32 = 0;
                    if !(vt.get_achievement_and_unlock_time)(
                        stats_ptr,
                        c_id.as_ptr(),
                        &mut achieved,
                        &mut unlock_time,
                    ) {
                        continue;
                    }
                    // Fallback display attribute from Steam if schema text was empty
                    if name == id {
                        let ptr = (vt.get_achievement_display_attribute)(
                            stats_ptr,
                            c_id.as_ptr(),
                            CStr::from_bytes_with_nul(b"name\0").unwrap().as_ptr(),
                        );
                        if !ptr.is_null() {
                            let s = CStr::from_ptr(ptr).to_string_lossy().trim().to_string();
                            if !s.is_empty() {
                                name = s;
                            }
                        }
                    }
                    if desc.is_empty() {
                        let ptr = (vt.get_achievement_display_attribute)(
                            stats_ptr,
                            c_id.as_ptr(),
                            CStr::from_bytes_with_nul(b"desc\0").unwrap().as_ptr(),
                        );
                        if !ptr.is_null() {
                            desc = CStr::from_ptr(ptr).to_string_lossy().trim().to_string();
                        }
                    }
                    items.push(AchievementItem {
                        id,
                        name,
                        description: desc,
                        unlocked: achieved,
                        unlock_time: if achieved { unlock_time } else { 0 },
                        protected,
                    });
                }
                Ok(serde_json::to_value(items).unwrap())
            }
        }
        SteamOpRequest::ApplyAchievements {
            app_id,
            unlock,
            lock,
        } => {
            let sess = SteamSession::open(app_id, custom_steam_dir)?;
            unsafe {
                let stats_ptr = (sess.client_vt.get_i_steam_user_stats)(
                    sess.client_ptr,
                    sess.user,
                    sess.pipe,
                    CStr::from_bytes_with_nul(b"STEAMUSERSTATS_INTERFACE_VERSION011\0")
                        .unwrap()
                        .as_ptr(),
                );
                if stats_ptr.is_null() {
                    return Err("获取 ISteamUserStats011 失败".to_string());
                }
                let vt = &**(stats_ptr as *const *const ISteamUserStats011VTable);
                if !(vt.request_current_stats)(stats_ptr) {
                    return Err("请求当前成就状态失败".to_string());
                }
                let eresult = sess.wait_callback(CB_USER_STATS_RECEIVED, app_id as u64, Duration::from_secs(12))?;
                if eresult != 1 {
                    return Err(format!("Steam 拒绝访问该游戏成就 (EResult={eresult})"));
                }

                for id in &unlock {
                    if let Ok(c_id) = CString::new(id.as_str()) {
                        let _ = (vt.set_achievement)(stats_ptr, c_id.as_ptr());
                    }
                }
                for id in &lock {
                    if let Ok(c_id) = CString::new(id.as_str()) {
                        let _ = (vt.clear_achievement)(stats_ptr, c_id.as_ptr());
                    }
                }

                if !(vt.store_stats)(stats_ptr) {
                    return Err("提交成就更改（StoreStats）失败".to_string());
                }
                let store_res = sess.wait_callback(CB_USER_STATS_STORED, app_id as u64, Duration::from_secs(12))?;
                if store_res != 1 {
                    return Err(format!("Steam 拒绝保存成就更改 (EResult={store_res})"));
                }
                Ok(serde_json::json!({ "saved": true }))
            }
        }
    }
}

/// Entrypoint for `--steam-op` child process: reads one JSON `SteamOpRequest` from stdin
/// and prints one JSON `SteamOpResponse` to stdout.
pub fn run_steam_op_worker(custom_steam_dir: Option<&str>) -> i32 {
    let mut input = String::new();
    if let Err(e) = std::io::stdin().read_to_string(&mut input) {
        let resp = SteamOpResponse {
            ok: false,
            error: Some(format!("读取参数失败: {e}")),
            data: serde_json::Value::Null,
        };
        println!("{}", serde_json::to_string(&resp).unwrap());
        return 1;
    }
    let req: SteamOpRequest = match serde_json::from_str(&input) {
        Ok(r) => r,
        Err(e) => {
            let resp = SteamOpResponse {
                ok: false,
                error: Some(format!("解析参数失败: {e}")),
                data: serde_json::Value::Null,
            };
            println!("{}", serde_json::to_string(&resp).unwrap());
            return 1;
        }
    };
    let resp = match execute_op(req, custom_steam_dir) {
        Ok(data) => SteamOpResponse {
            ok: true,
            error: None,
            data,
        },
        Err(err) => SteamOpResponse {
            ok: false,
            error: Some(err),
            data: serde_json::Value::Null,
        },
    };
    println!("{}", serde_json::to_string(&resp).unwrap());
    if resp.ok { 0 } else { 1 }
}

/// Parent helper: spawns an isolated `--steam-op` subprocess so SteamAppId never leaks across games.
pub fn invoke_steam_op<T: for<'de> Deserialize<'de>>(
    req: &SteamOpRequest,
    custom_steam_dir: Option<&str>,
) -> Result<T, String> {
    let exe = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败: {e}"))?;
    let mut cmd = Command::new(exe);
    cmd.arg("--steam-op");
    if let Some(dir) = custom_steam_dir {
        if !dir.trim().is_empty() {
            cmd.arg("--steam-dir").arg(dir);
        }
    }
    cmd.creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("启动 Steam 操作进程失败: {e}"))?;
    let payload = serde_json::to_string(req).map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload.as_bytes());
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut out) = stdout_pipe {
            let _ = out.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut err) = stderr_pipe {
            let _ = err.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + Duration::from_secs(30);
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("等待 Steam 操作完成失败: {e}"));
            }
        }
    }

    let stdout_bytes = stdout_thread.join().unwrap_or_default();
    let stderr_bytes = stderr_thread.join().unwrap_or_default();
    if timed_out {
        return Err("Steam 操作超时（30s），请确认 Steam 客户端响应正常".to_string());
    }

    let stdout = String::from_utf8_lossy(&stdout_bytes);
    let resp: SteamOpResponse = serde_json::from_str(stdout.trim()).map_err(|_| {
        let stderr = String::from_utf8_lossy(&stderr_bytes);
        format!("Steam 子进程异常退出: {}", stderr.trim())
    })?;
    if !resp.ok {
        return Err(resp.error.unwrap_or_else(|| "Steam 操作失败".to_string()));
    }
    serde_json::from_value(resp.data).map_err(|e| format!("解析返回数据失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_read_local_achievements_if_present() {
        let Some(steam_dir) = resolve_steam_dir(None) else {
            return;
        };
        if steam_dir
            .join("appcache")
            .join("stats")
            .join("UserGameStatsSchema_1366540.bin")
            .is_file()
        {
            let schema = read_schema_achievements(&steam_dir, 1366540);
            println!("App 1366540 schema achievements: {}", schema.len());
            assert!(!schema.is_empty(), "expected achievements in 1366540 schema");
            if crate::steam::is_steam_running() {
                let res = execute_op(SteamOpRequest::ListAchievements { app_id: 1366540 }, None);
                match res {
                    Ok(v) => {
                        let count = v.as_array().map(|a| a.len()).unwrap_or(0);
                        println!("App 1366540 live Steam achievements: {count}");
                        assert!(count > 0, "expected live achievements for 1366540");
                    }
                    Err(e) => panic!("ListAchievements failed: {e}"),
                }
            }
        }
    }
}
