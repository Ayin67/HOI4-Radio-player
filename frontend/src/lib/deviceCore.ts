// Aero Music — on-device offline runtime for the installable mobile/PWA edition.
// This is a self-contained client authority used ONLY when no desktop daemon is
// attached (`?runtime=device`). It stores scanned metadata, cover bytes, audio
// blobs, favourites, playlists and history in IndexedDB and plays real audio
// through HTMLAudioElement. It never calls the network. The native desktop path
// always uses the Rust daemon instead.
import { AeroError, type AeroEvent, type EventHandler, type StatusHandler, type Transport } from './transport';
import { busListeners } from './bus';
import { emitBus } from './bus';
import type { Album, AppState, AppSettings, Artist, Capabilities, CoverRef, Folder, HistoryEntry, Lyrics, PlaybackState, Playlist, PlaylistDetail, QueueItemView, QueueView, SearchHit, SearchResponse, Track } from './types';

const DB_NAME = 'aero-device';
const DB_VER = 1;
const AUDIO_EXT = ['mp3', 'flac', 'm4a', 'mp4', 'aac', 'ogg', 'oga', 'opus', 'wav', 'webm'];
const DEFAULT_SETTINGS: AppSettings = {
  ui: { theme: 'light', accent: '#A6402D', reduceMotion: false, language: 'zh-CN' },
  library: { scanOnStartup: false, followSymlinks: false, legacyEncodingDetection: true, coverCacheMaxMb: 128, maxConsecutiveFailures: 8 },
  storage: { cacheMaxMb: 512 },
};
const clone = <T,>(v: T): T => structuredClone(v);
const now = () => Date.now();

function reqP<T = any>(r: IDBRequest<T>): Promise<T> { return new Promise((res, rej) => { r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); }); }
function txDone(tx: IDBTransaction): Promise<void> { return new Promise((res, rej) => { tx.oncomplete = () => res(); tx.onerror = () => rej(tx.error); tx.onabort = () => rej(tx.error || new Error('IndexedDB transaction aborted')); }); }
function openDB(): Promise<IDBDatabase> {
  return new Promise((res, rej) => {
    const r = indexedDB.open(DB_NAME, DB_VER);
    r.onupgradeneeded = () => {
      const db = r.result;
      for (const [name, key] of [['tracks', 'id'], ['covers', 'id'], ['blobs', 'id'], ['playlists', 'id'], ['history', 'id'], ['kv', 'key']]) if (!db.objectStoreNames.contains(name)) db.createObjectStore(name, { keyPath: key });
    };
    r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); r.onblocked = () => rej(new Error('IndexedDB blocked'));
  });
}
function arrayBufferToBase64(buf: ArrayBuffer): string {
  const bytes = new Uint8Array(buf); let binary = ''; const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  return btoa(binary);
}
function hashStr(s: string): number { let h = 2166136261; for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); } return h >>> 0; }
function norm(s: string): string { return (s || '').normalize('NFKC').toLowerCase().trim(); }
function safeTitle(fileName: string): string { return fileName.replace(/\.[^.]+$/, '').replace(/^\d{2,3}[\s._-]+/, '').trim() || fileName; }
function levenshtein(a: string, b: string, max = 2): number {
  if (Math.abs(a.length - b.length) > max) return max + 1;
  let prev = Array.from({ length: b.length + 1 }, (_, i) => i);
  for (let i = 1; i <= a.length; i++) { const cur = [i]; let best = i; for (let j = 1; j <= b.length; j++) { const v = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1)); cur.push(v); if (v < best) best = v; } if (best > max) return max + 1; prev = cur; }
  return prev[b.length];
}
function highlightRanges(text: string, query: string): { start: number; end: number }[] {
  const q = norm(query); if (!q) return [];
  const lower = text.toLowerCase(); const out: { start: number; end: number }[] = []; let from = 0;
  while (true) { const i = lower.indexOf(q, from); if (i < 0) break; out.push({ start: i, end: i + q.length }); from = i + Math.max(1, q.length); if (out.length > 8) break; }
  return out;
}

interface DeviceQueue extends QueueView { currentUid?: number | null }
interface KvSearchHistory { query: string; searchedAtMs: number; resultCount: number }

class DeviceTransport implements Transport {
  readonly kind = 'device' as const;
  private handlers = new Set<EventHandler>();
  private statusHandlers = new Set<StatusHandler>();
  private status: { backend: 'ready'; error?: string | null } = { backend: 'ready' };
  private db!: IDBDatabase;
  private tracks: Track[] = [];
  private covers = new Map<string, { mime: string; bytes: ArrayBuffer }>();
  private playlists: { id: string; name: string; description: string; createdAtMs: number; updatedAtMs: number; builtin: boolean; items: { trackId: string; addedAtMs: number }[] }[] = [];
  private history: HistoryEntry[] = [];
  private nextHistoryId = 1;
  private settings: AppSettings = clone(DEFAULT_SETTINGS);
  private eqLite = { enabled: false, bypassed: false };
  private searchHistory: KvSearchHistory[] = [];
  private savedSearches: any[] = [];
  private audio: HTMLAudioElement | null = null;
  private objectUrl: string | null = null;
  private tickTimer: number | null = null;
  private loadSeq = 0;
  private startedAt = 0; private sessionStartPos = 0; private sessionTrackId: string | null = null;
  private pinyinCache = new Map<string, { py: string; initials: string }>();
  private importing = false;
  private uidSeq = 1;
  private undoStack: DeviceQueue[] = [];
  private playback: PlaybackState = { status: 'stopped', trackId: null, positionMs: 0, durationMs: 0, volume: 0.8, muted: false, mode: 'sequential', error: null };
  private queue: DeviceQueue = { items: [], currentIndex: null, currentUid: null, mode: 'sequential', canUndo: false, undoDepth: 0, revision: 0 };
  private importHandler: ((p: { phase: string; done: number; total: number; added: number; updated: number; failed: number; file?: string }) => void) | null = null;

  async init() {
    this.db = await openDB();
    this.tracks = await this.idbAll<Track>('tracks');
    this.playlists = await this.idbAll('playlists');
    this.history = (await this.idbAll<HistoryEntry>('history')).sort((a, b) => b.startedAtMs - a.startedAtMs);
    this.nextHistoryId = this.history.reduce((m, h) => Math.max(m, h.id), 0) + 1;
    const savedSettings = await this.kvGet<AppSettings>('settings'); if (savedSettings) this.settings = { ...clone(DEFAULT_SETTINGS), ...savedSettings, ui: { ...DEFAULT_SETTINGS.ui, ...savedSettings.ui }, library: { ...DEFAULT_SETTINGS.library, ...savedSettings.library }, storage: { ...DEFAULT_SETTINGS.storage, ...savedSettings.storage } };
    this.searchHistory = (await this.kvGet<KvSearchHistory[]>('searchHistory')) || [];
    this.savedSearches = (await this.kvGet<any[]>('savedSearches')) || [];
    const savedPlayback = await this.kvGet<Partial<PlaybackState>>('playback'); if (savedPlayback) { this.playback = { ...this.playback, ...savedPlayback, status: 'stopped', trackId: savedPlayback.trackId || null, positionMs: 0, error: null, remote: undefined }; }
    const savedQueue = await this.kvGet<QueueView>('queue'); if (savedQueue?.items?.length) { this.queue = { ...this.queue, ...savedQueue, items: savedQueue.items.filter((i) => this.tracks.some((t) => t.id === i.trackId)), currentIndex: savedQueue.currentIndex ?? null, currentUid: savedQueue.currentUid ?? null, canUndo: false, undoDepth: 0 }; this.playback.mode = this.queue.mode || 'sequential'; }
    if (typeof window !== 'undefined') { window.addEventListener('pagehide', () => { this.closeSession(); }); }
  }
  private idbAll<T = any>(store: string): Promise<T[]> { return reqP(this.db.transaction(store, 'readonly').objectStore(store).getAll()); }
  private kvGet<T>(key: string): Promise<T | undefined> { return reqP<T | undefined>(this.db.transaction('kv', 'readonly').objectStore('kv').get(key)).then((r) => r?.value); }
  private async kvSet(key: string, value: any) { const tx = this.db.transaction('kv', 'readwrite'); tx.objectStore('kv').put({ key, value }); await txDone(tx); }
  private async put(store: string, value: any) { const tx = this.db.transaction(store, 'readwrite'); tx.objectStore(store).put(value); await txDone(tx); }
  private async del(store: string, key: string) { const tx = this.db.transaction(store, 'readwrite'); tx.objectStore(store).delete(key); await txDone(tx); }

  rpc = async <T = any>(method: string, params: Record<string, any> = {}): Promise<T> => {
    try { return clone(await this.dispatch(method, params || {})) as T; }
    catch (e: any) { if (e instanceof AeroError) throw e; throw new AeroError({ code: e?.code || 'internal', message: e?.message || String(e) }); }
  };
  onEvent(h: EventHandler) { this.handlers.add(h); return () => { this.handlers.delete(h); }; }
  onStatus(h: StatusHandler) { this.statusHandlers.add(h); return () => { this.statusHandlers.delete(h); }; }
  peekStatus() { return this.status; }
  dispose() { this.stopTicker(); this.audio?.pause(); if (this.objectUrl) URL.revokeObjectURL(this.objectUrl); this.handlers.clear(); this.statusHandlers.clear(); }
  private emit(event: string, data: any) { const ev: AeroEvent = { event, data, tsMs: now(), seq: 0 }; for (const h of this.handlers) h(ev); }

  // ---------------------------------------------------------------- import
  public setImportProgress(fn: typeof this.importHandler) { this.importHandler = fn; }
  async importFiles(files: File[]): Promise<{ added: number; updated: number; failed: number; skipped: number }> {
    if (this.importing) throw new AeroError({ code: 'scan_in_progress', message: '正在导入，请稍候' });
    const audioFiles = files.filter((f) => AUDIO_EXT.includes((f.name.split('.').pop() || '').toLowerCase()));
    const skipped = files.length - audioFiles.length;
    if (!audioFiles.length) throw new AeroError({ code: 'invalid_params', message: '没有可导入的音频文件（支持 MP3、FLAC、M4A、AAC、OGG、Opus、WAV）' });
    this.importing = true; let added = 0, updated = 0, failed = 0; const total = audioFiles.length;
    let meta: any = null; try { meta = await import('music-metadata'); } catch { meta = null; }
    this.emit('scan.progress', { phase: 'scanning', scanned: 0, total, added: 0, updated: 0, failed: 0 });
    try {
      for (let i = 0; i < audioFiles.length; i++) {
        const file = audioFiles[i];
        try {
          let common: any = {}; let fmt: any = {};
          if (meta?.parseBlob) { try { const parsed = await meta.parseBlob(file, { duration: true, skipCovers: false }); common = parsed.common || {}; fmt = parsed.format || {}; } catch { /* corrupt tags: fall back to filename + real file */ } }
          const ext = (file.name.split('.').pop() || 'mp3').toLowerCase();
          const rel = (file as any).webkitRelativePath || file.name;
          const id = 'dev_' + hashStr(`${file.name}|${file.size}|${file.lastModified}`).toString(16).padStart(8, '0');
          const existing = this.tracks.find((t) => t.id === id);
          const artists = (Array.isArray(common.artists) ? common.artists : common.artist ? [common.artist] : common.artists ? [common.artists] : []).map(String).filter(Boolean);
          const title = String(common.title || safeTitle(file.name)).trim();
          const albumName = common.album ? String(common.album).trim() : undefined;
          const albumArtist = common.albumartist ? String(common.albumartist) : artists[0];
          const genres = (Array.isArray(common.genre) ? common.genres || common.genre : common.genre ? [common.genre] : []).map(String).filter(Boolean);
          const durMs = Math.round((Number(common.duration) || Number(fmt.duration) || 0) * 1000);
          let cover: CoverRef | undefined;
          const pic = common.picture?.[0];
          if (pic?.data) {
            const bytes: Uint8Array = pic.data instanceof Uint8Array ? pic.data : new Uint8Array(pic.data);
            const coverId = `devcov_${id}`;
            const ab = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
            await this.put('covers', { id: coverId, mime: pic.format || 'image/jpeg', bytes: ab });
            this.covers.set(coverId, { mime: pic.format || 'image/jpeg', bytes: ab });
            cover = { id: coverId, mime: pic.format || 'image/jpeg', byteSize: bytes.byteLength };
          }
          const rec: Track = existing ? {
            ...existing, title, artists: artists.map((name: string, idx: number) => ({ id: `dev_art_${hashStr(name)}`, name })), album: albumName ? { id: `dev_alb_${hashStr((albumName + '|' + (albumArtist || '')).toLowerCase())}`, name: albumName } : undefined,
            albumArtist, genres: genres.map((name: string) => ({ id: `dev_gen_${hashStr(name.toLowerCase())}`, name })), durationMs: durMs || existing.durationMs, format: fmt.container === 'MPEG' ? 'mp3' : ext, bitrateKbps: fmt.bitrate ? Math.round(fmt.bitrate / 1000) : existing.bitrateKbps,
            sampleRateHz: fmt.sampleRate || existing.sampleRateHz, channels: fmt.numberOfChannels || existing.channels, year: common.year || existing.year, trackNo: common.track?.no || existing.trackNo, discNo: common.disk?.no || existing.discNo,
            fileSize: file.size, filePath: rel, cover: cover || existing.cover, availability: 'available', deviceKey: id, deviceMime: file.type || `audio/${ext === 'm4a' ? 'mp4' : ext}`,
          } : {
            id, title, artists: artists.map((name: string) => ({ id: `dev_art_${hashStr(name)}`, name })), album: albumName ? { id: `dev_alb_${hashStr((albumName + '|' + (albumArtist || '')).toLowerCase())}`, name: albumName } : undefined,
            albumArtist, genres: genres.map((name: string) => ({ id: `dev_gen_${hashStr(name.toLowerCase())}`, name })), trackNo: common.track?.no, discNo: common.disk?.no, year: common.year,
            durationMs: durMs, bitrateKbps: fmt.bitrate ? Math.round(fmt.bitrate / 1000) : undefined, sampleRateHz: fmt.sampleRate, channels: fmt.numberOfChannels,
            format: fmt.container === 'MPEG' ? 'mp3' : ext, filePath: rel, folderId: 'device', fileSize: file.size, cover, lyricsAvailable: false, availability: 'available',
            playCount: 0, playedMs: 0, favorite: false, dateAddedMs: now() + i, sourceId: 'src_device', deviceKey: id, deviceMime: file.type || `audio/${ext === 'm4a' ? 'mp4' : ext}`,
          };
          await this.put('blobs', { id, blob: file });
          await this.put('tracks', rec);
          if (existing) { const ix = this.tracks.findIndex((t) => t.id === id); this.tracks[ix] = rec; updated++; } else { this.tracks.push(rec); added++; }
          this.pinyinCache.delete(id);
        } catch (err) { failed++; }
        const p = { phase: 'scanning', scanned: i + 1, total, added, updated, failed, file: file.name }; this.emit('scan.progress', p); this.importHandler?.( { ...p, done: i + 1 });
      }
      this.emit('library.changed', { revision: now() });
      this.emit('state.changed', this.appState());
      const summary = { jobId: `device_${now()}`, state: failed === total ? 'failed' : 'completed', startedAtMs: now(), finishedAtMs: now(), durationMs: 0, totalFiles: total, added, updated, restored: 0, unchanged: 0, offline: 0, missing: 0, failed, skipped, coversExtracted: 0, roots: [] };
      this.emit('scan.completed', summary);
      return { added, updated, failed, skipped };
    } finally { this.importing = false; this.importHandler?.( { phase: 'completed', done: total, total, added, updated, failed } as any); }
  }
  async removeTrack(trackId: string) { if (this.audio && this.playback.trackId === trackId) this.audio.pause(); await this.del('tracks', trackId); await this.del('blobs', trackId); this.tracks = this.tracks.filter((t) => t.id !== trackId); this.queue.items = this.queue.items.filter((i) => i.trackId !== trackId); for (const p of this.playlists) p.items = p.items.filter((i) => i.trackId !== trackId); this.pinyinCache.delete(trackId); this.emit('library.changed', { revision: now() }); }
  async clearDeviceLibrary() { await new Promise<void>((res, rej) => { const tx = this.db.transaction(['tracks', 'blobs', 'covers', 'history'], 'readwrite'); for (const s of ['tracks', 'blobs', 'covers', 'history']) tx.objectStore(s).clear(); tx.oncomplete = () => res(); tx.onerror = () => rej(tx.error); }); this.audio?.pause(); this.tracks = []; this.history = []; this.covers.clear(); this.queue = { items: [], currentIndex: null, currentUid: null, mode: this.playback.mode, canUndo: false, undoDepth: 0, revision: this.queue.revision + 1 }; this.playback = { ...this.playback, status: 'stopped', trackId: null, positionMs: 0, durationMs: 0 }; this.pinyinCache.clear(); this.emit('library.changed', { revision: now() }); this.emit('state.changed', this.appState()); }
  getDeviceStorageInfo() {
    const audioBytes = 0; return { tracks: this.tracks.length, covers: this.covers.size, bytes: audioBytes };
  }

  // ---------------------------------------------------------------- state helpers
  private track(id?: string | null): Track | undefined { return id ? this.tracks.find((t) => t.id === id) : undefined; }
  private queueView(): QueueView {
    const items: QueueItemView[] = this.queue.items.map((i) => ({ uid: i.uid, trackId: i.trackId, track: this.track(i.trackId) ? clone(this.track(i.trackId)) : undefined }));
    return { items, currentIndex: this.queue.currentIndex ?? null, currentUid: this.queue.currentUid ?? null, mode: this.queue.mode, canUndo: this.undoStack.length > 0, undoDepth: this.undoStack.length, revision: this.queue.revision };
  }
  private appState(): AppState { return { revision: this.queue.revision + this.tracks.reduce((a, t) => a + t.playCount, 0), playback: clone(this.livePlayback()), queue: this.queueView(), view: { filter: { favoritesOnly: false, includeUnavailable: true }, sort: 'title', order: 'asc' }, auth: { status: 'anonymous' }, settings: clone(this.settings) }; }
  private livePlayback(): PlaybackState {
    if (this.audio && this.playback.status !== 'stopped') { const pos = Math.round((this.audio.currentTime || 0) * 1000); if (isFinite(pos)) this.playback.positionMs = pos; if (isFinite(this.audio.duration) && this.audio.duration > 0) this.playback.durationMs = Math.round(this.audio.duration * 1000); }
    return this.playback;
  }
  private emitState() { void this.kvSet('playback', { trackId: this.playback.trackId, volume: this.playback.volume, muted: this.playback.muted, mode: this.playback.mode }); void this.kvSet('queue', { items: this.queue.items, currentIndex: this.queue.currentIndex, mode: this.queue.mode }); this.emit('state.changed', this.appState()); }
  private ensureAudio(): HTMLAudioElement {
    if (!this.audio) {
      this.audio = new Audio(); this.audio.preload = 'auto';
      this.audio.addEventListener('ended', () => { this.closeSession(); if (this.playback.mode === 'repeatOne') { this.audio!.currentTime = 0; void this.audio!.play().catch(() => {}); return; } this.advanceAuto(); });
      this.audio.addEventListener('error', () => { if (this.playback.status === 'playing' || this.playback.status === 'paused') { const id = this.playback.trackId; this.playback = { ...this.playback, status: 'error', error: { code: 'decode_failed', message: '浏览器无法解码这个音频文件，可以尝试其它格式或使用桌面引擎。', trackId: id || undefined } }; this.stopTicker(); this.emit('playback.error', { code: 'decode_failed', message: '音频解码失败，可能文件已损坏或格式不受支持', trackId: id, autoSkipped: false, consecutiveFailures: 1 }); this.emitState(); } });
      this.audio.addEventListener('pause', () => { if (this.playback.status === 'playing' && this.audio && !this.audio.ended) { this.playback.status = 'paused'; this.playback.positionMs = Math.round(this.audio.currentTime * 1000); this.stopTicker(); this.emitState(); } });
    }
    return this.audio;
  }
  private stopTicker() { if (this.tickTimer != null) { window.clearInterval(this.tickTimer); this.tickTimer = null; } }
  private startTicker() {
    this.stopTicker();
    this.tickTimer = window.setInterval(() => { if (!this.audio || this.playback.status !== 'playing' || document.hidden) return; const pos = Math.round(this.audio.currentTime * 1000); const dur = isFinite(this.audio.duration) && this.audio.duration > 0 ? Math.round(this.audio.duration * 1000) : this.playback.durationMs; this.playback.positionMs = pos; this.playback.durationMs = dur; if (pos % 250 < 300) this.emit('playback.progress', { trackId: this.playback.trackId, positionMs: pos, durationMs: dur }); }, 250);
  }
  private closeSession() {
    this.stopTicker();
    const tid = this.sessionTrackId; if (!tid) return; this.sessionTrackId = null;
    const listened = Math.max(0, (this.playback.positionMs || 0) - this.sessionStartPos);
    const t = this.track(tid); if (!t) return;
    if (listened >= 1500) {
      t.playCount = (t.playCount || 0) + 1; t.playedMs = (t.playedMs || 0) + listened; t.lastPlayedAtMs = now();
      const entry: HistoryEntry = { id: this.nextHistoryId++, trackId: tid, track: clone(t), startedAtMs: this.startedAt, endedAtMs: now(), listenedMs: listened, completed: false };
      this.history.unshift(entry); if (this.history.length > 500) this.history.length = 500;
      void this.put('tracks', t).catch(() => {}); void this.put('history', entry).catch(() => {});
    }
  }
  private markSession(trackId: string, positionMs: number) { this.sessionTrackId = trackId; this.startedAt = now(); this.sessionStartPos = positionMs; }
  private async loadTrack(trackId: string, autoplay: boolean, startPosMs = 0, revokeOnly = false): Promise<boolean> {
    const token = ++this.loadSeq; const audio = this.ensureAudio(); audio.pause();
    if (this.objectUrl) { URL.revokeObjectURL(this.objectUrl); this.objectUrl = null; }
    if (revokeOnly) return true;
    const rec = await reqP(this.db.transaction('blobs', 'readonly').objectStore('blobs').get(trackId));
    if (token !== this.loadSeq) return false;
    if (!rec?.blob) { this.playback = { ...this.playback, status: 'error', error: { code: 'track_unavailable', message: '音频文件不在本机存储中', trackId } }; this.emit('playback.error', { code: 'track_unavailable', message: '音频文件不在本机存储中', trackId, autoSkipped: false }); this.emitState(); return false; }
    this.objectUrl = URL.createObjectURL(rec.blob); audio.src = this.objectUrl; audio.load();
    audio.volume = Math.max(0, Math.min(1, this.playback.volume)); audio.muted = this.playback.muted;
    const t = this.track(trackId); const dur = t?.durationMs || 0;
    this.playback = { ...this.playback, status: autoplay ? 'playing' : 'paused', trackId, positionMs: startPosMs, durationMs: dur, error: null, remote: undefined };
    const applyPos = () => { try { if (startPosMs > 0) audio.currentTime = startPosMs / 1000; } catch { /* metadata not ready yet */ } };
    if (startPosMs > 0) { if (audio.readyState >= 1) applyPos(); else audio.addEventListener('loadedmetadata', applyPos, { once: true }); }
    if (autoplay) { try { await audio.play(); } catch (err: any) { if (token !== this.loadSeq) return false; this.playback = { ...this.playback, status: 'paused', error: null }; this.emitState(); emitBus('playback:blocked', { message: '浏览器需要一次点击才能开始播放，请再点一下播放键。' }); return false; } if (token !== this.loadSeq) return false; this.markSession(trackId, startPosMs); this.startTicker(); } else this.stopTicker();
    this.emitState(); return true;
  }
  private setQueueCurrent(index: number | null) { this.queue.currentIndex = index; this.queue.currentUid = index != null ? this.queue.items[index]?.uid ?? null : null; this.queue.revision++; this.undoStack = this.undoStack.slice(-63); }
  private pushUndo() { this.undoStack.push({ items: clone(this.queue.items), currentIndex: this.queue.currentIndex, currentUid: this.queue.currentUid, mode: this.queue.mode, revision: this.queue.revision, canUndo: false, undoDepth: 0 }); if (this.undoStack.length > 64) this.undoStack.shift(); }
  private async advanceAuto() {
    const len = this.queue.items.length; const cur = this.queue.currentIndex ?? -1;
    if (!len) { this.playback = { ...this.playback, status: 'stopped', trackId: null, positionMs: 0, durationMs: 0 }; this.emitState(); return; }
    let next = cur + 1;
    if (this.playback.mode === 'shuffle' && len > 1) { next = cur; while (next === cur) next = Math.floor(Math.random() * len); }
    else if (next >= len) { if (this.playback.mode === 'repeatAll' || this.playback.mode === 'shuffle') next = 0; else { this.playback = { ...this.playback, status: 'stopped', positionMs: 0, trackId: this.playback.trackId }; if (this.audio) this.audio.currentTime = 0; this.emitState(); return; } }
    this.setQueueCurrent(next); await this.loadTrack(this.queue.items[next].trackId, true, 0);
  }

  // ---------------------------------------------------------------- dispatch
  private async dispatch(method: string, p: any): Promise<any> {
    switch (method) {
      case 'app.ping': return { pong: true, nowMs: now(), appVersion: '0.5.0-device', apiVersion: '3.0', offlineOnly: true };
      case 'app.getCapabilities': return this.capabilities();
      case 'app.getInfo': return { dataDir: 'IndexedDB · 设备本地私有存储', dbPath: 'aero-device', coversDir: 'IndexedDB/covers', pid: 0, uptimeMs: 0, appVersion: '0.5.0-device', apiVersion: '3.0', protocolVersion: '1', audioDevice: 'HTML Audio（设备输出）', audioAvailable: true, offlineOnly: true, networkUsed: false, desktopRequired: false };
      case 'app.getState': return this.appState();
      case 'app.shutdown': return { shuttingDown: true };
      case 'settings.get': return clone(this.settings);
      case 'settings.update': {
        const patch = p.patch || {}; const next: any = clone(this.settings);
        for (const section of ['ui', 'library', 'storage']) if (patch[section]) next[section] = { ...next[section], ...patch[section] };
        if (!/^#[0-9a-fA-F]{6}$/.test(next.ui.accent)) throw new AeroError({ code: 'invalid_params', message: 'accent 必须为 #RRGGBB' });
        this.settings = next; await this.kvSet('settings', this.settings); this.emitState(); return clone(this.settings);
      }
      case 'ui.setTheme': this.settings.ui = { ...this.settings.ui, mode: undefined, ...(p.mode ? { theme: p.mode } : {}), ...(p.accent ? { accent: p.accent } : {}), ...(p.reduceMotion != null ? { reduceMotion: !!p.reduceMotion } : {}) } as any; if (!['light', 'dark', 'system'].includes(this.settings.ui.theme)) throw new AeroError({ code: 'invalid_params', message: '未知主题' }); await this.kvSet('settings', this.settings); this.emitState(); return clone(this.settings.ui);
      case 'auth.get': return { status: 'anonymous' };
      case 'library.getStats': { const avail = this.tracks.filter((t) => t.availability === 'available'); return { tracks: this.tracks.length, availableTracks: avail.length, offlineTracks: 0, missingTracks: 0, albums: new Set(avail.map((t) => t.album?.id).filter(Boolean)).size, artists: new Set(avail.flatMap((t) => t.artists.map((a) => a.id))).size, playlists: this.playlists.length, favorites: this.tracks.filter((t) => t.favorite).length, totalDurationMs: avail.reduce((a, t) => a + (t.durationMs || 0), 0), offlineOnly: true }; }
      case 'library.listRoots': return { items: this.tracks.length ? [{ id: 'device', path: '本机浏览器私有存储（IndexedDB）', isRoot: true, authorized: true, status: 'online', trackCount: this.tracks.length, lastScanAtMs: Math.max(...this.tracks.map((t) => t.dateAddedMs), 0) } as Folder] : [] };
      case 'library.scanStatus': return { running: this.importing, lastSummary: this.importing ? undefined : undefined };
      case 'library.listTracks': { const { filter, sort = 'title', order = 'asc', offset = 0, limit = 200 } = p; let list = [...this.tracks]; if (filter?.favoritesOnly) list = list.filter((t) => t.favorite); if (filter?.artistId) list = list.filter((t) => t.artists.some((a) => a.id === filter.artistId)); if (filter?.albumId) list = list.filter((t) => t.album?.id === filter.albumId); if (filter?.genreId) list = list.filter((t) => t.genres.some((g) => g.id === filter.genreId)); list.sort((a, b) => this.sortTracks(a, b, sort, order)); const total = list.length; return { total, offset, limit, items: clone(list.slice(offset, offset + limit)) }; }
      case 'library.getTrack': { const t = this.track(p.trackId); if (!t) throw new AeroError({ code: 'not_found', message: 'track not found' }); return clone(t); }
      case 'library.getCover': { const c = this.covers.get(p.coverId); if (!c) { const rec = await reqP<any>(this.db.transaction('covers', 'readonly').objectStore('covers').get(p.coverId)); if (!rec) throw new AeroError({ code: 'not_found', message: 'cover not found' }); this.covers.set(rec.id, rec); return { id: rec.id, mime: rec.mime, byteSize: rec.bytes.byteLength, dataBase64: arrayBufferToBase64(rec.bytes) }; } return { id: p.coverId, mime: c.mime, byteSize: c.bytes.byteLength, dataBase64: arrayBufferToBase64(c.bytes) }; }
      case 'library.listAlbums': { const { offset = 0, limit = 200 } = p; const albums = this.albums(); return { total: albums.length, offset, limit, items: albums.slice(offset, offset + limit) }; }
      case 'library.getAlbum': { const id = p.albumId; const albums = this.albums(); const album = albums.find((a) => a.id === id); if (!album) throw new AeroError({ code: 'not_found', message: 'album not found' }); const tracks = this.tracks.filter((t) => t.album?.id === id).sort((a, b) => (a.discNo || 1) - (b.discNo || 1) || (a.trackNo ?? 9999) - (b.trackNo ?? 9999) || a.title.localeCompare(b.title, 'zh-CN')); return { album, tracks: clone(tracks) }; }
      case 'library.listArtists': { const { offset = 0, limit = 200 } = p; const artists = this.artists(); return { total: artists.length, offset, limit, items: artists.slice(offset, offset + limit) }; }
      case 'library.getArtist': { const id = p.artistId; const artist = this.artists().find((a) => a.id === id); if (!artist) throw new AeroError({ code: 'not_found', message: 'artist not found' }); const tracks = this.tracks.filter((t) => t.artists.some((a) => a.id === id)); return { artist, albums: this.albums().filter((a) => a.artists.some((ar) => ar.id === id)), tracks: clone(tracks) }; }
      case 'library.getLyrics': return { source: 'none', synced: false, lines: [], translations: [], offsetMs: 0 } satisfies Lyrics;
      case 'library.setLyricsOffset': return { source: 'none', synced: false, lines: [], translations: [], offsetMs: p.offsetMs || 0 };
      case 'library.rebuildIndex': return { rebuilt: true, docs: this.tracks.length, tookMs: 0, generation: this.queue.revision };
      case 'library.findDuplicates': return { groups: [], scannedTracks: this.tracks.length, tookMs: 0 };
      case 'library.findMovedFiles': return { candidates: [], unmatched: [], scannedFiles: 0 };
      case 'search.query': return this.search(p);
      case 'search.suggest': { const q = norm(p.query || ''); if (!q) return { items: [] }; return { items: this.tracks.filter((t) => norm(t.title).includes(q)).slice(0, p.limit || 8).map((t) => ({ text: t.title, kind: 'track', score: 1 })) }; }
      case 'search.stats': return { docs: this.tracks.length, tracks: this.tracks.length, terms: 0, builtAtMs: now(), lastRebuildMs: 0, generation: this.queue.revision };
      case 'search.history': return { items: clone(this.searchHistory.slice(0, p.limit || 20)) };
      case 'search.history.remove': { const before = this.searchHistory.length; this.searchHistory = this.searchHistory.filter((h) => h.query !== p.query); await this.kvSet('searchHistory', this.searchHistory); return { removed: before - this.searchHistory.length }; }
      case 'search.history.clear': { const cleared = this.searchHistory.length; this.searchHistory = []; await this.kvSet('searchHistory', this.searchHistory); return { cleared }; }
      case 'search.saved.list': return { items: clone(this.savedSearches) };
      case 'search.saved.save': { const name = String(p.name || '').trim(); const query = String(p.query || '').trim(); if (!name || !query) throw new AeroError({ code: 'invalid_params', message: '名称与查询内容不能为空' }); let item = p.id ? this.savedSearches.find((s: any) => s.id === p.id) : this.savedSearches.find((s: any) => s.name === name); if (item) { item.name = name; item.query = query; item.updatedAtMs = now(); } else { if (this.savedSearches.some((s: any) => s.name === name)) throw new AeroError({ code: 'conflict', message: '已有同名保存查询' }); item = { id: 'svd_' + hashStr(name + now()).toString(36), name, query, createdAtMs: now(), updatedAtMs: now() }; this.savedSearches.push(item); } await this.kvSet('savedSearches', this.savedSearches); return clone(item); }
      case 'search.saved.delete': { this.savedSearches = this.savedSearches.filter((s: any) => s.id !== p.id); await this.kvSet('savedSearches', this.savedSearches); return { deleted: true }; }
      case 'favorites.list': { const list = this.tracks.filter((t) => t.favorite); return { total: list.length, offset: p.offset || 0, limit: p.limit || 200, items: clone(list.slice(p.offset || 0, (p.offset || 0) + (p.limit || 200))) }; }
      case 'favorites.add': case 'favorites.remove': case 'favorites.toggle': { const t = this.track(p.trackId); if (!t) throw new AeroError({ code: 'not_found', message: '曲目不存在' }); t.favorite = method === 'favorites.add' ? true : method === 'favorites.remove' ? false : !t.favorite; await this.put('tracks', t); this.emit('library.changed', { revision: now() }); return { trackId: t.id, favorite: t.favorite }; }
      case 'history.list': { const { offset = 0, limit = 50 } = p; return { total: this.history.length, offset, limit, items: clone(this.history.slice(offset, offset + limit)) }; }
      case 'history.clear': { const c = this.history.length; this.history = []; await new Promise<void>((res, rej) => { const tx = this.db.transaction('history', 'readwrite'); tx.objectStore('history').clear(); tx.oncomplete = () => res(); tx.onerror = () => rej(tx.error); }); return { cleared: c }; }
      case 'playlist.list': return { items: clone(this.playlists.map((pl) => this.playlistView(pl))), total: this.playlists.length };
      case 'playlist.get': { const pl = this.playlists.find((x) => x.id === p.playlistId); if (!pl) throw new AeroError({ code: 'not_found', message: '歌单不存在' }); const detail: PlaylistDetail = { playlist: clone(this.playlistView(pl)), items: pl.items.map((it, position) => ({ position, trackId: it.trackId, addedAtMs: it.addedAtMs, track: this.track(it.trackId) ? clone(this.track(it.trackId)) : undefined })) }; return detail; }
      case 'playlist.create': { const name = String(p.name || '').trim(); if (!name) throw new AeroError({ code: 'invalid_params', message: '歌单名称不能为空' }); if (this.playlists.some((x) => x.name === name)) throw new AeroError({ code: 'conflict', message: '已有同名歌单' }); const pl = { id: 'pls_' + hashStr(name + '|' + now()).toString(16), name, description: String(p.description || ''), createdAtMs: now(), updatedAtMs: now(), builtin: false, items: [] }; this.playlists.push(pl); await this.put('playlists', pl); return clone(this.playlistView(pl)); }
      case 'playlist.rename': { const pl = this.requirePlaylist(p.playlistId); const name = String(p.name || '').trim(); if (!name) throw new AeroError({ code: 'invalid_params', message: '歌单名称不能为空' }); if (this.playlists.some((x) => x.id !== pl.id && x.name === name)) throw new AeroError({ code: 'conflict', message: '已有同名歌单' }); pl.name = name; pl.updatedAtMs = now(); await this.put('playlists', clone(pl)); return clone(this.playlistView(pl)); }
      case 'playlist.delete': { const pl = this.requirePlaylist(p.playlistId); this.playlists = this.playlists.filter((x) => x.id !== pl.id); await this.del('playlists', pl.id); return { deleted: true }; }
      case 'playlist.addTracks': { const pl = this.requirePlaylist(p.playlistId); const ids: string[] = p.trackIds || []; for (const id of ids) { if (!this.track(id)) throw new AeroError({ code: 'not_found', message: '要加入的曲目不存在' }); } const at = p.position != null ? Math.max(0, Math.min(pl.items.length, p.position)) : pl.items.length; pl.items.splice(at, 0, ...ids.map((trackId) => ({ trackId, addedAtMs: now() }))); pl.updatedAtMs = now(); await this.put('playlists', clone(pl)); return clone(this.playlistView(pl)); }
      case 'playlist.removeItem': { const pl = this.requirePlaylist(p.playlistId); if (p.position == null || p.position < 0 || p.position >= pl.items.length) throw new AeroError({ code: 'invalid_params', message: '位置超出歌单范围' }); pl.items.splice(p.position, 1); pl.updatedAtMs = now(); await this.put('playlists', clone(pl)); return clone(this.playlistView(pl)); }
      case 'playlist.moveItem': { const pl = this.requirePlaylist(p.playlistId); const { from, to } = p; if (from < 0 || from >= pl.items.length || to < 0 || to >= pl.items.length) throw new AeroError({ code: 'invalid_params', message: '位置超出歌单范围' }); const [it] = pl.items.splice(from, 1); pl.items.splice(to, 0, it); pl.updatedAtMs = now(); await this.put('playlists', clone(pl)); return clone(this.playlistView(pl)); }
      case 'playback.getState': return clone(this.livePlayback());
      case 'playback.play': {
        let ids: string[] = Array.isArray(p.trackIds) ? p.trackIds.slice() : []; let start = Math.max(0, Math.min(ids.length - 1, p.startIndex || 0));
        if (!ids.length && p.trackId) { ids = [p.trackId]; start = 0; } if (!ids.length) { ids = this.queue.items.map((i) => i.trackId); start = this.queue.currentIndex ?? 0; if (!ids.length) throw new AeroError({ code: 'conflict', message: '播放队列为空' }); }
        for (const id of ids) if (!this.track(id)) throw new AeroError({ code: 'not_found', message: '曲目不存在' });
        if (this.playback.status === 'playing' || this.playback.status === 'paused') this.closeSession();
        this.pushUndo(); this.queue.items = ids.map((trackId) => ({ uid: this.uidSeq++, trackId })); this.queue.mode = this.playback.mode = 'sequential'; this.setQueueCurrent(start);
        const ok = await this.loadTrack(ids[start], true, 0); if (!ok && this.playback.status === 'error') throw new AeroError({ code: this.playback.error?.code || 'decode_failed', message: this.playback.error?.message || '无法播放' });
        return clone(this.livePlayback());
      }
      case 'playback.pause': if (this.audio && this.playback.status === 'playing') { this.audio.pause(); this.playback.status = 'paused'; this.playback.positionMs = Math.round(this.audio.currentTime * 1000); this.stopTicker(); this.emitState(); } return clone(this.livePlayback());
      case 'playback.resume': if (this.audio && this.playback.trackId && this.playback.status !== 'playing') { try { await this.audio.play(); this.playback.status = 'playing'; this.playback.error = null; if (!this.sessionTrackId) this.markSession(this.playback.trackId, this.playback.positionMs); this.startTicker(); this.emitState(); } catch { throw new AeroError({ code: 'audio_device_unavailable', message: '无法开始音频输出' }); } } return clone(this.livePlayback());
      case 'playback.toggle': if (this.playback.status === 'playing') return await this.dispatch('playback.pause', {}); if (this.playback.status === 'paused') return await this.dispatch('playback.resume', {}); if (this.queue.items.length) { const idx = this.queue.currentIndex ?? 0; const ok = await this.loadTrack(this.queue.items[idx].trackId, true, this.playback.positionMs || 0); if (!ok) throw new AeroError({ code: 'decode_failed', message: '播放失败' }); return clone(this.livePlayback()); } return clone(this.playback);
      case 'playback.stop': if (this.playback.status === 'playing' || this.playback.status === 'paused') this.closeSession(); if (this.audio) { this.audio.pause(); try { this.audio.currentTime = 0; } catch {} } this.stopTicker(); this.playback = { ...this.playback, status: 'stopped', positionMs: 0, error: null, remote: undefined }; this.emitState(); return clone(this.playback);
      case 'playback.seek': { if (!this.audio || !(this.playback.status === 'playing' || this.playback.status === 'paused')) throw new AeroError({ code: 'conflict', message: '当前没有正在播放或暂停的曲目' }); const dur = this.playback.durationMs || this.track(this.playback.trackId)?.durationMs || 0; const ms = Math.max(0, Math.min(Math.max(0, dur - 1), Math.round(Number(p.positionMs) || 0))); try { this.audio.currentTime = ms / 1000; } catch { /* ignore */ } this.playback.positionMs = ms; this.emit('playback.progress', { trackId: this.playback.trackId, positionMs: ms, durationMs: dur }); this.emitState(); return clone(this.livePlayback()); }
      case 'playback.next': { if (!this.queue.items.length) return clone(this.playback); let next = (this.queue.currentIndex ?? 0) + 1; if (next >= this.queue.items.length) next = this.playback.mode === 'sequential' ? this.queue.items.length - 1 : 0; if (this.playback.status === 'playing' || this.playback.status === 'paused') this.closeSession(); this.setQueueCurrent(next); await this.loadTrack(this.queue.items[next].trackId, true, 0); return clone(this.livePlayback()); }
      case 'playback.prev': { if (!this.queue.items.length) return clone(this.playback); if (p.restartIfLate !== false && this.playback.positionMs > 3000 && this.audio) { this.audio.currentTime = 0; this.playback.positionMs = 0; this.emitState(); return clone(this.livePlayback()); } let prev = (this.queue.currentIndex ?? 0) - 1; if (prev < 0) prev = this.playback.mode === 'sequential' ? 0 : this.queue.items.length - 1; if (this.playback.status === 'playing' || this.playback.status === 'paused') this.closeSession(); this.setQueueCurrent(prev); await this.loadTrack(this.queue.items[prev].trackId, true, 0); return clone(this.livePlayback()); }
      case 'playback.setVolume': { const v = Number(p.volume); if (!(v >= 0 && v <= 1)) throw new AeroError({ code: 'invalid_params', message: 'volume 必须在 0..1' }); this.playback.volume = v; if (this.audio) this.audio.volume = v; this.emitState(); return clone(this.playback); }
      case 'playback.setMuted': this.playback.muted = !!p.muted; if (this.audio) this.audio.muted = !!p.muted; this.emitState(); return clone(this.playback);
      case 'playback.setMode': { if (!['sequential', 'repeatAll', 'repeatOne', 'shuffle'].includes(p.mode)) throw new AeroError({ code: 'invalid_params', message: '无效的播放模式' }); this.playback.mode = p.mode; this.queue.mode = p.mode; this.queue.revision++; this.emitState(); return clone(this.playback); }
      case 'queue.get': return this.queueView();
      case 'queue.set': { const ids: string[] = p.trackIds || []; for (const id of ids) if (!this.track(id)) throw new AeroError({ code: 'not_found', message: '曲目不存在' }); if (this.playback.status === 'playing' || this.playback.status === 'paused') this.closeSession(); this.pushUndo(); this.audio?.pause(); this.stopTicker(); this.queue.items = ids.map((trackId) => ({ uid: this.uidSeq++, trackId })); this.queue.mode = p.mode || this.queue.mode; const idx = ids.length ? Math.max(0, Math.min(ids.length - 1, p.startIndex || 0)) : null; this.setQueueCurrent(idx); this.playback = { ...this.playback, status: 'stopped', trackId: idx != null ? ids[idx] : null, positionMs: 0, durationMs: idx != null ? this.track(ids[idx])?.durationMs || 0 : 0 }; this.emitState(); return this.queueView(); }
      case 'queue.add': { const ids: string[] = p.trackIds || []; for (const id of ids) if (!this.track(id)) throw new AeroError({ code: 'not_found', message: '曲目不存在' }); if (!ids.length) return this.queueView(); this.pushUndo(); const wasEmpty = !this.queue.items.length; this.queue.items.push(...ids.map((trackId) => ({ uid: this.uidSeq++, trackId }))); this.queue.revision++; if (wasEmpty && this.queue.currentIndex == null) { this.queue.currentIndex = 0; this.queue.currentUid = this.queue.items[0].uid; this.playback.durationMs = this.track(this.queue.items[0].trackId)?.durationMs || 0; } this.emitState(); return this.queueView(); }
      case 'queue.playNext': { const ids: string[] = p.trackIds || []; for (const id of ids) if (!this.track(id)) throw new AeroError({ code: 'not_found', message: '曲目不存在' }); if (!ids.length) return this.queueView(); this.pushUndo(); const at = this.queue.currentIndex == null ? this.queue.items.length : this.queue.currentIndex + 1; this.queue.items.splice(at, 0, ...ids.map((trackId) => ({ uid: this.uidSeq++, trackId }))); this.queue.revision++; if (this.queue.currentIndex == null) { this.queue.currentIndex = 0; this.queue.currentUid = this.queue.items[0].uid; } this.emitState(); return this.queueView(); }
      case 'queue.remove': { const idx = p.index; if (!Number.isInteger(idx) || idx < 0 || idx >= this.queue.items.length) throw new AeroError({ code: 'invalid_params', message: '队列位置超出范围' }); this.pushUndo(); const removingCurrent = idx === this.queue.currentIndex; this.queue.items.splice(idx, 1); this.queue.revision++; if (!this.queue.items.length) { this.closeSession(); this.audio?.pause(); this.stopTicker(); this.queue.currentIndex = null; this.queue.currentUid = null; this.playback = { ...this.playback, status: 'stopped', trackId: null, positionMs: 0, durationMs: 0 }; this.emitState(); return this.queueView(); }
        if (idx < (this.queue.currentIndex ?? 0)) { this.queue.currentIndex! -= 1; this.queue.currentUid = this.queue.items[this.queue.currentIndex!].uid; }
        else if (removingCurrent) { const nextIdx = Math.min(idx, this.queue.items.length - 1); if (this.playback.status === 'playing' || this.playback.status === 'paused') this.closeSession(); this.queue.currentIndex = nextIdx; this.queue.currentUid = this.queue.items[nextIdx].uid; await this.loadTrack(this.queue.items[nextIdx].trackId, this.playback.status === 'playing', 0); return this.queueView(); }
        this.emitState(); return this.queueView(); }
      case 'queue.move': { const { from, to } = p; const len = this.queue.items.length; if (!Number.isInteger(from) || !Number.isInteger(to) || from < 0 || to < 0 || from >= len || to >= len) throw new AeroError({ code: 'invalid_params', message: '队列位置超出范围' }); if (from === to) return this.queueView(); this.pushUndo(); const curUid = this.queue.currentUid; const [it] = this.queue.items.splice(from, 1); this.queue.items.splice(to, 0, it); this.queue.currentIndex = this.queue.items.findIndex((x) => x.uid === curUid); this.queue.currentUid = curUid; this.queue.revision++; this.emitState(); return this.queueView(); }
      case 'queue.clear': this.pushUndo(); this.closeSession(); this.audio?.pause(); this.stopTicker(); this.queue.items = []; this.queue.currentIndex = null; this.queue.currentUid = null; this.queue.revision++; this.playback = { ...this.playback, status: 'stopped', trackId: null, positionMs: 0, durationMs: 0 }; this.emitState(); return this.queueView();
      case 'queue.undo': { const prev = this.undoStack.pop(); if (!prev) throw new AeroError({ code: 'conflict', message: '没有可以撤销的队列操作' }); this.closeSession(); this.audio?.pause(); this.stopTicker(); this.queue.items = prev.items; this.queue.currentIndex = prev.currentIndex ?? null; this.queue.currentUid = prev.currentUid ?? null; this.queue.revision++; this.playback = { ...this.playback, status: 'stopped', positionMs: 0, trackId: this.queue.currentIndex != null ? this.queue.items[this.queue.currentIndex]?.trackId : null, durationMs: this.queue.currentIndex != null ? this.track(this.queue.items[this.queue.currentIndex].trackId)?.durationMs || 0 : 0 }; this.emitState(); return this.queueView(); }
      case 'queue.jump': { const idx = p.index; if (!Number.isInteger(idx) || idx < 0 || idx >= this.queue.items.length) throw new AeroError({ code: 'invalid_params', message: '队列位置超出范围' }); if (idx === this.queue.currentIndex && this.playback.status === 'playing') return this.queueView(); if (this.playback.status === 'playing' || this.playback.status === 'paused') this.closeSession(); this.setQueueCurrent(idx); await this.loadTrack(this.queue.items[idx].trackId, this.playback.status === 'playing', 0); return this.queueView(); }
      default: throw new AeroError({ code: 'unsupported', message: `设备离线核心不提供 ${method}` });
    }
  }
  private requirePlaylist(id: string) { const pl = this.playlists.find((x) => x.id === id); if (!pl) throw new AeroError({ code: 'not_found', message: '歌单不存在' }); return pl; }
  private playlistView(pl: any): Playlist { return { id: pl.id, name: pl.name, description: pl.description || '', trackCount: pl.items.length, durationMs: pl.items.reduce((a: number, it: any) => a + (this.track(it.trackId)?.durationMs || 0), 0), createdAtMs: pl.createdAtMs, updatedAtMs: pl.updatedAtMs, builtin: !!pl.builtin }; }
  private albums(): Album[] {
    const map = new Map<string, Track[]>(); for (const t of this.tracks) { if (!t.album?.id) continue; const arr = map.get(t.album.id) || []; arr.push(t); map.set(t.album.id, arr); }
    return [...map.entries()].map(([id, arr]) => { const first = arr[0]; return { id, name: first.album!.name, albumArtist: first.albumArtist || first.artists[0]?.name, year: first.year, cover: first.cover, trackCount: arr.length, durationMs: arr.reduce((a, t) => a + t.durationMs, 0), artists: dedupeArtists(arr), discCount: new Set(arr.map((t) => t.discNo || 1)).size } as Album; }).sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'));
  }
  private artists(): Artist[] {
    const map = new Map<string, Track[]>(); for (const t of this.tracks) { const seen = new Set<string>(); for (const a of t.artists) { if (seen.has(a.id)) continue; seen.add(a.id); const arr = map.get(a.id) || []; arr.push(t); map.set(a.id, arr); } }
    return [...map.entries()].map(([id, arr]) => ({ id, name: arr[0].artists.find((a) => a.id === id)?.name || '未知艺术家', trackCount: arr.length, albumCount: new Set(arr.map((t) => t.album?.id).filter(Boolean)).size, cover: arr.find((t) => t.cover)?.cover } as Artist)).sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'));
  }
  private sortTracks(a: Track, b: Track, sort: string, order: string) {
    const dir = order === 'desc' ? -1 : 1; const s = (x: string, y: string) => x.localeCompare(y, 'zh-CN', { numeric: true });
    let r = 0; switch (sort) { case 'artist': r = s(a.artists[0]?.name || '', b.artists[0]?.name || ''); break; case 'album': r = s(a.album?.name || '', b.album?.name || '') || ((a.discNo || 1) - (b.discNo || 1)) || ((a.trackNo ?? 9999) - (b.trackNo ?? 9999)); break; case 'dateAdded': r = a.dateAddedMs - b.dateAddedMs; break; case 'playCount': r = a.playCount - b.playCount; break; case 'lastPlayed': r = (a.lastPlayedAtMs || 0) - (b.lastPlayedAtMs || 0); break; case 'duration': r = a.durationMs - b.durationMs; break; default: r = s(a.title, b.title); }
    return r * dir || s(a.title, b.title);
  }
  private capabilities(): Capabilities {
    return { apiVersion: '3.0', appVersion: '0.5.0-device', platform: 'device-web', transports: ['indexeddb+htmlaudio'], offlineOnly: true, mobile: true, networkUsed: false, desktopRequired: false,
      audio: { backend: 'html-audio', sharedMode: true, exclusiveMode: false, deviceName: '设备音频输出', sampleRateHz: 48000, channels: 2, bufferMs: null, decodeFormats: ['mp3', 'flac', 'm4a', 'aac', 'ogg', 'opus', 'wav'], dspHooks: ['gain', 'mute', 'volume_ramp'], dspReserved: ['equalizer', 'crossfade', 'replay_gain', 'fft_analysis'] },
      search: { hotIndex: true, pinyin: true, initials: true, typoTolerance: true, multiEntity: true, savedQueries: true, suggestions: true, snapshot: false, queryCache: false },
      library: { incrementalScan: true, offlineAvailabilityTracking: false, readOnlySourceFiles: true, coverExtraction: true, pinyinIndexFields: true, embeddedLyrics: false, sidecarLrc: false, formats: AUDIO_EXT },
      playback: { playPauseToggle: true, seek: true, nextPrevious: true, volume: true, mute: true, modes: ['sequential', 'repeatAll', 'repeatOne', 'shuffle'], queueUndo: true, gapless: false, crossfade: false, replayGain: false, equalizer: false, fftAnalysis: false },
      systemMedia: { systemMediaControls: false, smtcMetadataHooks: false, smtcCommandHooks: false },
      lyrics: { embedded: false, sidecar: false, perTrackOffset: false, translations: false },
      personalization: {}, sources: [{ id: 'src_device', kind: 'device_storage', name: '设备本地曲库', description: '完全离线，数据只保存在本机浏览器或 PWA 私有存储中', enabled: true, builtin: true, capabilities: ['import', 'play', 'tags', 'cover'] }],
      limits: { maxQueueLength: 100000, maxPlaylistNameChars: 120, maxCoverBytes: 8388608, searchDefaultLimit: 50, searchMaxLimit: 500, undoDepth: 64 },
    };
  }
  private async search(p: any): Promise<SearchResponse> {
    const started = performance.now(); const raw = String(p.query || ''); const q = norm(raw); const limit = Math.min(500, p.limit || 50); const offset = p.offset || 0;
    const empty: SearchResponse = { query: raw, normalizedQuery: q, total: 0, offset, limit, items: [], counts: { tracks: 0, artists: 0, albums: 0, genres: 0, radios: 0, playlists: 0, folders: 0, lyrics: 0 }, suggestions: [], fuzzyApplied: false, tookMs: 0 };
    if (!q) return empty;
    let px: any = null; try { px = await import('pinyin-pro'); } catch { px = null; }
    for (const t of this.tracks) { if (this.pinyinCache.has(t.id)) continue; const text = `${t.title} ${t.artists.map((a) => a.name).join(' ')}`; let py = '', initials = ''; if (px?.pinyin) { try { py = px.pinyin(text, { toneType: 'none', type: 'array' }).join('').toLowerCase().replace(/\s+/g, ''); initials = px.pinyin(text, { pattern: 'first', toneType: 'none', type: 'array' }).join('').toLowerCase().replace(/\s+/g, ''); } catch { /* ignore */ } } this.pinyinCache.set(t.id, { py, initials }); }
    const items: SearchHit[] = []; const counts = { tracks: 0, artists: 0, albums: 0, genres: 0, radios: 0, playlists: 0, folders: 0, lyrics: 0 }; let fuzzyApplied = false;
    const tokens = q.split(/\s+/).filter(Boolean);
    const scoreText = (text: string, weight: number) => { const n = norm(text); if (!n) return 0; if (n === q) return 100 * weight; if (n.startsWith(q)) return 82 * weight; if (n.includes(q)) return 66 * weight; if (tokens.length > 1 && tokens.every((tk) => n.includes(tk))) return 52 * weight; return 0; };
    for (const t of this.tracks) {
      if (t.availability !== 'available') continue;
      const py = this.pinyinCache.get(t.id) || { py: '', initials: '' }; const qCompact = q.replace(/\s+/g, '');
      let score = 0, matchedBy = '', field = 'title', fuzzy = false;
      const titleScore = scoreText(t.title, 1); if (titleScore > score) { score = titleScore; matchedBy = titleScore === 100 ? 'title' : titleScore === 82 ? 'titlePrefix' : 'title'; field = 'title'; }
      const artistNames = t.artists.map((a) => a.name).join(' '); const artistScore = scoreText(artistNames, 0.78); if (artistScore > score) { score = artistScore; matchedBy = 'artist'; field = 'artist'; }
      const albumName = t.album?.name || ''; const albumScore = scoreText(albumName, 0.68); if (albumScore > score) { score = albumScore; matchedBy = 'album'; field = 'album'; }
      const genreNames = t.genres.map((g) => g.name).join(' '); const genreScore = scoreText(genreNames, 0.55); if (genreScore > score) { score = genreScore; matchedBy = 'genre'; field = 'genre'; }
      if (score === 0 && py.py) { if (py.py === qCompact) { score = 74; matchedBy = 'titlePinyin'; field = 'title'; } else if (py.py.startsWith(qCompact)) { score = 62; matchedBy = 'titlePinyin'; field = 'title'; } else if (py.py.includes(qCompact)) { score = 48; matchedBy = 'titlePinyin'; field = 'title'; } else if (py.initials === qCompact) { score = 68; matchedBy = 'titleInitials'; field = 'title'; } else if (py.initials.startsWith(qCompact)) { score = 56; matchedBy = 'titleInitials'; field = 'title'; } }
      if (score === 0 && /^[a-z0-9]+$/.test(qCompact) && qCompact.length >= 3) {
        // bounded typo tolerance: edit distance 1 for 3..5 chars, 2 for longer
        const maxD = qCompact.length >= 6 ? 2 : 1;
        for (const [text, w, mb] of [[t.title.toLowerCase(), 60, 'typo'], [artistNames.toLowerCase(), 47, 'typo'], [albumName.toLowerCase(), 40, 'typo']] as [string, number, string][]) { if (!text) continue; const words = text.split(/\s+/); const dist = Math.min(...words.map((wd) => levenshtein(qCompact, wd, maxD)), levenshtein(qCompact, text.slice(0, qCompact.length + maxD), maxD)); if (dist <= maxD) { score = w - dist * 6; matchedBy = mb; fuzzy = true; field = 'title'; break; } }
        if (py.py && levenshtein(qCompact, py.py.slice(0, qCompact.length + maxD), maxD) <= maxD) { score = Math.max(score, 40); matchedBy = 'typo'; fuzzy = true; field = 'title'; }
      }
      if (score <= 0) continue; counts.tracks++; if (fuzzy) fuzzyApplied = true;
      let text = field === 'title' ? t.title : field === 'artist' ? artistNames : field === 'album' ? albumName : genreNames;
      let ranges = highlightRanges(text, q); if (!ranges.length && fuzzy) ranges = [{ start: 0, end: Math.min(text.length, raw.length) }];
      items.push({ kind: 'track', id: t.id, title: t.title, subtitle: `${artistNames}${albumName ? ' · ' + albumName : ''}`, trackId: t.id, score, matchedBy, fuzzy, highlights: [{ field, text, ranges }] });
    }
    // entity hits: playlists, artists, albums, genres
    for (const pl of this.playlists) { const sc = scoreText(pl.name, 0.7); if (sc > 0) { counts.playlists++; items.push({ kind: 'playlist', id: pl.id, title: pl.name, subtitle: `歌单 · ${pl.items.length} 首`, score: sc, matchedBy: 'playlist', fuzzy: false, highlights: [{ field: 'title', text: pl.name, ranges: highlightRanges(pl.name, q) }] }); } }
    for (const a of this.artists()) { const sc = scoreText(a.name, 0.8); if (sc > 0) { counts.artists++; items.push({ kind: 'artist', id: a.id, title: a.name, subtitle: `艺术家 · ${a.trackCount} 首`, score: sc, matchedBy: 'artist', fuzzy: false, highlights: [{ field: 'title', text: a.name, ranges: highlightRanges(a.name, q) }] }); } }
    for (const al of this.albums()) { const sc = scoreText(al.name, 0.72); if (sc > 0) { counts.albums++; items.push({ kind: 'album', id: al.id, title: al.name, subtitle: `专辑 · ${al.trackCount} 首`, score: sc, matchedBy: 'album', fuzzy: false, highlights: [{ field: 'title', text: al.name, ranges: highlightRanges(al.name, q) }] }); } }
    const genres = new Map<string, { id: string; name: string; n: number }>(); for (const t of this.tracks) for (const g of t.genres) { const rec = genres.get(g.id) || { id: g.id, name: g.name, n: 0 }; rec.n++; genres.set(g.id, rec); }
    for (const g of genres.values()) { const sc = scoreText(g.name, 0.58); if (sc > 0) { counts.genres++; items.push({ kind: 'genre', id: g.id, title: g.name, subtitle: `流派 · ${g.n} 首`, score: sc, matchedBy: 'genre', fuzzy: false, highlights: [{ field: 'title', text: g.name, ranges: highlightRanges(g.name, q) }] }); } }
    for (const t of this.tracks) { const lyr = scoreText(t.title, 1); if (lyr === 0) continue; /* lyrics kind is only for lyric hits; local fuzzy title stays a track */ break; }
    items.sort((a, b) => b.score - a.score || a.title.localeCompare(b.title, 'zh-CN') || a.id.localeCompare(b.id));
    const total = items.length; const page = items.slice(offset, offset + limit);
    // suggestions: real titles sharing first character or fuzzy neighbouring prefix, never fabricated content
    const suggestions: string[] = []; if (total === 0) { for (const t of this.tracks) { if (suggestions.length >= 4) break; if (t.title.toLowerCase().startsWith(q.slice(0, 1)) && !suggestions.includes(t.title)) suggestions.push(t.title); } }
    // record real local search history (dedupe, cap 30)
    if (raw.trim().length >= 1) { this.searchHistory = [{ query: raw.trim(), searchedAtMs: now(), resultCount: total }, ...this.searchHistory.filter((h) => norm(h.query) !== q)].slice(0, 30); void this.kvSet('searchHistory', this.searchHistory); }
    return { ...empty, total, items: page, counts, suggestions, fuzzyApplied, tookMs: Math.round((performance.now() - started) * 10) / 10 };
  }
}

export async function createDeviceTransport(): Promise<DeviceTransport & { importFiles?:(...args:any[])=>any }> {
  const t = new DeviceTransport();
  await t.init();
  return t;
}
export type DeviceCore = DeviceTransport;
