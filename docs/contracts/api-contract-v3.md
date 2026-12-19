# Aero Music — API 契约 v3（v1 + v2 + v3 累积版，第 3 轮冻结）

> **当前版本**：`apiVersion="3.0"`、`appVersion="0.3.0"`、`protocolVersion="1"`、SQLite schema **v4**。本文件是第 4–7 轮前端/评审的唯一当前契约；v1 基线文本见 [`api-contract-v1-frozen.md`](api-contract-v1-frozen.md)，v2 冻结增量见 [`api-contract-v2-delta.md`](api-contract-v2-delta.md)。v3 **只增不破**：v1/v2 的全部方法名、字段名、错误码、事件语义保持兼容；旧客户端忽略新增可选字段即可。
> 源码为最终形状事实来源：`crates/aero-core/src/**`、`crates/aero-service/src/**`、`crates/aero-sources/src/model.rs`。线上字段一律 `camelCase`；错误码 `snake_case`。

## 目录

1. [版本、兼容性与能力探测](#1-版本兼容性与能力探测)
2. [统一在线领域模型](#2-统一在线领域模型)
3. [在线来源、账号与隐私方法](#3-在线来源账号与隐私方法)
4. [聚合搜索、缓存与活动日志](#4-聚合搜索缓存与活动日志)
5. [在线封面、歌词与远程播放](#5-在线封面歌词与远程播放)
6. [数据韧性：校验、备份、恢复、导出/导入](#6-数据韧性校验备份恢复导出导入)
7. [快照与搜索统计扩展](#7-快照与搜索统计扩展)
8. [v2 方法目录速查（仍有效）](#8-v2-方法目录速查仍有效)
9. [事件表（累积）](#9-事件表累积)
10. [错误语义与故障隔离](#10-错误语义与故障隔离)
11. [共享离线移动核心（C ABI / JSON 命令）](#11-共享离线移动核心c-abi--json-命令)
12. [可运行示例](#12-可运行示例)

---

## 1. 版本、兼容性与能力探测

- 传输、帧封套、`id` 回显、单行 8 MiB 上限、stdio/TCP loopback+token 认证、15 个 `ErrorCode`、`state.changed` 全量快照语义均与 v1 相同。第 3 轮**未新增也未删除协议错误码**。
- `app.ping` 返回 `{pong:true,nowMs,appVersion:"0.3.0",apiVersion:"3.0"}`。
- `app.getCapabilities` 在 v1/v2 字段基础上新增：

```json
{
  "apiVersion": "3.0", "appVersion": "0.3.0", "platform": "windows",
  "search": { "hotIndex": true, "pinyin": true, "initials": true, "typoTolerance": true, "multiEntity": true, "savedQueries": true, "suggestions": true, "snapshot": true, "queryCache": true },
  "online": {
    "pluggableSources": true, "remoteAdapters": 5, "anonymousPublicSources": true, "accountSources": true,
    "aggregateSearch": true, "streamingSearchResults": true, "boundedQueryCache": true, "crossSourceDedupe": true,
    "remotePlayback": true, "streamUrlRefreshRetry": true, "onlineLyrics": true, "lyricsProvider": "lrclib",
    "osCredentialVault": true, "credentialVaultBackend": "windows-credential-manager", "transport": "ureq-rustls",
    "pureOfflineSwitch": true, "activityLog": true, "oauthPkceEngine": true, "oauthLiveProvider": false,
    "localPlaybackIndependentOfNetwork": true
  },
  "data": { "schemaVersion": 4, "autoBackupBeforeMigration": true, "manualBackup": true, "restoreFromBackup": true, "corruptionRecovery": true, "exportImportBundle": true, "integrityCheck": true, "rebuildDerivedIndex": true, "mobileSharedCore": true }
}
```

- `sources` 数组现包含本地 `src_local`（builtin）**以及** `src_navidrome/src_audius/src_deezer/src_itunes/src_archive`（`kind:"online"`, `enabled` 随离线模式/登录状态）；`sources.catalog` 提供更完整的结构化能力与限制说明。前端必须 **feature-detect**：`online.*` 为 false 的项目不得展示为可用；`oauthLiveProvider:false` 表示不提供真实 OAuth 平台登录。
- `app.getInfo` 新增 `onlineEnabled:boolean`、`credentialVaultBackend:string`。
- 本地 `search.query/stats` 等原有输出向后兼容；`search.stats` 增可选 `snapshot` 对象（§7）。

## 2. 统一在线领域模型

前端不感知上游 JSON 差异，只消费以下模型（`aero_sources::model`）。

### 2.1 `SourceInfo`（`sources.catalog.items[]`）

```json
{
  "id": "deezer", "name": "Deezer", "kind": "publicApi", "description": "…",
  "hosts": ["api.deezer.com", "cdnt-preview.dzcdn.net", "e-cdns-images.dzcdn.net"],
  "apiDocs": "https://developers.deezer.com/api", "homepage": "https://www.deezer.com",
  "requiresAccount": false, "available": true, "signedIn": false,
  "capabilities": {
    "auth": "none", "authKind": "none", "sessionRefresh": false,
    "search": true, "libraryRead": false, "playlistsRead": false, "stream": true, "streamKind": "previewOnly", "maxStreamDurationMs": 30000,
    "cover": true, "lyrics": false, "formats": ["mp3"], "maxResultsPerRequest": 25,
    "limitations": ["Anonymous public API: only official ~30 s previews are playable, never the full track.", "…"]
  },
  "privacy": { "outbound": ["search keywords typed by the user", "…"], "uploadsLocalData": false }
}
```

`kind`: `publicApi` | `selfHosted`（未来可扩展）。`available` = 在线模式开启且（无需账号或已选择 active 账号）。`capabilities.streamKind`: `full` | `previewOnly` | `mixed`；`auth`: `none` | `account`；`authKind`: `none` | `subsonicSaltedToken` | `oauth2Pkce`。能力与限制以第 3 轮实际返回为准。

### 2.2 `RemoteTrack`（统一在线曲目）

```json
{
  "id": "dz_67238732", "sourceId": "deezer", "sourceTrackId": "67238732",
  "title": "Instant Crush (feat. Julian Casablancas)", "artists": ["Daft Punk"], "album": "Random Access Memories",
  "durationMs": 337000, "coverUrl": "https://e-cdns-images.dzcdn.net/…", "coverRef": "https://e-cdns-images.dzcdn.net/…",
  "streamKind": "preview", "playable": true, "formatHint": "mp3", "bitrateKbps": 128,
  "year": null, "genres": [], "webUrl": "https://www.deezer.com/track/…", "license": null, "explicit": false, "sourceRank": 0
}
```

- `id`：统一 ID，前缀 `aud_`(Audius) / `dz_`(Deezer) / `it_`(iTunes) / `ia_<identifier>::<file>`(Archive) / `nv_<songId>`(Navidrome)。仅在同一来源内稳定，不写入本地 `library.tracks`。
- `durationMs` 为上游曲目元数据时长（可缺省）；**实际可播放时长**看 `streamKind`：`preview` 为官方约 30 秒预览（`remote.play` 返回的 `durationMs` 是引擎实测流时长）。`playable:false` 的条目不应用于播放按钮。
- `coverUrl` 仅匿名公开来源的官方图片 CDN 直链；Navidrome 的封面需通过 `source.cover {sourceId,coverRef}` 后端代理（`coverUrl` 缺省，`coverRef` 为不透明封面引用）。`RemoteTrack` 绝不含凭据/带令牌 URL。
- `artists` 统一为字符串数组；`sourceRank` 为来源内 0 基排名；`license` 仅 Internet Archive 条目声明时出现。
- `RemoteSearchResult`（`source.search` 返回）：`{sourceId,accountId?,query,items:RemoteTrack[],totalReturned,tookMs:number,fromCache:boolean,cachedAtMs?}`。

### 2.3 `AccountInfo`（非秘密元数据）

```json
{ "accountId":"acc_32836fb5d80b47ed", "sourceId":"navidrome", "label":"Navidrome public demo", "username":"demo", "serverUrl":"https://demo.navidrome.org", "createdAtMs":1797515472000, "lastVerifiedAtMs":1797515472300, "status":"active", "statusDetail":null, "active":true }
```

`status`: `active` | `expired` | `error`（新账号验证成功才创建为 active）。**任何响应、事件、导出包均不含密码/令牌。**

### 2.4 其他模型

- `SourceCollection`：`{id,sourceId,name,description?,coverUrl?,trackCount,owner?,tracks:RemoteTrack[]}`（列表接口 `tracks` 通常为空；读取曲目接口填充）。
- `OnlineLyrics`：`{provider:"lrclib", found, synced, lines:[{timeMs?,text}], plainLyrics?, trackName?, artistName?, albumName?, instrumental}`。
- `RemoteNowPlaying`（`PlaybackState.remote`，仅远程播放时出现）：`{sourceId, trackId, title, artists[], album?, streamKind:"full"|"preview", preview:boolean, coverUrl?, webUrl?}`。
- `ActivityEntry`：`{id,tsMs,op,sourceId?,host,outcome:"ok"|"error"|"cacheHit"|"blocked",bytes?,tookMs,detail?}`；`op` ∈ `search|login|verify|streamResolve|streamDownload|cover|lyrics|library|config`。
- `SourceError`（结构化来源错误，内嵌于 `details.sourceError` 或 `search.remote.error.error`）：`{code,message,retryable,retryAfterMs?,upstreamStatus?}`；`code` 取值：`invalid_params, unsupported, not_found, auth_required, auth_failed, session_expired, forbidden, rate_limited, upstream_error, timeout, network_error, offline_mode, cancelled, no_stream, stream_url_expired, storage_error`。

## 3. 在线来源、账号与隐私方法

所有来源方法在**内层状态锁之外**执行网络 I/O 与慢速凭据操作；本地 `search.query`/播放/队列调用不被阻塞。错误顶层映射见 §10。

| 方法 | 参数 | 返回 | 说明/错误 |
|---|---|---|---|
| `sources.catalog` | `{}` | `{items:SourceInfo[],total}` | 真实能力、限制、隐私外发说明；离线模式时 `available:false` |
| `sources.config.get` | `{}` | `{onlineEnabled,cacheTtlMs,cacheMaxEntries,remoteCacheMaxMb,requestTimeoutMs,maxRetries,effectiveOnline,offlineEnvOverride,vaultBackend,transport,cache:CacheStats}` | `effectiveOnline=false` 当配置关闭或 `AERO_OFFLINE=1` |
| `sources.config.set` | `{patch:{onlineEnabled?,cacheTtlMs?,cacheMaxEntries?,remoteCacheMaxMb?,requestTimeoutMs?,maxRetries?}}` 或直接平铺字段 | 同 `sources.config.get` | 严格校验未知字段 `invalid_params`；范围：`onlineEnabled` bool；`cacheTtlMs` 0..=3600000；`cacheMaxEntries` 1..=10000；`remoteCacheMaxMb` 16..=4096；`requestTimeoutMs` 1000..=60000；`maxRetries` 0..=3。**`onlineEnabled:false` 立即禁止一切外发**（包括已经缓存命中的远端路径与 `search.aggregate` 远端调度，均不联网/不返回远端数据）。持久化于 SQLite `state.sources.config` |
| `sources.listAccounts` / `source.accounts` | `{}` | `{items:AccountInfo[],total,active:{sourceId:accountId},onlineEnabled}` | 仅非秘密元数据 |
| `source.login` | `{sourceId,label?,accountId?,serverUrl?,username?,password?}` | `{account,active,vaultBackend}` | 仅账号型来源（当前 `navidrome`）；匿名来源→`unsupported`。先真实 `ping` 校验成功才写 OS 凭据库，再写 SQLite 元数据；错误密码不留下任何元数据。`serverUrl` 必须 https（仅 loopback 允许 http），拒绝内嵌用户名密码/查询/片段。复用同 (source,server,username) 账号；显式 `accountId` 可更新；再次登录已有账号自动设为 active 并清空搜索缓存。密码参数只存在于该请求内存 |
| `source.logout` | `{accountId}` | `{loggedOut:true,accountId,sourceId,secretRemoved:boolean,remainingAccountsForSource,activeAccountId?}` | 删除 OS 凭据条目 + 元数据 + active（若为当前）+ 清空搜索缓存；`not_found` 若账号不存在 |
| `source.logoutAll` | `{sourceId?}` | `{loggedOut:number,accountIds[]}` | 未给 sourceId 则所有账号 |
| `source.setActiveAccount` / `source.switchAccount` | `{sourceId,accountId?:string\|null}` | `{sourceId,activeAccountId?,accounts:AccountInfo[]}` | `accountId` 缺省/null 停用该来源；切换清空搜索缓存；`not_found` 若账号不属于该来源 |
| `source.verify` | `{accountId}` | `{verified:true,accountId,sourceId,session:{username?,serverType?,serverVersion?,expiresAtMs?,sessionModel}}` | 真实向服务器校验会话并更新 `lastVerifiedAtMs/status`；失败标记 `expired`/`error` 并返回错误 |
| `source.search` | `{sourceId,query,accountId?,limit?:u32,refresh?:bool=false（true 时强制跳过读缓存直接联网）,timeoutMs?}` | `RemoteSearchResult` | 单来源真实搜索；`limit` 按来源 `maxResultsPerRequest` 钳制；先查有界缓存（`fromCache:true` 时 `tookMs` 为真实缓存查找耗时，通常 <1 ms）；瞬时 5xx/网络/超时按 `maxRetries` 有限重试；429 不盲目重试；会话失败标记账号过期 |
| `source.library` | `{sourceId,accountId?,kind?:"playlists"\|"albums",limit?}` | `{sourceId,kind,items:SourceCollection[],total}` | 读取当前账号自己的歌单/专辑（Navidrome 已实测真实歌单/专辑；匿名来源 `unsupported`；未登录 `auth_required`） |
| `source.libraryTracks` | `{sourceId,kind?:"playlists"\|"albums",collectionId,accountId?}` | `SourceCollection`（含 `tracks`） | 读取某歌单/专辑内曲目（统一 RemoteTrack，可直接传 `remote.play`） |

## 4. 聚合搜索、缓存与活动日志

### 4.1 `search.aggregate`

参数：`{query, limit?:u32=10（本地条数，1..500）, remoteLimit?:u32=limit（每来源上限，1..25）, sources?:["navidrome","audius","deezer","itunes","archive"], refresh?:bool=false, timeoutMs?:u32(500..60000；覆盖该请求的每来源超时), localTypes?:["track",…]}`。`query` 必须非空。

**立即返回**（真实同步耗时只有本地热索引查询 + 启动远端工作线程，通常 <1 ms 本地查询）：

```json
{
  "requestId": "agg_1797515472000_1", "query": "love", "pending": ["navidrome","audius","deezer","itunes"],
  "skipped": [{"sourceId":"archive","reason":"timeout?"}], "totalSources": 5,
  "local": { /* 完整 SearchResponse：total,items,counts,suggestions,… */ },
  "localTookMs": 0.128, "dispatchTookMs": 0.636, "remoteEnabled": true
}
```

- `pending`：已实际调度的来源；`skipped[].reason` ∈ `unknown_source | search_unsupported | offline_mode | auth_required | session_expired`（未知 id 不报错，只跳过并说明）。
- 默认来源=全部 5 个已注册来源；账号型来源未登录/会话过期时跳过。每来源一个独立工作线程，**各自独立超时/取消/重试**；结果边到边推事件，本地响应绝不等待网络。
- 事件见 §9：`search.remote.results`、`search.remote.error`、`search.remote.done`。`requestId` 在三种事件中一致；可能先收到事件再收到响应帧（协议不保证响应/事件相对顺序），客户端应按 `requestId` 关联。
- 超时来源不会阻塞其他来源结束；`search.aggregate.done` 的 `sources[]` 每个来源有 `status:"ok"|"error"|"cancelled"`、`items`、`fromCache`、错误时 `error`。
- 取消：`search.aggregate.cancel {requestId}` → `{requestId,cancelled:boolean}`；已结束/未知返回 false；被取消来源在 done 中 `status:"cancelled"`/`cancelled:true`。

### 4.2 缓存管理

| 方法 | 参数 | 返回 |
|---|---|---|
| `search.cache.stats` | `{}` | `{hits,misses,expirations,evictions,entries,capacity,ttlMs,lastLookupMs}`（真实缓存临界区查找耗时） |
| `search.cache.clear` | `{}` | `{cleared,entries}` |
| `remote.cache.stats` | `{}` | `{files,bytes,maxBytes,hits,misses,evictions,dir}`（在线音频磁盘缓存） |
| `remote.cache.clear` | `{}` | `{removedFiles,freedBytes,inUseSkipped}`（正在播放占用的文件跳过删除） |

- 搜索缓存键：`sourceId + accountId? + 规范化 query(trim/折叠空白/大小写) + limit`。仅成功响应进入缓存；TTL 到期或 LRU 满时淘汰；有界容量见配置；登出/切换账号/数据导入/恢复后清空。命中路径不调用传输层。
- `search.remote.results.fromCache=true` 表示该批次为先前真实响应的缓存复用；`cachedAtMs` 为原响应写入时间；首次冷查询 `fromCache=false`。严禁把冷查询延迟或缓存查找延迟混报；实测两种口径见交接单。

### 4.3 外发活动日志

| 方法 | 参数 | 返回 |
|---|---|---|
| `sources.activity` | `{limit?:u32=50}` | `{items:ActivityEntry[]（新→旧，最多 200 条）,total}` |
| `sources.activity.clear` | `{}` | `{cleared}` |

每条外发/被阻止/缓存命中均记录操作、来源、主机（不接受 URL 查询串/路径）、结果、字节数、耗时、脱敏摘要；不记录密钥、令牌、密码、完整 URL。可用于 UI “网络活动/隐私”面板解释“哪些请求在何时发往何处”。

## 5. 在线封面、歌词与远程播放

### 5.1 `source.cover`

参数 `{sourceId, coverRef, accountId?}`；`coverRef` 取自 `RemoteTrack.coverRef`。返回 `{sourceId,mime,byteSize,dataBase64}`（>5 MiB 拒绝内联返回 `track_unavailable`；适配器层最大读取 8 MiB）。公开来源仅接受**本次 hub 搜索曾为该来源返回过的封面引用**（防任意 URL SSRF），且适配器验证 https 官方 CDN 域；Navidrome 由后端加盐令牌取图并代理，令牌不出后端。`source.cover` 真实测试返回 JPEG（Navidrome 19,990 B，Audius 98,153 B，Deezer 81,364 B，iTunes 61,113 B，Archive 3,243 B）。匿名/未在运行期见过的引用→`invalid_params`。

### 5.2 `lyrics.searchOnline`（别名 `lyrics.fetchOnline`）

参数：`{trackId}`（从本地库取 title/第一歌手/album/durationMs）或 `{title,artist,album?,durationMs?}`。返回 `OnlineLyrics` + `query:{title,artist,album,durationMs}`。先 `/api/get` 精确查询（404 正常回退），再 `/api/search` 选“有同步歌词优先、时长最接近”的条目；`lines` 支持 `[mm:ss.xx]` 多时间戳/增强词标签清洗/乱序稳定排序；纯文本无 `timeMs`。不支持/无结果返回 `found:false` 的 `OnlineLyrics`（非错误）；离线模式 `conflict`+`sourceError.code=offline_mode`；上游错误映射协议错误。

### 5.3 `remote.play`（真实在线播放）

参数二选一：

- `{track: RemoteTrack, accountId?}`：直接回传 `source.search` 或 `search.remote.results.items[]` 的完整对象；
- 平铺便捷形式：`{sourceId, trackId?统一ID（可从前缀推断 native id）, sourceTrackId?, title?, artists?, album?, durationMs?, streamKind?, formatHint?, coverUrl?, coverRef?, webUrl?, playable?, … , accountId?}`。

流程（不持有权威状态锁进行网络操作）：校验来源/能力/离线模式/可播放 → 解析 vault 凭据 → 适配器解析最新音频 URL → 下载至有界应用缓存（`<dataDir>/cache/remote/<source>_<hash>.audio`，复用已缓存完整文件；失败/地址被拒自动重新解析重试最多 2 次）→ 获取 `Inner` 锁，把文件交给共享 `AudioEngine` 的 WASAPI 共享模式流（应用当前音量/静音/EQ/FFT 配置；远程不使用 ReplayGain 标签，线性增益 1.0）→ 更新权威 `PlaybackState` 并提交 `state.changed`。

成功返回**标准 `PlaybackState`**（`status:"playing"`，`trackId` 为统一远程 ID，`durationMs` 为引擎实测流时长，`remote:{…}` 描述在线曲目），另含本次传输信息 `transfer:{cached,bytes,refreshed,downloadMs,streamKind}`。

语义与边界：

- 这是**下载到应用缓存后由同一引擎真实解码播放**（非渐进边下边播）；响应可能等待数秒（公网下载），但其他连接/本地搜索/队列控制不被阻塞。下载在引擎启动前完成，故不存在下载中途的半播状态；若起播前 URL 过期/被拒，自动刷新重试，不返回成功假象。
- 开始远程播放会结束当前本地播放会话（flush 统计/历史，本地队列保留但 `Stopped`，`queue.currentIndex` 不变）；远程曲目不写入本地 `play_counts/played_ms/history`，不上传本地曲库/历史。`playback.trackId` 在远程期间为 `RemoteTrack.id`，不是本地 `library.getTrack` 可查 ID；前端以 `playback.remote` 区分（本地播放时该字段缺省）。
- 可用的播放控制：`playback.pause`（`status:"paused"`, `remote` 保留，音频时钟冻结）、`playback.resume`（从暂停位置继续）、`playback.stop`（`stopped`, `remote` 清除, 位置 0，选回本地队列当前项）、`playback.seek`（受控于引擎真实时长）、`playback.setVolume/setMuted`、`remote.getState`（同 `playback.getState` 并附 `remoteActive:boolean`）。远程单曲自然播完：`status:"stopped"` 并推 `remote.playbackEnded`；引擎中途错误：`status:"error"`、`playback.error`、`playback.error`/`remote.playbackError` 事件。`next/prev` 是本地队列控制：有本地队列时可替换远程播放，远程模式不提供跨在线曲目自动预排/gapless。
- 失败不改变本地权威播放状态（下载/解析阶段失败直接返回错误、不触碰引擎/状态）；成功起播后引擎错误由 pump 转为 `Error` 状态。常见协议错误映射：未登录/会话过期/密码错→`forbidden`；离线模式→`conflict`；上游超时/5xx/限流/无流/URL 过期→`track_unavailable`（`details.sourceError.code` 为真实细码，`retryable` 可判断）；无音频设备→`audio_device_unavailable`；解码失败→`decode_failed`。

## 6. 数据韧性：校验、备份、恢复、导出/导入

`backupsDir` 固定为 `<dataDir>/backups`。所有备份文件伴随 `<id>.manifest.json`（sha256、字节数、schemaVersion、createdAtMs、kind、label、from/toVersion）。备份文件永不自动删除/覆盖。

| 方法 | 参数 | 返回 |
|---|---|---|
| `data.integrityCheck`（别名 `data.checkIntegrity`） | `{}` | `IntegrityReport:{ok,integrityCheck:string[],quickCheck:string[],foreignKeyViolations:[{table,rowid?,parent,fkid}],schemaVersion,pageSize,pageCount,freelistCount,fileSizeBytes,walSizeBytes,journalMode}` |
| `data.checkpoint` | `{}` | `CheckpointReport:{busy,logFrames,checkpointedFrames}` |
| `data.backup` | `{label?:string(≤80)}` | `{backup:BackupInfo,backupsDir}`。SQLite 在线备份 API 一致性快照（含 WAL），fsync + SHA-256 + 完整性校验后发布；`kind:"manual"`。不中断服务。 |
| `data.listBackups` | `{}` | `{items:BackupInfo[]（新→旧）,total,backupsDir}` |
| `data.export` | `{path?:string}` | `aero-backup` v1 **纯 bundle**；给出 `path` 时同时原子写 UTF-8 JSON 文件并仍只返回 bundle。见 §6.1 |
| `data.import` | `{bundle?:object \| path?:string, mode?:"merge"\|"replace"=merge, dryRun?:bool=false}` | `{dryRun,applied,report:ImportReport,libraryRevision}`。校验失败→`invalid_params`/`storage_error`，单事务全有或全无。`dryRun` 计算真实报告后回滚；成功后停止当前音频、重载设置/队列/热索引/快照并提交 `library.changed`+`state.changed`。扫描进行中→`conflict` |
| `data.restore` | `{backupId}` | **运行中在线恢复**：先校验备份校验和/完整性→保存 `pre-restore-*` 安全备份→用 SQLite Online Backup API 覆盖活动连接内容→对旧 schema 备份执行无损迁移→完整 `integrityCheck`→重建内存状态/热索引/快照/来源 hub 缓存。返回 `RestoreReport` + `{restored:true,restartRequired:false,sourceHubReloaded:boolean}`。扫描中→`conflict`；备份不存在→`not_found`。正在播放会被停止 |
| `data.recoverLatest` | `{}` | 运行中从最新到最旧逐个验证并在线恢复首个通过校验的备份；返回同 `data.restore` + `rejectedCandidates[]`；全部失败→`storage_error`。**数据库根本无法打开时的损坏恢复使用离线 CLI（见 §6.3）** |

`BackupInfo`：`{id,fileName,kind:"manual"|"preMigration"|"preRestore",createdAtMs,schemaVersion,byteSize,sha256,label?,fromVersion?,toVersion?}`。
`RestoreReport`：`{backupId,restoredAtMs,sha256,byteSize,schemaVersion,safetyBackup?:BackupInfo,integrity:IntegrityReport}`（在线恢复还附加 `restored/restartRequired/sourceHubReloaded`）。

### 6.1 `aero-backup` 导出包格式（`formatVersion:1`）

```json
{
  "schema": "aero-backup", "formatVersion": 1, "exportedAtMs": 1797514515417, "appVersion": "0.3.0",
  "data": {
    "tracks": [ { "trackId": "trk_…", "title": "…", "artists": ["…"], "album": "…", "durationMs": 2000, "format": "mp3", "favorite": true, "playCount": 1, "playedMs": 232, "dateAddedMs": …, "lastPlayedAtMs": …, "trackKey": "path:<sha256(lower(normalize(filePath)))>" } ],
    "playlists": [ { "id": "pls_…", "name": "通勤", "description": "…", "createdAtMs": …, "updatedAtMs": …, "builtin": false, "items": [ { "trackKey": "path:…", "addedAtMs": … } ] } ],
    "favorites": [ { "trackKey": "path:…", "createdAtMs": … } ],
    "history": [ { "id": 1, "trackKey": "path:…", "startedAtMs": …, "endedAtMs": …, "listenedMs": 232, "completed": false } ],
    "smartPlaylists": [], "savedSearches": [], "searchHistory": [], "tagEditLog": [],
    "settings": [ { "key": "state.settings", "value": "{…JSON 字符串…}", "updatedAtMs": … }, { "key": "state.view", … }, { "key": "state.equalizer", … }, { "key": "state.playback", … }, { "key": "state.queue", … }, … ],
    "sources": []
  }
}
```

- `data.tracks` 仅含指针/统计（非音频字节）；`trackKey` 由规范化后的用户音乐绝对路径小写 SHA-256 形成，不依赖本地 `trk_` ID。`settings` 是 KV 数组（含所有 `state.*` 设置；排除 `artwork.*/cache.*` 及任何 token/secret/password/credential/cookie/authorization/session 类键）。
- 不包含：封面/歌词二进制、缓存、索引、备份日志、OS 凭据、机器专属数据目录路径。**bundle 自身不含任何密钥。**
- 大小上限 **256 MiB**（第 7 轮上调：实测 20 万首导出为 109.36 MiB，旧 64 MiB 上限会拒绝应用自己的导出）；服务端严格按类型/去重/引用完整性校验（未知字段拒绝）。来自媒体标签/用户输入的自由文本只受总包上限约束，其余固定字段上限不变。

### 6.2 导入语义（`ImportReport` 字段均为 camelCase 计数）

- **匹配顺序**：已有本地曲目按文件路径（Windows 大小写不敏感）→ 再按 `(title, artists, durationMs)` 一对一兜底；不创建任何占位/假曲目。未匹配条目省略并记入 `tracksUnmatched/playlistItemsUnmatched/favoritesUnmatched/historyUnmatched/unmatched{tracks,playlistItems,favorites,history}`，整次导入不因部分缺失失败。
- **merge（默认）**：保留本地独有数据；已存在同 ID 实体跳过（重复导入幂等）；显示名冲突的导入歌单/智能歌单/保存搜索自动改名 `<name> (imported)`、`(imported 2)`…并记入 `renames`；收藏/标签已存在跳过；历史同 ID 或同自然事件元组跳过；曲目计数取 max（播放次数/时长/最近播放），dateAdded 取更早；设置逐键覆盖；搜索历史仅当 bundle 更新时写入。
- **replace**：在一个事务内清空被覆盖的用户数据表后写入精确匹配的 bundle 内容（ID 保留；本地曲目行不删不增，未匹配曲目的统计归零；旧设置 KV 移除后写入备份设置）。适合“恢复为某份导出时的状态”。
- `ImportReport` 主要字段：`mode,dryRun,tracksInBundle,tracksMatchedByPath,tracksMatchedByMetadata,tracksUnmatched,tracksStatsUpdated,playlistsImported,playlistsSkipped,playlistsRenamed,playlistItemsImported,playlistItemsUnmatched,favoritesImported,favoritesSkipped,favoritesUnmatched,historyImported,historySkipped,historyUnmatched,smartPlaylistsImported,smartPlaylistsSkipped,smartPlaylistsRenamed,savedSearchesImported,savedSearchesSkipped,savedSearchesRenamed,searchHistoryImported,searchHistorySkipped,tagEditsImported,tagEditsSkipped,settingsImported,sourcesImported,sourcesSkipped,unmatched,renames[]`。
- 无损口径：**同一音乐库在场**时 export→import→export 的用户数据（歌单/收藏/历史/计数/时间戳/设置值）一致；内部 `state.libraryRevision` 与 kv `updatedAtMs` 属服务记账会随操作变化。若导入到全新设备，先扫描同一批本地音乐使路径或元数据可匹配；音频字节不随包携带。跨设备导入账号元数据不会带入密钥：OS vault 无条目的账号标记为 `expired` 并要求重新登录。

### 6.3 离线恢复 CLI（daemon 无法启动/数据库损坏时）

```powershell
aero --data-dir <dir> backups        # 列出校验清单
aero --data-dir <dir> integrity      # PRAGMA 完整性/外键检查（打开失败会报存储错误）
aero --data-dir <dir> recover        # 选最新通过 SHA-256+完整性验证的备份恢复（先停 daemon；自动保留受损主库取证副本）
aero --data-dir <dir> restore <backupId>
```

离线恢复关联函数顺序：校验备份 → checkpoint 主库 → 保存 `pre-restore-*` 安全副本（含损坏主库原始副本）→ 清理旧 `-wal/-shm/-journal` → 同目录临时文件 fsync → 原子替换 `aero.sqlite` → 验证恢复结果。下次 `Store::open`/daemon 启动自动迁移旧 schema。已实测：位翻转/截断损坏主库检测→恢复→完整性 ok；旧 schema 迁移前自动备份、故障注入失败自动回滚。

## 7. 快照与搜索统计扩展

- 热索引快照 `search.snapshot`：魔数 `AEROSNAP`、formatVersion 1、头部 CRC + 载荷 CRC32、指纹 `v1:<libraryRevision>:<schemaVersion>`；原子写（临时文件+fsync+rename），加载时验证边界/UTF-8/校验和，损坏/截断/尾随/位翻转/指纹不匹配均安全回退到 SQLite 重建并重写，不 panic。
- 写入时机：服务 open 时缺失/失效则构建并保存；任意库内容导致索引重建或 `library.rebuildIndex`/导入/恢复后在持久化时原子重写；库 revision 改变（如歌单增删）但尚未重建索引时，旧快照在下次 open 因指纹不匹配自动重建。`library.rebuildIndex` 返回 `{rebuilt:true,docs,tookMs,generation}` 并立即落盘快照（`search.stats.snapshot.dirty=false`）。
- `search.stats` 新增 `snapshot`：

```json
{ "dirty": false,
  "meta": { "formatVersion":1, "createdAtUnixMs":1797514097053, "fingerprint":"v1:0:4", "payloadCrc32":"0787b98b", "fileBytes":111164686, "payloadBytes":111164632, "docs":59621, "tracks":50000, "terms":307412, "grams":25752, "vocabulary":307412, "readMs":37.7, "checksumMs":6.6, "decodeMs":26.4, "loadMs":70.7 },
  "open": { "loadedFromSnapshot":true, "rebuiltReason":null, "loadMs":70.7, "buildMs":0.0, "saveMs":0.0, "saved":true, "saveError":null } }
```

`open` 反映本次进程启动的加载/重建结果；重建时字段有 `buildMs/saveMs`，`rebuiltReason` 给出生效原因（如 `snapshot fingerprint mismatch: …`/校验失败）。`meta` 为当前已持久化快照元数据（索引脏时为 null）。前端可在设置/诊断页显示快照大小、是否命中、冷启动用时。

## 8. v2 方法目录速查（仍有效）

完整参数/返回/错误形状仍以 [`api-contract-v2-delta.md`](api-contract-v2-delta.md) 为规范，本轮未改其语义；发布包同时附带。方法清单：

| 域 | 方法 |
|---|---|
| DSP | `equalizer.getState/setEnabled/setBypass/setBands/applyPreset/savePreset/renamePreset/deletePreset/reset`；`replayGain.getConfig/setConfig/getTrackInfo`；`playback.getTransition/setTransition`；`spectrum.setEnabled/get`；`sleep.getState/set/cancel` |
| 搜索 | `search.query/suggest/stats/history/history.remove/history.clear/saved.list/saved.save/saved.delete`；`library.rebuildIndex`（v3 扩展快照行为） |
| 智能曲库 | `library.getDiscs/findDuplicates/findMovedFiles/applyRelocations`；`smartPlaylist.list/create/update/delete/evaluate`；`tags.editPreview/editApply/editUndo/editHistory`；`playlist.export/import` |
| 歌词/封面/集合/个性化 | `library.setLyricsOffset`；`lyrics.getTimeline`；`cover.resolve`；`collection.scan/queueStation`；`personalize.getConfig/setConfig/reset/radioRoam/autoMix/themes/themeTracks`；`stats.getListening` |

v2 已明确保留的限制/未实现项（不得在前端标为完成）：`cover.resolve` 的 `sourceDetail:"online_disabled"` 在线补全未实现（`online` 分支不联网）；HOI4 仅合成夹具（`realInstallVerified:false`）；SMTC `false`；独占输出 `false`；CUE 分轨不支持。`cover.resolve`/本地歌词等保持原行为；在线歌词使用新 `lyrics.searchOnline`，不改变本地歌词来源 `LyricsSource` 枚举。

## 9. 事件表（累积）

v1/v2 事件（`state.changed, playback.progress, playback.error, scan.progress, scan.completed, library.changed, notice, playback.transition, playback.lyricLine, playback.sleep`）全部保留。v3 新增：

| 事件名 | data | 触发/语义 |
|---|---|---|
| `search.remote.results` | `{requestId,sourceId,accountId?,query,items:RemoteTrack[]（已跨源去重的本批新增项）,returned,rawReturned,duplicatesSuppressed,fromCache,cachedAtMs?,upstreamMs,tookMs,deliveredAtMs}` | 某来源成功返回一“批”（每个来源一次）。`items` 可直接追加渲染；`rawReturned` 是上游原始条数；重复项不进 `items` 但计入 `duplicatesSuppressed`。缓存命中也会发此事件且 `fromCache:true`。`tookMs` 为工作线程从开始到投递耗时，事件由传输层 `pump` 实时发出（daemon 在远端作业/事件未清空时以 10 ms tick 唤醒，空闲恢复低功耗 tick） |
| `search.remote.error` | `{requestId,sourceId,error:SourceError,tookMs}` | 该来源失败/被取消/会话过期；不影响其他来源与本地结果 |
| `search.remote.done` | `{requestId,query,merged:MergedItem[],mergedCount,sources:[{sourceId,status,items,fromCache,error?}],skipped?（无任何可调度来源时）,tookMs,cancelled,requestedAtMs,totalSources}` | 所有已调度来源终结后恰好一次。`MergedItem` = `RemoteTrack` 全字段平铺 + `alsoFrom:[sourceId]` + `score:number`；按 `score` 降序、标题、ID 稳定 tie-break；`sources` 按 catalog 顺序。空 pending（如离线/全部跳过）也立即发 done（`merged:[]`） |
| `remote.playbackStarted` | `{sourceId,trackId,title,artists,streamKind,preview,durationMs,codec}` | 远程曲目已在真实引擎起播（同时有 `state.changed`，`playback.remote` 存在） |
| `remote.playbackEnded` | `{sourceId,trackId,completed:true,durationMs}` | 远程单曲自然播完；同时 `state.changed`（`Stopped`、`playback.remote` 清除） |
| `remote.playbackError` | `{sourceId,trackId,code,message}` | 远程播放中途引擎错误；同时有 `playback.error` + `state.changed`（`Error`） |

所有事件仍由 daemon 加 `seq/tsMs` 广播给已认证连接；`search.remote.*` 为短时进度型事件，客户端应在发起 aggregate 后持续监听直至 `search.remote.done`。

## 10. 错误语义与故障隔离

- 协议错误码保持 15 个；来源细码不新增枚举，置于 `error.details.sourceError`（`SourceError`）。映射：

| SourceError.code | 协议 `ErrorCode` | 典型场景 |
|---|---|---|
| `invalid_params` | `invalid_params` | 非法 serverUrl/空查询/无效 artwork 引用/参数越界 |
| `not_found` | `not_found` | 未知来源/账号/歌单/专辑/备份；上游 404 资源 |
| `auth_required`,`auth_failed`,`session_expired`,`forbidden` | `forbidden` | 未登录、密码错误、上游会话失效/权限不足 |
| `unsupported` | `unsupported` | 匿名来源登录、来源不支持的能力（如匿名来源读歌单） |
| `offline_mode`,`cancelled` | `conflict` | 纯离线模式阻止外发；操作取消 |
| `storage_error` | `storage_error` | OS 凭据库读写失败、缓存落盘失败、SQLite 失败 |
| `timeout`,`network_error`,`rate_limited`,`upstream_error`,`no_stream`,`stream_url_expired` 等 | `track_unavailable` | 上游超时/断网/限流/5xx/无音频/地址过期；真实细码与 `retryable/retryAfterMs/upstreamStatus` 在 details 中，前端可按细码显示重试/稍后再试 |

`search.aggregate` 本身在合法参数下不因单个远端失败而返回顶层错误；每来源错误只进事件。`data.*` 存储/校验错误映射 `invalid_params/not_found/conflict/storage_error`。`remote.play` 下载/解析失败不修改本地播放状态；`remote.play` 成功后引擎错误通过事件与 `PlaybackState.error` 暴露。

## 11. 共享离线移动核心（C ABI / JSON 命令）

`aero-mobile-core`（`crate-type=["rlib","cdylib","staticlib"]`）是面向手机/嵌入端的**独立进程内离线后端**：无 daemon、无电脑、无网络依赖（该 crate 的 Cargo 依赖树不含任何 HTTP/TLS/远端来源 crate）。头文件 `include/aero_mobile.h`：

```c
const char *aero_mobile_version(void);                       // "0.3.0"
void *aero_mobile_open(const char *data_dir_utf8);           // NULL on failure
void  aero_mobile_close(void *core);
char *aero_mobile_call(void *core, const char *method_utf8, const char *params_json_utf8); // caller frees
void  aero_mobile_free_string(char *s);
```

返回 JSON `{"ok":true,"result":…}` 或 `{"ok":false,"error":{code,message,retryable,details?}}`（与桌面 `ApiError` 同形状）；跨 FFI 边界捕获 panic，空指针安全；同步调用，移动壳应在工作 isolate/线程调用扫描/起播。命令（`params` 均 JSON object）：

| 方法 | 关键参数 | 返回/说明 |
|---|---|---|
| `mobile.getCapabilities` / `app.getCapabilities` | `{}` | `offlineOnly:true,networkUsed:false,desktopRequired:false,audio:{available,backend,sharedMode,error},localStorage:"SQLite WAL schema v4 in app-private directory",incrementalScan,autoOrganize,hotIndex,pinyin,typoTolerance,…` |
| `mobile.ping` / `app.ping` | `{}` | `{pong:true,nowMs,appVersion,offlineOnly:true}` |
| `mobile.sync` / `library.sync` | `{roots?:[绝对目录路径], full?:bool=false}` | 添加/使用设备本地授权目录→真实增量扫描（标签/封面/歌词/拼音）→重建热索引→自动整理；返回 `{summary,scan,index:{generation,stats},autoOrganization,wallMs,networkUsed:false,desktopRequired:false}`。无根目录→`conflict`；不存在目录→`invalid_params` |
| `mobile.autoOrganize` / `library.autoOrganize` | `{}` | 仅由本机真实标签/历史派生：`{tracks,availableTracks,favorites,albums,artists,genres,playlists,byFormat,topArtists[],topGenres[],recentlyAdded[],mostPlayed[],autoPlaylists:[{key,name,trackIds}],derivedFrom}`。`autoPlaylists` 为派生视图（`recentlyAdded`,`mostPlayed`,`favorites`），不改写用户歌单库 |
| `mobile.search` / `search.query` / `library.search` | `{query,limit?:u32}` | 与桌面同形 `SearchResponse`（多实体，含 `track/lyrics/artist/album/genre/playlist` 命中；拼音/首字母/错字/高亮）；纯本地内存索引，离线可用 |
| `library.listTracks` | `{offset?,limit?,sort?:SortField,order?:"asc"|"desc"}` | `Page<Track>`（含真实标签/格式/时长/路径/播放统计） |
| `library.getTrack` / `library.getLyrics` | `{trackId}` | `Track` / `Lyrics` |
| `library.favorite` / `favorites.set` | `{trackId,favorite?:bool=true}` | `{trackId,favorite}`，持久化并重建索引 |
| `library.getStats` / `mobile.getState` | `{}` | `{stats:LibraryStats,roots:Folder[],indexGeneration,index:SearchStats,lastScan,offlineOnly:true,desktopRequired:false}` |
| `playback.play` | `{trackIds:[本地TrackId…],startIndex?:u32=0}` | 用共享 `aero-audio` 引擎真实输出本地文件；返回 `PlaybackState` 风格对象（见下）；队列内自然播完自动下一首 |
| `playback.getState` | `{}` | `{status:"stopped"|"playing"|"paused"|"error",trackId?,queue:[…],queueIndex?,positionMs,durationMs,volume,muted,error?,localOnly:true}`（实时输出时钟） |
| `playback.pause` / `playback.resume` / `playback.stop` | `{}` | 暂停（冻结时钟）/恢复/停止并清空当前位置 |
| `playback.seek` | `{positionMs}` | 仅 Playing/Paused；钳制到 duration-1；否则 `conflict` |
| `playback.next` / `playback.prev` | `{}` | 队列顺序切歌；到边界重播/停住 |
| `playback.setVolume` / `playback.setMuted` | `{volume:0..=1}` / `{muted:bool}` | 实时引擎音量/静音 |
| `playback.shutdown` / `mobile.shutdown` | `{}` | 停止并关闭引擎线程 |

移动核心持久化于 `data_dir/aero.sqlite`（应用私有目录），重新 `aero_mobile_open` 自动恢复扫描结果/收藏；扫描输入文件严格只读。Android/iOS 交叉构建与真机音频后端桥接本轮未验证（见交接单已知限制）；宿主 Windows 上已真实验证离线扫描→拼音搜索→自动整理→WASAPI 真实播放→重开持久化→C FFI。

## 12. 可运行示例

```powershell
$aero = ".\target\release\aero.exe"; $d = "$env:TEMP\aero-demo"
& $aero --data-dir $d raw sources.catalog '{}'
& $aero --data-dir $d raw source.login '{"sourceId":"navidrome","label":"demo","serverUrl":"https://demo.navidrome.org","username":"demo","password":"demo"}'
& $aero --data-dir $d raw source.search '{"sourceId":"navidrome","query":"love","limit":3}'
& $aero --data-dir $d raw search.aggregate '{"query":"love","limit":5,"sources":["navidrome","audius","deezer","itunes"],"remoteLimit":3}' --json
# 前端：持续读取事件 search.remote.results / error / done，取 results.items[0] 作为 track 参数：
& $aero --data-dir $d raw remote.play '{"track":{ …完整 RemoteTrack… }}'
& $aero --data-dir $d raw playback.pause '{}'
& $aero --data-dir $d raw playback.resume '{}'
& $aero --data-dir $d raw playback.stop '{}'
& $aero --data-dir $d raw source.logout '{"accountId":"acc_…"}'
& $aero --data-dir $d raw data.backup '{"label":"daily"}'
& $aero --data-dir $d raw data.export '{"path":"D:\\aero-backup.json"}'
& $aero --data-dir $d raw data.import '{"path":"D:\\aero-backup.json","mode":"merge"}'
& $aero --data-dir $d raw data.restore '{"backupId":"manual-daily-…"}'
& $aero --data-dir $d raw sources.config.set '{"onlineEnabled":false}'   # 一键纯离线
& $aero --data-dir $d daemon stop
```

原始 JSONL（TCP 认证后）：`{"id":"1","method":"search.aggregate","params":{"query":"love","limit":5}}` → 响应含 `result.requestId`；随后事件 `{"event":"search.remote.results","seq":…,"data":{…}}` … `{"event":"search.remote.done",…}`；`state.changed` 中 `playback.remote` 表示远程播放。更多帧格式/CLI 退出码 `0/1/2` 同 v1 基线。
