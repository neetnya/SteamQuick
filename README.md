# SteamQuick

基于 **Rust + Tauri v2** 从零打造的超轻量 Steam 本地实用工具（Windows x64 单文件绿色版，约 3.5 MB，零外部 DLL、零运行时依赖，所有数据便携存放在 `exe` 同目录 `data\` 下）。

## 核心功能

1. **Steam 账号一键切换 + 桌面快捷方式直切**
   - 自动解析 Steam `config/loginusers.vdf` 与本地头像缓存，采用 Windows 11 浅色 Fluent 卡片式界面。
   - **双击卡片平滑切号**：切号前先执行 `steam.exe -shutdown` 等待最多 3.5 秒保护云存档同步，超时再兜底结束进程。
   - **右键卡片操作**：支持发送到桌面快捷方式（`.lnk`，自动将账号头像转为 `.ico`，双击走纯 CLI 无窗口路径 `--switch "<AccountName>"` 免开主程序瞬切）、编辑备注、删除本地旧账号记录。
2. **完整 Steam 游戏库（含未安装游戏）**
   - 原生解析 Steam 二进制 `appcache/appinfo.vdf`（V1/V2/V3 及分片）并结合 `ISteamApps008` 过滤出当前账号**全部已拥有游戏**，支持搜索与「全部 / 已安装」分段筛选。
   - 优先读取 Steam 本地 `librarycache` 竖版封面，并支持官方 CDN 兜底显示；卡片底部简洁标示本地就绪状态与云存档图标。
   - **双击已安装游戏直接启动，右键卡片支持**：
     - 加入挂机列表
     - **成就管理（解锁 / 反解锁）**：隔离短生命周期子进程直连 `steamclient64.dll`（`ISteamUserStats011`），自动识别受保护成就。
     - **Steam 云存档管理**：直连 `ISteamRemoteStorage012`，支持查看配额、导出到本地、上传覆盖与删除云端文件。
     - **本地存档一键备份**：按 Steam `userdata` 与 `ufs.savefiles` 规则备份到 `data\backups\`。
     - 打开游戏安装目录。
3. **挂时长 & 系统托盘后台常驻**
   - 从游戏库右键加入挂机列表，卡片式展示实时挂机计时，支持单卡启停与一键全部开始 / 停止。
   - 直连 Steam 自带 `steamclient64.dll`（`SteamClient018`），每个挂机游戏独立无头子进程（约 2–3 MB 内存），最多同时挂 32 款。
   - **关闭主窗口自动最小化到系统托盘**继续后台挂机；托盘右键支持打开主窗口、快捷切换 Steam 账号、停止全部挂机与彻底退出。
   - **单实例防多开 & 切回前台自动刷新状态**。

## 便携数据目录

程序不向 `%APPDATA%` 写入配置，所有运行数据均存放在 `steam-quick.exe` 同级 `data\` 目录中：

- `data\config.json`：Steam 路径、账号备注与挂机列表
- `data\icons\`：桌面快捷方式生成的账号 `.ico` 图标
- `data\backups\`：本地游戏存档备份
- `data\cloud_exports\`：导出的 Steam 云存档文件

## 构建方法（无需 Node.js）

需要安装 Rust（`x86_64-pc-windows-msvc` 工具链）：

```powershell
cd src-tauri
cargo build --release
```

产物位于 `src-tauri/target/release/steam-quick.exe`。

## 致谢与参考

本项目使用 **Rust + Tauri v2** 从零独立实现，不包含任何第三方项目的原始源码或二进制文件。在设计与实现 Steam 本地交互细节时参考了以下开源项目的公开实现思路：

- [BeyondDimension/SteamTools (Watt Toolkit)](https://github.com/BeyondDimension/SteamTools)（GPLv3）—— 参考了 Steam 切号流程、`appinfo.vdf` 二进制格式解析细节及本地存档路径规则。
- [gibbed/SteamAchievementManager (SAM)](https://github.com/gibbed/SteamAchievementManager)（zlib License）—— 参考了 Steam 客户端 `steamclient64.dll` 原生接口（`ISteamClient018` / `ISteamUserStats011` / `ISteamRemoteStorage012`）与回调结构定义。

## 开源协议

本项目基于 **[GNU General Public License v3.0 (GPLv3)](./LICENSE)** 协议开源。
