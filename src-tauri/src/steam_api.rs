use crate::bkv::load_binary_kv_file;
use crate::steam::resolve_steam_dir;
use serde::{Deserialize, Serialize};
use std::ffi::{c_char, c_int, c_void, CStr, CString, OsStr};
use std::fs;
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

#[repr(C, packed)]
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
    _get_i_steam_networking: *const c_void,
    get_i_steam_remote_storage:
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
}

#[repr(C)]
struct ISteamRemoteStorage014VTable {
    file_write: unsafe extern "C" fn(this: *mut c_void, file: *const c_char, data: *const u8, len: c_int) -> bool,
    file_read: unsafe extern "C" fn(this: *mut c_void, file: *const c_char, data: *mut u8, len: c_int) -> c_int,
    _file_forget: *const c_void,
    file_delete: unsafe extern "C" fn(this: *mut c_void, file: *const c_char) -> bool,
    _4: *const c_void,
    _5: *const c_void,
    _6: *const c_void,
    _7: *const c_void,
    _8: *const c_void,
    _9: *const c_void,
    _file_exists: *const c_void,
    file_persisted: unsafe extern "C" fn(this: *mut c_void, file: *const c_char) -> bool,
    get_file_size: unsafe extern "C" fn(this: *mut c_void, file: *const c_char) -> c_int,
    get_file_timestamp: unsafe extern "C" fn(this: *mut c_void, file: *const c_char) -> i64,
    _get_sync_platforms: *const c_void,
    get_file_count: unsafe extern "C" fn(this: *mut c_void) -> c_int,
    get_file_name_and_size:
        unsafe extern "C" fn(this: *mut c_void, index: c_int, size_out: *mut c_int) -> *const c_char,
    get_quota: unsafe extern "C" fn(this: *mut c_void, total: *mut u64, avail: *mut u64) -> bool,
    is_cloud_enabled_for_account: unsafe extern "C" fn(this: *mut c_void) -> bool,
    is_cloud_enabled_for_app: unsafe extern "C" fn(this: *mut c_void) -> bool,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudFileItem {
    pub name: String,
    pub size: i32,
    pub timestamp: i64,
    pub persisted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudSnapshot {
    pub account_enabled: bool,
    pub app_enabled: bool,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub files: Vec<CloudFileItem>,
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
    ListCloud {
        app_id: u32,
    },
    DownloadCloud {
        app_id: u32,
        file_name: String,
        dest_path: String,
    },
    UploadCloud {
        app_id: u32,
        file_name: String,
        src_path: String,
    },
    DeleteCloud {
        app_id: u32,
        file_name: String,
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
        let typ = stat_val
            .get_ci("type")
            .or_else(|| stat_val.get_ci("type_int"))
            .and_then(|v| v.as_i32())
            .unwrap_or(0);
        // 4 = Achievements, 5 = GroupAchievements
        if typ != 4 && typ != 5 {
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

                let defs = read_schema_achievements(&sess.steam_dir, app_id);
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
        SteamOpRequest::ListCloud { app_id } => {
            let sess = SteamSession::open(app_id, custom_steam_dir)?;
            unsafe {
                let rs_ptr = (sess.client_vt.get_i_steam_remote_storage)(
                    sess.client_ptr,
                    sess.user,
                    sess.pipe,
                    CStr::from_bytes_with_nul(b"STEAMREMOTESTORAGE_INTERFACE_VERSION012\0")
                        .unwrap()
                        .as_ptr(),
                );
                if rs_ptr.is_null() {
                    return Err("获取 ISteamRemoteStorage 失败".to_string());
                }
                let vt = &**(rs_ptr as *const *const ISteamRemoteStorage014VTable);
                let account_enabled = (vt.is_cloud_enabled_for_account)(rs_ptr);
                let app_enabled = (vt.is_cloud_enabled_for_app)(rs_ptr);
                let mut total_bytes: u64 = 0;
                let mut available_bytes: u64 = 0;
                let _ = (vt.get_quota)(rs_ptr, &mut total_bytes, &mut available_bytes);
                let count = (vt.get_file_count)(rs_ptr).max(0);
                let mut files = Vec::with_capacity(count as usize);
                for i in 0..count {
                    let mut size: c_int = 0;
                    let name_ptr = (vt.get_file_name_and_size)(rs_ptr, i, &mut size);
                    if name_ptr.is_null() {
                        continue;
                    }
                    let name = CStr::from_ptr(name_ptr).to_string_lossy().into_owned();
                    let timestamp = (vt.get_file_timestamp)(rs_ptr, name_ptr);
                    let persisted = (vt.file_persisted)(rs_ptr, name_ptr);
                    files.push(CloudFileItem {
                        name,
                        size,
                        timestamp,
                        persisted,
                    });
                }
                files.sort_by(|a, b| a.name.cmp(&b.name));
                Ok(serde_json::to_value(CloudSnapshot {
                    account_enabled,
                    app_enabled,
                    total_bytes,
                    available_bytes,
                    files,
                })
                .unwrap())
            }
        }
        SteamOpRequest::DownloadCloud {
            app_id,
            file_name,
            dest_path,
        } => {
            let sess = SteamSession::open(app_id, custom_steam_dir)?;
            unsafe {
                let rs_ptr = (sess.client_vt.get_i_steam_remote_storage)(
                    sess.client_ptr,
                    sess.user,
                    sess.pipe,
                    CStr::from_bytes_with_nul(b"STEAMREMOTESTORAGE_INTERFACE_VERSION012\0")
                        .unwrap()
                        .as_ptr(),
                );
                if rs_ptr.is_null() {
                    return Err("获取 ISteamRemoteStorage 失败".to_string());
                }
                let vt = &**(rs_ptr as *const *const ISteamRemoteStorage014VTable);
                let c_name = CString::new(file_name.as_str()).map_err(|_| "文件名无效")?;
                let size = (vt.get_file_size)(rs_ptr, c_name.as_ptr());
                if size < 0 {
                    return Err("云端文件不存在或大小无效".to_string());
                }
                let mut buf = vec![0u8; size as usize];
                let read = if size > 0 {
                    (vt.file_read)(rs_ptr, c_name.as_ptr(), buf.as_mut_ptr(), size)
                } else {
                    0
                };
                if read < 0 {
                    return Err("读取云端文件失败".to_string());
                }
                buf.truncate(read as usize);
                let dest = PathBuf::from(&dest_path);
                if let Some(p) = dest.parent() {
                    fs::create_dir_all(p).map_err(|e| format!("创建导出目录失败: {e}"))?;
                }
                fs::write(&dest, &buf).map_err(|e| format!("写入导出文件失败: {e}"))?;
                Ok(serde_json::json!({ "saved_to": dest_path, "bytes": buf.len() }))
            }
        }
        SteamOpRequest::UploadCloud {
            app_id,
            file_name,
            src_path,
        } => {
            let bytes = fs::read(&src_path).map_err(|e| format!("读取本地文件失败: {e}"))?;
            let sess = SteamSession::open(app_id, custom_steam_dir)?;
            unsafe {
                let rs_ptr = (sess.client_vt.get_i_steam_remote_storage)(
                    sess.client_ptr,
                    sess.user,
                    sess.pipe,
                    CStr::from_bytes_with_nul(b"STEAMREMOTESTORAGE_INTERFACE_VERSION012\0")
                        .unwrap()
                        .as_ptr(),
                );
                if rs_ptr.is_null() {
                    return Err("获取 ISteamRemoteStorage 失败".to_string());
                }
                let vt = &**(rs_ptr as *const *const ISteamRemoteStorage014VTable);
                let c_name = CString::new(file_name.as_str()).map_err(|_| "云端文件名无效")?;
                let ok = (vt.file_write)(rs_ptr, c_name.as_ptr(), bytes.as_ptr(), bytes.len() as c_int);
                if !ok {
                    return Err("上传至 Steam 云存档失败（可能超过配额或云同步未开启）".to_string());
                }
                Ok(serde_json::json!({ "uploaded": file_name, "bytes": bytes.len() }))
            }
        }
        SteamOpRequest::DeleteCloud { app_id, file_name } => {
            let sess = SteamSession::open(app_id, custom_steam_dir)?;
            unsafe {
                let rs_ptr = (sess.client_vt.get_i_steam_remote_storage)(
                    sess.client_ptr,
                    sess.user,
                    sess.pipe,
                    CStr::from_bytes_with_nul(b"STEAMREMOTESTORAGE_INTERFACE_VERSION012\0")
                        .unwrap()
                        .as_ptr(),
                );
                if rs_ptr.is_null() {
                    return Err("获取 ISteamRemoteStorage 失败".to_string());
                }
                let vt = &**(rs_ptr as *const *const ISteamRemoteStorage014VTable);
                let c_name = CString::new(file_name.as_str()).map_err(|_| "文件名无效")?;
                if !(vt.file_delete)(rs_ptr, c_name.as_ptr()) {
                    return Err("删除云存档失败".to_string());
                }
                Ok(serde_json::json!({ "deleted": file_name }))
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

    let output = child
        .wait_with_output()
        .map_err(|e| format!("等待 Steam 操作完成失败: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let resp: SteamOpResponse = serde_json::from_str(stdout.trim()).map_err(|_| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        format!("Steam 子进程异常退出: {}", stderr.trim())
    })?;
    if !resp.ok {
        return Err(resp.error.unwrap_or_else(|| "Steam 操作失败".to_string()));
    }
    serde_json::from_value(resp.data).map_err(|e| format!("解析返回数据失败: {e}"))
}
