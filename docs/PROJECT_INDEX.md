D:\dsh\aero-music-player

# Aero Music — 项目索引（PROJECT_INDEX）

> 首行锚点：**`D:\dsh\aero-music-player`**（全局唯一项目根目录；后续第 4–7 轮直接读写此路径，不扫盘、不猜测）。
> 当前轮次：**第 7 轮 · 评审 2｜新鲜独立终审与最终裁定（未通过/尚未收敛）** · 里程碑标签 `round-7-final`（历史 `round-1`…`round-6`）。**最终权威入口：[`docs/最终验收审计报告.md`](最终验收审计报告.md) · [`docs/handoff/round-7.md`](handoff/round-7.md) · [`docs/audit/issues-ledger.md`](audit/issues-ledger.md) §五。** 下方 §0A 起的第5轮摘要及更早条目为历史基线，其中“最终候选”哈希/无视觉读图等口径已被第7轮重建与263张真实读图证据取代；最新最终zip SHA-256 `56d272bb3ceb29609ab615d87f3e7846e9f8d8c9fefa8ce1f3d534be615262db`。
> 当前契约：**[`docs/contracts/api-contract-v3.md`](contracts/api-contract-v3.md)**（`apiVersion="3.0"`, `appVersion="0.3.0"`, 协议 `"1"`, schema **v4**；[`api-contract.md`](contracts/api-contract.md) 同步为 v3；v1 基线归档 [`api-contract-v1-frozen.md`](contracts/api-contract-v1-frozen.md)，v2 增量 [`api-contract-v2-delta.md`](contracts/api-contract-v2-delta.md) 仍有效）。Rust 后端本轮未修改。

## 0A. 第 5 轮交付摘要（当前 · 发布候选 0.5.0）

- **最终发布候选包**：`dist/desktop/AeroMusic-0.5.0-win-x64.zip`（gitignored 构建产物，166.73 MiB / 174,811,547 B；解压 378.1 MiB）· **SHA-256 `308e8d56a6ad5dc9a480f8d65b0d3a7c9f9aaf0bad137c99fad2f8f6fd7ab1a7`** · `dist/desktop/VERSION.json`、`.sha256`。`AeroMusic.exe` `b7b4c9a6…`、`resources/app.asar` 7,190,304 B `64d6a8dc…`、`resources/aero-daemon.exe` `3d2cb493…`（与 Round 3 后端逐字节一致）。Electron 45.8.1；前端 0.5.0；后端 0.3.0/api3.0。规范便携包，**未签名、无 NSIS/MSI**。
- **清洁安装实跑**：最终 zip 解压到全新 `.tmp/round5/clean-install`，新数据目录/新 profile 启动真实 `AeroMusic.exe` → 严格 CSP 无警告、新引导/新图标/离线三字体通过 → 真实扫描 17 首合成评审曲到新 SQLite → 真实 WASAPI 播放时钟推进 → 打包版真实 FFT 信标 LIVE 23 带 → SW 注册 → 优雅退出 gateway 关闭。`docs/evidence/round5/package-install.json` **17/17 checks true**，包内无 node_modules/src/tests/.tmp/SQLite/音乐夹具/凭据。
- **视觉精品化**：新原创应用图标源 `docs/design/aero-app-icon.svg` → `assets/aero.ico`（16–256 多尺寸替换旧图标）+ PWA 192/512/180 + favicon；刊号 VOL.05/ISSUE 005/MODEL R5。原创四航天线稿 `frontend/src/components/LineArt.tsx`（统一 320×200 网格）：斯普特尼克→Now Playing/加载/专注场景；旅行者号→电台金唱片；东方红一号→调谐盘/晨间；卡西尼→睡眠谢幕/夜间。新样式层 `src/styles/round5.css` 保持印刷色/硬边/零模糊/无玻璃无霓虹；新增海报三色全部 AA。
- **巧思共 12 项 = 旧 7 项全部保留打磨 + 新 5 项**：⑧ 真实输出 FFT「信号信标」32 对数频带（可关闭；暂停/不可见/减少动态/低电量自动停并释放后端 FFT；sendBeacon 硬刷新释放）；⑨ 曲库「轨道图」真实艺人星盘（悬停档案、点击/Enter 即播、方向键/Home/End roving focus、同频电台）；⑩ 时段场景晨间广播/深空专注/夜间谢幕（真实主题电台+主题+强调色+音量+夜间真实谢幕定时；按本地时间只推荐不自动；顶栏 chip 一键退出还原快照；切场景保留原快照）；⑪ `/archive` 聆听周刊（真实 `history.list` 本地周聚合、三套构成主义印刷配色、自包含 SVG + 2400×3000 PNG、空周如实安静）；⑫ 曲库「标签勘误」`tags.editPreview/Apply/Undo/History`（真实改前改后清样→应用库→撤销；不改音频文件）。矩阵与逐项测试见 `docs/handoff/round-5.md §4`。
- **测试**：单元 **15/15**（旧5+新10）；真实 UI 回归 `smoke.mjs` **13/13**（修正 Round4 有状态断言后）；新功能真实集成 `tests/round5.mjs` **18/18**，均 0 console error；打包检查 17/17；真实截图 **65 张**（`docs/evidence/round5/screenshots`，含最终包经 CDP 实拍 `p01–p03`），`screenshots-manifest.json`；`docs/evidence/round5/exports/` 样例 SVG/PNG；两轮以上真实截图评审 `docs/evidence/round5/visual-review.md`（M4/Pro 不可用，全部由主智能体 `deepseek-v4.1-flash` 亲自查验并如实记录）。
- **性能收口（最终构建/包，详见 `docs/evidence/round5/benchmark.md`）**：真实 50k 服务库（`.tmp/r3-50k`，快照 loadedFromSnapshot，59,621 docs）热搜索真实输入→首帧 **p50 24.1 / p95 43.4 / p99 44.9 ms**，完整稳定 **p95 75.7 ms**；全新上下文冷首搜 **58.2 ms**；快输 0 个 >50 ms longtask；50k 虚拟滚动 **60 fps**；网关 RPC p95 27.531 ms。打包应用热启可交互 **p95 955.0 ms**、冷首启 **p95 957.0 ms**。空闲整棵打包进程树 CPU：首页 **0.651%** 单核、Now 暂停待机 **0.078%** 单核（修复旧 `.lyric-now-mark` 暂停仍动画：修复前15.7%）。修复大曲库首搜阻塞：>3000 首时 albums/artists/personalization 重聚合改为空闲自适应水合，50k 完全水合约14.4 s期间搜索/播放可用（如实折衷）。10 分钟成品包浸泡结果见 `soak-memory.json`（脚本已消除自动化 ElementHandle 保留污染，详见交接单 §6/§9）。
- **许可**：`docs/licenses/round5-frontend.md`（生产依赖清零、移除未用 ws、新增仅构建期 `@electron/packager` BSD-2；Electron 运行时 LICENSE/Chromium 声明随包；原创图标/四线稿/海报/字体 OFL 登记）；`docs/licenses.md` 顶部注明 Rust 168 包清单不变。
- **诚实边界（不是全绿）**：20 万首仅后端 Round3 内存热索引证据，**最终 UI 200k 未验收**（populate 超线性，100k 止损）；内存浸泡 **10 分钟** 非 1 小时；GPU 仅单次快照+架构证据，无连续硬件功耗/真实 GPU 桌面播放 CPU；软件渲染播放态 CPU 62% 单核仅压力参考；大曲库首页水合占位约14.4 s；未签名便携包无安装器/自动更新；仍无原生 APK/IPA/真机 FFI；SMTC 仍 false；真实 Navidrome 浏览器端到端未重做；HOI4 仅合成夹具；未做屏幕阅读器全程朗读；Rust 零改动沿用206 pass/4 ignored。详见 [`docs/handoff/round-5.md`](handoff/round-5.md) §9。

## 0B. 第 4 轮交付摘要（历史基线）

- **新增前端**：[`frontend/`](../../frontend) React 19 + TypeScript strict + Vite 8；原创设计系统「印刷轨道 / Printed Orbit」，日间纸本 + 深空夜航双主题、扩展色板、本地打包 OFL 字体（Noto Sans SC Variable / Oswald / IBM Plex Mono）。源码 `frontend/src`，令牌 `src/styles/tokens.css` + `src/lib/theme.ts`。
- **真实后端接入**：`frontend/server/gateway.mjs` 仅做认证/转发/事件流，无业务状态；`src/lib/transport.ts` HTTP RPC + SSE 连真实 release `aero-daemon.exe 0.3.0`；`src/lib/store.ts` 只消费权威快照与事件。已实现首页活海报、虚拟化曲库（歌曲/专辑/艺人/流派/文件夹/歌单/智能歌单/整理修复）、统一拼音/首字母/容错搜索与命令面板、常驻播放器/可重排队列撤销、正在播放/同步双语歌词/逐首偏移、10 段真实 EQ/自定义预设/ReplayGain/交叉淡化/睡眠定时、来源目录/账号/离线总闸/活动日志、调谐盘主题电台/漫游/自动混播/金唱片与聆听海报、HOI4 折叠只读专区、完整性检查/备份/恢复/导出/导入预演、诊断与快照。
- **桌面壳**：`frontend/electron` Electron 45 单实例、中文菜单、托盘、原生文件对话框，已实启健康检查通过（未打包签名安装器）。启动：`pwsh -NoProfile -File scripts/round4/start-aero.ps1`。
- **手机与离线**：≤960px 独立移动层级（底部 5 Tabs + 迷你播放器 + 全屏播放/搜索/队列/设置）；可安装 PWA `frontend/public/{sw.js,manifest.webmanifest}`；`src/lib/deviceCore.ts` 为设备独立离线 JS 引擎，实测导入真实 17 个合成 MP3、标签/封面解析、拼音搜索、HTMLAudio 真实播放、IndexedDB 刷新持久化。**它是 PWA 运行时，不是原生 aero-mobile-core FFI 封装；本轮未产出 APK/IPA，移动原生壳/真机验证仍待后续。**
- **巧思 7 项**：斯普特尼克过境、卡西尼式谢幕、旅行者金唱片、平面调谐盘、真实聆听公报 SVG 海报、`>` 全局命令面板、队列撤销与可访问重排。详见交接单 §4。
- **验证**：`frontend` 单元测试 5 pass；真实 UI smoke **13 pass / 0 fail / 0 console errors**；真实截图 **39 张**（日/夜 × 桌面/手机 × 关键页面/空错态/设备离线）；Electron 壳实启通过；性能初测 gateway 本地搜索 RPC p95 **1.359 ms**、UI 输入到本地结果 p95 **30.972 ms**（17 首小库，含自动化开销）、虚拟列表滚动 ≈60fps、冷上下文首屏 **584.2 ms**。证据 `docs/evidence/round4/`，前端依赖/字体/合成素材登记 `docs/licenses/round4-frontend.md`。
- **诚实边界**：原生移动封装/真机/音频桥未做；Electron 未打包/签名；SMTC 未接；来源真实登录与远程播放本轮未重做浏览器端到端（只读真实目录/离线开关/匿名搜索结果真实）；HOI4 仅合成夹具；Rust 回归沿用第 3 轮 206 pass，本轮未重跑全量。

## 0. 第 3 轮交付摘要（后端基线）

- **版本/规模**：workspace **14 crate**（新增 `aero-sources`、`aero-mobile-core`）；`apiVersion 3.0`、`appVersion 0.3.0`；SQLite schema v4（`0004_round3` 只增 `backup_log`）；v1/v2 全部方法/形状向后兼容，协议 15 个错误码未增删。
- **自动化**：`cargo test --workspace -- --test-threads=1` → **206 passed / 0 failed / 4 ignored**（真实 WASAPI 设备；默认不联网）。ignored：真实公网 `aero-sources::live_sources`、`aero-e2e::round3_live`、`vault` 证据生成器、1 个历史 doc-test；前 3 个已显式运行通过并留证据。新增：aero-sources 22 单测+6 故障注入+1 live、mobile-core 2、store vault 13（store 合计 27）、search 快照 +3（合计 9）、e2e round3 3、live release e2e 1。
- **真实合规来源（P0）**：`source.login` 对真实 Navidrome 公共演示服 `demo.navidrome.org`（公开测试账号）成功 → `verify` 成功 → 真实搜索 → 真实下载 6,556,160 B MP3（解码 302,116 ms）→ release `remote.play` 经 WASAPI 共享输出真实播放（时钟 252→1152 ms、暂停冻结、恢复继续、无错误）→ 登出并删除 Windows 凭据管理器条目。另实测 **Audius** 完整曲目（12.8 MB 真实流服务播放）、**Deezer** 官方 ~30 s 预览（479,827 B/29,988 ms）、**iTunes** 官方 AAC 预览（1,003,902 B/30,023 ms/真实解码探测）、**Internet Archive** 公开音频（446,797 B mp3）、**LRCLIB** 同步歌词（37 行）、Navidrome 歌单/专辑/封面代理。商业平台完整流/OAuth 未启用均如实标注，**没有 mock 冒充接通**。详见 [`docs/sources-capability-matrix.md`](sources-capability-matrix.md)、`docs/evidence/round3/live-sources.json`、`live-service-evidence.json`。
- **凭据/隐私**：OS 凭据库 = Windows Credential Manager（`advapi32` 通用凭据，真实读写删除测试通过）；密码/令牌不入 SQLite/日志/事件/导出；日志脱敏；`sources.config.set {"onlineEnabled":false}` 一键纯离线（0 外发，本地完全可用）；`sources.activity` 可解释外发记录。默认不上传本地曲库/历史，远程播放不写本地播放计数/历史。
- **聚合搜索/性能（P0 release）**：`search.aggregate` 本地结果即时返回；4 个真实远端并发流式追加、单源错误隔离（5xx 有限重试、429/超时/会话过期诚实上报/标记）；跨源去重+合并排序；有界 TTL/LRU 缓存。**在线重复查询缓存命中首批 p95：release daemon TCP 16.005 ms / release 服务 7.025 ms ≤50 ms**（真实公网响应缓存，100%/50 轮全来源命中）。50k 首批 p95 **20.980**/完整 **31.671 ms**；200k p95 **41.028**/完整 **89.339 ms**；真实服务 50k 热查 p95 **25.873 ms**。**冷启动首搜（Round 2 红项）真实 release `AeroService` 20 次 wall p50 153.112 / p95 185.643 ms ≤200 ms**（有效快照；首次无快照重建约 6.5–8 s 如实计入边界）。增量未变化扫描降低 **95.19%**；冷启 daemon ready p95 **149.471 ms**、热启 **127.220 ms**、50k 带快照 ready **215.142 ms**；20 s 静止空闲 CPU **0.4685% 单核**、WS 恒定 17,027,072 B；优雅退出无孤儿/runtime 清理。详见 [`docs/evidence/round3-benchmark.md`](evidence/round3-benchmark.md)。
- **数据韧性（P0）**：迁移前自动在线备份+失败自动回滚；`data.integrityCheck/checkpoint/backup/listBackups/export/import/restore/recoverLatest`；运行中校验+安全副本+在线恢复；导出/导入 merge/replace/dryRun 全事务、幂等、未匹配不造假曲目；旧库 v1/v3→v4 演练、故障注入迁移回滚、损坏检测恢复、导出→导入→导出一致性均真实测试（`vault-drills.json` 10/10、`round3_e2e` 3 项）。
- **跨端**：`aero-mobile-core`（rlib/cdylib/staticlib + `include/aero_mobile.h`）：无网络依赖的独立离线后端，真实宿主验证扫描 7 个真实音频→拼音/错字/歌词搜索→自动整理→共享引擎真实 WASAPI 起播/暂停/恢复/seek→关闭重开持久化→C FFI 边界；Android/iOS 交叉构建/真机音频桥未验证，如实限制。可选双端协同同步（P1）本轮**未启用/未实现**，不影响独立路径。
- **发布工程**：`scripts/package-release.ps1` 一键 `cargo build --release --locked` + 路径重映射 + 图标/名称/版本资源 + 打包。产物 `dist/aero-music-backend-0.3.0-windows-x64.zip` **11,403,793 B**，SHA-256 `5b6a7e350c4e16efd873a2db93ab123dc4205558601103fafef2b863ae01ecfa`（详情以交接单与 `.sha256` 文件为准）。解压冒烟：CLI/daemon `0.3.0`、`apiVersion 3.0`、5 个在线来源、Windows 资源版本信息正确；文档/二进制无 `D:\dsh`/`D:\DevTools`/用户目录绝对路径；安装→运行导入→卸载沙箱实测：应用目录/DB/快照/缓存清理干净，用户原音乐文件 SHA-256 不变、同目录无关个人文件保留。未代码签名如实说明。`docs/licenses.md` 自动刷新：168 个第三方包（runtime157/build9/dev2），0 GPL/AGPL/SSPL/LGPL，16 个 MPL/数据许可文件级；未运行 cargo-audit 如实声明。
- **未达标/未验证必读**：无有效快照首次启动重建 ~6.5–8 s；索引内存/构建成本仍高（200k 构建 24.7 s、常驻约 194–211 MiB@50k）；长时小时级能效/内存未测（仅 20 s 浸泡）；GPU 未硬件计量（纯 CPU 无 GPU 工作）；真实 OAuth 商业平台/完整付费曲库未接入；非 Windows 凭据库未实现；Android/iOS 真机构建与音频桥未验证；P1 配对同步未启用；代码未签名、无 cargo-audit 实时漏洞库扫描。详见交接单 §6。

---

## 1. 技术栈与架构（一句话）

**Rust 2021 workspace（14 crate）**：`aero-core`（纯领域/队列/协议/能力）→ `aero-audio`（Symphonia 解码 + cpal WASAPI 共享输出 + 同流 gapless/crossfade + DSP 管线）→ `aero-dsp`（EQ/ReplayGain/FFT/fade）→ `aero-search`（热倒排/拼音/错字/高亮 + CRC 快照）→ `aero-sources`（真实来源适配/Windows 凭据库/搜索缓存/聚合/在线音频缓存/LRCLIB/OAuth PKCE 引擎）→ `aero-collections`（只读外部集合+HOI4）→ `aero-store`（SQLite WAL v4 + 迁移自动备份/回滚 + 备份/恢复/导出导入）→ `aero-scanner`（lofty+自研老 ID3 编码容错、拼音、封面、LRC、增量扫描）→ `aero-service`（权威 `AeroService`：本地播控/队列/曲库/搜索/DSP/个性化 + v3 来源与数据方法、远程播放共享引擎）→ `aero-daemon`（stdio/TCP loopback+token JSONL，自适应 tick，优雅排空退出，图标/版本资源）→ `aero-cli`（`aero` 客户端 + 离线 `recover/restore/backups/integrity`）→ `aero-mobile-core`（离线共享核心 + C ABI）→ `aero-bench`（release 基准，不随包）→ `aero-e2e`（真实设备/服务/故障注入/真实公网证据测试）。

- 线上字段 `camelCase`，错误码 `snake_case`；唯一权威状态 `AppState`/`state.changed`；本地热搜索/播放绝不等待网络；来源只返回统一 `RemoteTrack` 等领域模型。
- 选型/双端路线：[`docs/decisions/tech-selection.md`](decisions/tech-selection.md)（原生共享 Rust core 路线；本轮交付移动共享库并宿主验证，未产出 APK/IPA）。

## 2. 目录布局（Round 3 当前）

```
aero-music-player/
├─ Cargo.toml / Cargo.lock / LICENSE / README.md / .gitignore(dist, .tmp, target)
├─ assets/aero.ico                         # 原创程序绘制图标（Windows 资源注入）
├─ crates/
│  ├─ aero-core/       领域模型/队列/协议 v3 常量/能力(online,data,snapshot)/RemoteNowPlaying
│  ├─ aero-audio/      WASAPI shared 引擎/解码/同流过渡/DSP 接线/真实设备测试
│  ├─ aero-dsp/        10段EQ/ReplayGain/FFT/fade
│  ├─ aero-search/     热索引 + snapshot.rs（AEROSNAP v1，CRC32，load_or_build，惰性文档）+ 测试
│  ├─ aero-store/      SQLite v4 + migrations/0004_round3.sql + vault.rs(备份/恢复/完整性) + transfer.rs(导出导入) + tests/vault.rs
│  ├─ aero-scanner/    标签/老编码/拼音/封面/LRC/增量扫描
│  ├─ aero-collections/外部只读集合/HOI4 合成夹具
│  ├─ aero-sources/    lib, model, error(redact), http(ureq+rustls), vault(WinCred), cache(TTL/LRU), adapters/{navidrome,audius,deezer,itunes,archive}, lyrics(LRCLIB), oauth(PKCE/refresh), hub; tests/{hub_fault_injection,live_sources}
│  ├─ aero-service/    lib.rs(dispatch v3 整合), sources.rs(v3 来源/远程播放), data.rs(数据韧性/reload), playback.rs(+remote), search.rs(+snapshot), 其余 round2 模块
│  ├─ aero-daemon/     lib.rs/main.rs + build.rs + resources/aero-daemon.rc
│  ├─ aero-cli/        lib.rs/main.rs(+离线恢复命令) + build.rs + resources/aero-cli.rc
│  ├─ aero-mobile-core/ src/lib.rs, include/aero_mobile.h, tests/mobile_offline.rs
│  ├─ aero-bench/      aero-search-bench（index/service/cold/cold-one/snapshot-*，不随包）
│  └─ aero-e2e/        tests/{library,playback,queue,restore,round2}_e2e.rs + round3_e2e.rs + round3_live.rs(ignored 真实公网)
├─ scripts/            cargo.ps1, package-release.ps1, install-backend.ps1, uninstall-backend.ps1, round3_bench.py, gen_licenses.py, bench.ps1/bench.py(第1轮)
├─ packaging/README-BACKEND.md             # 随发布包的安装/启动/升级/缓存/卸载/隐私说明
├─ dist/               # gitignored；最终便携文件夹 + aero-music-backend-0.3.0-windows-x64.zip + .sha256
├─ docs/
│  ├─ PROJECT_INDEX.md（本文件） / handoff/round-3.md（当前）
│  ├─ contracts/api-contract-v3.md = api-contract.md；v1-frozen/v2-delta 历史规范
│  ├─ sources-capability-matrix.md；licenses.md（当前）、licenses/third-party.md（历史）
│  ├─ evidence/round3-benchmark.md + evidence/round3/*.json/md；round2/round1 证据保留
│  ├─ internal/{snapshot-design,vault-design,architecture-freeze}.md
│  └─ decisions, design, evidence 历史文档
└─ tools/ gen_fixtures.py, audio-evidence（独立，不随包）
```

运行时数据（不在仓库/包内）：默认 `%LOCALAPPDATA%\AeroMusic\data`（`AERO_DATA_DIR`/`--data-dir` 可覆盖）：`aero.sqlite`(WAL)、`search.snapshot`、`backups/`、`cache/covers/`、`cache/remote/`、`runtime.json`(仅 TCP daemon 运行期，退出删除；测试用 Windows 凭据目标 `AeroMusic.source.<来源>.<账号>` 登出即删)。

## 3. 构建 / 运行 / 测试入口

> 本机 Rust 工具链在 PATH，MSVC 链接器/Windows SDK 在 `D:\DevTools\VSBuildTools` 与 Windows Kits；统一用 `scripts/cargo.ps1`（cargo 参数写成一个带引号字符串）。最终发布打包脚本自动注入资源并用 `RUSTFLAGS --remap-path-prefix` 清除工具链/项目绝对路径。

```powershell
cd D:\dsh\aero-music-player
pwsh -NoProfile -File scripts/cargo.ps1 "build --release --locked -p aero-daemon -p aero-cli -p aero-bench -p aero-mobile-core"
pwsh -NoProfile -File scripts/cargo.ps1 "test --workspace -- --test-threads=1"        # 206/0/4 ignored
pwsh -NoProfile -File scripts/package-release.ps1                                     # 发布包 dist/*.zip + SHA-256 + VERSION.json
```

- **真实联网证据（opt-in）**：`AERO_EVIDENCE_OUT=...; cargo test -p aero-sources --test live_sources -- --ignored --nocapture --test-threads=1`；`cargo test --release -p aero-e2e --test round3_live -- --ignored --nocapture --test-threads=1`。真实公网受上游影响，不纳入默认 CI 门禁。
- **性能复测**：见 [`docs/evidence/round3-benchmark.md`](evidence/round3-benchmark.md) §5 命令；Python 用本机运行时 Python 3（stdlib only）。
- **CLI 体验**：`target\release\aero.exe --help`；`--data-dir` 隔离；`aero raw <method> [json]` 可调用任意 v3 方法；离线恢复 `aero --data-dir DIR recover|restore <id>|backups|integrity` 不启动 daemon。
- **移动核心**：`target\release\aero_mobile_core.dll` + `crates\aero-mobile-core\include\aero_mobile.h`；直接/C ABI 用法见契约 §11；包内 `lib/aero_mobile_core.dll` 为 Windows 主机构建。

## 4. 许可证 / 素材 / 依赖安全

当前完整清单 **[`docs/licenses.md`](licenses.md)**（168 第三方包，全部声明许可证；无 GPL/AGPL/SSPL/LGPL/专有；MPL-2.0/Unicode-3.0/CDLA-Permissive-2.0 等弱 copyleft/数据许可按原声明保留；本轮新增 `ureq/rustls/ring/webpki-roots/md-5/crc32fast/url/...`）。项目自身 MIT。原创图标 `assets/aero.ico`；无第三方字体/商业封面/歌词入包；测试夹具全合成。`docs/licenses/third-party.md` 为 round1/2 历史基线。未运行 `cargo-audit`/RustSec 在线库，详见清单 §0。

## 5. 第 4 轮衔接

见交接单 §5“第 4 轮前端接入清单”：以 `app.getCapabilities` feature-detect；使用 v3 契约 `sources.*/search.aggregate/remote.*/data.*/lyrics.searchOnline`；监听 `search.remote.results/error/done` 与 `remote.playback*`；真实在线能力要显示 preview/full 与限制、未登录/过期状态；移动前端使用 `aero-mobile-core` C ABI/JSON 命令在设备离线工作，自行完成 Dart/Flutter 绑定与真机音频桥验证。不得另建第二套权威状态。
