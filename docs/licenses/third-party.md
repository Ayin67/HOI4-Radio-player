# Aero Music — 第三方依赖登记（third-party registry）

> 项目自身许可证：**MIT**（见根 `Cargo.toml`）。本文件登记运行时/构建期第三方依赖的来源与许可证。
> **数据来源**：`Cargo.lock` + `cargo metadata`（当前已解析图）。**重要**：撰写本文件时 `aero-audio/store/scanner/service/daemon/cli` 的依赖正被并发添加，`Cargo.lock` 仅含 `aero-core` 的闭包；本文件在「已解析」节列出当前真实闭包，另设「计划引入（冻结文档声明、尚未入锁）」节，待依赖全部落定后需按 `cargo tree` 重跑刷新（最后刷新责任：docs-pro，第 1 轮收尾）。

## 0. 许可证合规结论（TL;DR）

- **无 GPL / AGPL / SSPL 污染**。当前闭包全部为 MIT / Apache-2.0 / BSD / Unlicense 类宽松许可；Symphonia 为 **MPL-2.0**（文件级弱 copyleft，本项目不改其源码、只作静态链接调用，无传染义务）。
- **ffmpeg 仅作测试夹具生成工具**（`tools/gen_fixtures.py` 调用），**不随应用分发**，不计入运行时依赖。
- **字体**：第 1 轮仅用系统字体栈，**不打包任何字体**；未来打包字体候选须为 OFL 等可再分发许可（由 design-m4 在 `docs/design/resource-reserve.md` 列候选并核许可）。
- **测试素材**：全部程序合成（正弦/噪声 + Python 手写 ID3 帧），无版权素材。

## 1. 已解析依赖（当前 `Cargo.lock` 闭包）

> direct = 由 `aero-core` 直接声明；transitive = 间接引入。许可证为 crates.io 声明值（常见为双许可）。

| 名称 | 版本 | 许可证 | 仓库 | 直接/传递 |
|---|---|---|---|---|
| serde | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde | direct |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | https://github.com/serde-rs/json | direct |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | https://github.com/dtolnay/thiserror | direct |
| uuid | 1.29.3 | MIT OR Apache-2.0 | https://github.com/uuid-rs/uuid | direct |
| rand | 0.8.8 | MIT OR Apache-2.0 | https://github.com/rust-random/rand | direct |
| serde_core | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde | transitive |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde | transitive |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 | https://github.com/dtolnay/thiserror | transitive |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | https://github.com/dtolnay/proc-macro2 | transitive |
| quote | 1.0.47 | MIT OR Apache-2.0 | https://github.com/dtolnay/quote | transitive |
| syn (2.0.119) | 2.0.119 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn | transitive |
| syn (3.0.10) | 3.0.10 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn | transitive |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-DFS-2016 | https://github.com/dtolnay/unicode-ident | transitive |
| itoa | 1.0.19 | MIT OR Apache-2.0 | https://github.com/dtolnay/itoa | transitive |
| zmij | 1.0.23 | MIT OR Apache-2.0 | https://github.com/serde-rs/zmij | transitive |
| memchr | 2.8.4 | Unlicense OR MIT | https://github.com/BurntSushi/memchr | transitive |
| rand_core | 0.6.4 | MIT OR Apache-2.0 | https://github.com/rust-random/rand | transitive |
| rand_chacha | 0.3.1 | MIT OR Apache-2.0 | https://github.com/rust-random/rand | transitive |
| ppv-lite86 | 0.2.21 | MIT OR Apache-2.0 | https://github.com/cryptocorrosion/cryptocorrosion | transitive |
| getrandom (0.2.17) | 0.2.17 | MIT OR Apache-2.0 | https://github.com/rust-random/getrandom | transitive |
| getrandom (0.4.4) | 0.4.4 | MIT OR Apache-2.0 | https://github.com/rust-random/getrandom | transitive |
| libc | 0.2.191 | MIT OR Apache-2.0 | https://github.com/rust-lang/libc | transitive |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | https://github.com/alexcrichton/cfg-if | transitive |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | https://github.com/bytecodealliance/wasi | transitive |
| r-efi | 7.2.0 | MIT OR Apache-2.0 | https://github.com/r-efi/r-efi | transitive |
| zerocopy | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | https://github.com/google/zerocopy | transitive |
| zerocopy-derive | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | https://github.com/google/zerocopy | transitive |
| bumpalo | 3.20.4 | MIT OR Apache-2.0 | https://github.com/fitzgen/bumpalo | transitive |
| rustversion | 1.0.23 | MIT OR Apache-2.0 | https://github.com/dtolnay/rustversion | transitive |
| wasm-bindgen | 0.2.130 | MIT OR Apache-2.0 | https://github.com/rustwasm/wasm-bindgen | transitive |
| wasm-bindgen-macro | 0.2.130 | MIT OR Apache-2.0 | https://github.com/rustwasm/wasm-bindgen | transitive |
| wasm-bindgen-macro-support | 0.2.130 | MIT OR Apache-2.0 | https://github.com/rustwasm/wasm-bindgen | transitive |
| wasm-bindgen-shared | 0.2.130 | MIT OR Apache-2.0 | https://github.com/rustwasm/wasm-bindgen | transitive |
| js-sys | 0.3.107 | MIT OR Apache-2.0 | https://github.com/rustwasm/wasm-bindgen | transitive |
| futures-core | 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs | transitive |
| futures-task | 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs | transitive |
| futures-util | 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs | transitive |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT | https://github.com/taiki-e/pin-project-lite | transitive |
| slab | 0.4.12 | MIT | https://github.com/tokio-rs/slab | transitive |

> 说明：`wasm-bindgen`/`js-sys`/`futures-*` 等由 `uuid` 的 `wasm` 目标依赖引入，仅编译 WASM 目标时链接，桌面 MSVC 构建不产生代码（构建期仍入锁）。

## 2. 计划引入（冻结文档声明、待锁/待复验）

> 由 `docs/internal/architecture-freeze.md` §2–§4 指定，由各模块实现者写入各自 crate `Cargo.toml`。此处预登记许可证；**最终版本与许可以 `cargo tree` 刷新为准**。

| 名称 | 许可证 | 用途 | 声明处 |
|---|---|---|---|
| cpal 0.15 | Apache-2.0 | WASAPI 共享模式输出（Windows 默认） | aero-audio |
| symphonia 0.5 | MPL-2.0 | 解码（mp3/aac/isomp4/flac/ogg/vorbis/opus/wav/pcm） | aero-audio |
| rubato | MIT OR Apache-2.0 | 重采样（不合用则自写多相，需注明） | aero-audio |
| ringbuf / rtrb | MIT OR Apache-2.0 | SPSC 无锁环 | aero-audio |
| rusqlite 0.32 (bundled) | MIT（bundled SQLite：公有领域） | 嵌入式存储 | aero-store |
| lofty | MIT OR Apache-2.0 | 非 MP3 标签 + 属性 | aero-scanner |
| encoding_rs | MIT OR Apache-2.0 | 老编码解码（GB18030/Shift_JIS/…） | aero-scanner |
| chardetng | Apache-2.0 OR MIT | 编码探测 | aero-scanner |
| pinyin 0.11 | MIT | 汉字→拼音/首字母 | aero-scanner |
| walkdir | Unlicense OR MIT | 目录遍历 | aero-scanner |
| sha2 | MIT OR Apache-2.0 | 封面内容哈希 | aero-scanner |
| hex | MIT OR Apache-2.0 | hex 编码 | aero-scanner |
| crossbeam-channel 0.5 | MIT OR Apache-2.0 | 线程通道（各 crate） | workspace |
| anyhow 1 | MIT OR Apache-2.0 | 便捷错误（工具/测试） | workspace |
| tempfile | MIT OR Apache-2.0 | 测试临时目录 | 各测试 |

## 3. 非运行时 / 工具链 / 素材

| 项 | 许可证 | 说明 |
|---|---|---|
| ffmpeg 7 | LGPL-2.1+ / GPL（取决于构建） | **仅测试夹具生成**，不随应用分发；用户机器不需安装 |
| 系统字体 | 系统自带 | 第 1 轮 UI 仅引用系统字体栈，不打包 |
| 未来打包字体 | 候选须 OFL 等可再分发许可 | 由 design-m4 提名并核许可 |
| 测试音频/封面 | 程序合成 | Python stdlib + ffmpeg 生成正弦/噪声，封面为纯色 PNG；无版权素材 |

## 4. 许可证要点核查

- **MIT / Apache-2.0 / BSD / Unlicense**：均为宽松许可，静态链接分发无义务冲突（保留版权声明即可）。
- **MPL-2.0（Symphonia）**：文件级弱 copyleft。本项目只调用其公开 API、不改其源码，故无需开源本项目代码；分发时需随附 Symphonia 的 LICENSE 与源码（或其修改文件）。
- **Unicode-DFS-2016（unicode-ident）**：随数据文件附带许可声明即可，无传染。
- **wasi（Apache-2.0 WITH LLVM-exception）**：编译期/嵌入式 target 依赖，无运行时义务。
- **SQLite（bundled）**：SQLite 源码为**公有领域**，rusqlite 包装为 MIT，无义务。
- **无 GPL / AGPL / SSPL**：全图（含计划项）不含强 copyleft；FFmpeg 仅工具用途且不分发。
