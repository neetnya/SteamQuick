use crate::steam::{is_steam_running, resolve_steam_dir};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CStr, OsStr};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_IDLE_GAMES: usize = 32;

#[repr(C)]
struct ISteamClient018VTable {
    create_steam_pipe: unsafe extern "C" fn(this: *mut c_void) -> c_int,
    release_steam_pipe: unsafe extern "C" fn(this: *mut c_void, pipe: c_int) -> bool,
    connect_to_global_user: unsafe extern "C" fn(this: *mut c_void, pipe: c_int) -> c_int,
    _create_local_user: *const c_void,
    release_user: unsafe extern "C" fn(this: *mut c_void, pipe: c_int, user: c_int),
}

type CreateInterfaceFn =
    unsafe extern "C" fn(name: *const c_char, return_code: *mut c_int) -> *mut c_void;

/// Runs inside the headless child process (`SteamQuick.exe --idle <appid>`).
/// Connects directly to Steam's own `steamclient64.dll` with ~2-3 MB RAM and exits
/// cleanly the moment stdin reaches EOF (parent stops it or exits).
pub fn run_idle_worker(app_id: u32, custom_steam_dir: Option<&str>) -> i32 {
    if app_id == 0 {
        eprintln!("无效的 AppID: 0");
        return 1;
    }

    let Some(steam_dir) = resolve_steam_dir(custom_steam_dir) else {
        eprintln!("未找到 Steam 安装目录");
        return 1;
    };

    let dll_path = steam_dir.join("steamclient64.dll");
    if !dll_path.exists() {
        eprintln!("未找到 steamclient64.dll: {}", dll_path.display());
        return 1;
    }

    // Tell Steam which AppID this process represents
    std::env::set_var("SteamAppId", app_id.to_string());
    std::env::set_var("SteamGameId", app_id.to_string());

    unsafe {
        let wide_path: Vec<u16> = OsStr::new(&dll_path)
            .encode_wide()
            .chain(Some(0))
            .collect();
        let Ok(module) = LoadLibraryExW(
            PCWSTR(wide_path.as_ptr()),
            None,
            LOAD_WITH_ALTERED_SEARCH_PATH,
        ) else {
            eprintln!("加载 steamclient64.dll 失败");
            return 1;
        };

        let Some(proc_addr) = GetProcAddress(module, PCSTR(b"CreateInterface\0".as_ptr())) else {
            eprintln!("steamclient64.dll 缺少 CreateInterface 导出");
            return 1;
        };
        let create_interface: CreateInterfaceFn = std::mem::transmute(proc_addr);

        let iface_name = CStr::from_bytes_with_nul(b"SteamClient018\0").unwrap();
        let client_ptr = create_interface(iface_name.as_ptr(), std::ptr::null_mut());
        if client_ptr.is_null() {
            eprintln!("创建 SteamClient018 接口失败");
            return 1;
        }

        let vtable_ptr = *(client_ptr as *const *const ISteamClient018VTable);
        if vtable_ptr.is_null() {
            eprintln!("SteamClient018 vtable 为空");
            return 1;
        }
        let vtable = &*vtable_ptr;

        let pipe = (vtable.create_steam_pipe)(client_ptr);
        if pipe == 0 {
            eprintln!("CreateSteamPipe 失败（请确认 Steam 客户端已启动）");
            return 1;
        }

        let user = (vtable.connect_to_global_user)(client_ptr, pipe);
        if user == 0 {
            let _ = (vtable.release_steam_pipe)(client_ptr, pipe);
            eprintln!("ConnectToGlobalUser 失败（请确认 Steam 已登录且当前账号拥有该游戏）");
            return 1;
        }

        // Notify parent GUI that Steam accepted the idle session
        println!("READY");
        let _ = std::io::stdout().flush();

        // Wait until parent closes stdin OR Steam client exits
        let (eof_tx, eof_rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            let mut stdin = std::io::stdin();
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            let _ = eof_tx.send(());
        });

        loop {
            match eof_rx.recv_timeout(Duration::from_secs(5)) {
                Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !is_steam_running() {
                        break;
                    }
                }
            }
        }

        // Graceful Steam pipe cleanup
        (vtable.release_user)(client_ptr, pipe, user);
        let _ = (vtable.release_steam_pipe)(client_ptr, pipe);
    }

    0
}

pub struct RunningIdle {
    child: Child,
    stdin: Option<ChildStdin>,
    started_at: u64,
    name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunningIdleInfo {
    pub app_id: u32,
    pub name: String,
    pub started_at: u64,
}

#[derive(Default)]
pub struct IdleManager {
    running: HashMap<u32, RunningIdle>,
    starting: HashSet<u32>,
    generation: u64,
}

impl IdleManager {
    pub fn prune_exited(&mut self) {
        self.running
            .retain(|_, entry| matches!(entry.child.try_wait(), Ok(None)));
    }

    pub fn list_running(&mut self) -> Vec<RunningIdleInfo> {
        self.prune_exited();
        let mut list: Vec<_> = self
            .running
            .iter()
            .map(|(&app_id, entry)| RunningIdleInfo {
                app_id,
                name: entry.name.clone(),
                started_at: entry.started_at,
            })
            .collect();
        list.sort_by_key(|x| x.started_at);
        list
    }

    /// Validates limits and reserves `app_id` without holding the lock during process startup.
    /// Returns `Ok(Some(generation))` if the caller should spawn the worker, or `Ok(None)` if already running/starting.
    pub fn prepare_start(&mut self, app_id: u32) -> Result<Option<u64>, String> {
        self.prune_exited();
        if self.running.contains_key(&app_id) || self.starting.contains(&app_id) {
            return Ok(None);
        }
        if !is_steam_running() {
            return Err("Steam 未运行，请先启动并登录 Steam 客户端".to_string());
        }
        if self.running.len() + self.starting.len() >= MAX_IDLE_GAMES {
            return Err(format!("同时挂机游戏数量已达 Steam 上限（{MAX_IDLE_GAMES} 个）"));
        }
        self.starting.insert(app_id);
        Ok(Some(self.generation))
    }

    /// Commits a spawned idle process; returns `Some(entry)` to terminate outside the lock if `stop_all` raced.
    pub fn finish_start(
        &mut self,
        app_id: u32,
        gen: u64,
        res: Result<RunningIdle, String>,
    ) -> Result<Option<RunningIdle>, String> {
        self.starting.remove(&app_id);
        match res {
            Ok(entry) => {
                if self.generation != gen {
                    return Ok(Some(entry));
                }
                self.running.insert(app_id, entry);
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }

    pub fn detach(&mut self, app_id: u32) -> Option<RunningIdle> {
        self.running.remove(&app_id)
    }

    pub fn detach_all(&mut self) -> Vec<RunningIdle> {
        self.generation = self.generation.wrapping_add(1);
        self.running.drain().map(|(_, v)| v).collect()
    }

    pub fn stop_all(&mut self) {
        let entries = self.detach_all();
        terminate_entries(entries);
    }
}

/// Spawns a headless `--idle` child process and waits for `READY` without holding any mutex.
pub fn spawn_idle_process(
    app_id: u32,
    name: String,
    steam_dir: Option<&str>,
) -> Result<RunningIdle, String> {
    let exe = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败: {e}"))?;
    let mut cmd = Command::new(exe);
    cmd.arg("--idle").arg(app_id.to_string());
    if let Some(dir) = steam_dir {
        if !dir.trim().is_empty() {
            cmd.arg("--steam-dir").arg(dir);
        }
    }
    cmd.creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("启动挂机子进程失败: {e}"))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let (tx, rx) = mpsc::channel::<bool>();
    if let Some(out) = stdout {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(out);
            let mut line = String::new();
            let mut ready = false;
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if line.trim() == "READY" {
                            ready = true;
                            break;
                        }
                    }
                }
            }
            let _ = tx.send(ready);
        });
    } else {
        let _ = tx.send(false);
    }

    let ready = rx.recv_timeout(Duration::from_secs(6)).unwrap_or(false);

    if !ready {
        drop(stdin);
        let _ = child.kill();
        let _ = child.wait();
        let mut err_msg = String::new();
        if let Some(mut err) = stderr {
            let _ = err.read_to_string(&mut err_msg);
        }
        let detail = err_msg.trim();
        return Err(if detail.is_empty() {
            format!("初始化 AppID {app_id} 挂机失败，请确认 Steam 已登录")
        } else {
            detail.to_string()
        });
    }

    let started_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    Ok(RunningIdle {
        child,
        stdin,
        started_at,
        name,
    })
}

/// Gracefully closes stdin on all entries in parallel, waits up to 750ms total, then kills stragglers.
pub fn terminate_entries(mut entries: Vec<RunningIdle>) {
    if entries.is_empty() {
        return;
    }
    for entry in &mut entries {
        drop(entry.stdin.take());
    }
    for _ in 0..15 {
        entries.retain_mut(|e| !matches!(e.child.try_wait(), Ok(Some(_))));
        if entries.is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    for mut entry in entries {
        let _ = entry.child.kill();
        let _ = entry.child.wait();
    }
}

impl Drop for IdleManager {
    fn drop(&mut self) {
        self.stop_all();
    }
}
