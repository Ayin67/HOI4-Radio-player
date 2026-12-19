// Wire types — mirrors docs/contracts/api-contract.md (v1+v2+v3). camelCase on the wire.
export type ThemeMode = 'light' | 'dark' | 'system';
export type PlayMode = 'sequential' | 'repeatAll' | 'repeatOne' | 'shuffle';
export type PlaybackStatus = 'stopped' | 'playing' | 'paused' | 'error';
export type Availability = 'available' | 'offline' | 'missing' | 'unreadable';

export interface Ref { id: string; name: string }
export interface CoverRef { id: string; mime: string; byteSize: number; width?: number; height?: number }
export interface Track {
  id: string; title: string; artists: Ref[]; album?: Ref; albumArtist?: string; genres: Ref[];
  trackNo?: number; discNo?: number; year?: number; durationMs: number; bitrateKbps?: number; sampleRateHz?: number; channels?: number;
  format: string; filePath: string; folderId: string; fileSize: number; cover?: CoverRef; lyricsAvailable: boolean;
  mediaKind?: 'radio_music' | 'vanilla_sfx' | 'mod_sfx' | 'personal_music' | string;
  availability: Availability; availabilityReason?: string; playCount: number; playedMs: number; favorite: boolean;
  dateAddedMs: number; lastPlayedAtMs?: number; sourceId: string; tagEncoding?: string;
  // device-runtime only (never sent over the Rust wire)
  deviceKey?: string; deviceMime?: string; coverDataUrl?: string;
}
export interface Album { id: string; name: string; albumArtist?: string; year?: number; cover?: CoverRef; trackCount: number; durationMs: number; artists: Ref[]; discCount?: number }
export interface Artist { id: string; name: string; albumCount: number; trackCount: number; cover?: CoverRef }
export interface Genre { id: string; name: string; trackCount?: number }
export interface Folder { id: string; path: string; isRoot: boolean; authorized: boolean; status: string; lastScanAtMs?: number; trackCount: number }
export interface Playlist { id: string; name: string; description: string; trackCount: number; durationMs: number; createdAtMs: number; updatedAtMs: number; builtin: boolean }
export interface PlaylistItem { position: number; trackId: string; addedAtMs: number; track?: Track }
export interface PlaylistDetail { playlist: Playlist; items: PlaylistItem[] }
export interface HistoryEntry { id: number; trackId: string; track?: Track; startedAtMs: number; endedAtMs: number; listenedMs: number; completed: boolean }
export interface LibraryStats { tracks: number; availableTracks: number; offlineTracks: number; missingTracks: number; albums: number; artists: number; playlists: number; favorites: number; totalDurationMs: number; mediaKinds?: Record<string, number> }

export interface RemoteNowPlaying { sourceId: string; trackId: string; title: string; artists: string[]; album?: string; streamKind: 'full' | 'preview'; preview: boolean; coverUrl?: string; webUrl?: string }
export interface PlaybackState {
  status: PlaybackStatus; trackId?: string | null; positionMs: number; durationMs: number; volume: number; muted: boolean; mode: PlayMode;
  error?: { code: string; message: string; trackId?: string; autoSkipped?: boolean } | null; remote?: RemoteNowPlaying;
  transfer?: { cached: boolean; bytes: number; refreshed: number; downloadMs: number; streamKind: string };
}
export interface QueueItemView { uid: number; trackId: string; track?: Track }
export interface QueueView { items: QueueItemView[]; currentIndex?: number | null; currentUid?: number | null; mode: PlayMode; canUndo: boolean; undoDepth: number; revision: number }
export interface AuthState { status: string; userId?: string; displayName?: string }
export interface AppSettings { ui: { theme: ThemeMode; accent: string; reduceMotion: boolean; language: string }; library: { scanOnStartup: boolean; followSymlinks: boolean; legacyEncodingDetection: boolean; coverCacheMaxMb: number; maxConsecutiveFailures: number }; storage: { cacheMaxMb: number } }
export interface ViewState { filter: { artistId?: string; albumId?: string; genreId?: string; folderId?: string; favoritesOnly: boolean; includeUnavailable: boolean }; sort: string; order: 'asc' | 'desc' }
export interface AppState { revision: number; playback: PlaybackState; queue: QueueView; view: ViewState; auth: AuthState; settings: AppSettings }

export interface SourceCapabilities { auth: string; authKind: string; sessionRefresh: boolean; search: boolean; libraryRead: boolean; playlistsRead: boolean; stream: boolean; streamKind: 'full' | 'previewOnly' | 'mixed'; maxStreamDurationMs?: number; cover: boolean; lyrics: boolean; formats: string[]; maxResultsPerRequest: number; limitations: string[] }
export interface SourceInfo { id: string; name: string; kind: string; description: string; hosts: string[]; apiDocs?: string; homepage?: string; requiresAccount: boolean; available: boolean; signedIn: boolean; capabilities: SourceCapabilities; privacy: { outbound: string[]; uploadsLocalData: boolean } }
export interface AccountInfo { accountId: string; sourceId: string; label: string; username: string; serverUrl: string; createdAtMs: number; lastVerifiedAtMs?: number; status: 'active' | 'expired' | 'error' | string; statusDetail?: string | null; active: boolean }
export interface SourceConfig { onlineEnabled: boolean; cacheTtlMs: number; cacheMaxEntries: number; remoteCacheMaxMb: number; requestTimeoutMs: number; maxRetries: number; effectiveOnline: boolean; offlineEnvOverride?: string | null; vaultBackend?: string; transport?: string; cache?: { hits: number; misses: number; expirations: number; evictions: number; entries: number; capacity: number; ttlMs: number; lastLookupMs?: number } }
export interface SourceError { code: string; message: string; retryable: boolean; retryAfterMs?: number; upstreamStatus?: number }
export interface ActivityEntry { id: number; tsMs: number; op: string; sourceId?: string; host: string; outcome: 'ok' | 'error' | 'cacheHit' | 'blocked' | string; bytes?: number; tookMs: number; detail?: string }
export interface RemoteTrack {
  id: string; sourceId: string; sourceTrackId: string; title: string; artists: string[]; album?: string; durationMs?: number; coverUrl?: string; coverRef?: string;
  streamKind: 'full' | 'preview'; playable: boolean; formatHint?: string; bitrateKbps?: number; year?: number | null; genres?: string[]; webUrl?: string; license?: string | null; explicit?: boolean; sourceRank: number;
  alsoFrom?: string[]; score?: number;
}
export interface OnlineLyrics { provider?: string; found: boolean; synced: boolean; lines: LyricLine[]; plainLyrics?: string; trackName?: string; artistName?: string; albumName?: string; instrumental?: boolean; query?: Record<string, unknown> }

export interface SearchHighlight { field: string; text: string; ranges: { start: number; end: number }[] }
export interface SearchHit { kind: 'track' | 'artist' | 'album' | 'genre' | 'radio' | 'playlist' | 'folder' | 'lyrics'; id: string; title: string; subtitle?: string; trackId?: string; score: number; matchedBy: string; fuzzy: boolean; highlights: SearchHighlight[] }
export interface SearchResponse { query: string; normalizedQuery?: string; total: number; offset: number; limit: number; items: SearchHit[]; counts: { tracks: number; artists: number; albums: number; genres: number; radios: number; playlists: number; folders: number; lyrics: number }; suggestions: string[]; fuzzyApplied: boolean; tookMs: number }
export interface SearchHistoryItem { query: string; searchedAtMs: number; resultCount: number }
export interface SavedSearch { id: string; name: string; query: string; filters?: Record<string, unknown>; createdAtMs: number; updatedAtMs: number }
export interface AggregateResponse { requestId: string; query: string; pending: string[]; skipped: { sourceId: string; reason: string }[]; totalSources: number; local: SearchResponse; localTookMs: number; dispatchTookMs: number; remoteEnabled: boolean }

export interface LyricLine { timeMs?: number; text: string; translation?: string }
export interface Lyrics { source: string; synced: boolean; lines: LyricLine[]; translations?: LyricLine[]; offsetMs: number; encoding?: string; rawLines?: { timeMs?: number; text: string; translation?: string }[]; _online?: OnlineLyrics }

export interface EqualizerPreset { id: string; name: string; builtin: boolean; gainsDb: number[]; preampDb: number }
export interface EqualizerState { enabled: boolean; bypassed: boolean; activePresetId?: string | null; preampDb: number; gainsDb: number[]; bandFrequenciesHz: number[]; presets: EqualizerPreset[] }
export interface ReplayGainConfig { enabled: boolean; mode: 'track' | 'album'; preampDb: number; preventClipping: boolean; fallbackToAlbum: boolean }
export interface TransitionConfig { mode: 'off' | 'gapless' | 'crossfade'; crossfadeMs: number; curve: 'linear' | 'equalPower' | 'sCurve' }
export interface SleepState { armed: boolean; phase: 'idle' | 'armed' | 'fading' | 'fired' | 'cancelled'; action?: 'duration' | 'endOfTrack'; durationMs?: number; firesAtMs?: number; remainingMs?: number; fadeOutMs: number; progress: number }
export interface Spectrum { enabled: boolean; active: boolean; sampleRateHz?: number; fftSize?: number; bins?: number; sequence?: number; updatedAtMs?: number; frequenciesHz?: number[]; magnitudesDb?: number[] }

export interface Capabilities {
  apiVersion?: string; appVersion?: string; platform?: string; transports?: string[];
  audio?: { backend: string; sharedMode: boolean; exclusiveMode: boolean; deviceName: string; sampleRateHz: number; channels: number; bufferMs?: number | null; decodeFormats: string[]; dspHooks: string[]; dspReserved: string[] };
  library?: Record<string, unknown>; playback?: Record<string, unknown>; systemMedia?: Record<string, unknown>; limits?: Record<string, number>;
  search?: Record<string, boolean>; dsp?: Record<string, unknown>; online?: Record<string, unknown>; data?: Record<string, unknown>; collections?: Record<string, unknown>; personalization?: Record<string, unknown>; lyrics?: Record<string, unknown>;
  sources?: { id: string; kind: string; name: string; description?: string; enabled: boolean; builtin?: boolean; capabilities?: string[] }[];
  offlineOnly?: boolean; networkUsed?: boolean; desktopRequired?: boolean; mobile?: boolean;
}
export interface RpcErrorShape { code: string; message: string; details?: Record<string, unknown>; retryable?: boolean }
export interface ThemeDescriptor { id: string; name: string; description: string; reason?: string; trackCount: number }
export interface RecommendationItem { trackId: string; track: Track; score: number; reasons: string[]; position?: number }
export interface ListeningStats { generatedAtMs: number; totalSessions: number; totalListenedMs: number; completedSessions: number; uniqueTracksPlayed: number; totalPlayCount: number; topTracks: { trackId: string; title: string; artists: string[]; playCount: number; playedMs: number }[]; topArtists: { name: string; playCount: number; listenedMs: number }[]; topGenres: { name: string; playCount: number }[]; byHourUtc: number[]; byWeekdayUtc: number[]; recentDays: { day: string; sessions: number; listenedMs: number }[] }
export interface ExternalStation { id: string; name: string; description?: string; artworkPath?: string; sourceFile: string; tracks: { order: number; path: string; resolvedPath?: string; title?: string; volume?: number; exists: boolean; sourceFile: string }[] }
export interface ExternalCollection { id: string; name: string; root: string; stations: ExternalStation[] }
export interface CollectionScan { adapter: string; collections: ExternalCollection[]; diagnostics: { path: string; severity: string; message: string }[]; scannedAtMs: number }
export interface BackupInfo { id: string; fileName: string; kind: 'manual' | 'preMigration' | 'preRestore' | string; createdAtMs: number; schemaVersion: number; byteSize: number; sha256: string; label?: string; fromVersion?: number; toVersion?: number }
export interface IntegrityReport { ok: boolean; integrityCheck: string[]; quickCheck?: string[]; foreignKeyViolations?: unknown[]; schemaVersion: number; pageSize?: number; pageCount?: number; freelistCount?: number; fileSizeBytes?: number; walSizeBytes?: number; journalMode?: string }
export interface SmartCondition { field: string; op: string; value?: unknown }
export interface SmartRules { match: 'all' | 'any'; groups?: SmartRules[]; conditions?: SmartCondition[]; sort?: string; order?: 'asc' | 'desc'; limit?: number }
export interface SmartPlaylist { id: string; name: string; description?: string; rules: SmartRules; createdAtMs: number; updatedAtMs: number }
export interface DuplicateGroup { id: string; reason: string; similarity: number; recommendedTrackId: string; items: { track: Track; score: number; reasons: string[] }[] }
export interface SearchStats { docs: number; tracks: number; terms: number; builtAtMs: number; lastRebuildMs: number; generation: number; snapshot?: { dirty: boolean; meta?: Record<string, unknown> | null; open?: Record<string, unknown> } }
