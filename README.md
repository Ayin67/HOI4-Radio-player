# Aero Music · 航迹频率（HOI4 音乐修复 + 全局音乐扫描）

本地优先的 Windows 音乐播放器发行项目：低至中饱和平面构成主义「印刷轨道」界面与原创航天线稿；本分支在 Aero Music 0.5.0 电脑端发行包基础上增加了 HOI4 音乐识别修复、原版音乐去除、误收录清理和全盘音乐扫描。

> **当前状态**：0.5.2 Windows x64 便携包/安装程序已构建并在真实 Windows 环境验证；仓库公开的是**发行说明 + 增量扩展源码**（`extension/`）。安装包与便携包作为 GitHub Releases 附件发布，不直接提交进 Git（单文件 >100 MB）。完整上游源码不在本仓库内。

## 0.5.2 更新内容

- **HOI4 音乐模组台**：按真实 `music` 目录、`.asset` 曲名/文件定义、`_songs.txt`/`soundtrack.txt` 站台曲序与 `.yml` 本地化识别；自动发现 Steam 游戏、创意工坊 `394360` 与本地/启动器内嵌 Mod。
- **不再误收游戏音效**：跳过 `sound/`、`sfx/`、`animations/`、`super_events/`、`menu/`、`steamui/sounds` 等；没有音乐目录的普通功能/图形/汉化 Mod 不产生曲目。
- **修复 HOI4 歌单**：Default Soundtrack 22 首、Classics 合并旧版经典 35 首、DLC/附赠原声分站识别；旧版相对路径解析错、全部显示缺失且点播报“没有可用音频”的问题解决。
- **去除原版音乐**：面板开关隐藏全部原版/DLC/附赠原声，只保留模组新增曲目；设置持久化，可取消。
- **清理曲库误收录**：对旧版整装 Steam/游戏目录误扫进普通曲库的音效/原版音乐，先自动备份 Aero SQLite，再只清理 Aero 自己的数据库记录并仅重新收录模组 `music` 目录；不删磁盘文件。
- **全局音乐扫描（0.5.2 新增）**：本机固定磁盘范围内查找真实音乐目录/文件，跳过系统/程序/缓存/游戏音效目录和过短音效；可分组试听，完全本地、只读、无上传。

详细图文步骤见 [docs/使用教程.md](docs/使用教程.md)。

## 发行文件（由维护者在 GitHub Releases 上传）

| 文件 | 大小 | SHA-256 |
|---|---:|---|
| `AeroMusic-0.5.2-win-x64-Setup.exe` | 154,895,978 B | `8ae9d6f5bdd20ae6226006405e9ef65e773e9fd4bfa7662ae63f32d962725b1d` |
| `AeroMusic-0.5.2-win-x64.zip` | 176,366,304 B | `90c199ec56cdb617e52afb38ab580ae0a04705b6856952ef945bcd50a57329e2` |

- 安装程序：Inno Setup 6.7.4，按当前用户安装，无需管理员权限；带开始菜单/桌面快捷方式与卸载程序；卸载默认保留用户数据与音乐。
- 运行版本：Aero Music **0.5.2**；Rust 后端 0.3.0；API 3.0；数据库 schema v4；Electron 45.8.1；Windows 10/11 x64。
- **未做 Authenticode 签名**；首次运行可能触发 Windows SmartScreen“未知发布者”，可点“更多信息 → 仍要运行”。校验 SHA-256 后使用。
- 便携包需完整解压后运行其中的 `AeroMusic.exe`。

## 仓库结构

```text
docs/使用教程.md                 用户教程（安装 / HOI4 修复 / 全局扫描 / FAQ）
extension/server/gateway.mjs    已注入发行包的本地网关（新增 /api/hoi4/* 与 /api/music/*）
extension/server/hoi4-engine.mjs       HOI4 原版/模组音乐解析（纯 Node 内置模块）
extension/server/global-engine.mjs     固定磁盘全局音乐发现与音效过滤
extension/renderer/hoi4-enhance.js      HOI4 音乐模组台界面（无框架注入）
extension/renderer/global-enhance.js    全局音乐扫描界面
extension/renderer/*.css                两个面板样式
```

`extension/` 是相对于 Aero Music 0.5.0 发行包 `resources/app.asar` 内 `server/`、`dist/` 的增量/覆盖文件；`gateway.mjs` 与渲染注入脚本可直接审阅。0.5.2 发行包由这些文件和原 0.5.0 电脑端运行时重新封装得到。通用 Electron/Rust 二进制不属于本仓库增量源码。

## 隐私与安全

- **不包含**：用户路径、曲库数据库、播放历史、曲名清单、截图、账号、Token、Cookie、密码、代码签名私钥、APK keystore。发行包仅含程序与公开教程。
- 所有 HOI4/全盘扫描在本机 Node/Electron 进程完成；网关只监听 `127.0.0.1`，保留 Host/Origin/Content-Type/Sec-Fetch-Site 校验；扫描结果只返回本机前端，无遥测/无上传。
- 播放与扫描对磁盘只读。唯一的删除操作是用户主动确认的“清理曲库误收录”，作用于 Aero 自己的 SQLite，且先备份；不会删除游戏、Mod 或任何音乐文件。
- 详细报告方式见 [SECURITY.md](SECURITY.md)。

## 已验证摘要

- 真实 Steam 安装（含 DLC/整合 DLC）+ 真实创意工坊环境：25 个音乐 Mod 的曲目数与参考 HOI4 播放器缓存逐项一致（2,913 首），另发现启动器目录内嵌音乐 Mod 4 首；原版/DLC 共 32 个歌单、244 首。音效目录命中 0。
- 在真实用户数据库的隔离副本上：10,729 → 2,916 首纯模组音乐，数据库 `integrity_check=ok`，自动备份生成，1 个异常文件安全跳过；原数据未被直接改动。
- 真实打包 Electron 经 CDP：勾选“去除原版音乐”后原版集合为 null、只剩 25 个 Mod 歌单；真实播放 UI 无控制台错误。
- 0.5.2 全局扫描在真实 Windows 固定磁盘约 1 秒检查 1,862 个目录，得到 3 个音乐文件夹/49 首，过滤 17 个过短音效；通过面板实际点播成功，无控制台错误。
- 以上数字随机器环境不同会变化；仅为验证记录，不包含任何用户曲名或绝对路径。

## 许可

本项目新增扩展源码采用 MIT，见 [LICENSE](LICENSE)。Electron 运行时、Chromium、原 Aero Music 0.5.0 程序及其依赖保留各自原始许可；再分发安装包请保留包内 `LICENSE`、`LICENSES.chromium.html` 与 `LICENSES.chromium.html` 等上游声明。
