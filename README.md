# Steel Echo · 钢铁回响（Aero Music）0.5.5

> **0.5.5：** 电台曲目支持逐首点击播放；HOI4/全局扫描结果持久化缓存（24h，手动重扫强制刷新）；主曲库默认仅列可用曲目并过滤已消失文件。


> **0.5.4（当前）：原生整合。** HOI4 音乐电台与全局扫描现在是 React RadioHub.tsx / NativeMusic.tsx 与正式网关路由，直接并入左侧「电台」导航；发布包只有一个前端入口，不再加载 hoi4-enhance.js / global-enhance.js 悬浮补丁。完整源码位于本压缩包。


本地优先的 Windows 音乐播放器。界面为平面构成主义「印刷轨道」风格，Rust 音频后端，支持 HOI4 音乐模组识别、去除原版音乐、误收录清理、全盘音乐扫描，以及 **0.5.3 新增的按媒体角色分类曲库**。

> 项目名称为 **Steel Echo / 钢铁回响**；应用内及安装包暂时仍显示原名 Aero Music（仅项目更名，不改应用品牌）。

## 0.5.3：曲库真正区分四类音频

之前的版本只清了误收录并加了 HOI4 面板，主曲库没有分类字段 — 这是一个未修到位的问题。0.5.3 从恢复后的完整源码重新构建：

| `mediaKind` | 界面标签 | 判定要点 |
|---|---|---|
| `radio_music` | 电台音乐 | HOI4 原版/DLC/附赠原声、创意工坊与本地模组的 `music/` 电台歌曲 |
| `mod_sfx` | 模组音效 | 模组 `sound/`、`sfx/`、超事件提示音 `Super_Events/`、枪炮声等 |
| `vanilla_sfx` | 游戏原版音效 | 游戏原版音效、Steam/启动器提示音等平台音频 |
| `personal_music` | 个人音乐 | 未归入上述游戏资源的个人音频 |

- 数据库迁移 **v5** 为 `tracks` 新增 `media_kind` 并回填旧曲库；新扫描在写入时分类。
- `library.listTracks.filter.mediaKind` 在 SQL 层真实过滤并正确分页；`library.getStats` 返回 `mediaKinds` 计数。
- 主曲库「歌曲」页新增分类筛选按钮，每行显示类型标签，曲目信息中显示归类依据。
- 在真实用户曲库的隔离副本上（10,777 行）：电台音乐 3,195、模组音效 2,411、游戏原版音效 5,122、个人音乐 49；界面实测点击「模组音效」只显示 2,411 行且无前端错误。
- 这是基于路径与角色规则的可审计启发式，不是听感模型；遇到特殊命名的 Mod 可在 `crates/aero-core/src/models.rs::classify_media_kind` 扩展规则。

### 0.5.2 原有能力

HOI4 音乐模组台按真实 `.asset` / `_songs.txt` / `soundtrack.txt` 解析；去除原版音乐开关；清理误收录（先备份 SQLite、只改 Aero 自己的数据库、不删磁盘文件）；全盘音乐扫描（只读、本机、不上传）。

## 下载（GitHub Releases）

- `AeroMusic-0.5.3-win-x64-Setup.exe` — 154,779,063 B  
  SHA-256 `61e5506891aa1919a8d582d9ceb3a4bf87d73c228716ea55a0e976c7e764b4b0`
- `AeroMusic-0.5.3-win-x64.zip` — 176,245,353 B  
  SHA-256 `d128d00a192ec2202842ec37141e9648ea862974f58fbdb9f46e4b5d4cc3aea3`

安装包未做 Authenticode 签名，SmartScreen 提示时选择「更多信息 → 仍要运行」。使用教程见 [docs/使用教程.md](docs/使用教程.md)。

## 源码结构

```text
crates/                Rust workspace：core / store / scanner / search / audio / dsp / service / daemon / cli 等
frontend/              React + Vite + TypeScript 界面与 Electron 桌面壳
migrations in crates/aero-store/migrations/   数据库 schema v1–v5
extension/             0.5.1–0.5.2 期间加入的 HOI4 / 全局扫描增量源码（已整合进 0.5.3 构建）
packaging/, scripts/, tools/    构建、测试与发行辅助
```

构建（Windows + Rust 工具链；前端需要 Node）：

```powershell
cd frontend
npm install
npx vite build
cd ..
pwsh -File scripts/cargo.ps1 "build --release -p aero-daemon --offline"
```

原生二进制是 Electron + Rust，不含完整本仓库前端源码的开发启动说明；发行包由 Rust daemon、Vite `dist`、网关与 Electron 壳装入 `resources/app.asar` / `resources/aero-daemon.exe` 构成。

## 隐私与安全

- 仓库不含用户路径、曲库/历史、截图、Token、Cookie、密码、签名私钥或 Android keystore；内部审计/交接文档与构建产物未纳入。
- 网关只监听 `127.0.0.1` 并校验 Host/Origin/Content-Type/Fetch Metadata。
- 扫描与播放对磁盘只读；唯一删除路径是用户主动确认的「清理曲库误收录」，只清理 Aero 自己的 SQLite 且先备份。
- 分类完全本地执行，无遥测、无上传。

## 许可

新增扩展与修复源码采用 MIT。Electron/Chromium 及原 Aero Music 0.5.0 运行时保留上游各自许可。详见 [LICENSE](LICENSE)、[SECURITY.md](SECURITY.md)。
