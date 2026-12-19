# Aero Music — 后端发布包（Round 3，版本 0.3.0）

本包是 **后端发布构建**：可直接运行的 Windows x64 便携包（无需 Rust、Python、.NET、ffmpeg 或任何开发工具）。
它供第 4–5 轮前端集成测试使用；第 5 轮会在此后端之上合入桌面/移动前端并产出最终安装包。

## 包内容

| 路径 | 说明 |
|---|---|
| `bin/aero-daemon.exe` | 权威后端守护进程（stdio JSONL / TCP loopback+token）。内嵌应用名、原创图标与 0.3.0 版本资源；已 `strip` 符号。 |
| `bin/aero.exe` | 命令行客户端：`aero --help`；首次使用自动后台拉起 daemon，经 `runtime.json` 发现端口与临时 token。 |
| `lib/aero_mobile_core.dll` + `include/aero_mobile.h` | 跨端共享的**离线移动核心库**（Windows 主机 CDylib/头文件用于集成/FFI 验证）。Android/iOS 由同一份 Rust 源码用各自 NDK/Xcode 工具链构建，本轮环境无移动工具链，未在真机验证。 |
| `docs/API_CONTRACT.md` | v3 完整协议契约（v1 向后兼容 + 第 2/3 轮增量）。 |
| `docs/SOURCE_MATRIX.md` | 来源能力与验证边界矩阵（真实能力/限制/合规声明）。 |
| `docs/THIRD_PARTY_LICENSES.md`、`LICENSE` | 第三方依赖许可证与安全登记、Aero 自身 MIT 许可。 |
| `scripts/install-backend.ps1`、`scripts/uninstall-backend.ps1` | 可选安装/卸载助手（只操作应用自身目录）。 |
| `VERSION.json`、`SHA256SUMS.txt` | 构建清单与产物 SHA-256。 |

系统要求：Windows 10/11 x64。音频输出使用 WASAPI **共享模式**（不独占设备）；没有可用输出设备时服务仍可打开，播放请求返回 `audio_device_unavailable`。
本包**未做代码签名**（无签名证书）：从网络分发后首次运行可能触发 Windows SmartScreen，请核对 `SHA256SUMS.txt` 与发布记录；不要绕过系统安全策略。

## 安装 / 启动

- **便携使用**：解压后直接运行 `bin\aero.exe --help`。默认数据目录 `%LOCALAPPDATA%\AeroMusic\data`，可用 `--data-dir <dir>` 或环境变量 `AERO_DATA_DIR` 覆盖（所有数据都在应用私有目录，绝不改写你的音乐文件）。
- **可选安装**：`powershell -ExecutionPolicy Bypass -File scripts\install-backend.ps1`（`-AddToPath` 才修改当前用户 PATH）。安装到 `%LOCALAPPDATA%\AeroMusic\app`，保留已有用户数据；升级 = 对新包再次运行同一脚本（旧程序目录被替换，`data` 不动）。
- 直接体验：

```powershell
$aero = ".\bin\aero.exe"
& $aero scan D:\Music
& $aero search 星尘 --json
& $aero raw sources.catalog '{}'
& $aero raw search.aggregate '{"query":"love","limit":5,"sources":["audius","deezer","itunes"]}'
& $aero daemon stop
```

前端通过 TCP `127.0.0.1:端口`（见 `runtime.json`）或 stdio JSONL 调用 `docs/API_CONTRACT.md` 的 v3 方法；`app.getCapabilities` 为能力探测的唯一入口（`online.*`、`data.*`、`search.snapshot` 等）。

## 在线来源、隐私与离线模式

- 内置来源：`navidrome`（用户自己的 Navidrome/OpenSubsonic 服务器，官方 Subsonic API 加盐 MD5 令牌）、`audius`（官方公开 API，完整曲目）、`deezer`（公开 API，官方约 30 秒预览）、`itunes`（官方 Search API，官方约 30 秒 AAC 预览）、`archive`（Internet Archive 公开音频）；歌词来自 LRCLIB。匿名来源**不登录、不冒充账号**；付费/需 OAuth 注册的完整曲库未启用，详见来源矩阵。
- 凭据：账号密码只写入 **Windows 凭据管理器**（`AeroMusic.source.<来源>.<账号>`），SQLite/配置/日志/事件/导出包均不含密钥。`source.logout` 立即删除对应凭据。演示账号仅用于验证，发布包不含任何账号。
- 默认不上传本地曲库或听歌历史；外发仅限你主动触发的搜索关键词、所选曲目的解析/下载与封面/歌词请求。`sources.config.set {"onlineEnabled":false}` **一键关闭全部外发**（纯离线模式），本地搜索/扫描/播放完全不受影响。`sources.activity` 列出所有外发请求（操作、主机、结果、耗时、字节数，永不记录令牌/URL 查询串）。`AERO_OFFLINE=1` 环境变量可强制离线。
- 在线曲目播放流程：解析音频地址 → 下载到有界应用缓存 `<dataDir>\cache\remote`（默认上限 256 MiB，LRU 淘汰，已缓存内容复用）→ 交给同一 WASAPI 共享模式引擎真实解码播放。地址被拒绝/过期时自动重新解析并重试（最多 2 次刷新），失败如实报告 `stream_url_expired`，不拖垮本地播放。不是边下边播的渐进流；需等待所选曲目下载完成。

## 数据目录、备份、迁移、导出/导入

`<dataDir>` 内容：`aero.sqlite`（WAL，schema v4）、`search.snapshot`（版本化 CRC32 校验热索引快照，可删可重建）、`backups/`（校验和清单 + sqlite 备份）、`cache/covers`、`cache/remote`、`runtime.json`（仅 TCP daemon 运行时存在，退出删除）。

- **自动备份**：旧库升级到新 schema 前自动在线备份到 `backups/pre-migration-*.sqlite`，失败自动回滚；全新空库不产生无意义备份。
- **备份/恢复**：`data.backup {"label":"..."}`、`data.listBackups`、`data.restore {"backupId":"..."}`（运行中在线恢复并重建内存状态/索引，返回 `restartRequired:false`）；恢复前先校验 SHA-256 与完整性并保存 `pre-restore-*` 安全副本。`data.integrityCheck` 检查完整性与外键。
- **损坏恢复（无需能打开数据库）**：`bin\aero.exe --data-dir <dataDir> recover`（选最新通过校验的备份恢复）、`restore <backupId>`、`backups`、`integrity`。这些命令不自动启动 daemon；如 daemon 在运行请先 `aero daemon stop`。
- **导出/导入**：`data.export {"path":"D:\\backup-aero.json"}`（或省略 path 直接返回 `aero-backup` v1 JSON）导出设置/歌单/收藏/历史/统计/智能歌单/保存搜索；`data.import {"path":"...","mode":"merge"|"replace","dryRun":true|false}`。导入全部在单事务内校验，不创建虚假可播放曲目；同名曲目按文件路径再按元数据匹配；merge 幂等并保留本地独有数据；凭据永不进入导出包。恢复/导入后热索引与快照自动重建。
- 热索引快照绑定 `libraryRevision:schemaVersion`：快照缺失、损坏或过期时自动从 SQLite 重建并原子重写（诚实耗时，一次性），不会阻塞正确性。

## 缓存清理与卸载

- 清理缓存（不影响歌单/收藏/历史/账号）：`aero cache clear`（封面缓存）、`aero raw search.cache.clear '{}'`、`aero raw remote.cache.clear '{}'`。`cache.stats` / `remote.cache.stats` / `search.cache.stats` 报告有界容量与命中。
- 卸载：`powershell -ExecutionPolicy Bypass -File scripts\uninstall-backend.ps1`（可选 `-KeepUserData` 只删程序保留数据；`-InstallDir` / `-DataDir` 可覆盖目录）。卸载只删除安装目录及**明确列举的 Aero 自有数据文件**（数据库、快照、备份、缓存、runtime、日志）；不读取/不跟随库内音乐路径，**绝不删除用户音乐、歌单导出文件或任何个人文件**。卸载前会尽力调用 `source.logoutAll` 清除 OS 凭据库中的应用账号，然后优雅停止 daemon。

## 验证摘要（Round 3，release 构建；详见交接单）

- 真实来源全链路：Navidrome 公共演示服（`demo.navidrome.org`）加盐令牌登录 → 搜索 → 6,556,160 B MP3 真实下载 → WASAPI 共享输出时钟推进；同时实测 Audius 完整曲目、Deezer 预览、iTunes AAC 预览、Internet Archive 音频、LRCLIB 同步歌词与封面代理。测试结束登出并删除凭据。
- 性能：50k 热搜索/20 万搜索、真实服务冷启动首搜、在线重复查询缓存命中、增量扫描、后端启动、静止空闲 CPU/内存见交接单与原始证据；未达标项不会写入“通过”。
- 未签名、未在真实 Android/iOS 设备验证、未接入付费 OAuth 来源等在交接单“已知限制”中列明。
