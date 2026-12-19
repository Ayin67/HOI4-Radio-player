# Aero Music — 来源能力与验证边界矩阵（Round 3）

> 原则：**真实、合规、诚实**。只调用官方公开 API / 用户授权会话；不实现任何私有签名、加密参数逆向、抓取、DRM 绕过或未授权接口。下表“已验证”均指 2026-12-17 在本机使用 **release 构建的真实 HTTPS 传输**对真实服务完成的联调（原始证据 `docs/evidence/round3/live-sources.json` 与 `live-service-evidence.json`）；脚本化假传输只用于确定性的故障注入单测/集成测试，**从未注册为真实来源，也不作为接通证据**。测试只使用公开演示账号或匿名公开 API，不涉及任何真实用户账号；测试结束已登出并删除 Windows 凭据管理器条目（`cmdkey /list` 无残留）。

## 1. 统一适配层

`crates/aero-sources`：`MusicSource` trait 统一覆盖 `validate/登录会话校验`、`search/在线搜索`、`resolve_stream/播放地址解析`、`fetch_cover/封面`、`library_collections / library_collection_tracks`（用户曲库/歌单/专辑）、`AuthMode` 与静态 `SourceCapabilities/ PrivacyInfo` 真实能力声明；`vault` 管理凭据与登出；`hub::SourceHub` 管理多账号、会话状态、聚合搜索、缓存、在线播放缓存、歌词与活动日志。前端只消费 `model.rs` 的统一领域模型（`SourceInfo`、`RemoteTrack`、`RemoteSearchResult`、`SourceCollection`、`OnlineLyrics`、`AccountInfo`、`RemoteNowPlaying`），不感知底层平台字段。`aero-core` 不依赖任何网络 crate，本地播放内核不感知来源实现；来源异常只返回结构化 `SourceError`，不拖垮本地队列/搜索/播放。

### 1.1 真实来源联调结果（登录/授权 → 读取或搜索 → 真实音频）

| 来源 `sourceId` | 官方 API / 文档 | 认证与账号 | 搜索实测 | 音频实测（官方流 → 解码探测） | 封面/歌词/曲库 | 结论与边界 |
|---|---|---|---|---|---|---|
| **Navidrome / OpenSubsonic** `navidrome` | Subsonic REST API 1.16.1（`ping/search3/getPlaylists/getPlaylist/getAlbumList2/getAlbum/stream/getCoverArt`）https://www.subsonic.org/pages/api.jsp ；https://www.navidrome.org | **需要用户自己的服务器账号**；每请求随机盐 `t=md5(password+salt)` 官方加盐令牌；密码仅存 Windows 凭据管理器 | 对公开演示服 `https://demo.navidrome.org`（Navidrome 0.65.0，公开测试账号，仅用于验证）真实登录 → `source.verify` 成功；搜 `love` 返回真实歌曲（首条 *Can I Have Your Love Tonight*，mp3，302 s） | **全链路已实测**：`Can I Have Your Love Tonight` 流下载 **6,556,160 B** → `aero-audio` 真实探测 mp3/44,100 Hz/2ch/174 kbps/302,116 ms → 经 release `AeroService remote.play` 交给 WASAPI 共享输出，输出时钟 252→1152 ms 推进、暂停冻结、恢复继续、停止无 `playback.error` | 真实读取用户歌单 10 个（首个 *Cedar Explore* 含曲目）、专辑 5 张；`getCoverArt` 返回 JPEG 19,990 B；`source.cover` 经后端代理返回真实图片（令牌不出后端） | **唯一带账号授权的真实全链路来源**。仅限用户有权访问的服务器；演示服内容/可用性由 Navidrome 项目控制，不保证长期在线；不代理写操作。会话过期（上游 code 40）→ 标记 `expired` 并返回 `session_expired`，需重新登录；每个请求重新派生新盐令牌属于会话刷新机制 |
| **Audius** `audius` | 官方公开 API `https://api.audius.co/v1` https://docs.audius.org/api | 匿名公开 API，无需登录；不冒充已注册 OAuth 应用 | 搜 `electronic` 返回 3 条真实曲目；搜 `love` 聚合返回 3 条 | **完整曲目**：`aud_80mlZM9` 下载 9,723,123 B → mp3/48,000 Hz/2ch/320 kbps/243,017 ms；服务播放另一真实结果 12,812,205 B，输出时钟 212→722 ms 推进 | 官方封面 URL 经后端代理取回 JPEG 98,153 B | **已真实验证** 匿名搜索/完整流/封面。私有账号曲库/歌单需 OAuth 应用注册（未启用，`library_read:false`）。内容为创作者上传，可用性由 Audius/节点决定；流地址每次经官方 `/stream` 解析并由 ureq 跟随其官方重定向 |
| **Deezer** `deezer` | 官方公开 API `https://api.deezer.com` https://developers.deezer.com/api | 匿名公开搜索；完整流与个人曲库需 OAuth 应用凭据（未启用） | 搜 `daft punk` 返回 3 条真实曲目（如 *Instant Crush*） | **仅官方预览**：下载 479,827 B → mp3/44,100 Hz/2ch/128 kbps/**29,988 ms**；服务播放 `love` 结果 479,827 B，`remote.preview=true`、`streamKind=preview`，时钟 222→722 ms 推进 | 官方 CDN 封面 JPEG 81,364 B；仅允许 `*.dzcdn.net`/deezer.com https | **真实可用但明确只播放约 30 秒官方预览**，绝不冒充完整歌曲；不得绕过预览限制。曲目 `durationMs` 为完整曲长，播放状态 `durationMs` 为引擎实测流长度 |
| **iTunes Search / Apple 预览** `itunes` | 官方 iTunes Search API `https://itunes.apple.com/search|lookup` https://performance-partners.apple.com/search-api | 匿名公开 API；完整 Apple Music 需 MusicKit 授权（未接入） | 搜 `daft punk` 返回 3 条真实歌曲（*One More Time* 等） | **仅官方预览**：下载 1,003,902 B → AAC(isomp4)/44,100 Hz/2ch/268 kbps/**30,023 ms**，本地引擎真实可解码 | 官方 mzstatic 封面 JPEG 61,113 B | **真实可用但仅约 30 秒官方预览**（`streamKind=previewOnly`）。Storefront 固定 US；预览是否可用随曲目/地区；MP4 AAC 为可解码预览而非完整受保护音轨 |
| **Internet Archive 音频** `archive` | 官方 `advancedsearch.php / metadata / download / services/img` https://archive.org/developers/ | 匿名公开；仅访问 archive.org 公开提供的文件 | 搜 `title:(jazz) AND format:(MP3)` 返回来自真实公共条目的音频文件（如 `jazz`） | **完整公开音频**：下载 446,797 B → mp3/44,100 Hz/2ch/128 kbps/27,846 ms | 条目封面 JPEG 3,243 B；返回条目 `licenseurl`（如有） | **真实可用**。内容为社区上传，版权/许可逐条不同，用户须遵守条目声明；受限/借阅条目会出现搜索可见但下载失败，已如实报上游错误；每次最多取前几个条目的真实音频文件而非整馆 |
| **LRCLIB**（歌词提供方，非音乐来源） | `https://lrclib.net/api/get`（失败回退 `/api/search`） https://lrclib.net | 匿名，无 API key | 精确查询 *Take On Me / a-ha* | — | **同步歌词已实测**：`found:true, synced:true`，37 行，首行时间 34,130 ms “We're talking away” | 仅发送用户请求的曲名/歌手/专辑/时长；`lyrics.searchOnline`（支持 `trackId` 或显式字段）；尚未与本地歌词库自动合并/持久化，只返回统一模型 |

**“登录/授权”真实证据边界**：Navidrome 演示账号使用真实账号密码登录自有服务器软件并访问授权曲库（服务器公开提供 demo/demo 供试用 API）；这是本轮唯一可合规验证的账号型来源。商业平台需要开发者账号注册 OAuth 应用（client id/secret）或用户付费账号，本环境没有这些凭据，**我们不创建虚假账号、不把匿名预览写成完整登录、不把脚本化测试写成真实接通**。

### 1.2 声明但未启用的能力/平台（诚实列出）

| 平台/能力 | 状态 | 原因与替代 |
|---|---|---|
| Spotify / Apple Music 完整曲库 / YouTube Music / Tidal / SoundCloud / QQ 音乐 / 网易云音乐 / 酷狗等完整播放 | **未接入** | 官方开放 API 需开发者/商业 OAuth 审核与 client 凭据，或仅提供 SDK/受 DRM 保护流；没有凭据无法真实联调。任何私有加密接口/逆向签名/抓包 cookie 均被合规铁律禁止。替代：iTunes 官方预览、Deezer 官方预览、Audius 完整公开曲目、自建 Navidrome。 |
| Deezer 完整流 / 个人歌单 | 未启用 | 需注册 OAuth 应用；当前只开放公开搜索与官方预览。 |
| Audius OAuth 账号曲库/歌单 | 未启用 | 需 Audius API key/OAuth 注册；当前只匿名公开 API。 |
| 通用 OAuth 2.0 Authorization Code + PKCE / refresh | 引擎已实现并通过脚本化故障注入（RFC 7636 向量、授权 URL、code exchange、提前 30 s 主动刷新、refresh token 轮换保留、400/401/403→`auth_failed`、429→`rate_limited`+`retry_after`、无 refresh token→`session_expired`、刷新后回写 vault） | **无真实在线 OAuth 提供方启用**（`capabilities.online.oauthLiveProvider=false`）；待用户提供自己注册的 client id/secret 后可适配；不声称真实 OAuth 平台已验证。 |
| 系统凭据库非 Windows 实现 | macOS Keychain / libsecret 未实现；非 Windows 编译仅提供 0600 权限文件回退（未在 macOS/Linux 实机验证） | 本轮交付目标 Windows x64；接口 `SecretBackend` 可替换。 |
| 离线缓存离线播放（下载后断网重播） | 已设计/实测缓存复用（第二次 `fetch_audio` 从 app cache 返回），**未做飞行模式断网后的跨进程播放专项实测** | 本地播放/搜索完全离线已验证；在线曲目下载后可复用缓存文件，但需遵守来源服务条款且缓存有界/可清。 |
| 在线歌词自动匹配写入本地 LRC / 翻译合并 | 未实现 | 当前返回同步/纯文本统一模型；本地 LRC 编码/翻译/offset 由第 2 轮本地功能负责。 |

## 2. 账号安全与隐私边界

- **凭据存储**：`aero-sources::vault::WindowsCredentialBackend` 直接调用 `advapi32!CredWriteW/CredReadW/CredDeleteW`，`CRED_TYPE_GENERIC`、`CRED_PERSIST_LOCAL_MACHINE`，目标名 `AeroMusic.source.<sourceId>.<accountId>`，加密 blob 为 UTF-8 JSON（`ServerPassword` 或 `OAuthTokens`）。真实 Windows 凭据管理器读写/删除测试通过；真实联调确认 `vaultBackend=windows-credential-manager`、登录后条目存在、登出后不存在。SQLite 仅存非秘密 `state.sources.accounts`（label/username/serverUrl/status/createdAt/lastVerified；测试断言导出元数据不含密码字符串）。
- **日志/事件/错误脱敏**：HTTP 传输错误不转发可能含查询串的 ureq 文本；活动日志仅记录主机、操作、结果、耗时、字节数、错误码；`redact()` 对 password/token/secret/authorization/cookie/refresh_token/access_token/t= /s= 做兜底；Navidrome 派生令牌/带令牌 URL 从不序列化给前端/日志/导出。证据 JSON 已检查 `activityContainsCredentialMaterial=false`。
- **多账号与切换**：同一来源可保存多个账号（每账号独立 vault 条目），`source.setActiveAccount/switchAccount` 切换并清空搜索缓存避免跨账号串数据；仅登出当前 active 时回退到未选择；再次登录已有账号自动选为 active。真实环境只有公开 demo 一个有效账号；多账号/错误密码/限流/会话过期路径由脚本化 Subsonic 协议传输确定性验证（不冒充真实多账号平台）。
- **故障隔离**：未登录→`auth_required`；登录失败/限流/5xx 不创建元数据；上游 429→`rate_limited`（带 `retryAfterMs`）；5xx/网络/超时有限重试（默认 1 次，退避 200 ms，可取消），拒绝逐秒重试；单来源失败在聚合中只产生该来源 `search.remote.error`，其他来源/本地正常；过期账号被标记 `expired` 后不再向上游发请求直到重登。`AERO_OFFLINE=1` 或 `sources.config.set {"onlineEnabled":false}` 使所有外发路径返回 `offline_mode` 且测试确认 0 个传输调用。
- **在线播放缓存**：`<dataDir>/cache/remote/*.audio` 原子临时文件+fsync+rename，SHA-256 键含来源/账号/曲目/格式；默认上限 256 MiB（可调 16..4096），超限按最久未用淘汰，跳过 Windows 正在占用的当前播放文件；`remote.cache.clear` 清理；不缓存失败/非音频响应。完整曲目是下载完成后交给同一音频引擎播放（不是渐进流）。
- **流地址过期刷新**：每次播放通过适配器解析新地址（Deezer/iTunes 再查官方 API，Navidrome 重新派生盐令牌，Audius 重新走官方 `/stream`）。下载被 401/403/404/410 或网络错误拒绝时自动重新解析并重试，最多 2 次刷新（共 3 次尝试）；仍失败返回 `stream_url_expired`/上游错误且 `retryable` 如实标记。Deezer 脚本化故障注入验证旧 URL 403→刷新新 URL→200 成功且活动日志含刷新记录；真实各来源下载均验证正常路径。
- **聚合搜索语义**：`search.aggregate` 同步返回本地热索引结果 + `requestId/pending/skipped`；每个远端在独立线程并发请求，完成即推送 `search.remote.results`，异常推 `search.remote.error`；全部结束推 `search.remote.done`。跨源去重键=规范化标题+主歌手，先到先得，后到重复项计入 `duplicatesSuppressed` 并记录 `alsoFrom`；最终 `merged` 按来源优先级与来源内排名加权分排序（启发式，不是相关性真值）。`search.aggregate.cancel` 取消未完成工作；超时/重试上限独立于其他来源。
- **有界缓存**：`TtlLruCache` 容量默认 512 条、TTL 300 s（可配 0 禁用/上限 3600000 ms、1..10000 条）；键=来源+账号+规范化查询(trim/折叠空白/大小写)+limit；只缓存成功真实响应；命中仅做短临界区克隆，不联网；登出/切换/导入/恢复清空；过期/淘汰/命中统计见 `search.cache.stats`。真实 release 联调：冷查询 0.46–1.34 s（上游真实延迟，如实记录），随后 50 次重复查询 **首批 p95=16.128 ms（守护进程 TCP 实测）/ 7.025 ms（release 服务进程内实测）≤50 ms**，全部 3 个来源 50/50 来自缓存；`cacheStats {capacity:512,entries:3,hits:150,misses:3}`。
- **屏幕截图/源码凭据**：源码中只出现公开演示服的 `demo` 凭据字面量（为可复现的真实 API 验证）；无任何个人/真实账号 token/cookie/密码；`runtime.json` 临时 token 不提交、证据不含 token；发布包将做凭据/绝对路径扫描。

## 3. 复现真实联调证据

```powershell
# 1) aero-sources 真实 HTTP + 真实 Windows 凭据管理器（约 30 s）
$env:AERO_EVIDENCE_OUT="$PWD\docs\evidence\round3\live-sources.json"
pwsh -NoProfile -File scripts/cargo.ps1 "test -p aero-sources --test live_sources -- --ignored --nocapture --test-threads=1"
Remove-Item Env:\AERO_EVIDENCE_OUT
# 2) release AeroService + WASAPI 真实远程播放 + 聚合搜索 + 缓存延迟（约 20 s）
$env:AERO_EVIDENCE_OUT="$PWD\docs\evidence\round3\live-service-evidence.json"
pwsh -NoProfile -File scripts/cargo.ps1 "test --release -p aero-e2e --test round3_live -- --ignored --nocapture --test-threads=1"
Remove-Item Env:\AERO_EVIDENCE_OUT
# 3) release daemon TCP 在线缓存实测（真实公网）
python scripts/round3_bench.py --parts online --out docs/evidence/round3/release-daemon-bench.json
```

真实公网测试受上游状态、地区与限流影响，失败时应按证据中的 `status/error/upstreamStatus` 如实记录；不重试到伪造成功。故障注入覆盖见 `crates/aero-sources/tests/hub_fault_injection.rs`（6 项）与 `oauth.rs`、`cache.rs`、`vault.rs` 单测。
