# Aero Music — API 契约 v2（v1 基线与第 2 轮增量）

> **v2 增量冻结**：`apiVersion="2.0"`、`appVersion="0.2.0"`；协议 `protocolVersion="1"` 与以下 §1–§11 全部 v1 形状向后兼容。第 2 轮新增方法、字段、事件与能力标志见独立冻结文档 **[`api-contract-v2-delta.md`](api-contract-v2-delta.md)**，与本文件共同构成唯一权威边界。下文保留 v1 冻结文本作基线（其中“第 2 轮待做/预留为 false”等描述由 v2 增量覆盖）。

> 本文件是第 1 轮冻结的前后端接口契约，是第 2–7 轮（后端扩展、桌面/移动前端、来源插件）的**唯一权威边界**。
> 线上字段一律 `camelCase`；错误码一律 `snake_case`。字段名以 `crates/aero-core/src/**` 源码为准（source of truth）。
> 本文件随 `aero-core` 冻结；v1 内只增不破，破坏性变更必须升 API 版本并另行评审。

## 目录

1. [版本与命名约定](#1-版本与命名约定)
2. [传输层](#2-传输层)
3. [帧格式（Envelope）](#3-帧格式envelope)
4. [错误码表](#4-错误码表)
5. [通用值约定](#5-通用值约定)
6. [数据结构](#6-数据结构)
7. [方法目录](#7-方法目录)
8. [事件表](#8-事件表)
9. [语义规则](#9-语义规则)
10. [兼容性策略与 v1.x 预留](#10-兼容性策略与-v1x-预留)
11. [可运行示例](#11-可运行示例)

---

## 1. 版本与命名约定

| 常量 | 值 | 含义 |
|---|---|---|
| `protocolVersion` | `"1"` | 帧/认证协议版本（`session.authenticate` 返回） |
| `apiVersion` | `"1.0"` | 接口契约语义版本（`app.ping` / `app.getInfo` 返回） |
| `appVersion` | `"0.1.0"` | daemon/应用版本（`CARGO_PKG_VERSION`） |

- **字段名**：线上 JSON 一律 `camelCase`（Rust 侧 `snake_case` + `#[serde(rename_all="camelCase")]`）。
- **时间**：Unix 毫秒 `i64`（字段名带 `Ms`，如 `tsMs`、`nowMs`、`startedAtMs`）或相对毫秒 `u64`（`positionMs`、`durationMs`、`listenedMs`）。
- **路径**：对外一律**绝对路径字符串**；Windows 反斜杠原样保留，不强制 `/`。
- **空参数**：`params` 省略等价 `{}`。
- **请求 id**：客户端建议用字符串；数字与 `null` 也接受并按原样回显（便于简单客户端用计数器）。

---

## 2. 传输层

两种传输承载同一套 JSONL 帧与同一套方法，语义完全一致。

### 2.1 stdio（受信父进程）

- `aero-daemon --transport stdio`（默认）。后端直接服务 stdin/stdout。
- stdio 连接**自动信任**：`session.authenticate` 返回 `{"authenticated":true,"alreadyTrusted":true}`，即使不调用也可直接请求。
- stdin EOF 触发优雅退出。

### 2.2 TCP loopback（`127.0.0.1` + `runtime.json` + token 握手）

- `aero-daemon --transport tcp [--port <u16>]`。`--port` 默认 `0`（临时端口）。仅绑定 `127.0.0.1`，不对外网暴露。
- 启动时生成 **32 位 hex token**，原子写 `<data_dir>/runtime.json`（tmp+rename）：

```json
{"pid": 12345, "port": 53127, "token": "9f3c…(32 hex)…", "startedAtMs": 1700000000000, "appVersion": "0.1.0", "dataDir": "C:\\Users\\…\\AeroMusic\\data"}
```

- 退出时删除（仅当 pid 是自己）。
- **认证握手**：连接后第一条**必须**是 `session.authenticate {"token":"…"}`。
  - 成功 → `{"id":…,"ok":true,"result":{"authenticated":true,"protocolVersion":"1"}}`，此后该连接才接收事件并可调用其它方法。
  - 未认证调用其它方法（含 `app.ping`）→ `unauthenticated`。
  - token 错误 → `forbidden`（保持未认证）。

### 2.3 帧规则

- 每行一个 JSON，`\n` 结尾；单行上限 **8 MiB**；空行忽略。
- 非法 JSON / 不匹配请求信封 → 回 `{"id":null,"ok":false,"error":{"code":"invalid_request","message":"…","retryable":false}}` 并继续。
- 日志只写 stderr，绝不污染 stdout。

---

## 3. 帧格式（Envelope）

### 3.1 请求（client → server）

```json
{"id":"1","method":"playback.play","params":{"trackIds":["trk_…"]}}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | string \| number \| null | 客户端自定义，回显原值 |
| `method` | string | 点分方法名（见 §7） |
| `params` | object | 省略等价 `{}` |

### 3.2 响应（server → client）

成功：

```json
{"id":"1","ok":true,"result":{…}}
```

失败：

```json
{"id":"1","ok":false,"error":{"code":"not_found","message":"track not found","details":{"trackId":"trk_x"},"retryable":false}}
```

`result` 与 `error` 互斥；`ok` 指示哪个存在。`error` 对象字段：

| 字段 | 类型 | 说明 |
|---|---|---|
| `code` | string | `ErrorCode`（§4） |
| `message` | string | 人类可读，可含中文 |
| `details` | object \| null | 可选，结构化补充（如越界 `{index,len}`） |
| `retryable` | boolean | 恒有值，默认 `false` |

### 3.3 事件（server → client，无 `id`）

```json
{"event":"state.changed","seq":12,"tsMs":1700000000000,"data":{…}}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `event` | string | 事件名（§8） |
| `seq` | u64 | 全局单调，从 1 起，按连接递增 |
| `tsMs` | i64 | 服务端事件时刻 |
| `data` | object | 事件载荷 |

- 事件总线向**已认证**连接广播。响应与事件的相对顺序**不保证**（单连接写线程串行写）。
- 进度类事件（`playback.progress`、`scan.progress`）可用有界队列，满则丢最旧；`state.changed` 与 `library.changed` 不得静默丢失（慢连接可断开）。

---

## 4. 错误码表

15 个 `ErrorCode`（`aero-core/src/protocol.rs`，线上 `snake_case`）：

| 错误码 | 含义 / 触发 |
|---|---|
| `invalid_request` | 帧不是合法 JSON 或不匹配请求信封 |
| `invalid_params` | 参数缺失 / 类型错 / 越界 / 校验失败（如 accent 格式、`positionMs` 越界、队列 `index` 越界） |
| `method_not_found` | 方法名不在本 API 版本中 |
| `not_found` | 引用的实体不存在（track/playlist/cover/album/artist/radio 无结果） |
| `conflict` | 与当前状态冲突（重名歌单、无可撤销、seek 于非 Playing/Paused、扫描无授权根、`playback.resume` 空队列） |
| `unauthenticated` | TCP 连接尚未认证 |
| `forbidden` | 当前上下文/授权策略不允许（TCP token 错误） |
| `unsupported` | 方法存在但本构建/平台不提供该能力 |
| `root_not_authorized` | `library.scan` 指定的 `roots` 中存在非授权根 |
| `scan_in_progress` | 已有扫描任务在运行（`details.jobId`） |
| `audio_device_unavailable` | 无可用音频输出设备或设备打不开 |
| `track_unavailable` | 曲目文件缺失 / 离线 / 不可读 |
| `decode_failed` | 文件存在但无法解码（损坏或不受支持的编码） |
| `storage_error` | 持久化存储失败（SQLite I/O、Schema…） |
| `internal` | 未预期内部失败（详情只记服务端日志） |

---

## 5. 通用值约定

### 5.1 标识符（ID）

透明字符串，前缀自描述；生成用 UUID v4；实体生命周期内稳定（曲目在介质离线时**保持同一 id**）。

| 前缀 | 实体 |
|---|---|
| `trk_` | 曲目 TrackId |
| `art_` | 歌手 ArtistId |
| `alb_` | 专辑 AlbumId |
| `gen_` | 流派 GenreId |
| `pls_` | 歌单 PlaylistId |
| `fld_` | 授权文件夹/根 FolderId |
| `rad_` | 电台 RadioId |
| `cov_` | 封面 CoverId（内容寻址：`cov_<sha256 hex>`） |
| `src_` | 来源适配器 SourceId（内置 `src_local`） |

队列条目标识 `QueueUid` 是 `u64`（`uid` 字段，队列重排时稳定）。**当前曲目指针按 uid 存**，重排不丢当前项。

### 5.2 枚举线上值（camelCase 字符串）

| 枚举 | 值 |
|---|---|
| `PlaybackStatus` | `stopped` \| `playing` \| `paused` \| `error` |
| `PlayMode` | `sequential` \| `repeatAll` \| `repeatOne` \| `shuffle` |
| `Availability` | `available` \| `offline` \| `missing` \| `unreadable` |
| `FolderStatus` | `online` \| `offline` |
| `ThemeMode` | `system` \| `light` \| `dark` |
| `SortField` | `title` \| `artist` \| `album` \| `dateAdded` \| `playCount` \| `lastPlayed` \| `duration` |
| `SortOrder` | `asc` \| `desc` |
| `AuthStatus` | `anonymous` \| `signedIn` |
| `LyricsSource` | `none` \| `sidecar` \| `embedded` |
| `RadioKind` | `library` \| `favorites` \| `artist` \| `album` \| `genre` |

---

## 6. 数据结构

> 字段即线上 JSON（camelCase）。带 `?` 者可能缺省（`skip_serializing_if`）；`=默认` 者反序列化缺省时回退默认值。

### 6.1 `AppState`（权威快照，`app.getState` / `state.changed`）

```json
{
  "revision": 42,
  "playback": { …PlaybackState… },
  "queue": { …QueueView… },
  "view": { …ViewState… },
  "auth": { …AuthState… },
  "settings": { …AppSettings… }
}
```

| 字段 | 类型 |
|---|---|
| `revision` | u64，后端单调修订号，每次权威变更 +1 |
| `playback` | `PlaybackState` |
| `queue` | `QueueView` |
| `view` | `ViewState` |
| `auth` | `AuthState` |
| `settings` | `AppSettings` |

前端**只消费**该权威源，不得另建第二套状态。

### 6.2 `PlaybackState`

```json
{"status":"playing","trackId":"trk_…","positionMs":12345,"durationMs":210000,
 "volume":0.8,"muted":false,"mode":"sequential","error":null}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `status` | `PlaybackStatus` | 播放态 |
| `trackId` | string? | 当前曲目 id |
| `positionMs` | u64 | 真实输出时钟（已渲染曲目帧/输出采样率），非墙钟 |
| `durationMs` | u64 | 当前曲目时长 |
| `volume` | f32 | `0.0..=1.0` 线性增益（默认 `0.8`） |
| `muted` | bool | 静音 |
| `mode` | `PlayMode` | 播放模式 |
| `error` | `PlaybackErrorInfo`? | 最近一次播放失败（含 `code`,`message`,`trackId?`,`autoSkipped`） |

### 6.3 `QueueView`

```json
{"items":[{"uid":1,"trackId":"trk_…","track":{…Track…}}],
 "currentIndex":0,"currentUid":1,"mode":"sequential",
 "canUndo":true,"undoDepth":1,"revision":5}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `items` | `QueueItemView[]` | `{uid, trackId, track?}`；`track` 缺省表示库内已无该行（墓碑化后不应出现） |
| `currentIndex` | number? | 当前项在显示序中的下标（0 起） |
| `currentUid` | number? | 当前项 uid |
| `mode` | `PlayMode` | 队列模式 |
| `canUndo` | bool | 是否可撤销 |
| `undoDepth` | u32 | 撤销栈深度（≤64） |
| `revision` | u64 | 队列修订号 |

### 6.4 `Track`

```json
{"id":"trk_…","title":"星尘漫游","artists":[{"id":"art_…","name":"林深"}],
 "album":{"id":"alb_…","name":"轨道之外"},"albumArtist":"林深",
 "genres":[{"id":"gen_…","name":"Electronic"}],"trackNo":3,"discNo":2,"year":2026,
 "durationMs":2000,"bitrateKbps":192,"sampleRateHz":44100,"channels":2,
 "format":"mp3","filePath":"C:\\…\\x.mp3","folderId":"fld_…","fileSize":123456,
 "cover":{"id":"cov_…","mime":"image/jpeg","byteSize":2048,"width":300,"height":300},
 "lyricsAvailable":true,"availability":"available","availabilityReason":null,
 "playCount":12,"playedMs":24000,"favorite":true,"dateAddedMs":1700000000000,
 "lastPlayedAtMs":1700000001000,"sourceId":"src_local","tagEncoding":"gb18030"}
```

字段：`id, title, artists: ArtistRef[], album?: AlbumRef, albumArtist?: string, genres: GenreRef[], trackNo?: u32, discNo?: u32, year?: i32, durationMs: u64, bitrateKbps?: u32, sampleRateHz?: u32, channels?: u16, format: string(mp3|flac|m4a|ogg|opus|wav), filePath: string, folderId: string, fileSize: u64, cover?: CoverRef, lyricsAvailable: bool, availability: Availability, availabilityReason?: string, playCount: u32, playedMs: u64, favorite: bool, dateAddedMs: i64, lastPlayedAtMs?: i64, sourceId: string, tagEncoding?: string`。

`ArtistRef = {id,name}`、`AlbumRef = {id,name}`、`GenreRef = {id,name}`、`CoverRef = {id,mime,byteSize,width?,height?}`。

### 6.5 `Album` / `Artist` / `Playlist` / `PlaylistDetail` / `HistoryEntry`

- **Album**：`{id, name, albumArtist?, year?, cover?, trackCount: u32, durationMs: u64, artists: ArtistRef[]}`。
- **Artist**：`{id, name, albumCount: u32, trackCount: u32, cover?}`。
- **Playlist**：`{id, name, description, trackCount: u32, durationMs: u64, createdAtMs, updatedAtMs, builtin: bool}`。
- **PlaylistItem**：`{position: u32, trackId, addedAtMs, track?: Track}`。
- **PlaylistDetail**：`{playlist: Playlist, items: PlaylistItem[]}`。
- **HistoryEntry**：`{id: i64, trackId, track?: Track, startedAtMs, endedAtMs, listenedMs: u64, completed: bool}`。

### 6.6 `Folder`

`{id, path, isRoot: bool, authorized: bool, status: FolderStatus, lastScanAtMs?: i64, trackCount: u32}`。

### 6.7 `Lyrics` / `LyricLine`

- **Lyrics**：`{source: LyricsSource, synced: bool, lines: LyricLine[]}`。
- **LyricLine**：`{timeMs?: u64, text: string}`（同步歌词有 `timeMs`，纯文本无）。

### 6.8 `SourceDescriptor`

`{id, kind, name, description, enabled: bool, builtin: bool, capabilities: string[]}`。

内置 `local`：`{id:"src_local", kind:"local_folders", name:"本地曲库", capabilities:["scan","play","tags","cover","lyrics"], builtin:true}`。

### 6.9 `AppSettings` / `UiSettings` / `LibrarySettings` / `StorageSettings`

- **AppSettings**：`{ui, library, storage}`。
- **UiSettings**：`{theme: ThemeMode, accent: "#RRGGBB", reduceMotion: bool, language: "zh-CN"}`（默认 `system` / `#C26B4E` / `false` / `zh-CN`）。
- **LibrarySettings**：`{scanOnStartup: false, followSymlinks: false, legacyEncodingDetection: true, coverCacheMaxMb: 128, maxConsecutiveFailures: 8}`。
- **StorageSettings**：`{cacheMaxMb: 512}`。

校验：`accent` 匹配 `^#[0-9A-Fa-f]{6}$`；`coverCacheMaxMb` ∈ `4..=4096`；`maxConsecutiveFailures` ∈ `0..=100`；`language` 非空。

### 6.10 `LibraryFilter` / `ViewState`

- **LibraryFilter**：`{artistId?, albumId?, genreId?, folderId?, favoritesOnly: bool, includeUnavailable: bool}`（默认 `includeUnavailable=true`，离线曲目灰显可见）。
- **ViewState**：`{filter: LibraryFilter, sort: SortField, order: SortOrder}`（默认 `title`/`asc`）。

### 6.11 `AuthState`

`{status: AuthStatus, userId?, displayName?}`。第 1 轮恒 `{status:"anonymous"}`。

### 6.12 `Capabilities`（`app.getCapabilities`）

```json
{"apiVersion":"1.0","appVersion":"0.1.0","platform":"windows","transports":["stdio","tcp-loopback"],
 "audio":{"backend":"wasapi-shared","sharedMode":true,"exclusiveMode":false,"deviceName":"…",
          "sampleRateHz":48000,"channels":2,"bufferMs":null,
          "decodeFormats":["mp3","flac","m4a","aac","ogg","opus","wav"],
          "dspHooks":["gain","mute","volume_ramp"],
          "dspReserved":["crossfade","gapless","replay_gain","equalizer","fft_analysis"]},
 "library":{"incrementalScan":true,"backgroundScan":true,"cancellableScan":true,
            "legacyId3Detection":true,"offlineAvailabilityTracking":true,"readOnlySourceFiles":true,
            "coverExtraction":true,"pinyinIndexFields":true,"embeddedLyrics":true,"sidecarLrc":true,
            "formats":["mp3","flac","m4a","aac","ogg","opus","wav"]},
 "playback":{"playPauseToggle":true,"seek":true,"nextPrevious":true,"volume":true,"mute":true,
             "modes":["sequential","repeatAll","repeatOne","shuffle"],"queueUndo":true,
             "shuffleFairCycle":true,"persistAndRestore":true,"autoSkipUnplayable":true,
             "gapless":false,"crossfade":false,"replayGain":false,"equalizer":false,"fftAnalysis":false},
 "systemMedia":{"systemMediaControls":false,"smtcMetadataHooks":true,"smtcCommandHooks":true},
 "sources":[…SourceDescriptor…],
 "limits":{"maxQueueLength":100000,"maxPlaylistNameChars":120,"maxCoverBytes":8388608,
           "searchDefaultLimit":50,"searchMaxLimit":500,"undoDepth":64}}
```

`audio` 字段填**实测设备信息**；`sources` 来自库内 `source.list`。前端一律 feature-detect，不硬编码。

### 6.13 `ScanProgress` / `ScanSummary`（扫描事件载荷）

- **ScanProgress**：`{jobId, phase: "discovering"|"scanning"|"finalizing"|"completed"|"failed"|"cancelled", scanned, total?, added, updated, restored, unchanged, offline, missing, failed, currentPath?}`。
- **ScanSummary**：`{jobId, state: "completed"|"failed"|"cancelled", startedAtMs, finishedAtMs, durationMs, totalFiles, added, updated, restored, unchanged, offline, missing, failed, skipped, coversExtracted, roots: string[], error?}`。

---

## 7. 方法目录

统一 `dispatch(method, params)`；`→` 为 `result` 顶层 JSON。所有状态变更命令在响应后触发 `state.changed` 或 `library.changed`（见 §8）。

### 系统

| 方法 | 参数 | 返回 | 错误 |
|---|---|---|---|
| `app.ping` | `{}` | `{pong:true, nowMs, appVersion, apiVersion}` | — |
| `app.getCapabilities` | `{}` | `Capabilities` | — |
| `app.getState` | `{}` | `AppState` | — |
| `app.getInfo` | `{}` | `{dataDir, dbPath, coversDir, pid, uptimeMs, appVersion, apiVersion, protocolVersion, audioDevice, audioAvailable: boolean, audioError?: string}` | — |
| `app.shutdown` | `{}` | `{shuttingDown:true}`（仅 daemon：响应后退出） | — |
| `session.authenticate` | `{token}` | `{authenticated:true, protocolVersion:"1", alreadyTrusted?:bool}` | `forbidden`(token 错) |

### 设置 / 视图 / 认证

| 方法 | 参数 | 返回 | 错误 |
|---|---|---|---|
| `settings.get` | `{}` | `AppSettings` | — |
| `settings.update` | `{patch:{ui?,library?,storage?}}` | `AppSettings`（深合并 + 校验 + 持久化） | `invalid_params` |
| `view.set` | `{filter?: LibraryFilter, sort?: SortField, order?: SortOrder}` | `ViewState` | `invalid_params` |
| `ui.setTheme` | `{mode: ThemeMode, accent?: string, reduceMotion?: bool}` | `UiSettings` | `invalid_params` |
| `auth.get` | `{}` | `AuthState`（第 1 轮 `{status:"anonymous"}`） | — |

### 队列（均可撤销，越界 `invalid_params` 带 `details{index,len}`）

| 方法 | 参数 | 返回 | 说明 |
|---|---|---|---|
| `queue.get` | `{}` | `QueueView` | |
| `queue.set` | `{trackIds:[...], startIndex?:u32}` | `QueueView` | 替换队列，停止当前播放，选 `startIndex` 或 0 |
| `queue.add` | `{trackIds:[...]}` | `QueueView` | 追加末尾（稍后播放），不打断当前；空队列则首曲成 current |
| `queue.playNext` | `{trackIds:[...]}` | `QueueView` | 插到 current 之后（插播下一首），不打断当前 |
| `queue.remove` | `{index:u32}` | `QueueView` | 删当前且播放中→自动播后继；暂停→加载后继暂停于 0；空→停止 |
| `queue.move` | `{from:u32, to:u32}` | `QueueView` | 最终位置语义，当前曲目跟随 |
| `queue.clear` | `{}` | `QueueView` | 停播、清空 |
| `queue.undo` | `{}` | `QueueView` | 无可撤销→`conflict`；恢复内容与 current |
| `queue.jump` | `{index:u32}` | `QueueView` | 选中；Playing→立即播目标；Paused→加载暂停于 0；Stopped→仅选中 |

### 播放

| 方法 | 参数 | 返回 | 错误 |
|---|---|---|---|
| `playback.play` | `{trackIds?, startIndex?, trackId?, paths?}` | `PlaybackState` | `track_unavailable`/`decode_failed`(全失败，首因) |
| `playback.pause` | `{}` | `PlaybackState` | |
| `playback.resume` | `{}` | `PlaybackState` | `conflict`(队列空) |
| `playback.toggle` | `{}` | `PlaybackState` | |
| `playback.stop` | `{}` | `PlaybackState`（`stopped`、`positionMs 0`、current 保留） | |
| `playback.seek` | `{positionMs: u64}` | `PlaybackState`（钳制 `[0,duration-1]`） | `conflict`(非 Playing/Paused) |
| `playback.next` | `{}` | `PlaybackState` | |
| `playback.prev` | `{restartIfLate?: bool=true}` | `PlaybackState` | |
| `playback.setVolume` | `{volume: f32}` | `PlaybackState` | `invalid_params`(越界) |
| `playback.setMuted` | `{muted: bool}` | `PlaybackState` | |
| `playback.setMode` | `{mode: "sequential"\|"repeatAll"\|"repeatOne"\|"shuffle"}` | `PlaybackState`（同时更新队列模式） | `invalid_params`(无效值) |
| `playback.getState` | `{}` | `PlaybackState`（实时位置） | |

`playback.play` 语义：
- `trackIds`：替换队列并从 `startIndex`(默认 0) 播放。
- `paths`：先 `library.importFiles` 再同上。
- `trackId`：在队列中则跳转播放，否则插播下一首并播放。
- 全无：`Paused`→resume；否则从 current（无 current 则首曲）起播（`Stopped`/`Error` 从 0，`Paused` 从暂停位）。
- 首曲失败自动按队列顺序跳过不可用/解码失败曲目（上限 `maxConsecutiveFailures`）；全部失败→`track_unavailable` 或 `decode_failed`（首因），state 置 `error` 并记录 error，发 `playback.error`。

### 曲库

| 方法 | 参数 | 返回 | 错误 |
|---|---|---|---|
| `library.addRoot` | `{path}` | `Folder` | `invalid_params`(不存在/非目录) |
| `library.removeRoot` | `{folderId}` | `{removed:true, offlineTracks:u32}` | |
| `library.listRoots` | `{}` | `{items:[Folder]}` | |
| `library.scan` | `{full?:bool=false, roots?:[FolderId]}` | `{jobId, state:"running"}` | `scan_in_progress`(details.jobId) / `conflict`(无授权根) / `root_not_authorized` |
| `library.scanStatus` | `{}` | `{running, jobId?, progress?:ScanProgress, lastSummary?:ScanSummary}` | |
| `library.cancelScan` | `{}` | `{cancelling:bool}` | |
| `library.importFiles` | `{paths:[string]}` | `{tracks:[Track], failed:[{path,error}], imported:u32}` | `invalid_params`(空 paths) |
| `library.getTrack` | `{trackId}` | `Track` | `not_found` |
| `library.listTracks` | `{filter?,sort?,order?,offset?:u32=0,limit?:u32=200}` | `{total,offset,limit,items:[Track]}` | |
| `library.search` | `{query, limit?:u32=50, offset?:u32=0}` | `{query,total,offset,limit,items:[Track]}` | |
| `library.listAlbums` | `{offset?:u32=0,limit?:u32=200}` | `{total,offset,limit,items:[Album]}` | |
| `library.getAlbum` | `{albumId}` | `{album:Album, tracks:[Track]}` | `not_found` |
| `library.listArtists` | `{offset?:u32=0,limit?:u32=200}` | `{total,offset,limit,items:[Artist]}` | |
| `library.getArtist` | `{artistId}` | `{artist:Artist, albums:[Album], tracks:[Track]}` | `not_found` |
| `library.getLyrics` | `{trackId}` | `Lyrics`（无歌词→`{source:"none",synced:false,lines:[]}`） | |
| `library.getCover` | `{coverId}` | `{id,mime,byteSize,dataBase64}` | `not_found` |
| `library.getStats` | `{}` | `LibraryStats` | |
| `source.list` | `{}` | `{items:[SourceDescriptor]}` | |
| `cache.stats` | `{}` | `{coversDir, files:u32, bytes:u64, maxBytes:u64, covers:u32}` | |
| `cache.clear` | `{}` | `{removedFiles:u32, freedBytes:u64}`（清封面缓存 + covers 行 + tracks.coverId；`library.changed`） | |

`LibraryStats` = `{tracks, availableTracks, offlineTracks, missingTracks, albums, artists, playlists, favorites, totalDurationMs}`。

### 歌单

| 方法 | 参数 | 返回 | 错误 |
|---|---|---|---|
| `playlist.list` | `{}` | `{items:[Playlist], total}` | |
| `playlist.get` | `{playlistId}` | `PlaylistDetail` | `not_found` |
| `playlist.create` | `{name, description?}` | `Playlist` | `invalid_params`(空名) / `conflict`(重名) |
| `playlist.rename` | `{playlistId, name}` | `Playlist` | |
| `playlist.delete` | `{playlistId}` | `{deleted:true}` | |
| `playlist.addTracks` | `{playlistId, trackIds:[...], position?:u32}` | `Playlist` | `invalid_params`(position 越界) / `not_found`(track) |
| `playlist.removeItem` | `{playlistId, position:u32}` | `Playlist` | `invalid_params` |
| `playlist.moveItem` | `{playlistId, from:u32, to:u32}` | `Playlist` | `invalid_params` |

### 收藏 / 历史 / 电台

| 方法 | 参数 | 返回 | 错误 |
|---|---|---|---|
| `favorites.list` | `{offset?:u32=0,limit?:u32=200}` | `{total,offset,limit,items:[Track]}` | |
| `favorites.add` | `{trackId}` | `{trackId, favorite:true}` | `not_found` |
| `favorites.remove` | `{trackId}` | `{trackId, favorite:false}` | |
| `favorites.toggle` | `{trackId}` | `{trackId, favorite:bool}` | |
| `history.list` | `{offset?:u32=0,limit?:u32=50}` | `{total,offset,limit,items:[HistoryEntry]}` | |
| `history.clear` | `{}` | `{cleared:u32}`（仅清历史，播放次数保留） | |
| `radio.start` | `{kind:"library"\|"favorites"\|"artist"\|"album"\|"genre", seedId?, limit?:u32=50, play?:bool=true}` | `PlaybackState` | `not_found`(无曲目) / `invalid_params`(artist/album/genre 缺 seedId) |

`radio.start`：从可用曲目筛选 → 洗牌 → 替换队列并设 `shuffle` → 默认播放。

未知方法 → `method_not_found`。

---

## 8. 事件表

| 事件名 | 载荷 `data` | 触发 |
|---|---|---|
| `state.changed` | `AppState` | 每次权威状态变更（播放态/当前曲目/队列/音量/静音/模式/视图/设置/主题/认证） |
| `playback.progress` | `{trackId, positionMs, durationMs}` | 播放中高频进度（≈4 Hz 节流），不带全量状态 |
| `playback.error` | `{code, message, trackId, autoSkipped, consecutiveFailures}` | 曲目加载/解码失败 |
| `scan.progress` | `ScanProgress` | 后台扫描进度（节流） |
| `scan.completed` | `ScanSummary` | 扫描结束（成功/失败） |
| `library.changed` | `{revision}` | 曲库内容变化（tracks/albums/playlists/favorites） |
| `notice` | `{level, message, code?}` | 供 UI toast 的人类可读通知 |

---

## 9. 语义规则

### 9.1 模式 / next / prev / seek

- **顺序 `sequential`**：0..n 播完停。**列表循环 `repeatAll`**：0..n 循环。**单曲循环 `repeatOne`**：自然结束重复当前曲，手动 `next`/`prev` 仍移动到相邻曲。**随机 `shuffle`**：洗牌排列，每轮每首恰好一次；新一轮避免以刚结束的曲目开头（及上一首），不出现短期 A,B,A,B。
- **`next`**：Playing/Paused→按模式播下一曲；Stopped/Error→仅选中下一曲保持 Stopped；队列空→no-op。
- **`prev`**：`positionMs > 3000` 且 `restartIfLate`→重播当前（播放中 seek 0 继续，暂停中 seek 0 保持暂停）；否则按模式退一首并播放；首曲无环→重播当前。
- **`seek`**：仅 Playing/Paused 合法，钳制 `[0, duration-1]`；暂停中 seek 后 `positionMs` 立即反映目标位置，resume 从新位置继续。seek 精度目标 ≤30ms。

### 9.2 恢复 / 撤销

- 重启后自动恢复队列、当前曲目、播放进度、音量、模式（队列快照持久化；撤销栈仅内存、有界 64）。
- **Undo**：结构编辑（set/add/playNext/remove/move/clear）压撤销快照；`undo` 恢复内容与 current；当前状态为 Playing/Paused 则同步播放状态，Stopped 仅恢复队列。

### 9.3 真实播放计数

- 每次为某曲目开始出声/加载建立 play session（`started_at=now`，`last_played_at=now`）。
- 每 tick 累加实际播放时长（引擎 position 增量，上限为墙钟增量；暂停不计）；每 ~5s 持久化 `played_ms` 增量与 session。
- 阈值 `min(30_000, max(1_000, duration/2))`：累计 `listened ≥ 阈值` 时 `playCount` +1（同一 session 只加一次）。短曲（<60s）听一半计一次；长曲 30s。自然播完视为达标（`completed=true`）。
- 切歌/暂停/停止/退出 flush session；重启后恢复继续累计（不重复计数）。
- 自动跳过的损坏曲目**不计**播放次数/时长，只发 `playback.error`。

### 9.4 扫描 / 离线 / 只读

- **只读铁律**：默认对原音频文件严格只读；标签编辑只写应用库，绝不改写/移动/删除用户原文件。扫描前后原文件哈希一致。
- **授权根**：只扫用户显式授权的目录。`importFiles` 会把每个文件的父目录确保为 root（addRoot 语义）。
- **增量**：按 `file_path` 唯一 upsert；离线介质（移动盘/网络卷未挂载、`!is_dir()`、盘符不存在）→ 根置 `offline`，其下曲目标 `offline` + reason `root_unreachable`；**绝不物理删除**曲目/收藏/歌单/历史/计数。根内消失文件 → `missing` + `file_not_found`。恢复后指纹一致 → `restored`，`availability=available`，关联完好。
- **容错**：损坏文件不 panic，`failed` 计数（已有曲目置 `unreadable` + `tag_read_failed`，新文件不建行）。
- **扫描不阻塞**：后台线程；每 20 文件或 ≥150ms 发一次进度；`cancel` 逐文件检查；不接触音频输出/CoreAudio。

### 9.5 自动跳过

- 播放/切歌时首曲或后续曲目解码失败，按队列顺序跳过（上限 `maxConsecutiveFailures`）；每次跳过发 `playback.error`（含 `autoSkipped:true`、`consecutiveFailures`）。全部失败→首因错误码，state 置 `error`。

### 9.6 封面缓存

- 封面按内容 sha256 寻址（`cov_<hex>`），存 `<data_dir>/cache/covers/`，先写临时文件再 rename；提取失败不影响入库。超过 `coverCacheMaxMb` 按 LRU（`list_lru_covers`）清理。`cache.clear` 清文件 + covers 行 + 清空 `tracks.coverId`。

### 9.7 编码容错（老标签）

- MP3 文本标签自研 ID3v2 reader（v2.2/2.3/2.4）+ ID3v1 兜底。编码字节 0（Latin-1）若含 `0x80+` 字节启用自动探测：严格 UTF-8 优先，否则 `chardetng` 限制候选集 `{GB18030, Shift_JIS, Big5, EUC-KR, windows-1252}`，默认优先级 GB18030 → Shift_JIS → windows-1252；支持 NUL 截断、去尾部填充。`tag_encoding` 记录 `utf-8/utf-16/gb18030/shift_jis/windows-1252/…`。
- 非 MP3 容器（FLAC/OGG/OPUS/M4A/WAV）用 `lofty`（UTF-8 原生）；无标签用文件名（去扩展名）作 title。
- 多歌手拆分：按 NUL、`;`、`；`、`、`、` / `、` feat. `、` ft. `、` & `；ID3v2.3 TPE1 额外把 `/` 视为分隔符。`album_artist` 不拆。多碟 `DiscNumber` 保留。

---

## 10. 兼容性策略与 v1.x 预留

### 10.1 兼容性承诺

- v1 内**只增不破**：新增方法、新增可选字段、新增事件、新增能力项都向后兼容；已冻结的方法名/字段名/错误码不得改名或删除。
- 前端必须通过 `app.getCapabilities` feature-detect，不得硬编码构建/平台假设。
- 破坏性变更必须升 `apiVersion`（`1.0` → `2.0`）并另行评审，旧客户端通过 `apiVersion` 协商降级。

### 10.2 已冻结形状的预留（v1.x 翻 `true` / 增方法）

| 项 | 状态（第 1 轮） | 挂点 |
|---|---|---|
| SMTC（Windows 系统媒体传输控制） | `systemMediaControls=false`，`smtcMetadataHooks=true`、`smtcCommandHooks=true` | 播放状态事件模型已暴露元数据 + 指令桥接点，第 2 轮接入不改协议 |
| 真无缝 / 交叉淡化 / ReplayGain / 10 段 EQ / FFT | `gapless/crossfade/replayGain/equalizer/fftAnalysis=false` | 音频管线 `dspHooks`/`dspReserved` 已留槽位 |
| 独占 WASAPI / 位完美输出 | `exclusiveMode=false`（共享模式铁律） | 第 2 轮可选高级项 |
| 来源插件（网络/云/电台） | 仅 `src_local` | `SourceDescriptor` 形状已冻结，`sources` 能力声明 |
| 备份 / 导出导入 | 未实现 | 存储层预留（§10.3） |
| 移动端音频输出 | 未实现 | `aero-audio` 需按平台接 cpal/oboe 桥（见 tech-selection） |
| 云账号 | `AuthState={status:"anonymous"}` | `AuthState` 形状已冻结 |

### 10.3 存储预留

- 数据与缓存限定在本应用专属目录（或用户指定位置）：`<data_dir>/aero.sqlite`、`<data_dir>/cache/covers/`。有容量边界（`cacheMaxMb`/`coverCacheMaxMb`）、可清理、可从曲库重建。
- Schema 版本管理与迁移框架（`schema_migrations` + `PRAGMA user_version`，WAL，`synchronous=NORMAL`，`busy_timeout=5000`）；第 3 轮备份/导出导入在此基础上扩展。

---

## 11. 可运行示例

### 11.1 CLI（`aero` 全部走协议，不绕过 service 直改库）

```bash
aero --version
aero status --json                # 人类/JSON 状态
aero play "C:\music\a.mp3" "C:\music\b.flac"   # 先 importFiles 再 play
aero pause ; aero toggle ; aero next ; aero prev
aero seek 1:05                    # mm:ss
aero volume 50 ; aero volume +5   # 读当前 state 再调
aero mute on
aero mode shuffle                 # sequential|repeat-all|repeat-one|shuffle 别名
aero queue --json ; aero add "C:\music\c.ogg" ; aero playnext "C:\music\d.wav"
aero remove 3 ; aero move 1 4 ; aero clear ; aero undo ; aero jump 0
aero scan "C:\music" --full --no-wait ; aero roots
aero search 星尘 --limit 20 ; aero tracks ; aero albums ; aero artists
aero favorite trk_xxx ; aero favorites ; aero history
aero radio library --limit 50 ; aero playlists ; aero playlist create 我的歌单
aero capabilities ; aero daemon status ; aero help
```

退出码：`0` 成功；`1` 协议错误（stderr `错误[code]: message`）；`2` 用法/连接错误。

### 11.2 原始 JSONL（stdio，自动信任）

```jsonl
{"id":"1","method":"app.ping","params":{}}
{"id":"2","method":"app.getCapabilities","params":{}}
{"id":"3","method":"library.addRoot","params":{"path":"C:\\music"}}
{"id":"4","method":"library.scan","params":{"full":false}}
{"id":"5","method":"playback.play","params":{"trackIds":["trk_a","trk_b"]}}
{"id":"6","method":"playback.seek","params":{"positionMs":30000}}
{"id":"7","method":"app.shutdown","params":{}}
```

响应（顺序不保证与事件交错）：

```jsonl
{"id":"1","ok":true,"result":{"pong":true,"nowMs":1700000000000,"appVersion":"0.1.0","apiVersion":"1.0"}}
{"id":"4","ok":true,"result":{"jobId":"scan-…","state":"running"}}
{"event":"scan.progress","seq":1,"tsMs":1700000000100,"data":{"jobId":"scan-…","phase":"scanning","scanned":20,"total":120,"added":18,"updated":0,"restored":0,"unchanged":2,"offline":0,"missing":0,"failed":0,"currentPath":"C:\\music\\x.mp3"}}
{"id":"5","ok":true,"result":{"status":"playing","trackId":"trk_a","positionMs":0,"durationMs":210000,"volume":0.8,"muted":false,"mode":"sequential","error":null}}
{"event":"state.changed","seq":2,"tsMs":1700000000200,"data":{"revision":9,"playback":{…},"queue":{…},"view":{…},"auth":{…},"settings":{…}}}
{"event":"playback.progress","seq":3,"tsMs":1700000000500,"data":{"trackId":"trk_a","positionMs":500,"durationMs":210000}}
```

### 11.3 TCP 认证会话

```bash
# 读运行时文件取 port 与 token
$ cat "$LOCALAPPDATA/AeroMusic/data/runtime.json"
{"pid":12345,"port":53127,"token":"9f3c…","startedAtMs":…,"appVersion":"0.1.0","dataDir":"…"}

# 连接后第一条必须是认证
{"id":"1","method":"session.authenticate","params":{"token":"9f3c…"}}
→ {"id":"1","ok":true,"result":{"authenticated":true,"protocolVersion":"1"}}

{"id":"2","method":"app.ping","params":{}}
→ {"id":"2","ok":true,"result":{"pong":true,"nowMs":…,"appVersion":"0.1.0","apiVersion":"1.0"}}
```
