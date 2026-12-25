# SteamQuick

基于 **Rust + Tauri v2** 从零打造的超轻量 Steam 本地实用工具（Windows x64 单文件绿色版，零外部 DLL、零运行时依赖）：

## 核心功能

1. **Steam 账号一键切换 + 桌面快捷方式直切**
   - 自动解析 `config/loginusers.vdf` 与本地头像缓存，支持备注与移除本地旧账号记录。
   - **平滑关闭 Steam**：切号前先执行 `steam.exe -shutdown` 等待最多 3.5 秒保护云存档同步，超时再兜底结束进程。
   - **桌面快捷方式（`.lnk`）**：自动把账号头像转为 `.ico`，双击走纯 CLI 无窗口路径（`--switch "<AccountName>"`），跳过 WebView2 瞬切。
2. **完整 Steam 游戏库（含未安装游戏）**
   - 原生解析 Steam 二进制 `appcache/appinfo.vdf`（V1/V2/V3 及分片）并结合 `ISteamApps008` 过滤出当前账号**全部已拥有游戏**，支持中文译名、仅已安装 / 仅云存档筛选、一键加入挂机与启动游戏。
   - **成就解锁 / 反解锁**：隔离短生命周期子进程直连 `steamclient64.dll`（`ISteamUserStats011`），自动识别受保护成就。
   - **Steam 云存档管理**：直连 `ISteamRemoteStorage`，支持查看配额、导出到本地、上传覆盖与删除云端文件。
   - **本地存档一键备份**：按 Steam `userdata` 与 `ufs.savefiles` 规则一键备份到 `%APPDATA%\SteamQuick\backups\`。
3. **挂时长 & 系统托盘后台常驻**
   - 直连 Steam 自带 `steamclient64.dll`（`SteamClient018`），每个挂机游戏独立无头子进程（~2–3 MB 内存），最多 32 个。
   - **关闭主窗口自动最小化到系统托盘**继续后台挂机；托盘右键支持**打开主窗口、快捷切换 Steam 账号、停止全部挂机、彻底退出**。
   - **单实例防多开**：重复打开时自动唤醒已有主窗口。

## 构建方法（无需 Node.js）

```powershell
cd src-tauri
cargo build --release
```

产物：`src-tauri/target/release/steam-quick.exe`（约 3.5 MB 单文件绿色版）。

## 致谢与参考

本项目使用 **Rust + Tauri v2** 从零独立实现，不包含任何第三方项目的原始源码或二进制文件。在设计与实现 Steam 本地交互细节时参考了以下优秀开源项目的公开实现思路：

- [BeyondDimension/SteamTools (Watt Toolkit)](https://github.com/BeyondDimension/SteamTools)（GPLv3）—— 参考了 Steam 切号流程、`appinfo.vdf` 二进制格式解析细节及本地存档路径规则。
- [gibbed/SteamAchievementManager (SAM)](https://github.com/gibbed/SteamAchievementManager)（zlib License）—— 参考了 Steam 客户端 `steamclient64.dll` 原生接口（`ISteamClient018` / `ISteamUserStats011` / `ISteamRemoteStorage`）与回调结构定义。

## 开源协议

本项目基于 **[GNU General Public License v3.0 (GPLv3)](./LICENSE)** 协议开源。
