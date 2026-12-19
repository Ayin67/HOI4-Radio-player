import { useSyncExternalStore } from 'react';
import { DaemonTransport, fetchRuntimeInfo, AeroError, type Transport, type AeroEvent } from './transport';
import { createDeviceTransport } from './deviceCore';
import { emitBus, progressSignal, searchEventSignal } from './bus';
import { applyTheme } from './theme';
import { errorCopy, uid } from './format';
import type {
  AccountInfo, ActivityEntry, Album, AppState, Artist, BackupInfo, Capabilities, EqualizerState, Folder, HistoryEntry, LibraryStats, ListeningStats,
  LyricLine, Lyrics, PlaybackState, Playlist, QueueView, ReplayGainConfig, SavedSearch, SearchHistoryItem, SearchStats, SleepState, SourceConfig, SourceInfo, ThemeDescriptor, Track, TransitionConfig,
} from './types';

export type RouteName = 'home' | 'library' | 'radio' | 'archive' | 'sources' | 'settings' | 'now';
export interface Route { name: RouteName; path: string; tab?: string; }
export type Connection = 'connecting' | 'ready' | 'reconnecting' | 'disconnected';

export interface Toast { id: string; kind: 'info' | 'success' | 'error' | 'warn'; title: string; body?: string; duration: number; actionLabel?: string; actionRun?: () => void; }
export interface ConfirmRequest { title: string; body?: string; confirmLabel?: string; cancelLabel?: string; danger?: boolean; resolve: (ok: boolean) => void; }
export interface PromptRequest { title: string; label: string; initial?: string; placeholder?: string; hint?: string; confirmLabel?: string; resolve: (value: string | null) => void; }
export interface ScanUi { running: boolean; jobId?: string; phase?: string; scanned?: number; total?: number; added?: number; updated?: number; unchanged?: number; failed?: number; currentPath?: string; summary?: any; }

export interface SearchUi { open: boolean; initialQuery: string; focusTick: number }
export interface AeroUiState {
  search: SearchUi;
  queueOpen: boolean;
  sidebarCollapsed: boolean;
  toasts: Toast[];
  confirm: ConfirmRequest | null;
  prompt: PromptRequest | null;
  remoteBusyId: string | null;
  remoteTrack?: any;
  onboardingDismissed: boolean;
  mobileNowOpen?: boolean;
  sceneOpen: boolean;
}

export interface AeroState {
  booted: boolean;
  connection: Connection;
  backendError: string | null;
  backendFatal: string | null;
  corruptDb: boolean;
  autoReconnectHalted: boolean;
  hasCliRecover: boolean;
  transportKind: 'daemon' | 'device' | null;
  runtimeInfo: { mode: string; platform: string; version: string; apiVersion: string; dataDir?: string } | null;
  apiCompatible: boolean;
  route: Route;
  caps: Capabilities | null;
  info: Record<string, any> | null;
  app: AppState | null;
  eq: EqualizerState | null;
  rg: ReplayGainConfig | null;
  transition: TransitionConfig | null;
  sleep: SleepState | null;
  personalization: Record<string, any> | null;
  stats: LibraryStats | null;
  albums: Album[];
  artists: Artist[];
  playlists: Playlist[];
  favorites: Track[];
  history: HistoryEntry[];
  samples: Track[];
  roots: Folder[];
  scan: ScanUi;
  searchStats: SearchStats | null;
  searchHistory: SearchHistoryItem[];
  savedSearches: SavedSearch[];
  sources: SourceInfo[];
  accounts: AccountInfo[];
  sourceConfig: SourceConfig | null;
  searchCache: Record<string, any> | null;
  remoteCache: Record<string, any> | null;
  activity: ActivityEntry[];
  themes: ThemeDescriptor[];
  listening: ListeningStats | null;
  backedUpAt?: number;
  ui: AeroUiState;
}

function parseRoute(): Route {
  const p = window.location.pathname || '/';
  const tab = new URLSearchParams(window.location.search).get('tab') || undefined;
  if (p.startsWith('/library')) return { name: 'library', path: '/library', tab };
  if (p.startsWith('/radio')) return { name: 'radio', path: '/radio' };
  if (p.startsWith('/archive')) return { name: 'archive', path: '/archive' };
  if (p.startsWith('/sources')) return { name: 'sources', path: '/sources' };
  if (p.startsWith('/settings')) return { name: 'settings', path: '/settings', tab };
  if (p.startsWith('/now')) return { name: 'now', path: '/now' };
  return { name: 'home', path: '/' };
}

const initialUi: AeroUiState = {
  search: { open: false, initialQuery: '', focusTick: 0 }, queueOpen: false, sidebarCollapsed: false, toasts: [], confirm: null, prompt: null, remoteBusyId: null, onboardingDismissed: false, remoteTrack: undefined, sceneOpen: false,
};
try { const sb = localStorage.getItem('aero.sidebar'); if (sb === '1') initialUi.sidebarCollapsed = true; initialUi.onboardingDismissed = localStorage.getItem('aero.onboarding.done.v1') === '1'; } catch { /* storage optional */ }

class AeroStore {
  private transport: Transport | null = null;
  private listeners = new Set<() => void>();
  private refreshTimer: number | null = null;
  private resyncTimer: number | null = null;
  private started = false;
  private lastBackend = 'connecting';
  private deviceRT: { dispose?: () => void } | null = null;
  private heavyTimer: number | null = null;
  private bootFallbackTimer: number | null = null;
  private lastInteractiveAt = 0;
  private searchOpenerEl: HTMLElement | null = null;
  /** Libraries larger than this hydrate albums/artists/personalization adaptively after an idle gap so the first interactive search never queues behind multi-second aggregates. */
  private static readonly LARGE_LIBRARY_TRACKS = 3000;
  state: AeroState = {
    booted: false, connection: 'connecting', backendError: null, backendFatal: null, corruptDb: false, autoReconnectHalted: false, hasCliRecover: false, transportKind: null, runtimeInfo: null, apiCompatible: true, route: parseRoute(),
    caps: null, info: null, app: null, eq: null, rg: null, transition: null, sleep: null, personalization: null,
    stats: null, albums: [], artists: [], playlists: [], favorites: [], history: [], samples: [], roots: [],
    scan: { running: false }, searchStats: null, searchHistory: [], savedSearches: [],
    sources: [], accounts: [], sourceConfig: null, searchCache: null, remoteCache: null, activity: [], themes: [], listening: null,
    ui: initialUi,
  };

  subscribe = (l: () => void) => { this.listeners.add(l); return () => { this.listeners.delete(l); }; };
  getSnapshot = () => this.state;
  private set(patch: Partial<AeroState>) { this.state = { ...this.state, ...patch }; for (const l of this.listeners) l(); }
  private patchUi(p: Partial<AeroUiState>) { this.set({ ui: { ...this.state.ui, ...p } }); }

  get transportKind() { return this.state.transportKind; }
  get deviceCore(): any { return this.deviceRT; }

  async init() {
    if (this.started) return; this.started = true;
    window.addEventListener('popstate', () => {
      this.set({ route: parseRoute() });
      const ui = this.state.ui;
      if (ui.search.open || ui.queueOpen || ui.confirm || ui.prompt) {
        const opener = this.searchOpenerEl;
        this.searchOpenerEl = null;
        this.patchUi({ search: { ...ui.search, open: false }, queueOpen: false, confirm: null, prompt: null });
        if (ui.search.open && opener && opener.isConnected) window.setTimeout(() => { if (opener.isConnected) opener.focus(); }, 20);
      }
    });
    window.matchMedia?.('(prefers-color-scheme: dark)').addEventListener?.('change', () => {
      const theme = this.state.app?.settings.ui.theme;
      if (theme === 'system' && this.state.app) applyTheme(this.state.app.settings.ui);
    });
    const params = new URLSearchParams(window.location.search);
    const wantDevice = params.get('runtime') === 'device' || window.location.protocol === 'file:';
    if (wantDevice || !params.has('runtime')) {
      let reachable = false;
      if (!wantDevice) {
        try { const ctrl = new AbortController(); const timer = window.setTimeout(() => ctrl.abort(), 2800); const r = await fetch('/api/runtime', { signal: ctrl.signal, cache: 'no-store' }); window.clearTimeout(timer); reachable = r.ok; if (reachable) this.set({ runtimeInfo: await r.json() }); } catch { reachable = false; }
      }
      if (!wantDevice && reachable) {
        this.attachTransport(new DaemonTransport(''));
      } else {
        try {
          const dev = await createDeviceTransport(); this.deviceRT = dev as any;
          this.attachTransport(dev);
        } catch (e: any) {
          this.set({ connection: 'disconnected', backendError: String(e?.message || e), booted: true });
          this.toast({ kind: 'error', title: '设备本地引擎初始化失败', body: '浏览器可能处于隐私模式或禁用了本地存储。' });
          return;
        }
      }
    } else {
      this.toast({ kind: 'error', title: '未找到本地 Aero 网关', body: '请通过 Aero 桌面应用或 npm run gateway 启动完整应用。' });
      this.set({ connection: 'disconnected', backendError: 'gateway unreachable', booted: true });
    }
  }

  private attachTransport(t: Transport) {
    this.transport = t;
    const kind = t.kind;
    this.set({ transportKind: kind });
    if (this.bootFallbackTimer) window.clearTimeout(this.bootFallbackTimer);
    if (kind === 'daemon') {
      // Never hang forever on Splash if gateway/daemon fails to become ready.
      this.bootFallbackTimer = window.setTimeout(() => {
        this.bootFallbackTimer = null;
        if (!this.state.booted) {
          void this.refreshGatewayHealth();
          this.set({ booted: true });
        }
      }, 4500);
      void this.refreshGatewayHealth();
    }
    t.onStatus((s) => {
      const mapped: Connection = s.backend === 'ready' ? 'ready' : (this.lastBackend === 'ready' ? 'reconnecting' : 'disconnected');
      const prev = this.lastBackend; this.lastBackend = s.backend;
      const patch: Partial<AeroState> = {
        connection: mapped,
        backendError: s.error || null,
        backendFatal: s.backendFatal || null,
        corruptDb: !!s.corruptDb,
        autoReconnectHalted: !!s.autoReconnectHalted,
        hasCliRecover: !!s.hasCliRecover,
      };
      if (s.backend === 'disconnected' && (s.backendFatal || s.corruptDb || s.autoReconnectHalted || s.error)) {
        patch.booted = true;
      }
      this.set(patch);
      if (s.backend === 'ready' && prev !== 'ready') {
        if (this.bootFallbackTimer) { window.clearTimeout(this.bootFallbackTimer); this.bootFallbackTimer = null; }
        this.resyncSoon(prev === 'disconnected' || prev === 'connecting' ? 30 : 250);
      }
    });
    t.onEvent((ev) => this.onEvent(ev));
    const st = t.peekStatus();
    if (st.backend === 'ready') { this.lastBackend = 'ready'; this.set({ connection: 'ready' }); this.resyncSoon(20); }
    else if (st.backend === 'disconnected' && (st.backendFatal || st.corruptDb || st.error)) {
      this.set({
        connection: 'disconnected',
        backendError: st.error || null,
        backendFatal: st.backendFatal || null,
        corruptDb: !!st.corruptDb,
        autoReconnectHalted: !!st.autoReconnectHalted,
        hasCliRecover: !!st.hasCliRecover,
        booted: true,
      });
    }
  }

  async refreshGatewayHealth(): Promise<any | null> {
    if (this.state.transportKind !== 'daemon') return null;
    try {
      const ctrl = new AbortController();
      const timer = window.setTimeout(() => ctrl.abort(), 2500);
      const r = await fetch('/api/health', { signal: ctrl.signal, cache: 'no-store' });
      window.clearTimeout(timer);
      if (!r.ok) return null;
      const h = await r.json();
      const patch: Partial<AeroState> = {
        backendError: h.error || null,
        backendFatal: h.backendFatal || null,
        corruptDb: !!h.corruptDb,
        autoReconnectHalted: !!h.autoReconnectHalted,
        hasCliRecover: !!h.hasCliRecover,
      };
      if (h.backend !== 'ready' && (h.backendFatal || h.corruptDb || h.autoReconnectHalted || h.error)) {
        patch.connection = 'disconnected';
        patch.booted = true;
      }
      this.set(patch);
      return h;
    } catch {
      return null;
    }
  }

  async recoverLatestBackupFromGateway(): Promise<{ ok: boolean; error?: string; result?: any }> {
    try {
      const r = await fetch('/api/recover-latest', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: '{}',
        cache: 'no-store',
      });
      const data = await r.json();
      if (!r.ok || !data?.ok) {
        const msg = data?.error?.message || `恢复失败 (HTTP ${r.status})`;
        this.set({ backendError: msg });
        return { ok: false, error: msg };
      }
      this.set({ backendError: null, backendFatal: null, corruptDb: false, autoReconnectHalted: false });
      await this.resync();
      return { ok: true, result: data.result };
    } catch (e: any) {
      const msg = String(e?.message || e);
      return { ok: false, error: msg };
    }
  }

  private resyncSoon(delay = 0) {
    if (this.resyncTimer) window.clearTimeout(this.resyncTimer);
    this.resyncTimer = window.setTimeout(() => { this.resyncTimer = null; void this.resync(); }, delay);
  }

  async rpc<T = any>(method: string, params: Record<string, any> = {}): Promise<T> {
    if (!this.transport) throw new AeroError({ code: 'backend_disconnected', message: '引擎尚未就绪' });
    this.lastInteractiveAt = performance.now();
    return this.transport.rpc<T>(method, params);
  }

  async resync() {
    if (!this.transport) return;
    try {
      const runtime = this.state.runtimeInfo;
      const [caps, info, app] = await Promise.all([this.rpc<Capabilities>('app.getCapabilities'), this.rpc<Record<string, any>>('app.getInfo'), this.rpc<AppState>('app.getState')]);
      let appState = app;
      // Round-4 token migration: the round-1 default accent is replaced by the expanded print red.
      if (app.settings.ui.accent.toLowerCase() === '#c26b4e') {
        try { const ui = await this.rpc('ui.setTheme', { mode: app.settings.ui.theme, accent: '#A6402D', reduceMotion: app.settings.ui.reduceMotion }); appState = { ...app, settings: { ...app.settings, ui: { ...app.settings.ui, ...ui } } }; } catch { /* non-fatal */ }
      }
      applyTheme(appState.settings.ui);
      progressSignal.set({ trackId: appState.playback.trackId || undefined, positionMs: appState.playback.positionMs, durationMs: appState.playback.durationMs, at: performance.now(), playing: appState.playback.status === 'playing' });
      const compatible = (caps.apiVersion || runtime?.apiVersion || '').startsWith('3.') || !!caps.mobile || !!caps.offlineOnly;
      this.set({ caps, info, app: appState, apiCompatible: compatible, booted: true });
      await this.loadAll();
    } catch (e: any) {
      this.set({ booted: true });
      if (this.state.connection === 'ready') this.set({ backendError: String(e?.message || e) });
    }
  }

  async loadAll() {
    await Promise.allSettled([this.refreshLibrary(), this.loadDsp(), this.loadSources(), this.loadRoots(), this.loadSearchAux()]);
    // Small/medium libraries hydrate everything immediately. Large libraries defer the expensive aggregates to scheduleHeavyLoads() (see refreshLibrary).
    if ((this.state.stats?.tracks ?? 0) <= AeroStore.LARGE_LIBRARY_TRACKS) await this.loadPersonalization();
  }

  refreshLibrarySoon = () => {
    if (this.refreshTimer) window.clearTimeout(this.refreshTimer);
    this.refreshTimer = window.setTimeout(() => { this.refreshTimer = null; void this.refreshLibrary(); }, 160);
  };

  async refreshLibrary() {
    const caps = this.state.caps; if (!caps) return;
    const reqs: Promise<any>[] = [
      this.rpc('library.getStats'), this.rpc('playlist.list'), this.rpc('favorites.list', { limit: 500 }), this.rpc('history.list', { limit: 24 }),
      this.rpc('library.listTracks', { limit: 500, sort: 'dateAdded', order: 'desc' }),
    ];
    const res = await Promise.allSettled(reqs);
    const val = (i: number, f: any) => res[i].status === 'fulfilled' ? res[i].value : f;
    const stats = val(0, null) as LibraryStats | null;
    this.set({
      stats,
      playlists: (val(1, { items: [] }).items || []) as Playlist[],
      favorites: (val(2, { items: [] }).items || []) as Track[],
      history: (val(3, { items: [] }).items || []) as HistoryEntry[],
      samples: (val(4, { items: [] }).items || []) as Track[],
    });
    if (stats && stats.tracks > AeroStore.LARGE_LIBRARY_TRACKS) this.scheduleHeavyLoads(2200);
    else await this.loadCatalogHeavy();
    if (stats?.tracks === 0 && this.state.roots.length === 0) void this.loadRoots();
  }

  /** Albums + artists: on a 50k library these aggregates cost ~1.5 s each on the single-threaded daemon, so they are isolated from the interactive path. */
  private async loadCatalogHeavy() {
    const res = await Promise.allSettled([this.rpc('library.listAlbums', { limit: 500 }), this.rpc('library.listArtists', { limit: 1000 })]);
    const out: Partial<AeroState> = {};
    if (res[0].status === 'fulfilled') out.albums = (res[0].value?.items || []) as Album[];
    if (res[1].status === 'fulfilled') out.artists = (res[1].value?.items || []) as Artist[];
    if (Object.keys(out).length) this.set(out);
  }
  /** Adaptive hydration: only start expensive aggregates after the user has been idle for a while and the search overlay is closed. Any interaction pushes the idle window forward. */
  private scheduleHeavyLoads(delay = 2200) {
    if (this.heavyTimer != null) return;
    const run = async () => {
      this.heavyTimer = null;
      if (!this.transport || !this.state.caps) return;
      if (this.state.ui.search.open || this.state.ui.queueOpen || performance.now() - this.lastInteractiveAt < 1200) { this.scheduleHeavyLoads(650); return; }
      await this.loadCatalogHeavy();
      if (this.state.caps?.personalization && !this.state.themes.length) await this.loadPersonalization();
      // A new library revision may have arrived while hydrating; refresh once more after another quiet window.
      if (this.state.ui.search.open) this.scheduleHeavyLoads(650);
    };
    this.heavyTimer = window.setTimeout(() => { void run(); }, delay);
  }

  async loadDsp() {
    const c = this.state.caps; if (!c) return;
    if (c.dsp || c.playback?.equalizer || c.audio?.dspHooks?.includes('equalizer')) {
      const res = await Promise.allSettled([this.rpc('equalizer.getState'), this.rpc('replayGain.getConfig'), this.rpc('playback.getTransition'), this.rpc('sleep.getState')]);
      const out: Partial<AeroState> = {};
      if (res[0].status === 'fulfilled') out.eq = res[0].value; if (res[1].status === 'fulfilled') out.rg = res[1].value;
      if (res[2].status === 'fulfilled') out.transition = res[2].value; if (res[3].status === 'fulfilled') out.sleep = res[3].value;
      this.set(out);
    }
  }

  async loadSources() {
    const c = this.state.caps; if (!c?.online?.aggregateSearch && !c?.online?.remoteAdapters) return;
    try {
      const [cat, cfg, acc] = await Promise.all([this.rpc('sources.catalog'), this.rpc('sources.config.get'), this.rpc('sources.listAccounts')]);
      const out: Partial<AeroState> = { sources: cat.items || [], sourceConfig: cfg, accounts: acc.items || [] };
      const extra = await Promise.allSettled([this.rpc('search.cache.stats'), this.rpc('remote.cache.stats'), this.rpc('sources.activity', { limit: 80 })]);
      if (extra[0].status === 'fulfilled') out.searchCache = extra[0].value; if (extra[1].status === 'fulfilled') out.remoteCache = extra[1].value;
      if (extra[2].status === 'fulfilled') out.activity = extra[2].value.items || [];
      this.set(out);
    } catch { /* capability may be advertised but source hub unavailable: UI shows honest empty state */ }
  }

  async loadRoots() {
    try {
      const [roots, status] = await Promise.all([this.rpc('library.listRoots'), this.rpc('library.scanStatus')]);
      const scan: ScanUi = { ...this.state.scan, running: !!status.running, jobId: status.jobId ?? this.state.scan.jobId, summary: status.lastSummary ?? this.state.scan.summary };
      if (status.running && status.progress) Object.assign(scan, status.progress);
      this.set({ roots: roots.items || [], scan });
    } catch { /* ignore */ }
  }

  async loadSearchAux() {
    const c = this.state.caps; if (!c?.search) return;
    const res = await Promise.allSettled([this.rpc('search.stats'), this.rpc('search.history', { limit: 20 }), this.rpc('search.saved.list')]);
    const out: Partial<AeroState> = {};
    if (res[0].status === 'fulfilled') out.searchStats = res[0].value;
    if (res[1].status === 'fulfilled') out.searchHistory = res[1].value.items || [];
    if (res[2].status === 'fulfilled') out.savedSearches = res[2].value.items || [];
    this.set(out);
  }

  async loadPersonalization() {
    const c = this.state.caps; if (!c?.personalization) return;
    const res = await Promise.allSettled([this.rpc('personalize.getConfig'), this.rpc('personalize.themes'), this.rpc('stats.getListening')]);
    const out: Partial<AeroState> = {};
    if (res[0].status === 'fulfilled') out.personalization = res[0].value;
    if (res[1].status === 'fulfilled') out.themes = res[1].value.items || [];
    if (res[2].status === 'fulfilled') out.listening = res[2].value;
    this.set(out);
  }

  // ------------------------------------------------------------------ events
  private onEvent(ev: AeroEvent) {
    const d = ev.data || {};
    switch (ev.event) {
      case 'state.changed': {
        const prev = this.state.app; const next = d as AppState;
        this.set({ app: next });
        if (!prev || JSON.stringify(prev.settings.ui) !== JSON.stringify(next.settings.ui)) applyTheme(next.settings.ui);
        const pb = next.playback;
        if (!prev || prev.playback.trackId !== pb.trackId || prev.playback.status !== pb.status || prev.playback.durationMs !== pb.durationMs || pb.status !== 'playing' || Math.abs(pb.positionMs - progressSignal.value.positionMs) > 1200) {
          progressSignal.set({ trackId: pb.trackId || undefined, positionMs: pb.positionMs, durationMs: pb.durationMs, at: performance.now(), playing: pb.status === 'playing' });
        }
        if (prev?.playback.muted !== pb.muted) emitBus('mute', pb.muted);
        if (next.settings.ui.theme === 'system') applyTheme(next.settings.ui);
        break;
      }
      case 'playback.progress':
        progressSignal.set({ trackId: d.trackId, positionMs: d.positionMs, durationMs: d.durationMs, at: performance.now(), playing: true });
        break;
      case 'playback.sleep': this.set({ sleep: d as SleepState }); break;
      case 'playback.error': {
        const copy = errorCopy({ code: d.code, message: d.message });
        this.toast({ kind: 'error', title: copy.title, body: d.message ? `${d.message}${d.autoSkipped ? '（已自动跳到下一首）' : ''}` : copy.body });
        break;
      }
      case 'remote.playbackError': {
        const copy = errorCopy({ code: d.code, message: d.message });
        this.toast({ kind: 'error', title: `在线播放中断 · ${copy.title}`, body: d.message });
        break;
      }
      case 'scan.progress':
        this.set({ scan: { ...this.state.scan, running: true, ...d } });
        break;
      case 'scan.completed': {
        const s = d;
        this.set({ scan: { running: false, summary: s, jobId: s.jobId } });
        const failed = s.failed ? `，${s.failed} 个文件未通过` : '';
        this.toast({ kind: s.state === 'completed' ? 'success' : 'warn', title: s.state === 'completed' ? `扫描完成 · 新增 ${s.added ?? 0} 首` : s.state === 'cancelled' ? '扫描已取消' : '扫描没有完成', body: s.state === 'completed' ? `共检查 ${s.totalFiles ?? 0} 个文件，更新 ${s.updated ?? 0}，未变化 ${s.unchanged ?? 0}${failed}。` : (s.error || '已保留此前扫描到的曲目。') });
        this.refreshLibrarySoon(); void this.loadRoots(); void this.loadSearchAux();
        break;
      }
      case 'library.changed': this.refreshLibrarySoon(); break;
      case 'notice': if (d.message) this.toast({ kind: d.level === 'error' ? 'error' : 'info', title: String(d.message) }); break;
      case 'remote.playbackEnded': this.refreshLibrarySoon(); break;
      case 'playback.transition': this.toast({ kind: 'info', title: d.mode === 'off' ? '已按清晰边界切换到下一首' : `无缝过渡 · ${d.mode === 'crossfade' ? '交叉淡化' : 'Gapless'}` , body: d.fallbackReason || undefined, duration: 2200 }); break;
      default:
        if (ev.event.startsWith('search.remote.')) { searchEventSignal.set({ event: ev.event, data: d }); emitBus('search.remote', { event: ev.event, data: d }); }
    }
  }

  // ------------------------------------------------------------------ UI
  toast(input: string | Partial<Toast> & { title: string }): string {
    const t: Toast = typeof input === 'string' ? { id: uid('t'), kind: 'info', title: input, duration: 4200 } : { id: uid('t'), kind: 'info', duration: 4500, ...input };
    const toasts = [...this.state.ui.toasts.slice(-3), t];
    this.patchUi({ toasts });
    if (t.duration > 0) window.setTimeout(() => this.dismissToast(t.id), t.duration);
    return t.id;
  }
  dismissToast(id: string) { this.patchUi({ toasts: this.state.ui.toasts.filter((t) => t.id !== id) }); }
  reportError(e: any, prefix?: string) {
    const c = errorCopy(e);
    this.toast({ kind: 'error', title: prefix ? `${prefix} · ${c.title}` : c.title, body: [c.body, c.hint].filter(Boolean).join(' ') });
  }
  confirm(opts: Omit<ConfirmRequest, 'resolve'>): Promise<boolean> {
    return new Promise((resolve) => this.patchUi({ confirm: { ...opts, resolve: (v) => { this.patchUi({ confirm: null }); resolve(v); } } }));
  }
  prompt(opts: Omit<PromptRequest, 'resolve'>): Promise<string | null> {
    return new Promise((resolve) => this.patchUi({ prompt: { ...opts, resolve: (v) => { this.patchUi({ prompt: null }); resolve(v); } } }));
  }

  navigate(to: string, opts: { replace?: boolean } = {}) {
    const params = new URLSearchParams(window.location.search);
    if (params.get('runtime') === 'device') { const u = new URL(to, window.location.origin); if (!u.searchParams.has('runtime')) { u.searchParams.set('runtime', 'device'); to = u.pathname + u.search; } }
    if (opts.replace) history.replaceState({}, '', to); else history.pushState({}, '', to);
    const route = parseRoute();
    const ui = this.state.ui;
    this.searchOpenerEl = null;
    this.set({ route, ui: { ...ui, search: { ...ui.search, open: false }, queueOpen: false, sceneOpen: false } });
    const main = document.getElementById('main-scroll'); if (main) main.scrollTop = 0;
  }
  back(fallback = '/') { if (history.length > 1) history.back(); else this.navigate(fallback); }
  openSearch(initialQuery = '') {
    if (this.state.ui.search.open) { this.patchUi({ search: { open: true, initialQuery, focusTick: this.state.ui.search.focusTick + 1 } }); return; }
    this.searchOpenerEl = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    history.pushState({ ...(history.state || {}), aeroOverlay: 'search' }, '', location.href);
    this.patchUi({ search: { open: true, initialQuery, focusTick: Date.now() }, queueOpen: false, sceneOpen: false });
  }
  closeSearch(opts: { restoreFocus?: boolean } = {}) {
    const wasOpen = this.state.ui.search.open;
    const opener = this.searchOpenerEl;
    if (opts.restoreFocus === false) this.searchOpenerEl = null;
    this.patchUi({ search: { ...this.state.ui.search, open: false } });
    if (wasOpen && history.state?.aeroOverlay === 'search') history.back();
    if (wasOpen && opts.restoreFocus !== false && opener && opener.isConnected) {
      this.searchOpenerEl = null;
      window.setTimeout(() => { if (opener.isConnected) opener.focus(); }, 20);
    } else {
      this.searchOpenerEl = null;
    }
  }
  toggleQueue(force?: boolean) { const open = force ?? !this.state.ui.queueOpen; this.patchUi({ queueOpen: open, ...(open ? { sceneOpen: false } : {}) }); }
  toggleScenes(force?: boolean) { const open = force ?? !this.state.ui.sceneOpen; this.patchUi({ sceneOpen: open, ...(open ? { queueOpen: false, search: { ...this.state.ui.search, open: false } } : {}) }); }
  toggleSidebar() { this.patchUi({ sidebarCollapsed: !this.state.ui.sidebarCollapsed }); }
  setOnboarding(dismissed: boolean) { try { if (dismissed) localStorage.setItem('aero.onboarding.done.v1', '1'); else localStorage.removeItem('aero.onboarding.done.v1'); } catch { /* optional */ } this.patchUi({ onboardingDismissed: dismissed }); }

  async importDeviceFiles(files: File[]) {
    const core: any = this.deviceRT; if (!core?.importFiles) { this.toast({ kind: 'warn', title: '只有设备离线模式可以导入本机文件' }); return null; }
    try { const r = await core.importFiles(files); if (r) { this.toast({ kind: r.failed && !r.added && !r.updated ? 'warn' : 'success', title: r.failed && !r.added && !r.updated ? '没有导入成功的音频' : `本机音乐已导入 · 新增 ${r.added} 首${r.updated ? `，更新 ${r.updated} 首` : ''}`, body: r.failed ? `${r.failed} 个文件无法解析，已保留原文件并跳过。` : '文件副本与封面保存在此设备的应用私有存储，离线也能搜索和播放。', duration: 3500 }); await this.refreshLibrary(); await this.loadRoots(); } return r; } catch (e) { this.reportError(e, '导入本机音乐'); return null; }
  }

  // ------------------------------------------------------------------ theme/settings
  async setTheme(patch: { mode?: 'light' | 'dark' | 'system'; accent?: string; reduceMotion?: boolean }) {
    const cur = this.state.app?.settings.ui; if (!cur) return;
    try {
      const ui = await this.rpc('ui.setTheme', { mode: patch.mode ?? cur.theme, accent: patch.accent ?? cur.accent, reduceMotion: patch.reduceMotion ?? cur.reduceMotion });
      const app = this.state.app!; const next = { ...app, settings: { ...app.settings, ui: { ...app.settings.ui, ...ui } } };
      applyTheme(next.settings.ui); this.set({ app: next });
      if (ui.theme === 'system') void this.rpc('settings.update', { patch: { ui: { theme: 'system' } } });
    } catch (e) { this.reportError(e, '保存外观设置'); }
  }
  async updateSettings(patch: Record<string, any>) {
    try {
      const settings = await this.rpc('settings.update', { patch });
      const app = this.state.app!; const next = { ...app, settings }; applyTheme(settings.ui); this.set({ app: next }); this.toast({ kind: 'success', title: '设置已保存', duration: 2200 });
      return settings;
    } catch (e) { this.reportError(e, '保存设置'); return null; }
  }

  // ------------------------------------------------------------------ library / scan
  async addRoot(path: string, opts: { scan?: boolean; silent?: boolean } = {}) {
    const p = path.trim(); if (!p) return null;
    try {
      const folder = await this.rpc<Folder>('library.addRoot', { path: p });
      await this.loadRoots(); if (!opts.silent) this.toast({ kind: 'success', title: '已授权音乐目录', body: folder.path, duration: 2800 });
      if (opts.scan !== false) await this.startScan({ full: false });
      return folder;
    } catch (e) { if (!opts.silent) this.reportError(e, '添加音乐目录'); throw e; }
  }
  async startScan(opts: { full?: boolean; roots?: string[] } = {}) {
    try {
      const r = await this.rpc('library.scan', { full: !!opts.full, ...(opts.roots?.length ? { roots: opts.roots } : {}) });
      this.set({ scan: { ...this.state.scan, running: true, jobId: r.jobId, phase: 'discovering', scanned: 0, added: 0, updated: 0 } });
      return r as { jobId: string };
    } catch (e) { this.reportError(e, '开始扫描'); return null; }
  }
  async cancelScan() { try { await this.rpc('library.cancelScan'); this.toast({ title: '正在停止扫描…', duration: 2200 }); } catch (e) { this.reportError(e); } }
  async removeRoot(folderId: string) {
    const ok = await this.confirm({ title: '移除这个音乐目录？', body: '只撤销 Aero 对该目录的访问，不会删除磁盘上的任何音乐文件。相关曲目会保留为离线状态。', confirmLabel: '移除目录', danger: true });
    if (!ok) return;
    try { await this.rpc('library.removeRoot', { folderId }); await this.loadRoots(); this.refreshLibrarySoon(); this.toast({ kind: 'success', title: '已移除目录，原文件未受影响' }); } catch (e) { this.reportError(e); }
  }
  async rebuildIndex(quiet = false) {
    try { const r = await this.rpc('library.rebuildIndex'); await this.loadSearchAux(); if (!quiet) this.toast({ kind: 'success', title: '搜索索引已重建', body: `${r.docs} 个文档 · ${Math.round(r.tookMs)} ms` }); return r; } catch (e) { if (!quiet) this.reportError(e); return null; }
  }
  async toggleFavorite(trackId: string) {
    try {
      const r = await this.rpc<{ trackId: string; favorite: boolean }>('favorites.toggle', { trackId });
      const patchTrack = (t: Track) => t.id === trackId ? { ...t, favorite: r.favorite } : t;
      const samples = this.state.samples.map(patchTrack);
      const favorites = r.favorite ? [...this.state.favorites.filter((t) => t.id !== trackId), ...samples.filter((t) => t.id === trackId)].slice(0, 500) : this.state.favorites.filter((t) => t.id !== trackId);
      const stats = this.state.stats ? { ...this.state.stats, favorites: Math.max(0, this.state.stats.favorites + (r.favorite ? 1 : -1)) } : null;
      this.set({ samples, favorites, stats });
      this.refreshLibrarySoon();
      return r.favorite;
    } catch (e) { this.reportError(e, '收藏'); return null; }
  }
  async setLyricsOffset(trackId: string, offsetMs: number): Promise<Lyrics | null> {
    try { return await this.rpc<Lyrics>('library.setLyricsOffset', { trackId, offsetMs }); } catch (e) { this.reportError(e, '保存歌词偏移'); return null; }
  }
  async playlistMutated(rebuild = true) { if (rebuild) await this.rebuildIndex(true); await this.refreshLibrary(); }
  async createPlaylist(name: string, description = '') {
    try { const p = await this.rpc<Playlist>('playlist.create', { name, description }); await this.playlistMutated(); this.toast({ kind: 'success', title: '歌单已创建', body: `「${p.name}」` }); return p; } catch (e) { this.reportError(e, '创建歌单'); return null; }
  }
  async renamePlaylist(id: string, name: string) { try { await this.rpc('playlist.rename', { playlistId: id, name }); await this.playlistMutated(); this.toast({ kind: 'success', title: '歌单已改名', duration: 2200 }); return true; } catch (e) { this.reportError(e, '重命名歌单'); return false; } }
  async deletePlaylist(id: string, name: string) {
    const ok = await this.confirm({ title: `删除歌单「${name}」？`, body: '只删除歌单及其中的排列，不会删除曲目、收藏或磁盘上的任何音频文件。此操作无法撤销。', confirmLabel: '删除歌单', danger: true }); if (!ok) return false;
    try { await this.rpc('playlist.delete', { playlistId: id }); await this.playlistMutated(); this.toast({ kind: 'success', title: '歌单已删除，音乐文件保持不变' }); return true; } catch (e) { this.reportError(e, '删除歌单'); return false; }
  }
  async addToPlaylist(playlistId: string, trackIds: string[]) { try { const p = await this.rpc('playlist.addTracks', { playlistId, trackIds }); await this.refreshLibrary(); this.toast({ kind: 'success', title: `已加入歌单 · 现在共 ${p.trackCount} 首`, duration: 2400 }); return true; } catch (e) { this.reportError(e, '加入歌单'); return false; } }

  // ------------------------------------------------------------------ playback / queue
  private async pb(method: string, params: Record<string, any> = {}, okTitle?: string): Promise<PlaybackState | null> {
    try {
      const r = await this.rpc<PlaybackState>(method, params);
      if (okTitle) this.toast({ kind: 'success', title: okTitle, duration: 2000 });
      return r;
    } catch (e) { this.reportError(e); return null; }
  }
  playTrack(trackOrId: Track | string, contextIds?: string[]): Promise<PlaybackState | null> {
    const id = typeof trackOrId === 'string' ? trackOrId : trackOrId.id;
    const ids = contextIds?.length ? contextIds : [id]; const idx = Math.max(0, ids.indexOf(id));
    return this.pb('playback.play', { trackIds: ids, startIndex: idx });
  }
  playIds(ids: string[], startIndex = 0) { if (!ids.length) { this.toast({ title: '这里还没有可播放的曲目' }); return Promise.resolve(null); } return this.pb('playback.play', { trackIds: ids, startIndex }); }
  togglePlayback() { return this.pb('playback.toggle'); }
  pause() { return this.pb('playback.pause'); }
  resume() { return this.pb('playback.resume'); }
  stopPlayback() { return this.pb('playback.stop'); }
  nextTrack() { return this.pb('playback.next'); }
  prevTrack() { return this.pb('playback.prev', { restartIfLate: true }); }
  seek(positionMs: number) { return this.pb('playback.seek', { positionMs: Math.max(0, Math.round(positionMs)) }); }
  async setVolume(volume: number) { try { await this.rpc('playback.setVolume', { volume: Math.max(0, Math.min(1, volume)) }); } catch (e) { /* transient drag error: do not spam */ } }
  async setMuted(muted: boolean) { try { await this.rpc('playback.setMuted', { muted }); } catch (e) { this.reportError(e); } }
  async setMode(mode: string) { try { await this.rpc('playback.setMode', { mode }); } catch (e) { this.reportError(e); } }
  async cycleMode() { const m = this.state.app?.playback.mode || 'sequential'; const order = ['sequential', 'repeatAll', 'repeatOne', 'shuffle']; const next = order[(order.indexOf(m) + 1) % order.length]; await this.setMode(next); const label: Record<string, string> = { sequential: '顺序播放', repeatAll: '列表循环', repeatOne: '单曲循环', shuffle: '随机播放' }; if (this.state.app) this.toast({ title: `播放模式 · ${label[next]}`, duration: 1700 }); }
  async remotePlay(track: any) {
    if (!track?.playable) { this.toast({ title: '这首暂时没有可用的音频流' }); return null; }
    this.patchUi({ remoteBusyId: track.id });
    try {
      const r = await this.rpc<PlaybackState>('remote.play', { track });
      if (this.state.app) this.set({ app: { ...this.state.app, playback: r }, ui: { ...this.state.ui, remoteTrack: track } });
      progressSignal.set({ trackId: r.trackId || undefined, positionMs: r.positionMs || 0, durationMs: r.durationMs || 0, at: performance.now(), playing: r.status === 'playing' });
      this.toast({ kind: 'success', title: r.remote?.preview ? '在线预览已开始 · 约 30 秒' : '在线曲目已开始播放', body: `${r.remote?.title || track.title}${r.transfer?.cached ? ' · 使用本地缓存' : ''}`, duration: 2600 });
      return r;
    } catch (e) { const se: any = (e as any)?.details?.sourceError; if (se?.code === 'session_expired') void this.loadSources(); this.reportError(e, '在线播放'); return null; } finally { this.patchUi({ remoteBusyId: null }); }
  }
  private patchQueue(q: QueueView) { if (!this.state.app) return; const app = this.state.app; this.set({ app: { ...app, queue: q, playback: { ...app.playback, mode: q.mode } } }); }
  private async q(method: string, params: Record<string, any> = {}): Promise<QueueView | null> { try { const r = await this.rpc<QueueView>(method, params); this.patchQueue(r); return r; } catch (e) { this.reportError(e); return null; } }
  addToQueue(trackIds: string[]) { return this.q('queue.add', { trackIds }).then((r) => { if (r) this.toast({ kind: 'success', title: '已加入“稍后播放”', duration: 1800 }); return r; }); }
  playNext(trackIds: string[]) { return this.q('queue.playNext', { trackIds }).then((r) => { if (r) this.toast({ kind: 'success', title: '已插播到下一首', duration: 1800 }); return r; }); }
  removeQueueItem(index: number) { return this.q('queue.remove', { index }); }
  moveQueueItem(from: number, to: number) { if (from === to) return Promise.resolve(this.state.app?.queue || null); return this.q('queue.move', { from, to }); }
  async clearQueue() {
    const ok = await this.confirm({ title: '清空播放队列？', body: '当前播放会停止。清空后可用“撤销”恢复整条队列。', confirmLabel: '清空队列', danger: true }); if (!ok) return;
    const r = await this.q('queue.clear'); if (r) this.toast({ title: '队列已清空', body: '曲库中的歌曲不受影响。', actionLabel: '撤销', actionRun: () => { void this.undoQueue(); }, duration: 6500 });
  }
  async undoQueue() { const r = await this.q('queue.undo'); if (r) this.toast({ kind: 'success', title: '已恢复上一步队列操作', duration: 2000 }); }
  jumpQueue(index: number) { return this.q('queue.jump', { index }); }

  // ------------------------------------------------------------------ DSP
  async eqCall(method: string, params: Record<string, any> = {}): Promise<EqualizerState | null> {
    try { const r = await this.rpc<EqualizerState>(`equalizer.${method}`, params); this.set({ eq: r }); return r; } catch (e) { this.reportError(e, '均衡器'); return null; }
  }
  async rgCall(patch: Record<string, any>) { try { const r = await this.rpc<ReplayGainConfig>('replayGain.setConfig', { patch }); this.set({ rg: r }); return r; } catch (e) { this.reportError(e, 'ReplayGain'); return null; } }
  async transitionCall(patch: Record<string, any>) { try { const r = await this.rpc<TransitionConfig>('playback.setTransition', patch); this.set({ transition: r }); return r; } catch (e) { this.reportError(e, '播放过渡'); return null; } }
  async sleepCall(method: 'set' | 'cancel', params: Record<string, any> = {}) { try { const r = await this.rpc<SleepState>(`sleep.${method}`, params); this.set({ sleep: r }); return r; } catch (e) { this.reportError(e, '睡眠定时'); return null; } }
  async spectrumCall(enabled: boolean) { try { return await this.rpc('spectrum.setEnabled', { enabled }); } catch { return null; } }
  async getSpectrum() { try { return await this.rpc('spectrum.get'); } catch { return null; } }

  // ------------------------------------------------------------------ sources / data
  async setOnlineEnabled(enabled: boolean) {
    try { const cfg = await this.rpc<SourceConfig>('sources.config.set', { onlineEnabled: enabled }); this.set({ sourceConfig: cfg }); await this.loadSources(); this.toast({ kind: 'success', title: enabled ? '已恢复在线来源' : '已切换到纯离线模式', body: enabled ? '本地音乐始终可用；联网请求将重新按配置发出。' : '所有外发路径即刻阻止，本地曲库与播放完全不受影响。', duration: 3200 }); return cfg; } catch (e) { this.reportError(e); return null; }
  }
  async refreshSources() { await this.loadSources(); }
}

export const store = new AeroStore();
export const rpc = <T = any>(method: string, params: Record<string, any> = {}) => store.rpc<T>(method, params);
export function useAero(): AeroState {
  return useSyncExternalStore(store.subscribe, store.getSnapshot, store.getSnapshot);
}
