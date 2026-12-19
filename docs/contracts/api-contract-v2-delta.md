# Aero Music — API v2 增量契约（第 2 轮冻结）

> 本文件是 [`api-contract.md`](api-contract.md)（v1 基线）的**第 2 轮冻结增量**，与其共同构成 v2 唯一权威边界。`apiVersion="2.0"`、`appVersion="0.2.0"`；传输 `protocolVersion="1"`、§1–§11 所有 v1 方法/字段/错误码保持兼容。线上字段 `camelCase`，错误码 `snake_case`；源码 `aero-core`/`aero-service` 为形状最终事实来源。
> 红线：仅本地计算、无登录/无隐私上传；原音频/游戏文件严格只读；默认只写应用数据库；任何未实现/未实测项必须在交接单如实标记。

## 12.1 版本、能力与兼容

- `app.ping` / `app.getInfo` 返回 `apiVersion:"2.0"`、`appVersion:"0.2.0"`；`session.authenticate.protocolVersion` 仍为 `"1"`。旧客户端忽略新增字段即可。
- `app.getCapabilities` 保留全部 v1 字段，并新增可选对象（缺省可忽略）：
  - `search:{hotIndex,pinyin,initials,typoTolerance,multiEntity,savedQueries,suggestions}`；
  - `dsp:{equalizerBands:10,equalizerPresets,customPresets,replayGain,gapless,crossfade,fftAnalysis,sleepTimer,offlineAnalysis}`；
  - `collections:{genericEngine,hoi4Adapter,readOnly,realInstallVerified:false,onlineCoverCompletion:false}`（实际值以交接单为准）；
  - `personalization:{localOnly,explainable,resettable,radioRoam,autoMix,themePlaylists,listeningStats}`；
  - `lyrics:{embedded,sidecar,legacyEncodingDetection,translations,perTrackOffset,timelineEvents}`。
- 已实现的 DSP 项从 `Capabilities.audio.dspReserved` 移入 `audio.dspHooks`（`gain,mute,volume_ramp,replay_gain,equalizer,crossfade,gapless,fft_analysis,winddown`）；`playback.gapless/crossfade/replayGain/equalizer/fftAnalysis` 翻 `true`。`exclusiveMode` 仍为 `false`。
- v1 `library.search` 由热索引执行但仍只返回曲目页 `{query,total,offset,limit,items:[Track]}`。全部错误复用 15 个错误码。

## 12.2 搜索与推荐排序

`SearchKind = "track"|"artist"|"album"|"genre"|"radio"|"playlist"|"folder"|"lyrics"`。

`SearchHit={kind:SearchKind,id:string,title:string,subtitle?:string,trackId?:string,score:number,matchedBy:string,fuzzy:bool,highlights:[{field:string,text:string,ranges:[{start:u32,end:u32}]}]}`。`start/end` 为 **UTF-16 code unit** 半开区间，对应原始字段 `text`。

| 方法 | 参数 | 返回 |
|---|---|---|
| `search.query` | `{query:string,limit?:u32=50,offset?:u32=0,types?:SearchKind[],filters?:{includeUnavailable?:bool=true,favoritesOnly?:bool=false,artistId?,albumId?,genreId?,folderId?},fuzzy?:bool=true}` | `SearchResponse` |
| `search.suggest` | `{query:string,limit?:u32=8}` | `{items:[{text:string,kind:SearchKind,score:number}]}` |
| `search.stats` | `{}` | `{docs,tracks,terms,builtAtMs,lastRebuildMs,generation}` |
| `search.history` | `{limit?:u32=20}` | `{items:[{query:string,searchedAtMs:i64,resultCount:u32}]}` |
| `search.history.remove` | `{query:string}` | `{removed:u32}` |
| `search.history.clear` | `{}` | `{cleared:u32}` |
| `search.saved.list` | `{}` | `{items:[SavedSearch]}`，`SavedSearch={id,name,query,filters?,createdAtMs,updatedAtMs}` |
| `search.saved.save` | `{id?:string,name:string,query:string,filters?:object}` | `SavedSearch`（同 id 更新；新建同名 `conflict`；空名/空查询 `invalidParams`） |
| `search.saved.delete` | `{id:string}` | `{deleted:true}` |

`SearchResponse={query,normalizedQuery,total,offset,limit,items:[SearchHit],counts:{tracks,artists,albums,genres,radios,playlists,folders,lyrics},suggestions:[string],fuzzyApplied:bool,tookMs:u64}`。`total/counts` 是过滤后的完整命中数，`items` 只是当前页；`offset` 可遍历完整排序结果。空/空白查询返回 `total=0,items=[]`。`limit` 最大 500（超过钳制）。无结果时基于真实曲库/别名尽量给纠错建议，不编造结果。

口径：NFKC/全半角/大小写规范化；多词 AND；中文全拼、首字母、中英混合；常见繁体字/别名映射；精确/前缀之后启用有界错字容忍（编辑距离随词长限定）。排序：精确歌名/歌手 > 歌名前缀 > 拼音精确/前缀 > 歌手/专辑/流派/路径/歌词；同分确定性 tie-break。`matchedBy` 为可解释命中通道（`title|titlePrefix|titlePinyin|titleInitials|artist|album|genre|lyrics|alias|typo|...`）。扫描/导入/编辑/重定位完成及 `library.rebuildIndex` 后热索引重建；`library.rebuildIndex {}` → `{rebuilt:true,docs:u32,tookMs:u64,generation:u64}`。搜索历史有界（默认最近 30 条）落应用库；清除仅清搜索历史。

## 12.3 听觉深度 DSP 与睡眠谢幕

DSP 参数通过真实音频工作线程/回调作用于输出；ReplayGain 开启时无标签曲目必须保持单位增益。

- **10 段均衡器**（Hz：`31,62,125,250,500,1000,2000,4000,8000,16000`，dB 范围 `-24..=24`，默认全 0、`enabled=false,bypassed=false`）：
  - `equalizer.getState {}` → `EqualizerState={enabled,bypassed,activePresetId,preampDb,gainsDb:[f64;10],bandFrequenciesHz:[f32;10],presets:[EqualizerPreset]}`；`EqualizerPreset={id,name,builtin,gainsDb:[f64;10],preampDb}`。内置 `flat,pop,rock,jazz,classical,electronic,vocal,bassBoost,trebleBoost,night`；自定义 id 前缀 `eqp_`，名称去空白后 1..40 字符且唯一。
  - `equalizer.setEnabled {enabled:bool}`；`equalizer.setBypass {bypassed:bool}`；`equalizer.setBands {gainsDb:[f64;10],preampDb?:f64,presetId?:string,bypass?:bool}`；`equalizer.applyPreset {presetId}`；`equalizer.savePreset {presetId?,name,gainsDb:[f64;10],preampDb?:f64,overwrite?:bool}`；`equalizer.renamePreset {presetId,name}`；`equalizer.deletePreset {presetId}`；`equalizer.reset {}`。全部变更返回最新 `EqualizerState`；自定义预设/当前开关/曲线持久化到应用库，重启恢复；内置预设只读（改名/删除 `conflict`）。
- **ReplayGain**：`replayGain.getConfig {}` → `{enabled,mode:"track"|"album",preampDb,preventClipping,fallbackToAlbum}`；`replayGain.setConfig {patch?:{...同名字段}}`（也接受顶层字段）返回完整配置；未知字段/越界 `invalidParams`（`preampDb∈-15..=15`）。默认 `enabled=true,mode:"track",preampDb:0,preventClipping:true,fallbackToAlbum:true`。`replayGain.getTrackInfo {trackId}` → `{trackId,trackGainDb?,trackPeak?,albumGainDb?,albumPeak?,decision:{source:"none"|"track"|"album",tagGainDb?,appliedGainDb,linearGain,peak?,limited}}`。扫描读取标签内 RG 增益/峰值（含常见 ID3 TXXX）；无标签不做衰减/提升；有标签按 track/album 模式、缺失回退；防削波 `linear*peak>1` 时降为 `1/peak` 并报告 `limited:true`。切歌即时应用，不改变用户 `volume`。
- **播放过渡**：`playback.getTransition {}` → `{mode:"off"|"gapless"|"crossfade",crossfadeMs:u32,curve:"linear"|"equalPower"|"sCurve"}`；`playback.setTransition {mode?,crossfadeMs?,curve?}` 返回配置。默认 `gapless`、`crossfadeMs=3000`、`curve="equalPower"`。`gapless`: 同一输出流连续输出当前曲与队列下一曲 PCM，不插入人工静音、不重建/关闭设备流；跨曲边界按样本精确触发旧曲 `TrackEnded` 并继续新曲。`crossfade`: 同流混合当前曲尾与下一曲首段，时长/曲线可配（`crossfadeMs∈0..=30000`；`0` 等同 `off`；`linear/equalPower/sCurve`），重叠区旧曲淡出、新曲淡入；模式互斥。自动过渡只作用于自然连续播放、非 `repeatOne`、非手动切歌/拖动/停止且下一曲可预解码；无法保证时回退清晰边界（不爆音/不卡死），发 `playback.transition {fromTrackId,toTrackId,mode,curve?,durationMs?,fallbackReason?}`（`mode` 为实际执行或 `"off"`）。`gapless` 不宣称消除有损编码器自带的 delay/padding；PCM/FLAC 等样本精确，其余格式不谎报位完美。
- **按需 FFT**：`spectrum.setEnabled {enabled:bool}` → `{enabled}`；`spectrum.get {}` → `{enabled,active,sampleRateHz,fftSize,bins,sequence,updatedAtMs,frequenciesHz:[f32],magnitudesDb:[f32]}`（无帧 `active:false,magnitudesDb:[]`）。仅 `enabled=true` 且实际正在输出 DSP 后音频时在工作线程计算（Hann、50% overlap、dBFS），回调不分配；关闭/暂停/停止/空闲零 FFT 计算。取实际送往输出设备的最终混合信号，不返回随机假数据。
- **睡眠定时/谢幕**：`sleep.getState {}` → `SleepState={armed,phase:"idle"|"armed"|"fading"|"fired"|"cancelled",action?:"duration"|"endOfTrack",durationMs?,firesAtMs?:i64,remainingMs?:u64,fadeOutMs:u32,progress:f64}`。`sleep.set {action:"duration",durationMs:u64∈1000..=86400000,fadeOutMs?:u32=0∈0..=300000}` 或 `{action:"endOfTrack",fadeOutMs?∈0..=300000}`；`sleep.cancel {}`。`duration`: 到点前 `fadeOutMs` 开始实际输出增益渐弱，到点停止输出（`phase:"fired",armed:false`）；`endOfTrack`: 当前曲自然结束时淡出，不自动下一曲；`fadeOutMs=0` 到点直接停止。新 `sleep.set` 替换旧任务；`cancel` 保留 `phase:"cancelled"`；手动 `playback.stop` 取消。状态变化/渐变发 `playback.sleep`（载荷 `SleepState`）；播放中 `pump` 约 100–250ms 驱动；不修改持久化 `volume`。计时到点但音频已暂停时 `fired` 停止/清除当前播放；后续恢复不应绕过定时。
- **音频输出格雷斯**：保持 WASAPI shared 默认设备；默认输出设备失效时工作线程报错而非叠音/假死；不请求独占。

## 12.4 歌词编码、双语与偏移

- `LyricLine={timeMs?:u64,text:string}`；`Lyrics` 向后兼容新增可选字段：`offsetMs:i64=0`、`encoding?:string`、`translations:[LyricLine]=[]`、`rawLines?:[{timeMs?:u64,text:string,translation?:string}]`。`lines` 为**应用曲目独立 offset 后**的有效时间轴：`timeMs=max(0,原始时间+offsetMs)` 稳定排序；`translations` 同步偏移。同一时间戳的重复行视为原文+翻译（或 A2 `<mm:ss.xx>` 扩展标记），`lines` 只保留原文并附带 `translations`。`source/synced/lines` 保持 v1 形状。无歌词仍 `{source:"none",synced:false,lines:[],translations:[],offsetMs:0}`。
- `library.getLyrics {trackId}` 返回有效结构；`library.setLyricsOffset {trackId,offsetMs:i64∈-600000..=600000}` → 最新 `Lyrics`（只写应用库，绝不写回标签/原文件）。
- `lyrics.getTimeline {trackId,positionMs?:u64}` → `{trackId,positionMs,offsetMs,synced,current?:{index,timeMs,text,translation?},next?:同形状,lines:[LyricLine],translations:[LyricLine]}`；无同步歌词 `current/next` 缺省。播放中 `pump` 在当前有效行变化时发 `playback.lyricLine` `{trackId,index,timeMs,text,translation?,nextTimeMs?,offsetMs}`；暂停/停止不发新行。
- 外部 `.lrc` 自动探测 UTF-8/BOM、UTF-16 BOM、GBK/GB18030、Shift-JIS、Big5 等；非法字节 lossy 降级不崩溃，记录 `encoding`。乱序/重复/非法时间戳稳定排序或忽略；内嵌纯文本保持 `synced:false`。

## 12.5 智能曲库（默认仅应用数据库，原文件只读）

- **重复识别与较优版本**：`library.findDuplicates {refresh?:bool=false}` → `{groups:[DuplicateGroup],scannedTracks:u32,tookMs:u64}`；`DuplicateGroup={id,reason:"exact_content"|"same_recording",similarity:f64,recommendedTrackId:string,items:[{track:Track,score:f64,reasons:[string]}]}`。内容指纹相同=exact_content（同字节副本）；规范化同名/近似歌手且时长接近=same_recording（可跨编码）。推荐优先可用、无损/高码率/高采样率/更完整时长；仅建议不删文件。指纹缓存失效：标签编辑/重定位/扫描完成。
- **失联文件重定位**：`library.findMovedFiles {searchRoots?:string[],trackIds?:string[]}`（只读扫描显式给定目录；未给 `searchRoots` 时仅检查失联曲目的原目录/原路径存在性，不扫盘）→ `{candidates:[{trackId,oldPath,newPath,confidence:f64,reasons:[string],fileSize:u64,availability}],unmatched:[string],scannedFiles:u32}`。`library.applyRelocations {items:[{trackId,toPath}]}` → `{relocated:u32,relocatedIds:[string],skipped:[{trackId,reason}]}`；校验目标为存在普通文件、其目录加入/复用授权根、不与其他曲目路径冲突，**保持同一 TrackId** 及收藏/歌单/历史/统计；只更新库不移动/删原文件；之后重建热索引。
- **多碟/多歌手归并**：保留 `discNo/trackNo` 与多歌手关系；`library.getAlbum` 的 `tracks` 按 `discNo(缺省=1),trackNo(缺省大),title,id` 升序，同碟多歌手段不合并；`library.getDiscs {albumId}` → `{albumId,discs:[{discNo:u32,name:string,tracks:[Track]}]}`。`Album` 新增可选 `discCount?:u32`。`albumArtist` 参与专辑归并键，不把多歌手字符串拼接成新歌手；多碟视为同一专辑的不同碟。
- **智能歌单**：`SmartRules={match:"all"|"any",groups?:[SmartRules],conditions?:[SmartCondition],sort?:SortField,order?:SortOrder,limit?:u32}`（递归 AND/OR；空条件匹配全部；求值参数 `limit∈1..=1000` 覆盖规则 limit）。`SmartCondition={field:string,op:string,value?:any}`。字段：`title,artist,album,albumArtist,genre,folder,format,path,lyrics,favorite,available,playCount,playedMs,durationMs,year,dateAddedMs,lastPlayedAtMs,sampleRateHz,bitrateKbps`；操作：`contains,notContains,equals,notEquals,startsWith,endsWith,gt,gte,lt,lte,in,notIn,isTrue,isFalse,between`（between 的 `value=[min,max]`；字符串大小写不敏感；缺失数值不匹配数值比较；isFalse 匹配未播/不存在布尔）。未知字段/操作/类型 `invalidParams`。`SmartPlaylist={id,name,description,rules,createdAtMs,updatedAtMs}`。方法：`smartPlaylist.list {}`→`{items}`；`smartPlaylist.create {name,description?,rules}`；`smartPlaylist.update {smartPlaylistId,name?,description?,rules?}`；`smartPlaylist.delete {smartPlaylistId}`→`{deleted:true}`；`smartPlaylist.evaluate {smartPlaylistId?,rules?,limit?:u32}`→`{rules,items:[Track],total:u32,limited:bool,evaluatedAtMs:i64}`（只读实时求值，未存规则可直接预览；重名 `conflict`，未知 id `notFound`）。
- **标签批量修正（仅应用库、预览+撤销）**：`tags.editPreview {trackIds?:string[],filter?:LibraryFilter,smartRules?:SmartRules,changes:TagChanges}`（至少一种选择器且非空；`TagChanges={title?,artists?:string[],album?:string|null,albumArtist?:string|null,genres?:string[],year?:i32|null,trackNo?:u32|null,discNo?:u32|null}` 至少一项；空/非法值 `invalidParams`）→ `{editId,count,items:[{trackId,before:TagSnapshot,after:TagSnapshot,changedFields:[string]}],unmodified:u32,expiresAtMs:i64}`；预览不改库，暂存内存 10 分钟。`TagSnapshot={title,artists:[string],album?,albumArtist?,genres:[string],year?,trackNo?,discNo?}`。`tags.editApply {editId}` → `{undoId,updated:u32,items:[同预览]}`，只更新 DB 及歌手/专辑/流派关系、发 `library.changed`、重建索引；保留统计/收藏/歌单/历史/封面/歌词。`tags.editUndo {undoId}` → `{restored:u32,undoId}`（仅数据库还原）；`tags.editHistory {}`→`{items:[{undoId,appliedAtMs,undoneAtMs?,updated:u32,summary}]}`（最近 30 条，持久化应用库）。
- **歌单导入导出**：`playlist.export {playlistId,format?:"m3u8"|"json"="m3u8"}` → `{playlistId,format,name,filename,mime,content:string,trackCount:u32}`。`m3u8`: UTF-8 `#EXTM3U`/`#PLAYLIST:`/`#EXTINF:<秒>,<artist> - <title>` + 原始绝对路径；`json`: `{format:"aero-playlist",version:1,name,description,exportedAtMs,items:[{trackId,title,artists,album?,durationMs,filePath}]}`。`playlist.import {name,format?:"auto"|"m3u8"|"m3u"|"json"="auto",content:string,createMissing?:bool=false}` → `{playlist:Playlist,imported:u32,skipped:[{entry,reason}],createdPlaylist:bool}`；仅匹配库内规范化路径/现有 `trackId`（`createMissing:true` 时才导入存在的本地音频）；不访问网络；空名/格式内容错误 `invalidParams`，重名 `conflict`，部分条目无法解析进 `skipped` 不整体失败。
- **CUE 边界**：本轮不解析 CUE 分轨；`cueSplitting:false`，不静默当作整轨假装分轨；`library.importCue` 等未定义方法保持 `unsupported` 或 `invalidParams`，文档明确边界。

## 12.6 封面优先级、原创回退与缓存

顺序：`embedded → folder（同目录 cover/folder/front/albumart 常见图片，大小写不敏感）→ game（外部电台美术）→ online（仅用户显式授权，默认禁用）→ fallback（原创设计，不空白/破图）`。

- `cover.resolve {trackId:string,allowOnline?:bool=false}` → `{trackId,kind:"embedded"|"folder"|"game"|"online"|"fallback",cover?:CoverRef,coverId?:string,sourceDetail?:string,artwork:Artwork}`。真实图片 `Artwork={type:"image",mime,byteSize,width?,height?}`（`coverId` 可取字节）；回退 `Artwork={type:"originalFallback",variant:"orbit"|"horizon"|"gate"|"signal"|"constellation",seed:u64,title,subtitle?,mime:"image/svg+xml",svg}`。回退 SVG 本地确定性原创航天几何标识，无网络、无随机假数据。
- 原图只读：同目录仅 `File::open` 读取，编码入 `<dataDir>/cache/covers`；不改写源文件。内容 SHA-256 寻址、LRU 磁盘缓存、内存缓存有界。`cache.stats` v1 字段保留并可加 `memoryBytes,memoryHits,memoryMisses,evictions`；`cache.clear` 同步清内存缓存。
- 在线补全默认禁用；未实现具体供应商时 `allowOnline:true` 不发起外部请求，`sourceDetail` 可注明 `online_disabled`，能力 `onlineCoverCompletion:false`。

## 12.7 通用外部曲目集与 HOI4 适配（只读）

- `collection.scan {adapter?:"hoi4"|"auto"="hoi4",roots:[string]（低→高优先级：游戏根再模组根）,language?:"english"|"chinese"|…="english"}` → `{adapter:"hoi4",collections:[ExternalCollection],diagnostics:[{path:string,severity:"warning"|"error",message:string}],scannedAtMs:i64}`。仅读取显式授权目录树内配置/本地化/音频，不写/改名/删任何文件；带来源文件；坏配置进 `diagnostics` 不影响有效电台；不存在/非目录 `invalidParams`，绝不自动扫盘。
- `ExternalCollection={id,name,root,stations:[ExternalStation]}`；`ExternalStation={id,name,description?,artworkPath?,sourceFile,tracks:[ExternalTrack]}`；`ExternalTrack={order,path,resolvedPath?,title?,volume?,exists,sourceFile}`。同一 root/station 的 id 稳定；重复站名不串台。
- `collection.queueStation {adapter?:"hoi4",roots:[...],stationId,language?,play?:bool=true}` → `{station:ExternalStation,playback:PlaybackState,imported:u32,missing:u32}`：存在音频按电台顺序导入本地库并替换队列播放/暂停装载；缺失计入 `missing` 并跳过。显式调用即授权只读这些目录并写应用库。未知 adapter `invalidParams`。HOI4 解析依据真实格式公开资料+合成夹具；除非有授权实机路径验证，不得宣称真实安装实机通过。

## 12.8 本地个性化、真实统计与可解释推荐

- `PersonalizationConfig={enabled:bool=true,radioRoam:bool=true,autoMix:bool=true,themePlaylists:bool=true,repeatWindow:u32=12}`；`personalize.getConfig {}`→配置；`personalize.setConfig {patch:{...}}` 严格校验/未知字段或越界 `invalidParams`（`repeatWindow∈0..=100`）并持久化；`personalize.reset {}`→`{reset:true,clearedSessions:u32,historyPreserved:true}` 只清推荐会话/缓存，不删真实历史/收藏/统计；`enabled=false` 或相应子开关关闭时对应推荐方法 `conflict`，本地不偷算/不上传；全部仅本地。
- `stats.getListening {}` → `{generatedAtMs,totalSessions:u32,totalListenedMs:u64,completedSessions:u32,uniqueTracksPlayed:u32,totalPlayCount:u64,topTracks:[{trackId,title,artists:[string],playCount:u32,playedMs:u64}],topArtists:[{name,playCount:u64,listenedMs:u64}],topGenres:[{name,playCount:u64}],byHourUtc:[u64;24],byWeekdayUtc:[u64;7],recentDays:[{day:string(UTC YYYY-MM-DD),sessions:u32,listenedMs:u64}]}`。全部来自 `play_history` 真实会话与曲目统计，不造假；清推荐缓存不影响统计。UTC 时段字段名明确标明时区。
- `personalize.radioRoam {limit?:u32=50,play?:bool=true,seed?:string}` → `{strategy:"radioRoam",title,explanation,items:[RecommendationItem],playback?:PlaybackState}`；`personalize.autoMix {limit?,play?,seed?}` 同形 `strategy:"autoMix"`。`RecommendationItem={trackId,track:Track,score:f64,reasons:[string]}`；候选仅 `available`。评分基于本地收藏、真实播放次数/近时收听、歌手/流派共现与时段；防短期重复：最近 `repeatWindow` 首/最近播放降权，候选充足时不排在前段。自动混播按与上一首共享歌手/流派/连贯度贪心排序；每项至少一条解释。`play:true` 按推荐顺序替换队列（明确顺序，不随机打乱）并播放首曲；无候选 `notFound`。
- `personalize.themes {}`→`{generatedAtMs,items:[ThemeDescriptor]}`；`ThemeDescriptor={id,name,description,reason,trackCount}`。`personalize.themeTracks {themeId,limit?:50,play?:bool=false}`→`{theme:ThemeDescriptor,items:[RecommendationItem],playback?:PlaybackState}`。至少 `nightVoyage` 夜航、`morningOrbit` 晨间轨道、`focusFlow` 专注流、`retroSignal` 复古信号；基于真实本地标签/收藏/历史映射（关键词/流派/时段），无匹配 `trackCount:0`，不编造。
- 推荐关闭时仅统计仍可用（真实记账不依赖推荐）；恢复/重置不修改历史事实。

## 12.9 新增事件

| 事件 | 载荷 `data` | 触发 |
|---|---|---|
| `playback.transition` | `{fromTrackId,toTrackId,mode:"gapless"|"crossfade"|"off",curve?,durationMs?,fallbackReason?}` | 自动跨曲过渡开始/回退 |
| `playback.lyricLine` | `{trackId,index,timeMs,text,translation?,nextTimeMs?,offsetMs}` | 当前有效歌词行变化（真实播放时钟） |
| `playback.sleep` | `SleepState` | 定时 armed/fading/fired/cancelled 及渐变进度节流 |

所有 v1 事件保持；前端仍以 `app.getState/state.changed` 为权威播放/队列状态，新增能力为增量按需查询接口。
