# Aero Music — 技术选型与复用决策

> 第 1 轮冻结文档。每条模块按四步判断（通用轮子？/ 核心竞争力？/ 横向对比 ≥2–3 候选 / 资源核算）落一个结论：采用方式（直接采用 / 薄封装 / 基于开源改造 / 自研）、候选对比、决策与理由、替换边界、已知限制。
> 本机盘点事实来自 `docs/internal/architecture-freeze.md` §0（2026-12-17）。全项目红线：`用户数据安全 > 正确稳定 > 好用 > 速度与低开销 > 功能丰富 > 装饰`。

## 目录

1. [环境盘点事实](#1-环境盘点事实)
2. [语言 / 运行时 / 架构](#2-语言--运行时--架构)
3. [音频解码](#3-音频解码)
4. [音频输出](#4-音频输出)
5. [存储与迁移](#5-存储与迁移)
6. [标签解析与老编码](#6-标签解析与老编码)
7. [拼音](#7-拼音)
8. [契约传输层](#8-契约传输层)
9. [桌面壳（第 4–5 轮）](#9-桌面壳第-45-轮)
10. [移动端路径（可行性结论）](#10-移动端路径可行性结论)
11. [硬指标前瞻预算](#11-硬指标前瞻预算)
12. [模型替代记录](#12-模型替代记录)

---

## 1. 环境盘点事实

| 项 | 事实 |
|---|---|
| 系统 | Windows 11 家庭版 10.0.26300 x64 |
| Rust | 1.100.1 `stable-x86_64-pc-windows-msvc`，crates.io 可达 |
| MSVC | `D:\DevTools\VSBuildTools`（不在默认 PATH）→ 统一用 `scripts/cargo.ps1`；直用 cargo 需先 `vcvars64.bat` |
| .NET SDK | **无** |
| Go | **无** |
| Node | 24 |
| Python | 3.12 |
| ffmpeg | 7（**仅作测试夹具生成工具**，不随应用分发） |
| 音频设备 | Intel SST + Conexant "Audio Device"（默认输出存在） |

约束：不引 tokio/axum/tauri 等重型运行时；线程用 `std` + `crossbeam-channel`；测试不依赖真实用户目录（合成音频在 `tests/fixtures/audio/`）。

---

## 2. 语言 / 运行时 / 架构

**采用方式**：直接采用 **Rust workspace + JSONL daemon + CLI**（已由架构冻结拍板，本文件记录决策依据）。

| 候选 | 匹配度 | 维护 | 跨平台 | 许可证 | 资源（CPU/GPU/RAM/启动/包体） | 结论 |
|---|---|---|---|---|---|---|
| **Rust（workspace）** | 高：内存安全、无 GC 抖动、`std` 线程即可满足音频/扫描独立调度 | 活跃 | Win/mac/Linux/Android/iOS | MIT/Apache-2.0 | 空闲 ~0%，启动 <50ms，核心二进制 ~1–3MB | ✅ 选定 |
| .NET / C# | 中：NAudio/Vortice 生态好但**本机无 .NET SDK**，冷启动/JIT 与 AOT 体积矛盾 | 活跃 | 部分 | MIT | AOT 包体 ~30MB+，启动 200ms+ | ❌ 无 SDK + 体积 |
| Electron（JS+Node） | 低：桌面壳可，但作为**后端内核**内存/启动/能耗全不达标 | 活跃 | 广 | MIT | 常驻 ≥100MB，启动 300ms+，Chromium 进程多 | ❌ 资源红线 |
| Tauri-only | 中：壳层，但把播放内核塞进 Webview 进程不可靠 | — | — | — | 见 §9 | ❌ 仅作壳，不承载内核 |
| Go | 中：单二进制分发好，但**本机无 Go**，音频/GC 生态不如 Rust | 活跃 | 广 | BSD | 单二进制 ~10MB | ❌ 无 Go + 音频生态 |

**理由**：播放内核与扫描是长驻热路径，Rust 的无 GC、`Send+Sync` 数据模型、`std::thread`/`crossbeam-channel` 即可隔离控制/解码/回调/扫描线程，天然满足「禁忙等、缓存有界、后台不阻塞控制线程」的能效约束；纯 `aero-core`（无 I/O）可原样复用于桌面壳、移动 FFI 与测试，达成单份核心。

**架构选择（Rust workspace + JSONL daemon + CLI）**：单一事实来源（SSOT）由 daemon 内的 `AeroService` 持有，前端（桌面/移动/CLI）只消费 `app.getState`/`state.changed`，杜绝「左右脑互搏」。daemon 化让桌面壳与移动壳都能以进程/嵌入两种方式复用同一后端。

**替换边界**：`aero-core`（纯领域/队列/协议/错误）与 `aero-service`（编排）自研、稳定；传输/音频/存储/扫描是薄封装第三方。语言/运行时本身不可替换（一旦改语言即重写）。

**已知限制**：Rust 编译期偏长（首次全量 build 分钟级）；跨进程 daemon 增加一层握手/恢复逻辑（换取多前端复用，属刻意取舍）。

---

## 3. 音频解码

**采用方式**：薄封装 **Symphonia 0.6.1**（features: mp3, aac, isomp4, alac + 默认 flac/ogg/vorbis/wav/pcm）解封装/解码；**Opus 由独立纯 Rust 解码器 `symphonia-opus 0.1.3` 提供**，以 `Tier::Fallback` 注册进自建 `CodecRegistry`（0.5.x 不含 Opus 解码器，故选 0.6 线）。重采样为本项目 `decode.rs` 内自研的流式线性插值（相位累加器 + 声道映射先归一到立体声），不引额外 C/重依赖。

| 候选 | 许可证 | 维护 | 格式覆盖 | 资源 | 结论 |
|---|---|---|---|---|---|
| **Symphonia 0.6.1 + symphonia-opus** | **MPL-2.0**（Symphonia；symphonia-opus 同为 MPL-2.0 线） | 活跃（0.6.1 解析/解码核心 + 2026 年发布的纯 Rust Opus 解码器 0.1.3） | MP3/FLAC/AAC(M4A/ADTS)/OGG-Vorbis/Opus/WAV-PCM/ALAC，纯 Rust | 纯 Rust，无 C 依赖；本机实测 6 类格式 probe + 真实回放 + WASAPI 环回主频吻合 | ✅ 选定 |
| Symphonia 0.5.4 | MPL-2.0 | 稳定旧线 | 同上但**无 Opus** | 纯 Rust | ❌ 缺 Opus，无法满足 Opus 夹具实测 |
| FFmpeg（libav*） | LGPL-2.1+/GPL（取决于构建） | 极活跃 | 最全 | C 库，体积大，LGPL 需动态链接与授权合规负担 | ⚠ 仅作测试夹具生成工具，不随应用分发 |
| miniaudio | MIT-0/公有领域（C） | C 库活跃，但 **Rust 包装 0.10.0 已归档（2020）** | 广 | C 单文件 | ❌ 包装停更 |
| rodio 的解码侧 | MIT/Apache-2.0 | 活跃 | 依赖 Symphonia/其它 | 与输出耦合 | ⚠ 只作输出候选（§4） |

**理由**：纯 Rust、免 C 工具链、MPL-2.0 对静态链接友好（文件级 copyleft，仅需对修改的 Symphonia 源文件开源，本项目不改其源码故无传染）；解码与输出解耦，符合「解码→声道映射→重采样→无锁环→回调」的清晰管线，为第 2 轮 DSP（gapless/crossfade/ReplayGain/EQ/FFT）留干净挂点。

**替换边界**：`aero-audio` 内部将 Symphonia 封装在解码器适配层之后，理论上可替换为 ffmpeg/miniaudio 解码器而不影响 `aero-core`/`aero-service` 契约。

**已知限制**：Symphonia 对少数边角编码（如 ALAC 34 位、CUE 分轨）覆盖不如 FFmpeg；M4A/AAC 时长以容器头为准（夹具 2043 ms vs ffprobe 2000 ms，在允许容差内）；重采样为自研线性插值（零额外依赖、实测 44.1k→48k 环回主频 440.000 Hz 与源一致），未带抗混叠滤波，下采样高频瞬态可能有轻微混叠——挂点隔离在 `decode.rs` 的 `Converter`，第 2 轮可换 sinc/rubato 而不动其他模块；CBR/VBR 码率字段为按文件大小/时长估算（`bitrateKbps` 仅作展示参考）。

---

## 4. 音频输出

**采用方式**：薄封装 **cpal 0.15**，Windows 走 **WASAPI 共享模式**（`build_output_stream` 默认设备默认配置）；**绝不独占**。

| 候选 | 许可证 | 共享模式 | 独占 | 资源/风险 | 结论 |
|---|---|---|---|---|---|
| **cpal** | Apache-2.0（0.15.x） | ✅ WASAPI Shared（Windows 默认） | ASIO 可选 feature（本轮关闭） | 纯 Rust，低层，回调可控 | ✅ 选定 |
| rodio | MIT/Apache-2.0 | 基于 cpal | 否 | 高一层混音器，但对「解码/输出分离 + 精确 seek + 真实位置时钟」控制力弱 | ⚠ 过高层 |
| portaudio | MIT | WASAPI | 可 | C 库，回调模型旧，需额外系统依赖 | ❌ |
| 独占 WASAPI（自研/`wasapi` crate） | — | 否 | ✅ | **抢占设备致浏览器/通讯软件静音**，违反产品纪律 | ❌ 本轮禁用 |

**共享模式铁律**：默认设备默认配置、共享输出，杜绝抢占设备导致其它应用静音；独占仅第 2 轮可选高级项评估。SMTC（系统媒体传输控制）为**系统级功能，与输出模式无关**，已在 `Capabilities.systemMedia` 预留元数据与指令桥接点。

**关键实现约束**（audio-eng 遵守）：实时回调不加锁/不分配/不打印；欠载补静音；音量/静音 ~15–30ms 平滑避免爆音；暂停/停止暂停 cpal Stream（等效静音不占 CPU）压低空闲 CPU；解码线程与回调经 SPSC 无锁环 + 控制通道交互；`position_ms` 由回调实际消费帧数推导（真实出声，禁假进度）。

**替换边界**：输出后端收敛在 `aero-audio` 的 `AudioEngine` 之后；Android/iOS 需按平台接 cpal/oboe 或平台桥（§10）。

**已知限制**：cpal WASAPI 共享模式输出 buffer 由系统决定（非位完美）；`buffer_ms` 为提示值；跨平台需为 Linux（ALSA/PulseAudio）、macOS（CoreAudio）、Android（oboe）、iOS 分别验证。

---

## 5. 存储与迁移

**采用方式**：薄封装 **SQLite（`rusqlite 0.32` + `bundled`）**，WAL + `synchronous=NORMAL` + 迁移框架。

| 候选 | 许可证 | 事务/崩溃安全 | 查询/索引 | 生态/风险 | 结论 |
|---|---|---|---|---|---|
| **SQLite/rusqlite(bundled)** | MIT（SQLite 公有领域 + rusqlite MIT） | ✅ 事务 + WAL 崩溃安全，`foreign_keys`/`busy_timeout` | 成熟 SQL、FTS5 预留、拼音列索引 | 最成熟，`bundled` 免系统版本差异 | ✅ 选定 |
| sled | MIT/Apache-2.0 | 崩溃安全 | 无 SQL/FTS，键值模型不匹配关系型曲库 | 停更风险（维护放缓） | ❌ |
| redb | MIT/Apache-2.0 | 崩溃安全 | 无 SQL/FTS | 纯 Rust 但无全文索引 | ❌ |
| LMDB | OpenLDAP（类 BSD，含特定条款） | mmap 事务 | 无 SQL/FTS | C 库、mmap 语义复杂 | ❌ |

**理由**：曲库是强关系模型（track×artist×album×genre×playlist×history），需要 SQL、`UNIQUE(file_path)`、外键与全文索引；SQLite 的 FTS5（第 2–3 轮热索引）与预计算拼音列（`title_pinyin/initials/…` 已在 v2 迁移预留）是搜索硬指标的落点。WAL 支持多连接并发（store 每线程各自 `open` 连接），`busy_timeout=5000` 抗并发写。

**崩溃安全**：`PRAGMA journal_mode=WAL; synchronous=NORMAL; foreign_keys=ON; busy_timeout=5000`；所有多语句写入用事务；迁移每步单独事务、失败回滚不记录、重复打开幂等；`schema_migrations` + `PRAGMA user_version`。

**离线防误删**：`tracks` 只改 `availability` 绝不物理删除；关联表（favorites/playlist_items/play_history）对 tracks 保持 RESTRICT，介质重连后无损恢复。

**替换边界**：存储收敛在 `aero-store` 的 `Store` API 之后；service/协议不直接触 SQL，换引擎只重写 store 层。

**已知限制**：SQLite 对超高频写（扫描逐首提交）吞吐有限，本轮按每首事务，若慢再引入批量 API；FTS5/拼音热索引属第 2–3 轮，本轮 `LIKE` + 拼音列已可正确匹配。

---

## 6. 标签解析与老编码

**采用方式**：**自研 ID3v2/ID3v1 老编码 reader**（核心竞争力）+ 薄封装 **lofty**（非 MP3 容器与属性）+ **encoding_rs**（解码）+ **chardetng**（探测）。

| 候选 | 许可证 | 覆盖 | 老编码（GBK/Shift-JIS/Big5） | 结论 |
|---|---|---|---|---|
| **lofty** | MIT OR Apache-2.0（0.25.x） | MP3/FLAC/M4A/OGG/Opus/WAV/AIFF/APE… | 按标准解码，但国内老 MP3 的编码字节 0 + 非 UTF-8 是**非标准历史包袱**，通用库不专门处理 | ✅ 用于非 MP3 + 属性 |
| **自研 ID3 老编码 reader** | 自研 | MP3 ID3v2.2/2.3/2.4 + ID3v1 | 编码字节 0 含 `0x80+` 时严格 UTF-8 优先，否则 chardetng 候选集探测（GB18030→Shift_JIS→windows-1252） | ✅ 选定（核心竞争力，隔离可替换） |
| mutagen（Python sidecar） | GPL-2.0+ | 全 | 强 | ❌ **GPL 传染 + 需 Python 运行时** |
| Symphonia 的标签侧 | MPL-2.0 | 部分 | 无老编码探测 | ❌ 覆盖不足 |

**编码库**：`encoding_rs`（MIT/Apache-2.0，Mozilla，WHATWG 40+ 编码 + 流式）负责实际解码；`chardetng`（Apache-2.0/MIT，Mozilla）负责探测（限制候选集 + 常见 CJK 合理性校验）。

**多歌手/多碟**：按 NUL、`;`、`；`、`、`、` / `、` feat. `、` ft. `、` & ` 拆分；ID3v2.3 TPE1 额外把 `/` 当分隔符；`DiscNumber` 保留。

**替换边界**：自研 reader 限定在 `aero-scanner` 的 `legacy_id3`/`tags` 模块，与 store/service 解耦；`tag_encoding` 字段使行为可审计。

**已知限制**：Big5 探测不作硬性要求（fixture 可选）；探测为启发式，极端混合编码可能误判（用 `tag_encoding` 记录以便用户反馈修正）。

---

## 7. 拼音

**采用方式**：薄封装 **`pinyin`（mozillazg/rust-pinyin 0.11）**，纯函数 `pinyin_fields(s) -> {full, initials}`。

| 候选 | 许可证 | 词典 | 维护 | 结论 |
|---|---|---|---|---|
| **rust-pinyin (pinyin)** | MIT | 完整汉字→拼音表 | 活跃（v0.11.0） | ✅ 选定 |
| pinyin-converter | MIT | 词典驱动 | 较新（2026-05），生态浅 | ⚠ 备选 |
| translit-rs | MIT | 20,924 条 Unihan | 面向 Python（PyO3） | ❌ 非纯 Rust 库形态 |

**理由**：预计算全拼与首字母列（`title_pinyin/title_initials/artist_*/album_*`，v2 迁移已建），搜索匹配 `LIKE` 拼音/首字母；纯函数便于测试。中文无大小写，`name_norm = trimmed lower` 归一归并。

**替换边界**：收敛在 `aero-scanner::pinyin_fields` 纯函数后。

**已知限制**：多音字按词典默认读音，个别词可能不中（可接受，不影响核心功能）。

---

## 8. 契约传输层

**采用方式**：自研 **newline JSON（JSONL）over stdio 与 TCP loopback + token**（协议/信封自研，属产品契约核心竞争力）。

| 候选 | 许可证/依赖 | 开销 | 适用性 | 结论 |
|---|---|---|---|---|
| **JSONL over stdio / TCP loopback + token** | 零新依赖（serde_json） | 极低，行级流式 | 本地进程对进程，调试友好（`aero raw`/`repl` 直接发） | ✅ 选定 |
| gRPC | Apache-2.0 | 中（HTTP/2 + protobuf） | 需 tonic/prost 重型依赖，本地 IPC 过重 | ❌ |
| WebSocket | — | 中 | 需 tokio/ws 依赖，帧语义冗余 | ❌ |
| 命名管道/共享内存 IPC | 平台绑定 | 低 | Windows 专属，跨平台不可复用 | ❌ 仅 Windows |

**理由**：本地「前端 ↔ 后端」场景不需要网络级协议；JSONL 一行一帧、人类可读、可被 `aero raw <method> [json]`、`repl`、测试直接驱动；stdio 供受信父进程，TCP loopback 供独立进程（CLI/桌面壳），二者共用同一信封与同一方法集。token 握手 + 仅 `127.0.0.1` 绑定保证本地安全边界。**不引 tokio**：daemon 用 `std` 线程 + `mpsc`/`recv_timeout` tick 即可满足 250ms/1000ms 调度。

**替换边界**：传输在 `aero-daemon` 内；`aero-core::protocol` 的信封与 `aero_service::dispatch/pump` 与传输无关，未来加 WebSocket/IPC 只改 daemon 层。

**已知限制**：单行 8 MiB 上限（封面走 base64 时由 `maxCoverBytes=8MiB` 保证不超）；事件广播为有界发送，进度类可丢最旧，`state.changed`/`library.changed` 不丢（慢连接断开）。

---

## 9. 桌面壳（第 4–5 轮）

**采用方式**：推荐 **Tauri 2 + Rust core**（复用 `aero-core`/`aero-audio`/`aero-store`/`aero-scanner`），薄封装。

| 候选 | 包体 | 启动 | 常驻内存 | 复用 Rust core | 结论 |
|---|---|---|---|---|---|
| **Tauri 2** | <10MB（系统 WebView2） | 毫秒级（无 JS 引擎预热） | <100MB | ✅ 直接调 Rust core，或内嵌 daemon | ✅ 推荐 |
| Electron | ~100MB+ | 300ms+ | ≥150MB | ⚠ 需另起 daemon 进程桥接 | ❌ 资源红线 |
| Flutter Desktop | ~20–40MB（Skia） | 数百 ms | ~140MB | ⚠ 需 FFI（flutter_rust_bridge） | ⚠ 若移动优先再评估 |

**理由**：与移动端（§10）共享同一 Rust core；WebView2 渲染层只做「低至中饱和平面构成主义 × 航天线稿」的展示与交互，状态一律来自 `app.getState`/`state.changed`。Tauri 2 的 IPC 直连 daemon 的 TCP loopback 或直接链接 `aero-service`，两条路都通。

**替换边界**：壳层纯展示，随时可换 Electron/Flutter 而不动 Rust core。

---

## 10. 移动端路径（可行性结论）

**结论**：PWA / 浏览器沙箱**无法**满足「脱离电脑独立管理海量本地曲库 + 后台息屏持续播放 + 音频 DSP」，移动端必须走**跨端原生共享 Rust core**。推荐 **Flutter + Rust FFI（flutter_rust_bridge）**，备选 Tauri 2 mobile。

### 10.1 为何 PWA 不成立（实测边界，非理论）

- **本地海量目录持久访问**：浏览器无法获得用户授权目录的持久化、可遍历文件句柄（File System Access API 需逐文件授权、不支持后台重启后静默恢复；Android/iOS 浏览器更无此 API）。
- **离线索引存储**：IndexedDB 对 20 万首规模的结构化倒排/拼音索引既无事务/崩溃安全保证，也无 FTS，且存储配额不可控。
- **后台息屏持续播放 + 解码/DSP**：浏览器 AudioContext 在后台被节流/挂起，无法保证息屏连续播放；无 WASAPI/AAudio/oboe 级音频管线，EQ/重采样等 DSP 无从谈起。
- 结论：以上三条均为浏览器沙箱硬限制，非「理论可行」可绕过 → 果断选择原生共享核心。

### 10.2 候选对比

| 候选 | 复用 Rust core | UI 一致 | 音频输出 | 打包 | 结论 |
|---|---|---|---|---|---|
| **Flutter + Rust FFI（flutter_rust_bridge）** | ✅ `aero-core/aero-audio/aero-store/aero-scanner` 编进共享库 | 高（Skia 自绘） | `aero-audio` 需按平台接 cpal(Android 经 oboe)/AVAudioEngine(iOS) 桥 | 标准 APK/IPA | ✅ 推荐 |
| Tauri 2 mobile | ✅ 直接 Rust | 中（WebView，移动端能力更受限） | 同 Rust core | 较小但移动 WebView 兼容面窄 | ⚠ 备选（桌面优先时） |
| Kotlin Multiplatform | ⚠ 需 JNI 桥接 Rust，或重写逻辑 | 原生 | Media3/AAudio 原生 | 标准 | ❌ 双重实现、JNI 成本高 |

**推荐路径**：`aero-core`（领域/队列/协议/错误）+ `aero-store`（SQLite）+ `aero-scanner`（标签/拼音）纯逻辑层可直接复用于移动；`aero-audio` 需要补两段平台输出桥——Android 用 **cpal 的 oboe 后端（或 `oboe-rs`/AAudio 桥）**、iOS 用 **AVAudioEngine/CoreAudio 桥**，解码与 DSP 管线（Symphonia + 重采样 + 无锁环）不变。flutter_rust_bridge 负责 Dart ↔ Rust 的类型安全绑定，前端通过同一 JSONL 契约（或直接函数调用）消费 `AppState`。

**移动端独立性**：Rust core 本地运行 → 离线搜索（预计算拼音列）、离线播放、本地曲库整理全部可脱离电脑；无需后台服务。

---

## 11. 硬指标前瞻预算

| 硬目标 | 架构如何支撑 | 第 2–3 轮剩余工作 |
|---|---|---|
| 启动 p95：热 ≤1.5s / 冷 ≤4s | daemon 无 tokio/axum 重型运行时，SQLite WAL 快开 + 迁移幂等，`open` 仅打开 DB+设备+恢复快照；前端留足余量 | 冷启动 profile：lazy 打开扫描/封面懒加载；发布版 LTO + `strip` 已配 |
| 搜索 50k 首批 p95≤50ms / 完整≤120ms；200k 首批≤80ms / 完整≤200ms；冷启首搜≤200ms | 预计算拼音列（v2 迁移已建 `*_pinyin/initials` + 索引）；`LIKE` + 空格 AND + 标题前缀优先 | 内存热索引 / FTS5 接入（第 2–3 轮）；热索引首屏分页 |
| 空闲 CPU ≤单核 1%、GPU 无负载 | 禁忙等/禁轮询：daemon tick 播放 250ms / 空闲 1000ms；暂停停 cpal Stream；扫描后台线程逐文件；缓存有界 LRU | 实测基准（`scripts/bench.ps1`）回归；低功耗 profile |
| 移动端独立 | 共享 Rust core 本地运行 | Android oboe / iOS AVAudioEngine 桥 + flutter_rust_bridge 绑定（第 4–5 轮前） |
| 包体 | Rust 静态链接 + WebView2 系统级 → 桌面 <10MB；核心二进制 ~1–3MB | 实测发布版体积入 `docs/evidence/benchmark.md` |

---

## 12. 模型替代记录

- 无预期模型替代。docs-pro（DeepSeek V4 Pro）执行本文件撰写；如后续 Flash/M4 有实际替代，由 Lead 在交接单统一记录。
