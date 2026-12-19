# Round 1 内部架构冻结（Lead → 团队）

> 本文件是第1轮并行实现的内部接口契约（非对外文档）。外部接口以 `docs/contracts/api-contract.md` 为准；
> 若实现中发现本文件确有笔误，由 Lead 修订并在 commit 中记录，模块实现者不要自行改动共享文件。
>
> 项目根：`D:\dsh\aero-music-player`。构建统一用：
> `pwsh -NoProfile -File scripts/cargo.ps1 "test -p aero-core"`（把 cargo 命令写成**一个带引号的字符串**）。
>
> 已冻结的 crate：`aero-core`（`crates/aero-core/src/**`，Lead 所有）。先读 `crates/aero-core/src/lib.rs` 与各模块。
>
> **文件所有权（互斥，勿越界）**
> - Lead：`crates/aero-core/**`、`crates/aero-service/**`、`crates/aero-e2e/**`、根 `Cargo.toml`、`scripts/cargo.ps1`、`.gitignore`、`docs/PROJECT_INDEX.md`、`docs/handoff/**`、`docs/internal/**`
> - audio-eng：`crates/aero-audio/**`
> - store-eng：`crates/aero-store/**`
> - scanner-eng：`crates/aero-scanner/**`
> - transport-eng：`crates/aero-daemon/**`、`crates/aero-cli/**`
> - evidence-eng：`tools/**`、`tests/fixtures/**`（生成器与夹具）、`scripts/bench*.ps1`、`docs/evidence/**`（仅该目录）
> - docs-pro：`docs/decisions/**`、`docs/contracts/**`、`docs/licenses/**`
> - design-m4：`docs/design/**`
> - 不要执行 `git commit` / `git add`（Lead 统一提交）；不要改根 `Cargo.toml` 的 members（已有 8 个成员）；需要新依赖只改自己 crate 的 `Cargo.toml`。
> - 不要读取、搜索或参考 `D:\dsh` 下与本项目无关的任何目录（零窥探红线）；只在本项目根内工作。勿触碰 `D:\dsh\program`。
> - 完成后向 Lead 报告：改了哪些文件、验证命令与结果、未完成/风险点。

## 0. 环境事实（2026-12-17 盘点）

- Windows 11 家庭版 10.0.26300 x64；Rust 1.100.1（`stable-x86_64-pc-windows-msvc`），crates.io 可达。
- MSVC Build Tools 位于 `D:\DevTools\VSBuildTools`，不在默认 PATH → 用 `scripts/cargo.ps1`；若直接 `cargo`，先 `cmd /c "call D:\DevTools\VSBuildTools\VC\Auxiliary\Build\vcvars64.bat && cargo ..."`。
- 无 .NET SDK；Node 24 / Python 3.12 / ffmpeg 7 可用；默认音频输出设备存在（Intel SST + Conexant "Audio Device"）。
- 禁止使用 `D:\music`、`D:\CloudMusic` 等用户真实音乐目录作为测试素材；所有测试素材用合成音频，放 `tests/fixtures/audio/`。

## 1. 全局约定

- 协议线上字段 `camelCase`；错误码 `snake_case`（见 `aero_core::ErrorCode`）。
- 所有时间是 Unix 毫秒（`i64`）或相对毫秒（`u64`），字段名带 `Ms`。
- 路径：对外一律绝对路径字符串；Windows 反斜杠原样保留（不强制 `/`）。DB 内同一路径只允许一条 track（`UNIQUE(file_path)`）。
- Rust 版本 edition 2021；不引入重型运行时（不引 tokio/axum/tauri；线程用 std / crossbeam-channel）。
- 测试不依赖真实用户目录；用 `tempfile` 或 `std::env::temp_dir()` 下唯一子目录并在结束时清理。真实出声测试除外（它需要本机音频设备）。

## 2. `aero-audio`（audio-eng）

依赖建议：`cpal = "0.15"`（WASAPI 共享模式）、`symphonia = "0.5"`（features: mp3, aac, isomp4, flac, ogg, vorbis, opus, wav, pcm）、`rubato`（重采样；若 API 不合用可自写高质量线性/多相，但需注明）、`ringbuf` 或 `rtrb`（SPSC 无锁环）、`crossbeam-channel`、`aero-core`（Event 不需要，但可用其 PlayMode 以外类型不必）；`serde`/`serde_json`。

公开 API（必须与 `aero-service` 对齐，签名可加 `#[derive(...)]` 不必改）：

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputInfo {
    pub backend: String,        // Windows 下形如 "wasapi-shared"（说明为 cpal WASAPI 共享模式）
    pub device_name: String,
    pub sample_rate_hz: u32,
    pub channels: u16,
    #[serde(skip_serializing_if = "Option::is_none")] pub buffer_ms: Option<u32>,
    pub sample_format: String,  // "f32" | "i16" | "u16" | "i24" | "i32"
    pub shared_mode: bool,      // 恒 true；独占模式本轮绝不使用
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeInfo {
    pub codec: String,          // "mp3" | "flac" | "aac" | "vorbis" | "opus" | "pcm_s16le" ...
    pub container: String,      // "mp3" | "flac" | "mp4" | "ogg" | "wav"
    pub duration_ms: u64,
    pub sample_rate_hz: u32,
    pub channels: u16,
    #[serde(skip_serializing_if = "Option::is_none")] pub bitrate_kbps: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioErrorKind { DeviceUnavailable, FileNotFound, UnsupportedFormat, CorruptStream, Io, InvalidState, EngineStopped, Internal }

#[derive(Debug, Clone)]
pub struct AudioError { pub kind: AudioErrorKind, pub message: String } // impl Display + Error + From<std::io::Error> 等
pub type AudioResult<T> = Result<T, AudioError>;

#[derive(Debug, Clone)]
pub enum EngineEvent {
    TrackEnded { generation: u64 },
    Error { generation: u64, error: AudioError },
}

#[derive(Debug, Clone)]
pub struct LoadedInfo {
    pub generation: u64,
    pub duration_ms: u64,
    pub codec: String,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub start_position_ms: u64,
}

pub struct AudioEngine { /* ... */ } // Send + Sync；内部单 worker 线程拥有 cpal Stream 与解码器；Drop 时 shutdown
impl AudioEngine {
    pub fn new() -> AudioResult<Self>;                      // 打开默认输出设备（共享模式）并启动线程
    pub fn output_info(&self) -> OutputInfo;
    pub fn probe(path: &Path) -> AudioResult<ProbeInfo>;    // 静态探测，不占用输出设备
    pub fn play(&self, path: &Path, start_ms: u64) -> AudioResult<LoadedInfo>;        // 加载并开始播放（替换当前曲目）
    pub fn load_paused(&self, path: &Path, start_ms: u64) -> AudioResult<LoadedInfo>; // 加载但不发声，位置=start_ms
    pub fn pause(&self);                                    // 若正在播放→暂停；位置冻结
    pub fn resume(&self) -> AudioResult<()>;                // 从暂停位置继续；未加载→InvalidState
    pub fn stop(&self);                                     // 停止并丢弃当前曲目；位置归 0
    pub fn seek(&self, position_ms: u64) -> AudioResult<()>; // 播放中/暂停中均可；钳制到 [0,duration-1]；未加载→InvalidState
    pub fn set_volume(&self, volume: f32);                  // 钳制 0..=1，平滑增益
    pub fn set_muted(&self, muted: bool);
    pub fn position_ms(&self) -> u64;                       // 真实输出时钟（已渲染的曲目帧 / 输出采样率）
    pub fn duration_ms(&self) -> u64;
    pub fn is_playing(&self) -> bool;
    pub fn is_loaded(&self) -> bool;
    pub fn generation(&self) -> u64;
    pub fn poll_event(&self) -> Option<EngineEvent>;        // 非阻塞取事件
    pub fn shutdown(&self);
}
```

硬性行为要求：
1. **真实出声**：解码 → 声道映射 → 重采样到设备采样率 → 无锁环 → cpal 回调输出。禁止机器人式假进度。`position_ms` 必须由回调实际消费的曲目帧数推导（暂停时冻结、seek 后归位、end 时=曲目时长）。
2. **WASAPI 共享模式**：只用默认输出设备默认配置，`build_output_stream`（共享）；**绝不**独占。
3. 实时回调里不加锁、不分配、不打印；欠载补静音；音量/静音带 ~15–30ms 平滑避免爆音；切歌/停止可有极短淡出。
4. 暂停/停止时让 cpal Stream 暂停（或等效静音且不占 CPU）以压低空闲 CPU；空闲/暂停不得忙等。
5. 解码线程与回调通过 SPSC 环 + 控制通道交互；**快速连点/连续切歌（≥100 次交替 play/stop/seek）不卡死、不泄漏线程、旧 generation 的事件不得错误上报**。`play` 是同步握手：返回 Ok 表示已成功打开并开始；返回 Err 表示文件缺失/格式不支持/解码失败，引擎回到无负载状态（保留上次音量设置）。
6. 曲目自然播完（全部帧被回调消费）恰好发一次 `TrackEnded{generation}`；中途解码错误发 `Error{generation}` 并停止输出（不发 TrackEnded）；错误后引擎仍可继续 `play` 下一首。
7. `seek` 精度目标 ≤30ms；播放中与暂停中都须正确（暂停时 seek 后 `position_ms` 立即反映目标位置，resume 后从新位置继续）。
8. 支持容器：MP3、FLAC、M4A(AAC)、AAC(ADTS)、OGG(Vorbis)、Opus、WAV(PCM 16/24/float)。采样率 8k–192k（至少 22.05k/44.1k/48k/96k）、单声道/立体声/多声道降混。
9. `aero-audio-probe` 小工具（`[[bin]] name = "aero-audio-probe"`）：`probe <file>` 输出 ProbeInfo JSON；`play <file> [--ms <duration>]` 打印 OutputInfo、每 ~250ms 打印 position，播完退出。供 evidence-eng 做环回录音验证。
10. 测试（`crates/aero-audio/tests/`）：
    - 解码回归：对 `tests/fixtures/audio/` 下每种格式 fixture（若尚未生成，可先用测试内生成的 WAV；fixture 名见 §6）`probe` 成功且时长/采样率合理；生成 440Hz WAV 用 `play` 真实播 600ms 断言 position 前进、暂停冻结、seek 后位置正确、resume 前进、自然结束触发 `TrackEnded` 一次。
    - 不可用性：不存在文件 → `FileNotFound`；随机字节 `.mp3`（`tests/fixtures/audio/corrupt.mp3`）→ Err（CorruptStream/UnsupportedFormat，不得 panic）。
    - 快速切换压力：100 次交替 play 两首 WAV 不超时（总耗时合理，最后状态正确）。
    - 这些真实设备测试在本机必须实际运行并通过；仅当 `cpal` 找不到设备时可 `#[ignore]` 并说明（本机有设备，不允许默认跳过）。

## 3. `aero-store`（store-eng）

依赖：`rusqlite = { version = "0.32", features = ["bundled"] }`、`aero-core`、`serde`、`serde_json`、`thiserror`、`uuid`。仅 store-eng 写 `crates/aero-store/**`。

### 3.1 数据库与迁移
- 文件：`<data_dir>/aero.sqlite`。打开时：`PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;`，然后跑迁移。
- 迁移文件 `crates/aero-store/migrations/0001_initial.sql`（核心表）与 `0002_pinyin_search.sql`（给 tracks/albums/artists 加拼音列并建索引，可含 more indexes）。`LATEST_SCHEMA_VERSION = 2`。
- 迁移框架：`schema_migrations(version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at_ms INTEGER NOT NULL)` + `PRAGMA user_version`；每个迁移在单独事务中执行（失败回滚且不记录）；重复打开幂等。
- **必须有迁移测试**：用 `Store::open_at_version(path, 1)` 建 v1 库 → 用原始 SQL 插入曲目/歌单/收藏/历史 → 正常 `Store::open(path)` 升到 v2 → 数据保留、可正常读取、`schema_version()==2`；重复 open 不再应用迁移；模拟失败迁移（如 `migrate_with(&[...])` 或测试内）回滚。`open_at_version` 与 `migrate_to` 可标 `#[doc(hidden)]` 但公开可用。
- SQLite 崩溃安全：所有多语句写入用事务；进程被强杀后重开库数据完整（WAL）。

### 3.2 表（最低要求；可加列，勿改名）
- `tracks(id TEXT PK, title TEXT NOT NULL, album_id TEXT NULL REFERENCES albums(id), album_artist TEXT, track_no INTEGER, disc_no INTEGER, year INTEGER, duration_ms INTEGER NOT NULL, bitrate_kbps INTEGER, sample_rate_hz INTEGER, channels INTEGER, format TEXT NOT NULL, file_path TEXT NOT NULL UNIQUE, folder_id TEXT NOT NULL REFERENCES folders(id), file_size INTEGER NOT NULL, mtime_ns INTEGER NOT NULL, cover_id TEXT NULL REFERENCES covers(id) ON DELETE SET NULL, lyrics_available INTEGER NOT NULL DEFAULT 0, availability TEXT NOT NULL DEFAULT 'available', availability_reason TEXT, play_count INTEGER NOT NULL DEFAULT 0, played_ms INTEGER NOT NULL DEFAULT 0, date_added_ms INTEGER NOT NULL, last_played_at_ms INTEGER, source_id TEXT NOT NULL DEFAULT 'src_local', tag_encoding TEXT, content_hash TEXT, title_pinyin TEXT NOT NULL DEFAULT '', title_initials TEXT NOT NULL DEFAULT '', artist_pinyin TEXT NOT NULL DEFAULT '', artist_initials TEXT NOT NULL DEFAULT '', album_pinyin TEXT NOT NULL DEFAULT '')`
- `artists(id TEXT PK, name TEXT NOT NULL, name_norm TEXT NOT NULL UNIQUE, pinyin TEXT NOT NULL DEFAULT '', initials TEXT NOT NULL DEFAULT '')`
- `albums(id TEXT PK, name TEXT NOT NULL, name_norm TEXT NOT NULL, album_artist TEXT, album_artist_norm TEXT NOT NULL DEFAULT '', year INTEGER, cover_id TEXT NULL REFERENCES covers(id) ON DELETE SET NULL, pinyin TEXT NOT NULL DEFAULT '', UNIQUE(name_norm, album_artist_norm))`（第二列在 v1 可通过 `UNIQUE(name_norm, album_artist)` 或等价唯一索引实现；v2 加 pinyin）
- `genres(id TEXT PK, name TEXT NOT NULL, name_norm TEXT NOT NULL UNIQUE)`
- `track_artists(track_id TEXT NOT NULL REFERENCES tracks(id) ON DELETE CASCADE, artist_id TEXT NOT NULL REFERENCES artists(id), role TEXT NOT NULL DEFAULT 'artist', position INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(track_id, artist_id, role))`
- `track_genres(track_id TEXT NOT NULL REFERENCES tracks(id) ON DELETE CASCADE, genre_id TEXT NOT NULL REFERENCES genres(id), position INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(track_id, genre_id))`
- `folders(id TEXT PK, path TEXT NOT NULL UNIQUE, path_norm TEXT NOT NULL, is_root INTEGER NOT NULL DEFAULT 1, authorized INTEGER NOT NULL DEFAULT 1, status TEXT NOT NULL DEFAULT 'online', added_at_ms INTEGER NOT NULL, last_scan_at_ms INTEGER)`
- `covers(id TEXT PK, mime TEXT NOT NULL, byte_size INTEGER NOT NULL, width INTEGER, height INTEGER, cache_rel_path TEXT NOT NULL, created_at_ms INTEGER NOT NULL, last_used_at_ms INTEGER NOT NULL)`
- `lyrics(track_id TEXT PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE, source TEXT NOT NULL, synced INTEGER NOT NULL DEFAULT 0, lines_json TEXT NOT NULL, updated_at_ms INTEGER NOT NULL)`
- `playlists(id TEXT PK, name TEXT NOT NULL, name_norm TEXT NOT NULL UNIQUE, description TEXT NOT NULL DEFAULT '', created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL, builtin INTEGER NOT NULL DEFAULT 0)`
- `playlist_items(playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE, position INTEGER NOT NULL, track_id TEXT NOT NULL REFERENCES tracks(id), added_at_ms INTEGER NOT NULL, PRIMARY KEY(playlist_id, position))`
- `favorites(track_id TEXT PRIMARY KEY REFERENCES tracks(id), created_at_ms INTEGER NOT NULL)`
- `play_history(id INTEGER PRIMARY KEY AUTOINCREMENT, track_id TEXT NOT NULL REFERENCES tracks(id), started_at_ms INTEGER NOT NULL, ended_at_ms INTEGER NOT NULL, listened_ms INTEGER NOT NULL DEFAULT 0, completed INTEGER NOT NULL DEFAULT 0)`
- `sources(id TEXT PK, kind TEXT NOT NULL, name TEXT NOT NULL, description TEXT NOT NULL DEFAULT '', enabled INTEGER NOT NULL DEFAULT 1, builtin INTEGER NOT NULL DEFAULT 1, capabilities_json TEXT NOT NULL DEFAULT '[]', created_at_ms INTEGER NOT NULL)`；迁移中 seed `('src_local','local_folders','本地曲库','本机授权目录的本地音频文件',1,1,'["scan","play","tags","cover","lyrics"]',0)`。
- `app_kv(key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_ms INTEGER NOT NULL)`（service 存 queue/playback/settings/view/auth 快照）。
- 索引：tracks(folder_id), tracks(availability), tracks(album_id), track_artists(artist_id), playlist_items(track_id), play_history(track_id, started_at_ms), favorites(created_at_ms), 以及 pinyin 列的索引（v2）。
- **严禁**扫描/更新逻辑对 tracks 做物理删除（离线/缺失只改 availability）；`tracks` 不被扫描删除。外键不加 `ON DELETE CASCADE` 到 tracks 的关联表（favorites/playlist_items/play_history 保持默认 RESTRICT）以防误删。

### 3.3 公开 API（`aero_store`，扁平在 `Store` 上；返回 `Result<_, StoreError>`）
```rust
pub const LATEST_SCHEMA_VERSION: u32;
#[derive(Debug, thiserror::Error)] pub enum StoreError { Sqlite(String), NotFound(String), Conflict(String), Invalid(String), Migration(String), Io(String) }
pub struct Store { /* rusqlite::Connection */ } // Send，不必 Sync；多线程各自 open 连接（WAL）
impl Store {
    pub fn open(db_path: &Path) -> Result<Store, StoreError>;
    pub fn open_in_memory() -> Result<Store, StoreError>;
    #[doc(hidden)] pub fn open_at_version(db_path: &Path, version: u32) -> Result<Store, StoreError>;
    #[doc(hidden)] pub fn migrate_to(&mut self, target: u32) -> Result<(), StoreError>;
    pub fn schema_version(&self) -> Result<u32, StoreError>;
    pub fn db_path(&self) -> &Path; // 若需要可保存 path
}
```
**NewTrack（扫描/导入的统一输入）**
```rust
#[derive(Debug, Clone, Default)]
pub struct NewTrack {
    pub title: String,
    pub artists: Vec<String>,          // 已按规范拆分、去空
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genres: Vec<String>,
    pub track_no: Option<u32>, pub disc_no: Option<u32>, pub year: Option<i32>,
    pub duration_ms: u64, pub bitrate_kbps: Option<u32>, pub sample_rate_hz: Option<u32>, pub channels: Option<u16>,
    pub format: String,                // 小写扩展/容器: mp3/flac/m4a/ogg/opus/wav
    pub file_path: String, pub folder_id: FolderId,
    pub file_size: u64, pub mtime_ns: i64,
    pub cover: Option<NewCover>,
    pub lyrics: Option<aero_core::Lyrics>,
    pub tag_encoding: Option<String>,
    // 拼音/检索字段（scanner 计算；为空则 store 用原文小写兜底）
    pub title_pinyin: String, pub title_initials: String,
    pub artist_pinyin: String, pub artist_initials: String, pub album_pinyin: String,
}
#[derive(Debug, Clone)]
pub struct NewCover { pub id: CoverId, pub mime: String, pub byte_size: u64, pub width: Option<u32>, pub height: Option<u32>, pub cache_rel_path: String }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertOutcome { pub track_id: TrackId, pub created: bool, pub restored: bool } // restored: 之前 availability != available，本次恢复可播
```
方法（均 `&mut self` 除非标 `&self`）：
- 根与文件夹：
  - `upsert_root(&mut self, path: &str, now_ms: i64) -> Result<Folder, StoreError>`（规范化：绝对路径、去尾分隔符、Windows 盘符大写？请定义并文档化 `normalize_path`；已存在则置 authorized=1 并返回；`path_norm` 小写用于唯一）
  - `get_folder(&self, id: &FolderId) -> Result<Option<Folder>, StoreError>`
  - `get_folder_by_path(&self, path: &str) -> Result<Option<Folder>, StoreError>`
  - `list_roots(&self) -> Result<Vec<Folder>, StoreError>`（authorized=1，含 track_count=该根下曲目数、status、last_scan_at）
  - `list_folders(&self) -> Result<Vec<Folder>, StoreError>`（全部根）
  - `set_folder_status(&mut self, id: &FolderId, status: FolderStatus, last_scan_at_ms: Option<i64>) -> Result<(), StoreError>`
  - `remove_root(&mut self, id: &FolderId, now_ms: i64) -> Result<u32, StoreError>`（authorized=0,status=offline；该根下所有曲目标记 `offline` + reason `root_removed`；返回受影响曲目数；关联表不动）
- 扫描：
  - `list_track_files_under_root(&self, root_id: &FolderId) -> Result<Vec<TrackFileState>, StoreError>`；`TrackFileState { track_id: TrackId, file_path: String, file_size: u64, mtime_ns: i64, availability: Availability }`
  - `upsert_scanned_track(&mut self, new_track: &NewTrack, now_ms: i64) -> Result<UpsertOutcome, StoreError>`：按 `file_path` 查旧行：存在→保留 id、play_count、played_ms、favorite、date_added、last_played；更新所有元数据/指纹/availability=available/reason=NULL；重建 artists/album/genres 关联与歌词/封面引用；`created=false, restored=旧availability!=Available`。不存在→新 TrackId、insert、关联、date_added=now_ms、created=true。类型转换（Availability ↔ TEXT 等）由 worms 内部处理。artist/album/genre 以 `name_norm = trimmed lower` 归并（重复名复用 id）。专辑唯一键 `(album name_norm, album_artist_norm)`；`album_artist_norm` 为空串表示无。
  - `mark_tracks_unavailable(&mut self, track_ids: &[TrackId], availability: Availability, reason: &str) -> Result<u32, StoreError>`（仅改 availability/reason；不删任何关联）
  - `mark_root_tracks_available`? 不需要（upsert 恢复）。
  - `touch_folder_scanned(&mut self, id: &FolderId, now_ms: i64)`
  - `ensure_track_for_playback`? 不需要。
- 曲目读取：
  - `get_track(&self, id: &TrackId) -> Result<Option<Track>, StoreError>`（组装 artists/album/genres/cover/lyrics_available/favorite）
  - `get_tracks(&self, ids: &[TrackId]) -> Result<Vec<Option<Track>>, StoreError>`（按入参顺序）
  - `page_tracks(&self, query: &TrackQuery) -> Result<Page<Track>, StoreError>`；`TrackQuery { filter: LibraryFilter, sort: SortField, order: SortOrder, offset: u32, limit: u32 }`；`Page<T> { total: u32, offset: u32, limit: u32, items: Vec<T> }`
  - `search_tracks(&self, query: &str, limit: u32, offset: u32) -> Result<Page<Track>, StoreError>`：匹配 title/artists/album/album_artist/genre/拼音全拼/首字母（`LIKE` 含 `%`/`_` 转义；空格分词 AND）。排序：标题精确/前缀优先，再按 title。空串→空页 total=0。`Page.offset/limit` 回填。
  - `list_albums(&self, offset: u32, limit: u32) -> Result<Page<Album>, StoreError>`（track_count 只计可用？统计全部曲目中 available 数；duration 同理至少 available；按 album_artist+name 排序）
  - `get_album(&self, id: &AlbumId) -> Result<Option<Album>, StoreError>`；`list_album_tracks(&self, album_id: &AlbumId) -> Result<Vec<Track>, StoreError>`（disc_no, track_no, title）
  - `list_artists(&self, offset: u32, limit: u32) -> Result<Page<Artist>, StoreError>`；`get_artist(&self, id: &ArtistId) -> Result<Option<Artist>, StoreError>`；`list_artist_tracks(&self, artist_id: &ArtistId) -> Result<Vec<Track>, StoreError>`；`list_artist_albums(&self, artist_id: &ArtistId) -> Result<Vec<Album>, StoreError>`
  - `list_available_track_ids(&self, filter: &LibraryFilter) -> Result<Vec<TrackId>, StoreError>`（radio 用；只返 availability='available'；按 filter）
  - `cover_record(&self, id: &CoverId) -> Result<Option<CoverRecord>, StoreError>`；`CoverRecord { id, mime, byte_size, width, height, cache_rel_path, created_at_ms, last_used_at_ms }`；`touch_cover(&mut self, id: &CoverId, now_ms: i64)`；`list_lru_covers(&self, limit: u32) -> Result<Vec<CoverRecord>, StoreError>`；`delete_cover(&mut self, id: &CoverId) -> Result<(), StoreError>`（删 covers 行；tracks.cover_id 由 FK SET NULL；同时清 lyrics? no）；`cover_stats(&self) -> Result<CoverStats, StoreError>`；`CoverStats { count: u32, total_bytes: u64 }`
  - `library_stats(&self) -> Result<LibraryStats, StoreError>`；`LibraryStats { tracks: u32, available_tracks: u32, offline_tracks: u32, missing_tracks: u32, albums: u32, artists: u32, playlists: u32, favorites: u32, total_duration_ms: u64 }`
  - `get_lyrics(&self, track_id: &TrackId) -> Result<Option<Lyrics>, StoreError>`
- 歌单：
  - `create_playlist(&mut self, name: &str, description: &str, now_ms: i64) -> Result<Playlist, StoreError>`（trim 空→Invalid；重名→Conflict）
  - `list_playlists(&self) -> Result<Vec<Playlist>, StoreError>`
  - `get_playlist(&self, id: &PlaylistId) -> Result<Option<Playlist>, StoreError>`
  - `get_playlist_detail(&self, id: &PlaylistId) -> Result<Option<PlaylistDetail>, StoreError>`
  - `rename_playlist(&mut self, id: &PlaylistId, name: &str, now_ms: i64) -> Result<Playlist, StoreError>`
  - `delete_playlist(&mut self, id: &PlaylistId) -> Result<(), StoreError>`
  - `add_playlist_tracks(&mut self, id: &PlaylistId, track_ids: &[TrackId], position: Option<u32>, now_ms: i64) -> Result<Playlist, StoreError>`（position=None 追加；position 越界→Invalid；track 不存在→NotFound("track ...")；允许重复曲目）
  - `remove_playlist_item(&mut self, id: &PlaylistId, position: u32, now_ms: i64) -> Result<Playlist, StoreError>`（越界→Invalid）
  - `move_playlist_item(&mut self, id: &PlaylistId, from: u32, to: u32, now_ms: i64) -> Result<Playlist, StoreError>`（越界→Invalid）
  - 所有 playlist 变更更新 `updated_at_ms` 与 track_count/duration。
- 收藏：
  - `set_favorite(&mut self, track_id: &TrackId, favorite: bool, now_ms: i64) -> Result<bool, StoreError>`（track 不存在→NotFound；幂等）
  - `list_favorites(&self, offset: u32, limit: u32) -> Result<Page<Track>, StoreError>`（按 favorites.created_at DESC；含离线/缺失曲目）
- 历史与统计：
  - `start_play_session(&mut self, track_id: &TrackId, now_ms: i64) -> Result<i64, StoreError>`（插 play_history(started=ended=now, listened=0, completed=0)，并把 tracks.last_played_at_ms=now；track 不存在→NotFound）
  - `update_play_session(&mut self, history_id: i64, listened_ms: u64, completed: bool, ended_at_ms: i64) -> Result<(), StoreError>`
  - `add_played_ms(&mut self, track_id: &TrackId, delta_ms: u64) -> Result<(), StoreError>`
  - `increment_play_count(&mut self, track_id: &TrackId, now_ms: i64) -> Result<u32, StoreError>`（返回新计数；并更新 last_played_at_ms）
  - `list_history(&self, offset: u32, limit: u32) -> Result<Page<HistoryEntry>, StoreError>`（started_at DESC, id DESC；解析 track）
  - `clear_history(&mut self) -> Result<u32, StoreError>`
- 来源与 KV：
  - `list_sources(&self) -> Result<Vec<SourceDescriptor>, StoreError>`
  - `get_kv(&self, key: &str) -> Result<Option<String>, StoreError>`；`set_kv(&mut self, key: &str, value: &str, now_ms: i64) -> Result<(), StoreError>`；`list_kv_prefix(&self, prefix: &str) -> Result<Vec<(String,String)>, StoreError>`（测试/诊断）
- 测试（`crates/aero-store/tests/` 或 `src` 内）：迁移（v1→v2、幂等、失败回滚）、upsert 幂等/保留播放统计/恢复 offline、offline 后歌单/收藏/历史/计数不丢、播放统计、歌单 CRUD+重排、收藏、搜索（标题/拼音/首字母/多歌手）、持久化重开、并发连接（WAL）写入、只读检查由 e2e 覆盖。

## 4. `aero-scanner`（scanner-eng）

依赖：`aero-core`、`aero-store`、`lofty`、`encoding_rs`、`chardetng`、`pinyin`、`walkdir`、`sha2`（封面内容哈希）、`crossbeam-channel`、`serde`、`serde_json`、`thiserror`、`hex`（或自写 hex）。仅 scanner-eng 写 `crates/aero-scanner/**`；不可改 store 代码（需要 store 新 API 时先告知 Lead；小型追加可协商）。**B 尚未完成前**，先写纯函数部分（`legacy_id3`、`tags`、`pinyin`、`lrc`）并自测；store 可用后接扫描循环。

公开 API：
```rust
pub struct TagOptions { pub legacy_encoding_detection: bool } // default true
#[derive(Debug, Clone)]
pub struct ParsedTrack {
    pub new_track: aero_store::NewTrack,
    pub encoding_detail: String, // e.g. "id3v2.3:gb18030", "id3v1:shift_jis", "utf-8", "filename-fallback"
}
pub fn parse_audio_file(path: &Path, folder_id: &FolderId, opts: &TagOptions) -> Result<ParsedTrack, ScanError>;
// 纯标签解析（含时长/码率/采样率/声道/内嵌封面提取到内存 + 可选歌词）。不写库。封面字节放入 ParsedTrack.cover_bytes: Option<Vec<u8>>? 为让 store 的 NewCover 可写，把 cover 文件落盘交给 scan 循环。

pub fn pinyin_fields(s: &str) -> PinyinFields { pub full: String, pub initials: String } // 纯函数，便于测试
pub fn parse_lrc(text: &str) -> Lyrics;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSettings { pub legacy_encoding_detection: bool, pub follow_symlinks: bool, pub cover_cache_max_bytes: u64, pub max_cover_bytes: u64 }
#[derive(Debug, Clone)]
pub struct ScanRequest { pub db_path: PathBuf, pub covers_dir: PathBuf, pub root_ids: Option<Vec<FolderId>>, pub force_full: bool, pub settings: ScanSettings }
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress { pub job_id: String, pub phase: String /* discovering|scanning|finalizing|completed|failed|cancelled */, pub scanned: u64, pub total: Option<u64>, pub added: u64, pub updated: u64, pub restored: u64, pub unchanged: u64, pub offline: u64, pub missing: u64, pub failed: u64, pub current_path: Option<String> }
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanSummary { pub job_id: String, pub state: String /* completed|failed|cancelled */, pub started_at_ms: i64, pub finished_at_ms: i64, pub duration_ms: u64, pub total_files: u64, pub added: u64, pub updated: u64, pub restored: u64, pub unchanged: u64, pub offline: u64, pub missing: u64, pub failed: u64, pub skipped: u64, pub covers_extracted: u64, pub roots: Vec<String>, pub error: Option<String> }
#[derive(Debug, Clone)]
pub enum ScanEvent { Progress(ScanProgress), Completed(ScanSummary) }
pub struct ScanHandle { pub job_id: String, pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>, pub events: crossbeam_channel::Receiver<ScanEvent>, pub join: Option<std::thread::JoinHandle<()>> }
impl ScanHandle { pub fn cancel(&self); pub fn wait(self) -> Option<ScanSummary>; } // wait: join thread then drain remaining events 取 Completed
pub fn start_scan(request: ScanRequest) -> Result<ScanHandle, ScanError>; // 后台线程；立即返回
pub fn scan_blocking(request: ScanRequest, on_event: &mut dyn FnMut(ScanEvent)) -> Result<ScanSummary, ScanError>; // 测试/嵌入用
pub fn import_file(db_path: &Path, covers_dir: &Path, path: &Path, root: &Folder, opts: &TagOptions) -> Result<ParsedTrack, ScanError>; // 单文件导入（service 的 library.importFiles 用；不写库? 由 service 写库，返回 ParsedTrack 含 NewTrack+cover_bytes？）
```
> 简化建议：`ParsedTrack` 直接携带 `new_track: NewTrack`（cover 已由 scanner 写入 covers 目录并填好 `NewCover`；`cache_rel_path` 相对 covers_dir 的文件名 `<hash>.<ext>`），以及 `encoding_detail`。`parse_audio_file` 可接受 `covers_dir: Option<&Path>`，有目录时落盘封面；`import_file` 供 service 调用：`pub fn parse_and_store_file(store: &mut Store, covers_dir: &Path, path: &Path, folder_id: Option<&FolderId>, opts: &TagOptions, now_ms: i64) -> Result<(ParsedTrack, UpsertOutcome), ScanError>`（service 负责 upsert_root 拿 folder_id；可接受 folder_id 必填）。请把最终签名写进你的汇报，Lead 按此调用。
> 扫描循环内：打开自己的 `Store::open(db_path)`；对每个 root：`let root = store.get_folder(id)`。
>
> 编码容错（核心 DoD）：
> - **MP3 文本标签**用自研 ID3v2 reader（v2.2/2.3/2.4，同步安全整数，扩展头跳过）+ ID3v1 兜底；解析 TIT2/TT2、TPE1/TP1、TALB/TAL、TPE2/TP2、TCON/TCO、TRCK/TRK、TPOS/TPA、TYER/TYE/TDRC、TORY/TORY（年份取前 4 位）。文本编码字节：0=Latin-1（**若含 0x80+ 字节则启用自动探测**：先严格 UTF-8；否则用 `chardetng` 限制候选集〔GB18030/Shift_JIS/Big5/EUC-KR/windows-1252〕，并对常见 CJK 解码结果做合理性校验；默认优先级 GB18030 → Shift_JIS → windows-1252；支持环境变量/opts 强制？不需要）；1=UTF-16 BOM；2=UTF-16BE；3=UTF-8。同时支持 NUL 截断、去尾部填充。`tag_encoding` 记录 `gb18030`/`shift_jis`/`windows-1252`/`utf-16`/`utf-8` 等。
> - 非 MP3 容器（FLAC/OGG/OPUS/M4A/WAV）用 `lofty` 读取（UTF-8 原生）；读不到标签时用文件名（去扩展名）作为 title，artists 空。
> - 时长/采样率/声道/码率：`lofty` 的 properties（`FileProperties` / `AudioFile::properties()`）优先；MP3 若 lofty 失败可再用自研帧头估算或 `aero-audio::probe`？**不要**引入 aero-audio（编译重）；lofty 对 MP3 时长估计可用即可（允许与真实解码时长有少量误差；播放时长以解码为准，service 会用引擎返回的 duration 覆盖 display？不需要）。若 properties 拿不到 → duration 0，但仍入库。
> - 多歌手拆分规范：输入先按 NUL、`;`、`；`、`、`、` / `、` feat. `、` ft. `、` & ` 拆分；对 MP3 ID3v2.3 的 TPE1 额外把 `/` 视为分隔符（v2.3 规范）；trim + 去空。`album_artist` 不拆。`genres` 同样支持 `;`、`/`、`、`、NUL。把规范写进 `docs`? 由 docs-pro 写进 contract；scanner 在代码注释注明。
> - 封面：lofty pictures 取第一张（优先 FrontCover）；大小 ≤ `max_cover_bytes`（8 MiB）才提取；内容 sha256 → `cov_<hex 前 32 位?>` 用完整 hex 或前 32；写 `covers_dir/<sanitized id>.<ext>`（mime 决定扩展 jpg/png/webp/bmp；未知 mime 用 bin）；先写临时文件再 rename；在 store upsert cover 行（NewCover）。无封面→None。封面提取失败不影响曲目入库。封面目录超 `cover_cache_max_bytes` 时按 LRU（`list_lru_covers`）删最旧文件与行（可放到扫描结束 finalizing 阶段做）。
> - 歌词：同目录同名 `.lrc` 优先（sidecar，解析 `[mm:ss.xx]`/`[mm:ss]` 多时间标签，synced=true）；否则尝试内嵌非同步歌词（lofty `ItemKey::Lyrics` 或自研 USLT；若复杂可仅 sidecar 并在汇报标注）。`new_track.lyrics = Some(Lyrics)` 时 store 写入。
> - 增量：见 §3.2 规则。遍历用 `walkdir`（`follow_links(follow_symlinks)`、不跨出 root；嵌套于另一授权 root 内的文件归最长匹配 root？简单起见：每个 root 独立扫描，若文件已存在且属于其它 root，upsert 更新其 folder_id 为当前 root? 避免重复：`upsert_scanned_track` 按 file_path 唯一，更新 folder_id 为新 root；或先按 root 路径最长者归属。选一种并注释）。支持扩展名（小写）：mp3, flac, m4a, aac, ogg, oga, opus, wav。其它文件忽略（skipped 不计）。
> - 不可达 root（`!is_dir()` 或 Windows 盘符不存在）→ `set_folder_status(Offline)`、`mark_tracks_unavailable(该root所有 track, Offline, "root_unreachable")`、`offline += n`、**绝不删曲目/关联**。可达 root 内消失的文件 → `Missing` + reason `"file_not_found"`；已存在但解析失败 → failed++（已有曲目保持/置 Unreadable? 若之前存在：置 Unreadable reason "tag_read_failed"；新文件不建行）。
> - 恢复：之前 Offline/Missing 的 track，文件再现且指纹一致 → 不需要重解析，直接 `upsert_scanned_track` 也应为 restored？（若指纹一致但之前非 available，可调用一次 upsert 重新解析，简单；或 store 提供 `mark_track_available(path)`——为简化，scanner 对「指纹一致且之前 availability != Available」走完整 `parse + upsert`，`restored++`，`updated` 不重复计。指纹一致且可播 → unchanged++。指纹变化或 force_full → parse + upsert：created → added++；否则 updated++（若之前不可用则 restored++ 而非 updated？二选一，明确写注释即可））。
> - 进度：每处理 20 个文件或 ≥150ms 发一次 Progress；开始/结束必发；`total` 在 discovering 阶段统计（walkdir 收集音频路径列表，内存 O(文件数) 可行）；cancel 检查每文件；取消 → Completed{Cancelled}。事件通道用 `crossbeam_channel::bounded(64)`? `ScanHandle.events` 需接收；用 unbounded 简单。发送失败（接收端丢弃）不 panic。
> - 扫描线程不得接触音频输出/CoreAudio；DB 写批量事务：可每 25 首一个事务？`upsert_scanned_track` 自带事务即可（每首一次提交）；性能测试若慢再优化（可在 store 增加批量 API，但需协商）。
> - 测试（`crates/aero-scanner/tests/`）：用 `tests/fixtures/audio/` 下 fixture（见 §6）：
>   * 解析各格式标签：title/artist/album/genre/track/disc/year/duration/sample_rate/channels 正确；M4A(ALAC? 用 AAC) 等。
>   * **GBK / Shift-JIS / Big5 老标签**（encoding byte 0 的 ID3v2.3）→ 正确中文/日文，`tag_encoding` 标明；UTF-8/UTF-16 标签正常；ID3v1 GBK 兜底。
>   * 多歌手 `;`/`/`/`、` 拆分；多碟 DiscNumber 保留。
>   * 封面提取到 covers 目录、hash 幂等；超过上限不提取。
>   * 增量：首扫 added=N；二扫 unchanged=N；改标题(重写 tag 或替换 fixture 副本)→updated=1；新增文件→added=1；卸载模拟：把 root 改名/移到不存在路径（用临时目录复制 fixture 后扫描）→ offline=N 且收藏/歌单/历史/播放次数保留，曲目行还在；恢复 root 名 → restored=N，availability=available，关联完好。
>   * 单文件真实缺失 → missing；损坏文件 → failed 不 panic。
>   * 取消、进度事件、后台运行不阻塞调用线程（在小测试里断言 `start_scan` 立即返回）。
>   * 原文件只读：扫描前后对 fixture 副本做 sha256 一致。

## 5. `aero-service`（Lead）与 `aero-daemon`/`aero-cli`（transport-eng）

### 5.1 `aero_service` 公开 API（transport 直接调用）
```rust
pub struct AeroService { /* ... */ } // Send + Sync（内部 Mutex）
#[derive(Debug, Clone)]
pub struct OutgoingEvent { pub name: String, pub data: serde_json::Value } // name 用 aero_core::events::* 常量；daemon 负责加 seq/tsMs 广播
pub fn default_data_dir() -> PathBuf;      // env AERO_DATA_DIR 优先；否则 Windows %LOCALAPPDATA%\AeroMusic\data，类 Unix ~/.local/share/aero-music
pub fn runtime_file(data_dir: &Path) -> PathBuf; // data_dir/runtime.json
impl AeroService {
    pub fn open(data_dir: &Path) -> Result<Self, ApiError>; // 建目录 data/, cache/covers/；打开 DB+migrate；打开音频引擎（失败则降级运行，播放时报 audio_device_unavailable）；恢复持久化状态
    pub fn dispatch(&self, method: &str, params: serde_json::Value) -> Result<serde_json::Value, ApiError>;
    pub fn pump(&self, now_ms: i64) -> Vec<OutgoingEvent>; // 排空引擎/扫描事件、刷新进度、按需持久化，返回待广播事件
    pub fn is_playing(&self) -> bool;       // daemon 用它决定 tick 间隔（播放 250ms；否则 1000ms）
    pub fn shutdown(&self);                 // 停播、flush 状态、取消扫描；幂等
}
```
- 所有状态变更命令在 `dispatch` 内部把事件放进待发队列；daemon 在 dispatch 后立刻 `pump` 并广播。`app.shutdown` 由 daemon 特判（响应后广播 pump，再 `shutdown`，退出）。
- 最终方法清单见 §5.2（contract 以此为准；如实现有删减 Lead 会更新 contract 并通知 docs-pro）。
- 事件 data：`state.changed` = `AppState`；`playback.progress` = `{trackId, positionMs, durationMs}`；`playback.error` = `{code, message, trackId, autoSkipped, consecutiveFailures}`；`scan.progress` = `ScanProgress`；`scan.completed` = `ScanSummary`；`library.changed` = `{revision}`；`notice` = `{level, message}`。

### 5.2 方法清单（冻结 v1）
详见第 6 节「方法清单」——docs-pro 写契约、transport-eng 写 CLI 都以它为准。
> 参数/返回的细节（超出冻结文档的边界情况）以 Lead 实现为准；transport-eng 只需按方法名与顶层字段调用，CLI 不硬编码内部结构。

### 5.3 `aero-daemon`（transport-eng）
- `aero-daemon [--data-dir <dir>] [--transport stdio|tcp] [--port <u16>]`：默认 `--transport stdio`、`--data-dir` = `aero_service::default_data_dir()`；`--port` 仅 tcp，默认 0（临时端口）。
- 启动：`AeroService::open`；stdio：直接服务 stdin/stdout；tcp：绑定 `127.0.0.1:<port>`，生成 32 hex token，写 `<data_dir>/runtime.json`（原子写：tmp+rename）：`{"pid":<u32>,"port":<u16>,"token":"<hex>","startedAtMs":<i64>,"appVersion":"0.1.0","dataDir":"<abs>"}`；退出时删除（仅当 pid 是自己）。
- 帧：每行一个 JSON，`\n` 结尾；单行上限 8 MiB；空行忽略；非法 JSON → 回 `{"id":null,"ok":false,"error":{"code":"invalid_request","message":"..."}}` 并继续。
- 响应：成功 `{"id":...,"ok":true,"result":...}`；失败 `{"id":...,"ok":false,"error":{...}}`；错误对象来自 `ApiError`。未知 method → `method_not_found`。
- 事件：`{"event":"...","seq":<u64>,"tsMs":<i64>,"data":...}`；`seq` 全局单调从 1 开始；每连接发其认证后收到的全部事件。客户端收到响应与事件的相对顺序不保证（同一连接写线程串行写）。
- TCP 认证：连接后第一条**必须**是 `session.authenticate {"token":"..."}`；成功回 `{ok:true,result:{authenticated:true,protocolVersion:"1"}}` 后该连接才接收事件与其它请求；未认证的其它请求 → `unauthorized`? 用 `unauthenticated`。token 错 → `forbidden`（并保持未认证）。stdio 自动信任：`session.authenticate` 返回 `{authenticated:true,alreadyTrusted:true}`。`app.ping` 在 TCP 认证前也拒绝（统一先认证）。
- 服务循环：单控制循环线程（`mpsc` 收命令 + `recv_timeout` tick）；连接读线程解析请求→送控制循环→回包经各连接写线程；事件总线向已认证连接广播（有界发送，满则丢弃最旧的进度类事件；state.changed 不得静默丢失——若满可阻塞极短或断开慢连接，二选一写注释）。tick：`service.is_playing()` → 250ms 否则 1000ms；每次 tick 调 `service.pump(now_ms)` 并广播返回事件。收到命令后也调用 pump。
- 退出：`app.shutdown` 响应+广播后退出码 0；Ctrl+C（Windows 用 `ctrlc` crate 或控制台 handler）优雅退出；stdio stdin EOF 也优雅退出。清理 runtime.json；`service.shutdown()`。
- 日志只写 stderr（`--log-level` 可选），不可污染 stdout。
- 测试：daemon 的集成测试可放 `crates/aero-daemon/tests/`（用 `CARGO_BIN_EXE_aero-daemon` 启动 stdio 后端，发 JSONL 断言 ping/getCapabilities/getState、错误码、事件流），以及 TCP 认证（错 token 拒绝、对 token 成功、事件推送）。

### 5.4 `aero` CLI（transport-eng）
- 同名可执行 `aero`（`crates/aero-cli`，`[[bin]] name="aero"`）。数据目录解析与 daemon 一致（`aero_service::default_data_dir()`，`--data-dir` 全局可覆盖、`AERO_DATA_DIR`）。
- 若 daemon 未运行且命令需要：自动 `daemon start`（后台拉起 `aero-daemon --transport tcp --port 0 --data-dir <dir>`，脱离控制台/隐藏窗口，stdout/stderr 重定向到 `<data_dir>/daemon.log` 或 null，等待 runtime.json 且 `app.ping` 成功，最长 5s）；连上后认证。
- 命令（最小集，全部走协议，不得绕过 service 直接改库）：
  `aero`(无参=status) / `status [--json]` / `play [paths...] [--json]` / `pause` / `resume` / `toggle` / `stop` / `next` / `prev` / `seek <ms|mm:ss|hh:mm:ss>` / `volume <0-100|+N|-N>` / `mute [on|off]` / `mode <sequential|repeat-all|repeat-one|shuffle|sequential|shuffle...>` / `queue [--json]` / `add <paths...>` / `playnext <paths...>` / `remove <index>` / `move <from> <to>` / `clear` / `undo` / `jump <index>` / `scan <dir> [--full] [--no-wait]` / `roots` / `search <query> [--limit N]` / `tracks [--limit N]` / `albums` / `artists` / `favorite <trackId>` / `unfavorite <trackId>` / `favorites` / `history [--limit N]` / `radio <library|favorites> [--limit N]` / `playlists` / `playlist create <name>` / `playlist show <id>` / `playlist add <id> <trackId...>` / `playlist remove <id> <position>` / `playlist delete <id>` / `raw <method> [json]` / `repl` / `capabilities` / `daemon start|stop|status` / `help` / `--version`。
- `play <paths>`：`library.importFiles {paths}` → 取回 tracks → `playback.play {trackIds}`。`add/playnext <paths>` 同理先 import 再 queue.add / queue.playNext。`seek` 解析 mm:ss。`volume`: `50` → set `0.5`；`+5`/`-5` → 读当前 state 再调；`--json` 输出协议 result 的原始 JSON（pretty）；否则人类可读摘要（中文标签，例如 `▶ 歌曲名 — 歌手  [00:12 / 03:45]  音量 80%  模式 顺序`）。退出码：0 成功；1 协议错误（stderr 打印 `错误[code]: message`）；2 用法/连接错误。
- 测试：`crates/aero-cli/tests/`（用 `CARGO_BIN_EXE_aero` 与临时 `AERO_DATA_DIR`，`--no-autostart`? 不必；测试串行避免端口冲突：每个测试独立 data dir 与临时端口；`daemon stop` 清理）。

## 6. `tests/fixtures`（evidence-eng）

用 Python(stdlib)+ffmpeg 生成并**提交**到 `tests/fixtures/audio/`（每文件尽量 <60KB，总 <2MB）：
- `tone_440_1s.wav`（PCM16 44.1k 立体声 440Hz 正弦，1.0s，时长精确）
- `tone_660_2s.wav`（PCM16 48k 单声道 660Hz，2.0s）
- `tone_a4_1s.wav`（48k stereo 440Hz 1s，用于 loopback 频率验证；或复用上两者）
- `sample_mp3.mp3`（44.1k stereo 2.0s 440Hz，libmp3lame 192k；ID3v2.3 UTF-16 标签：title="星尘漫游", artist="林深; 苏晚", album="轨道之外", album_artist="林深", genre="Electronic", track="3/12", disc="2/2", year="2026"）
- `sample_flac.flac`（48k stereo 2.0s 660Hz；title="Orbital Drift", artist="Nova Kin", album="Signals", track=1, disc=1, year=2025, genre="Ambient"）
- `sample_m4a.m4a`（AAC-LC 44.1k stereo 2.0s 523Hz；title="Aurora", artist="Echo Line", album="Night Geometry", track=2, disc=1, year=2024）
- `sample_ogg.ogg`（Vorbis 44.1k stereo 2.0s 392Hz；title="低轨回声", artist="海岸线", album="巡天"）
- `sample_opus.opus`（Opus 48k stereo 2.0s 330Hz；title="Line Art", artist="Vector", album="Blueprints"）
- `legacy_gbk.mp3`（ID3v2.3 编码字节 0 + GBK 字节：title="夜航星图", artist="陈默", album="旧磁带", genre="流行"；编码字节标 0 模拟老标签；音频同 mp3）
- `legacy_shiftjis.mp3`（ID3v2.3 编码字节 0 + Shift-JIS 字节：title="星の航路", artist="佐藤遥", album="夜空"）
- `legacy_big5.mp3`（可选，Big5：title="夜空中最亮的星", artist="五月天"）— 若编码探测不可靠可不作硬性要求
- `legacy_id3v1_gbk.mp3`（无 ID3v2，仅 ID3v1 128 字节 GBK：title="旧时光", artist="老歌"）
- `multidisc_utf16.mp3`（ID3v2.4 UTF-8 或 v2.3 UTF-16：disc="2/2", track="5/10", 多歌手 "A / B"）
- `corrupt.mp3`（随机/截断字节，不是合法 MP3）
- `lung_capacity_48k.wav`? 不需要。
- 用 ffmpeg 的 `-metadata` 写标签；UTF-16/GBK/Shift-JIS/ID3v1 自定义写帧用 Python 手写 ID3v2（可参考规范自行实现；需与 scanner 的编码探测独立验证：生成器打印期望值 JSON 到 `tests/fixtures/expected.json`，测试可对照）。若 ffmpeg 写中文 ID3 不可靠，可全部用 Python 写 ID3v2 标签（保留 ffmpeg 纯音频帧）。生成脚本 `tools/gen_fixtures.py` 可重复运行（幂等）；不提交 ffmpeg 输出日志。
- 不提交任何真实音乐/歌词/封面版权素材；封面测试图用程序生成的纯色 PNG（Python zlib 手写 PNG）。
- **音效证据**：`tools/audio-evidence/`（Rust 独立小工程或放 `tools/audio-evidence`，不加入 workspace members，避免拖慢主构建；可用 `cargo run --manifest-path tools/audio-evidence/Cargo.toml`）实现 WASAPI loopback 录音（用 `windows` crate 或 `wasapi` crate），在默认输出设备上录制 N 秒到 WAV；配 Python/Rust 分析脚本测 RMS 与主频峰值。等 `aero-audio-probe` / `aero` 可用后，由 evidence-eng 实际运行：播放 `tone_a4_1s.wav`/`sample_mp3.mp3` 同时 loopback 录音，输出 `docs/evidence/audio-loopback.md`（含测量命令、RMS、主频、环境说明）。若 loopback 在本机受限：改为 `IAudioMeterInformation`/音频会话峰值或 cpal 回调实测（记录证据与局限）；不得伪造。
- **基准脚本**：`scripts/bench.ps1`（或 .py）：用已发布 release 二进制在临时数据目录测：① 冷启动 daemon→可响应 `app.ping` 的耗时（多次取 p50/p95）；② 空闲（无播放）15s 的 CPU 时间与平均 CPU%、工作集内存；③ 播放中 15s 的 CPU%、内存；④ 二进制体积；⑤ 扫描 N 个生成文件耗时（可选）。输出 JSON/表，写入 `docs/evidence/benchmark.md`。与 Lead 协作：脚本可在二进制就绪后跑。

## 7. 文档分工
- **docs-pro**（`docs/decisions/**`、`docs/contracts/**`、`docs/licenses/**`）：
  1. `docs/decisions/tech-selection.md`：每模块（语言/运行时、音频解码、音频输出、存储迁移、标签解析与编码、拼音、契约传输、桌面壳、移动端）写：采用方式、≥2–3 真实候选对比（匹配/维护/跨平台/许可证/安全/资源）、选择理由、替换边界、已知限制；含**移动端可行性结论**（不空谈 PWA；给出 Flutter+Rust FFI / Tauri 2 mobile / Kotlin Multiplatform 等对比与推荐，及为何 PWA 不适合脱离电脑独立管理海量本地音频；给出桌面 Tauri 2 + Rust core 共享路径与硬指标预算：启动/搜索/空闲/包体）；含本机盘点事实与"未安装 .NET SDK、无 Go"等。
  2. `docs/contracts/api-contract.md`：冻结 v1：传输（stdio/TCP+认证、JSONL、runtime.json、帧格式）、Request/Response/Event、错误码表（与 `ErrorCode` 一致）、`AppState`/`Track`/`PlaybackState`/`QueueView`/`Settings`/`Capabilities` 数据结构、**全部方法**（参数、返回、错误、示例）、事件表、播放语义（模式/next/prev/seek/auto-skip/恢复/撤销/真实播放计数规则）、扫描与离线语义、只读承诺、兼容性策略（v1 内只加不破）、预留（SMTC、DSP 挂点、来源插件、v1.x）。
  3. `docs/licenses/third-party.md`：从 `cargo metadata` 生成直接+传递依赖清单（name/version/license/repository），核查所有许可证（无 GPL/AGPL 污染；标注 MIT/Apache-2.0/BSD/MPL 等），登记 ffmpeg 仅作为**测试夹具生成工具**不随应用分发、字体（系统字体 vs 未来打包 OFL 字体）、测试素材为程序合成。
  4. 产出后告知 Lead 审阅；不要写 `docs/PROJECT_INDEX.md` / `docs/handoff/round-1.md`（Lead 所有）。
- **design-m4**（`docs/design/**`）：产出 `docs/design/resource-reserve.md`：低至中饱和平面构成主义 × 航天线稿美学的设计 token 预留（浅/深色板、强调色、语义色、3 档字号/字体栈、间距、圆角、动效时长、`reduceMotion` 策略）、字体资源方案（桌面优先系统字体栈 + 未来可打包 OFL 字体候选及许可证；移动端字体策略；中文字重/回退）、主题如何映射到 `UiSettings`（`theme`/`accent`/`reduceMotion`）、封面/专辑占位图与图标线稿语言、窗口/手机最小尺寸与信息架构建议、给第4–5轮前端的设计约束清单。可附一个 SVG/JSON token 示例（放 `docs/design/` 内）。不要改源码。

## 8. 方法清单（冻结 v1，docs-pro / transport-eng 对齐）

统一：`dispatch(method, params)`；`params` 省略等价 `{}`。返回列 `→` 为 `result` 的顶层 JSON。所有状态变更命令在响应后还会触发 `state.changed`（全量 `AppState`）或 `library.changed`。

**系统**
- `app.ping {}` → `{pong:true, nowMs, appVersion, apiVersion}`
- `app.getCapabilities {}` → `Capabilities`（见 `aero-core/src/capabilities.rs`；audio 字段填实测设备信息；sources 来自库内 `source.list` 数据）
- `app.getState {}` → `AppState`
- `app.getInfo {}` → `{dataDir, dbPath, coversDir, pid, uptimeMs, appVersion, apiVersion, protocolVersion, audioDevice, audioAvailable:boolean}`
- `app.shutdown {}` → `{shuttingDown:true}`（仅 daemon：响应后退出）
- `session.authenticate {token}` → `{authenticated:true, protocolVersion:"1", alreadyTrusted?:bool}`（TCP 必须首先调用；stdio 自动信任）

**设置/视图/认证**
- `settings.get {}` → `AppSettings`
- `settings.update {patch: {ui?, library?, storage?}}` → `AppSettings`（深合并；校验：accent `^#[0-9A-Fa-f]{6}$`、coverCacheMaxMb 4..=4096、maxConsecutiveFailures 0..=100、language 非空；非法→invalid_params；持久化）
- `view.set {filter?: LibraryFilter, sort?: SortField, order?: SortOrder}` → `ViewState`
- `ui.setTheme {mode: ThemeMode, accent?: string, reduceMotion?: bool}` → `UiSettings`
- `auth.get {}` → `AuthState`（round 1：`{status:"anonymous"}`）

**队列**
- `queue.get {}` → `QueueView`
- `queue.set {trackIds:[...], startIndex?:u32}` → `QueueView`（替换队列，停止当前播放；选中 startIndex 或 0；可撤销）
- `queue.add {trackIds:[...]}` → `QueueView`（追加到末尾=稍后播放；不打断当前播放；空队列则首曲成为 current；可撤销）
- `queue.playNext {trackIds:[...]}` → `QueueView`（插到 current 之后=插播下一首；不打断当前播放；可撤销）
- `queue.remove {index:u32}` → `QueueView`（删除；若删的是 current 且正在播→自动播后继；暂停→加载后继并暂停于 0；若空→停止；可撤销）
- `queue.move {from:u32, to:u32}` → `QueueView`（最终位置语义；当前曲目跟随；可撤销）
- `queue.clear {}` → `QueueView`（停播、清空；可撤销）
- `queue.undo {}` → `QueueView`（无可撤销→`conflict`；恢复内容与 current；若当前状态为 Playing/Paused 则同步播放状态，若 Stopped 仅恢复队列）
- `queue.jump {index:u32}` → `QueueView`（选中；若 Playing→立即播放目标；Paused→加载目标暂停于 0；Stopped→仅选中）
- 越界 → `invalid_params`（details `{index, len}`）

**播放**
- `playback.play {trackIds?: [...], startIndex?: u32, trackId?: string, paths?: [string]}` → `PlaybackState`
  - `trackIds`：替换队列并从 startIndex（默认 0）播放；`paths`：先 import 再同上；`trackId`：在队列中则跳转播放，否则插播下一首并播放；全无：Paused→resume，否则从 current（无 current 则首曲）起播（Stopped/Error 从 0，Paused 从暂停位）。
  - 首曲失败自动按队列顺序跳过不可用/解码失败曲目（上限 `maxConsecutiveFailures`）；全部失败→`track_unavailable` 或 `decode_failed`（首因），state 置 `error` 并记录 error，事件 `playback.error`。
- `playback.pause {}` → `PlaybackState`
- `playback.resume {}` → `PlaybackState`（Paused→继续；Stopped/Error→从 0 或保存位置起播当前/首曲；队列空→`conflict`）
- `playback.toggle {}` → `PlaybackState`
- `playback.stop {}` → `PlaybackState`（status stopped, positionMs 0, current 保留）
- `playback.seek {positionMs: u64}` → `PlaybackState`（钳制至 [0,duration-1]；仅 Playing/Paused 合法，否则 `conflict`）
- `playback.next {}` → `PlaybackState`（Playing/Paused→播下一曲（按模式）；Stopped/Error→仅选中下一曲保持 Stopped；队列空→no-op）
- `playback.prev {restartIfLate?: bool=true}` → `PlaybackState`（position>3000ms 且 restartIfLate→重播当前（播放中 seek 0 继续；暂停中 seek 0 保持暂停）；否则按模式退一首并播放；首曲无环→重播当前）
- `playback.setVolume {volume: f32 0..=1}` → `PlaybackState`（越界 invalid_params）
- `playback.setMuted {muted: bool}` → `PlaybackState`
- `playback.setMode {mode: "sequential"|"repeatAll"|"repeatOne"|"shuffle"}` → `PlaybackState`（同时更新队列模式；无效值 invalid_params）
- `playback.getState {}` → `PlaybackState`（实时位置）

**曲库**
- `library.addRoot {path}` → `Folder`（不存在/非目录→`invalid_params`；返回 authorized root）
- `library.removeRoot {folderId}` → `{removed:true, offlineTracks:u32}`（不删数据；置 offline）
- `library.listRoots {}` → `{items:[Folder]}`
- `library.scan {full?:bool=false, roots?:[FolderId]}` → `{jobId:string, state:"running"}`；已有扫描→`scan_in_progress`（details.jobId）；无授权根→`conflict`；roots 中非授权→`root_not_authorized`
- `library.scanStatus {}` → `{running:bool, jobId?:string, progress?:ScanProgress, lastSummary?:ScanSummary}`
- `library.cancelScan {}` → `{cancelling:bool}`
- `library.importFiles {paths:[string]}` → `{tracks:[Track], failed:[{path, error:string}], imported:u32}`（每个文件的父目录确保为 root（addRoot 语义）；解析入库；空 paths→invalid_params；单文件失败进 failed 不整体报错；有成功则 library.changed）
- `library.getTrack {trackId}` → `Track`
- `library.listTracks {filter?:LibraryFilter, sort?:SortField, order?:SortOrder, offset?:u32=0, limit?:u32=200}` → `{total, offset, limit, items:[Track]}`（省略的 filter/sort/order 用当前 view）
- `library.search {query:string, limit?:u32=50, offset?:u32=0}` → `{query, total, offset, limit, items:[Track]}`
- `library.listAlbums {offset?:u32=0, limit?:u32=200}` → `{total, offset, limit, items:[Album]}`
- `library.getAlbum {albumId}` → `{album:Album, tracks:[Track]}`
- `library.listArtists {offset?:u32=0, limit?:u32=200}` → `{total, offset, limit, items:[Artist]}`
- `library.getArtist {artistId}` → `{artist:Artist, albums:[Album], tracks:[Track]}`
- `library.getLyrics {trackId}` → `Lyrics`（无歌词→`{source:"none", synced:false, lines:[]}`）
- `library.getCover {coverId}` → `{id, mime, byteSize, dataBase64}`（文件缺失→not_found）
- `library.getStats {}` → `LibraryStats`（见 store）
- `source.list {}` → `{items:[SourceDescriptor]}`
- `cache.stats {}` → `{coversDir, files:u32, bytes:u64, maxBytes:u64, covers:u32}`
- `cache.clear {}` → `{removedFiles:u32, freedBytes:u64}`（清封面缓存文件与 covers 行；tracks.coverId 清空；library.changed）

**歌单**
- `playlist.list {}` → `{items:[Playlist], total}`
- `playlist.get {playlistId}` → `PlaylistDetail`
- `playlist.create {name, description?}` → `Playlist`
- `playlist.rename {playlistId, name}` → `Playlist`
- `playlist.delete {playlistId}` → `{deleted:true}`
- `playlist.addTracks {playlistId, trackIds:[...], position?:u32}` → `Playlist`
- `playlist.removeItem {playlistId, position:u32}` → `Playlist`
- `playlist.moveItem {playlistId, from:u32, to:u32}` → `Playlist`

**收藏/历史/电台**
- `favorites.list {offset?:u32=0, limit?:u32=200}` → `{total, offset, limit, items:[Track]}`
- `favorites.add {trackId}` → `{trackId, favorite:true}`
- `favorites.remove {trackId}` → `{trackId, favorite:false}`
- `favorites.toggle {trackId}` → `{trackId, favorite:bool}`
- `history.list {offset?:u32=0, limit?:u32=50}` → `{total, offset, limit, items:[HistoryEntry]}`
- `history.clear {}` → `{cleared:u32}`（仅清历史；播放次数保留）
- `radio.start {kind:"library"|"favorites"|"artist"|"album"|"genre", seedId?:string, limit?:u32=50, play?:bool=true}` → `PlaybackState`（从可用曲目筛选、洗牌、替换队列并设 Shuffle、默认播放；无曲目→`not_found`；artist/album/genre 缺 seedId→invalid_params）
- 未知方法 → `method_not_found`

## 9. 真实播放计数规则（service）
- 每次"开始为某曲目出声/加载"建立一个 play session（`start_play_session`，started_at=now，last_played_at=now）。
- 播放期间每 tick 累加实际播放时长（基于引擎 position 的增量，上限为墙钟增量；暂停不计）；每 ~5s 持久化 `played_ms` 增量与 session。
- 阈值：`min(30_000 ms, max(1_000 ms, duration_ms/2))`；累计 listened ≥ 阈值时 `increment_play_count` 一次（同一 session 只加一次）。短曲（<60s）听一半即计一次；长曲 30s。自然播完视为达标（completed=true）。
- 切歌/暂停/停止/退出时 flush：`update_play_session(listened_ms, completed, ended_at)` 与 `add_played_ms`；重启后恢复的曲目继续累计（不重复计数）。
- 自动跳过的损坏曲目不计播放次数/时长，写 `playback.error` 事件（含 trackId/code）。
