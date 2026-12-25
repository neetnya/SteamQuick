use crate::config::icons_dir;
use crate::steam::find_avatar_path;
use image::imageops::FilterType;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::{Interface, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT};

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn sanitize_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if matches!(
            ch,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\0'..='\x1f'
        ) {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim().trim_matches('.');
    if trimmed.is_empty() {
        "SteamAccount".to_string()
    } else {
        trimmed.to_string()
    }
}

fn get_desktop_dir() -> Result<PathBuf, String> {
    unsafe {
        let pwstr = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None)
            .map_err(|e| format!("无法获取桌面路径: {e}"))?;
        let s = pwstr
            .to_string()
            .map_err(|e| format!("桌面路径解码失败: {e}"))?;
        CoTaskMemFree(Some(pwstr.as_ptr() as *const _));
        Ok(PathBuf::from(s))
    }
}

fn generate_avatar_ico(steam_dir: &Path, steam_id: &str, account_name: &str) -> Option<PathBuf> {
    let avatar_path = find_avatar_path(steam_dir, steam_id)?;
    let img = image::open(&avatar_path).ok()?;
    let resized = img.resize_exact(128, 128, FilterType::Lanczos3);
    let ico_name = format!("{}.ico", sanitize_filename(account_name));
    let ico_path = icons_dir().join(ico_name);
    resized
        .save_with_format(&ico_path, image::ImageFormat::Ico)
        .ok()?;
    Some(ico_path)
}

pub fn create_desktop_switch_shortcut(
    steam_dir: &Path,
    steam_id: &str,
    account_name: &str,
    display_name: &str,
) -> Result<String, String> {
    let exe_path = std::env::current_exe().map_err(|e| format!("获取当前程序路径失败: {e}"))?;
    let desktop = get_desktop_dir()?;
    let label = sanitize_filename(display_name);
    let lnk_path = desktop.join(format!("Steam - {label}.lnk"));

    let icon_path = generate_avatar_ico(steam_dir, steam_id, account_name).unwrap_or_else(|| exe_path.clone());

    let args = format!("--switch \"{}\"", account_name.replace('"', "\\\""));
    let desc = format!("一键切换 Steam 账号: {display_name} ({account_name})");
    let work_dir = exe_path
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = hr.is_ok();

        let result: Result<(), String> = (|| {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("创建 ShellLink COM 对象失败: {e}"))?;

            let target_w = to_wide(&exe_path.to_string_lossy());
            let args_w = to_wide(&args);
            let desc_w = to_wide(&desc);
            let work_w = to_wide(&work_dir);
            let icon_w = to_wide(&icon_path.to_string_lossy());
            let lnk_w = to_wide(&lnk_path.to_string_lossy());

            link.SetPath(PCWSTR(target_w.as_ptr()))
                .map_err(|e| format!("设置快捷方式路径失败: {e}"))?;
            link.SetArguments(PCWSTR(args_w.as_ptr()))
                .map_err(|e| format!("设置快捷方式参数失败: {e}"))?;
            link.SetDescription(PCWSTR(desc_w.as_ptr()))
                .map_err(|e| format!("设置快捷方式描述失败: {e}"))?;
            if !work_dir.is_empty() {
                let _ = link.SetWorkingDirectory(PCWSTR(work_w.as_ptr()));
            }
            let _ = link.SetIconLocation(PCWSTR(icon_w.as_ptr()), 0);

            let persist: IPersistFile = link
                .cast()
                .map_err(|e| format!("获取 IPersistFile 接口失败: {e}"))?;
            persist
                .Save(PCWSTR(lnk_w.as_ptr()), true)
                .map_err(|e| format!("保存桌面快捷方式失败: {e}"))?;
            Ok(())
        })();

        if should_uninit {
            CoUninitialize();
        }
        result?;
    }

    Ok(lnk_path.to_string_lossy().to_string())
}
