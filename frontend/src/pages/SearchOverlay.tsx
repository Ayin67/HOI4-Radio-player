import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { store, useAero } from '../lib/store';
import { onBus } from '../lib/bus';
import { cx, fmtTime, errorCopy, escapeRegExp, clamp } from '../lib/format';
import { Cover, RemoteCover } from '../components/Cover';
import { Icon, type IconName } from '../components/Icon';
import type { AggregateResponse, RemoteTrack, SearchHit, SearchResponse, SourceError, Track } from '../lib/types';

type KindFilter = 'all' | 'track' | 'artist' | 'album' | 'playlist' | 'genre';
interface RemoteSourceState { status: 'pending' | 'ok' | 'error' | 'cancelled'; items: RemoteTrack[]; error?: SourceError; fromCache?: boolean; tookMs?: number; upstreamMs?: number; returned?: number; rawReturned?: number; duplicatesSuppressed?: number; cachedAtMs?: number }
interface RemoteUi { requestId?: string; query: string; pending: string[]; skipped: { sourceId: string; reason: string }[]; sources: Record<string, RemoteSourceState>; order: string[]; merged: RemoteTrack[] | null; done: boolean; tookMs?: number; cancelled?: boolean }
const EMPTY_REMOTE: RemoteUi = { query: '', pending: [], skipped: [], sources: {}, order: [], merged: null, done: false };
interface Command { id: string; label: string; hint: string; icon: IconName; keys: string; run: () => void | Promise<void> }
type NavEntry = { type: 'hit'; hit: SearchHit } | { type: 'remote'; track: RemoteTrack } | { type: 'cmd'; cmd: Command };
const KIND_LABEL: Record<string, string> = { track: '歌曲', artist: '艺人', album: '专辑', genre: '流派', playlist: '歌单', radio: '电台', folder: '文件夹', lyrics: '歌词' };
const KIND_ICON: Record<string, IconName> = { track: 'record', artist: 'user', album: 'disc', genre: 'layers', playlist: 'playlist', radio: 'radio', folder: 'folder', lyrics: 'mic' };
const SKIP_COPY: Record<string, string> = { offline_mode: '纯离线模式，不调度', auth_required: '未登录，已跳过', session_expired: '会话过期，请重新登录', search_unsupported: '该来源不支持搜索', unknown_source: '未知来源', timeout: '超时' };
const SKIP_SHORT: Record<string, string> = { offline_mode: '离线', auth_required: '未登录', session_expired: '已过期', search_unsupported: '不支持', unknown_source: '未知', timeout: '超时' };

function Highlight({ text, ranges }: { text: string; ranges?: { start: number; end: number }[] }) {
  if (!ranges?.length) return <>{text}</>;
  const sorted = [...ranges].filter((r) => r.end > r.start && r.start >= 0).sort((a, b) => a.start - b.start); const out: React.ReactNode[] = []; let pos = 0;
  sorted.forEach((r, i) => { if (r.start > pos) out.push(<span key={`t${i}`}>{text.slice(pos, r.start)}</span>); out.push(<mark key={`m${i}`}>{text.slice(r.start, r.end)}</mark>); pos = Math.max(pos, r.end); });
  if (pos < text.length) out.push(<span key="tail">{text.slice(pos)}</span>);
  return <>{out}</>;
}
function matchedLabel(hit: SearchHit): string | null {
  if (hit.fuzzy) return '容错匹配'; const m = hit.matchedBy || ''; if (m.includes('Pinyin')) return '拼音匹配'; if (m.includes('Initials')) return '首字母'; if (m === 'lyrics') return '歌词命中'; return null;
}
function highlightQuery(text: string, q: string) { const raw = q.trim(); if (!raw) return []; const re = new RegExp(escapeRegExp(raw), 'gi'); const out: { start: number; end: number }[] = []; let m: RegExpExecArray | null; while ((m = re.exec(text)) && out.length < 6) { out.push({ start: m.index, end: m.index + m[0].length }); if (m.index === re.lastIndex) re.lastIndex++; } return out; }

export function SearchOverlay() {
  const s = useAero(); const open = s.ui.search.open; const inputRef = useRef<HTMLInputElement>(null); const listRef = useRef<HTMLDivElement>(null); const rowRefs = useRef(new Map<number, HTMLDivElement>());
  const [query, setQuery] = useState(''); const [mode, setMode] = useState<'all' | 'local' | 'online'>('all'); const [kind, setKind] = useState<KindFilter>('all');
  const [local, setLocal] = useState<SearchResponse | null>(null); const [localLoading, setLocalLoading] = useState(false); const [localError, setLocalError] = useState<any>(null);
  const [remote, setRemote] = useState<RemoteUi>(EMPTY_REMOTE); const [selected, setSelected] = useState(-1); const [remoteBusyId, setRemoteBusyId] = useState<string | null>(null); const [kindNote, setKindNote] = useState<string | null>(null);
  const composingRef = useRef(false); const tokenRef = useRef(0); const remoteTimer = useRef<number | null>(null); const activeRef = useRef<{ token: number; requestId?: string; done: boolean }>({ token: 0, done: true }); const earlyRef = useRef(new Map<string, { event: string; data: any }[]>());
  const onlineAvailable = !!s.caps?.online?.aggregateSearch; const effectiveOnline = !!s.sourceConfig?.effectiveOnline && onlineAvailable;
  const trimmed = query.trim(); const commandMode = /^[>＞]/.test(trimmed); const commandText = trimmed.replace(/^[>＞]\s*/, '');

  const cancelActive = useCallback(() => { const a = activeRef.current; if (a.requestId && !a.done) { store.rpc('search.aggregate.cancel', { requestId: a.requestId }).catch(() => {}); } activeRef.current = { token: a.token, requestId: undefined, done: true }; if (remoteTimer.current) { window.clearTimeout(remoteTimer.current); remoteTimer.current = null; } }, []);

  const applyRemoteEvent = useCallback((event: string, d: any) => {
    setRemote((prev) => {
      if (prev.requestId !== d.requestId) return prev;
      if (event === 'search.remote.results') {
        const src: RemoteSourceState = { status: 'ok', items: d.items || [], fromCache: !!d.fromCache, tookMs: d.tookMs, upstreamMs: d.upstreamMs, returned: d.returned, rawReturned: d.rawReturned, duplicatesSuppressed: d.duplicatesSuppressed, cachedAtMs: d.cachedAtMs };
        return { ...prev, pending: prev.pending.filter((x) => x !== d.sourceId), sources: { ...prev.sources, [d.sourceId]: src }, order: prev.order.includes(d.sourceId) ? prev.order : [...prev.order, d.sourceId] };
      }
      if (event === 'search.remote.error') { return { ...prev, pending: prev.pending.filter((x) => x !== d.sourceId), sources: { ...prev.sources, [d.sourceId]: { status: d.error?.code === 'cancelled' ? 'cancelled' : 'error', items: prev.sources[d.sourceId]?.items || [], error: d.error, tookMs: d.tookMs } }, order: prev.order.includes(d.sourceId) ? prev.order : [...prev.order, d.sourceId] }; }
      if (event === 'search.remote.done') { return { ...prev, done: true, pending: [], merged: d.merged || [], tookMs: d.tookMs, cancelled: !!d.cancelled }; }
      return prev;
    });
  }, []);

  useEffect(() => { const off = onBus('search.remote', (ev: { event: string; data: any }) => {
    const d = ev.data || {}; const rid = d.requestId; if (!rid) return; const a = activeRef.current;
    if (!a.requestId) { const arr = earlyRef.current.get(rid) || []; arr.push(ev); earlyRef.current.set(rid, arr); return; }
    if (a.requestId !== rid) return; if (ev.event === 'search.remote.done') a.done = true; applyRemoteEvent(ev.event, d);
  }); return off; }, [applyRemoteEvent]);

  const runRemote = useCallback(async (q: string, token: number) => {
    if (!effectiveOnline || !q || /^[>＞]/.test(q)) return;
    const act = activeRef.current; if (act.token !== token) return;
    // Marks this token as owning a live remote request; the requestId is filled on response.
    try {
      const res = await store.rpc<AggregateResponse>('search.aggregate', { query: q, limit: 20, remoteLimit: 8 });
      if (tokenRef.current !== token) { if (res.requestId) store.rpc('search.aggregate.cancel', { requestId: res.requestId }).catch(() => {}); return; }
      const a = activeRef.current; a.requestId = res.requestId;
      if (res.local) {
        setLocal((prev) => prev ?? res.local);
        setLocalLoading(false);
      }
      const sources: Record<string, RemoteSourceState> = {}; for (const id of res.pending) sources[id] = { status: 'pending', items: [] };
      for (const sk of res.skipped || []) sources[sk.sourceId] = { status: 'error', items: [], error: { code: sk.reason, message: SKIP_COPY[sk.reason] || sk.reason, retryable: false } };
      const init: RemoteUi = { requestId: res.requestId, query: res.query, pending: [...(res.pending || [])], skipped: res.skipped || [], sources, order: [], merged: null, done: false };
      setRemote(init);
      if (!res.pending?.length && !res.remoteEnabled) { activeRef.current.done = true; setRemote((p) => ({ ...p, done: true, merged: [] })); }
      const early = earlyRef.current.get(res.requestId) || []; earlyRef.current.delete(res.requestId);
      for (const ev of early) { if (ev.event === 'search.remote.done') a.done = true; applyRemoteEvent(ev.event, ev.data); }
    } catch (e: any) {
      if (tokenRef.current !== token) return; activeRef.current.done = true;
      setRemote({ ...EMPTY_REMOTE, query: q, done: true, requestId: undefined, pending: [] });
      store.reportError(e, '在线聚合搜索');
    }
  }, [effectiveOnline, applyRemoteEvent]);

  const runLocal = useCallback(async (q: string, token: number) => {
    if (!q || /^[>＞]/.test(q)) { setLocal(null); setLocalLoading(false); setLocalError(null); return; }
    setLocalLoading(true); setLocalError(null);
    try { const r = await store.rpc<SearchResponse>('search.query', { query: q, limit: 80 }); if (tokenRef.current === token) { setLocal(r); setLocalLoading(false); } } catch (e) { if (tokenRef.current === token) { setLocalError(e); setLocalLoading(false); } }
  }, []);

  const runFor = useCallback((raw: string) => {
    const token = ++tokenRef.current; cancelActive(); activeRef.current = { token, done: !effectiveOnline }; earlyRef.current.clear();
    setLocal(null); setLocalError(null); setLocalLoading(false); setRemote({ ...EMPTY_REMOTE, query: raw.trim(), done: true }); setSelected(-1); setKind('all'); setKindNote(null); setRemoteBusyId(null);
    const q = raw.trim(); if (!q || /^[>＞]/.test(q)) return;
    setRemote({ ...EMPTY_REMOTE, query: q, done: false }); activeRef.current.done = false;
    void runLocal(q, token);
    if (effectiveOnline) { remoteTimer.current = window.setTimeout(() => { remoteTimer.current = null; void runRemote(q, token); }, 170); }
  }, [cancelActive, effectiveOnline, runLocal, runRemote]);

  useEffect(() => {
    if (!open) return; const init = s.ui.search.initialQuery || ''; setQuery(init); composingRef.current = false; setMode('all'); runFor(init); void store.loadSearchAux();
    const t = window.setTimeout(() => { inputRef.current?.focus(); inputRef.current?.select?.(); }, 60);
    return () => { window.clearTimeout(t); tokenRef.current++; cancelActive(); earlyRef.current.clear(); };
  }, [open, s.ui.search.focusTick]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => { if (!open) return; if (query !== (s.ui.search.initialQuery || '') || true) { /* external saved query runs through setQueryAndRun */ } }, [open]); // eslint-disable-line

  const setQueryAndRun = (v: string) => { setQuery(v); runFor(v); inputRef.current?.focus(); };
  const onInputChange = (e: React.ChangeEvent<HTMLInputElement>) => { const v = e.target.value; setQuery(v); if (composingRef.current || (e.nativeEvent as any)?.isComposing) return; runFor(v); };
  const onCompositionStart = () => { composingRef.current = true; };
  const onCompositionEnd = (e: React.CompositionEvent<HTMLInputElement>) => { composingRef.current = false; const v = e.currentTarget.value; setQuery(v); runFor(v); };

  const commands: Command[] = useMemo(() => [
    { id: 'theme-dark', label: '切换到深空夜航主题', hint: '外观 · 夜间', icon: 'moon', keys: 'dark night 夜间 主题 theme 深空 夜航', run: () => store.setTheme({ mode: 'dark' }) },
    { id: 'theme-light', label: '切换到日间纸本主题', hint: '外观 · 日间', icon: 'sun', keys: 'light day 日间 纸本 主题 theme', run: () => store.setTheme({ mode: 'light' }) },
    { id: 'toggle', label: '播放 / 暂停', hint: 'Space', icon: 'play', keys: 'play pause toggle 播放 暂停', run: () => store.togglePlayback() },
    { id: 'next', label: '下一首', hint: '队列', icon: 'skipForward', keys: 'next 下一首 切歌', run: () => store.nextTrack() },
    { id: 'prev', label: '上一首', hint: '队列', icon: 'skipBack', keys: 'previous prev 上一首', run: () => store.prevTrack() },
    { id: 'mute', label: '静音 / 取消静音', hint: 'M', icon: 'mute', keys: 'mute 静音 声音', run: () => store.setMuted(!store.state.app?.playback.muted) },
    { id: 'roam', label: '启动曲库漫游电台', hint: '个性化 · 随机', icon: 'radio', keys: 'radio roam 漫游 电台 随机', run: async () => { await store.rpc('radio.start', { kind: 'library', limit: 80, play: true }); } },
    { id: 'eq', label: '打开均衡器与听觉设置', hint: '设置 › 听觉', icon: 'sliders', keys: 'eq equalizer 均衡器 音效 听觉 设置', run: () => store.navigate('/settings?tab=audio') },
    { id: 'sleep', label: '打开正在播放（睡眠定时）', hint: '卡西尼式谢幕', icon: 'timer', keys: 'sleep timer 睡眠 定时 谢幕', run: () => store.navigate('/now') },
    { id: 'offline', label: effectiveOnline ? '切换到纯离线模式' : '恢复在线来源', hint: '隐私 · 外发开关', icon: 'shield', keys: 'offline online 离线 在线 隐私 外发', run: async () => { await store.setOnlineEnabled(!(store.state.sourceConfig?.onlineEnabled)); } },
    { id: 'sources', label: '管理音乐来源与账号', hint: '来源', icon: 'globe', keys: 'sources accounts 来源 账号 登录', run: () => store.navigate('/sources') },
    { id: 'backup', label: '数据备份、恢复与导出', hint: '设置 › 数据', icon: 'database', keys: 'backup restore export import data 备份 恢复 导出 导入 数据', run: () => store.navigate('/settings?tab=data') },
    { id: 'newplaylist', label: '新建歌单', hint: '需要输入名称', icon: 'playlist', keys: 'new playlist create 新建 歌单', run: async () => { const name = await store.prompt({ title: '新建歌单', label: '给这本册子起个名字', placeholder: '例如：深夜通勤', confirmLabel: '创建歌单' }); if (name) await store.createPlaylist(name); } },
    { id: 'home', label: '前往首页 · 今日航报', hint: '导航', icon: 'home', keys: 'home 首页 航报', run: () => store.navigate('/') },
    { id: 'library', label: '前往曲库索引', hint: '导航', icon: 'record', keys: 'library 曲库 音乐', run: () => store.navigate('/library') },
    { id: 'radio', label: '前往轨道电台', hint: '导航', icon: 'radio', keys: 'radio 电台', run: () => store.navigate('/radio') },
    { id: 'settings', label: '打开设置', hint: '导航', icon: 'sliders', keys: 'settings 设置 外观', run: () => store.navigate('/settings') },
  ], [effectiveOnline]);
  const shownCommands = useMemo(() => { const k = commandText.toLowerCase(); return k ? commands.filter((c) => (c.label + ' ' + c.keys + ' ' + c.hint).toLowerCase().includes(k)) : commands; }, [commandText, commands]);

  const localItems = useMemo(() => (local?.items || []).filter((h) => kind === 'all' || h.kind === kind), [local, kind]);
  const remoteList: RemoteTrack[] = useMemo(() => { if (remote.merged) return remote.merged; const out: RemoteTrack[] = []; for (const sid of remote.order) for (const t of remote.sources[sid]?.items || []) out.push(t); return out; }, [remote]);
  const navigable: NavEntry[] = useMemo(() => { if (commandMode) return shownCommands.map((cmd) => ({ type: 'cmd', cmd })); const arr: NavEntry[] = []; if (mode !== 'online') for (const hit of localItems) arr.push({ type: 'hit', hit }); if (mode !== 'local' && effectiveOnline) for (const tr of remoteList) arr.push({ type: 'remote', track: tr }); return arr; }, [commandMode, shownCommands, mode, localItems, remoteList, effectiveOnline]);
  useEffect(() => { setSelected((cur) => navigable.length === 0 ? -1 : cur < 0 ? 0 : Math.min(cur, navigable.length - 1)); }, [navigable.length]);
  useEffect(() => { const el = rowRefs.current.get(selected); if (el) el.scrollIntoView({ block: 'nearest' }); }, [selected]);
  useEffect(() => { rowRefs.current.clear(); }, [query, commandMode]);

  if (!open) return null;

  const close = (restoreFocus = true) => store.closeSearch({ restoreFocus });
  const activateHit = async (hit: SearchHit) => {
    if (hit.kind === 'track' || hit.kind === 'lyrics') { const id = hit.trackId || hit.id; if (!id) return; const tr = s.samples.find((x) => x.id === id); if (tr && tr.availability !== 'available') { store.toast({ kind: 'warn', title: '这个音频文件暂时不可用', body: '可使用“整理与修复”重新定位原文件。' }); return; } const ids = localItems.filter((h) => h.kind === 'track' && h.trackId).map((h) => h.trackId!); const ix = ids.indexOf(id); const r = ix >= 0 ? await store.playIds(ids, ix) : await store.playTrack(id); if (r) close(); }
    else if (hit.kind === 'artist') { store.navigate('/library?tab=artists&artist=' + encodeURIComponent(hit.id)); }
    else if (hit.kind === 'album') { store.navigate('/library?tab=albums&album=' + encodeURIComponent(hit.id)); }
    else if (hit.kind === 'playlist') { store.navigate('/library?tab=playlists&playlist=' + encodeURIComponent(hit.id)); }
    else if (hit.kind === 'genre') { store.navigate('/library?tab=genres&genre=' + encodeURIComponent(hit.id) + '&gname=' + encodeURIComponent(hit.title)); }
    else if (hit.kind === 'folder') { store.navigate('/library?tab=folders'); }
    else if (hit.kind === 'radio') { store.navigate('/radio'); }
  };
  const activateRemote = async (tr: RemoteTrack) => { if (!tr.playable) { store.toast({ title: '这首暂时没有可用的音频流', body: '来源标记为不可播放，可以换一个版本或来源。' }); return; } if (remoteBusyId) return; setRemoteBusyId(tr.id); try { const r = await store.remotePlay(tr); if (r) close(); } finally { setRemoteBusyId(null); } };
  const activate = async (entry?: NavEntry) => { if (!entry) return; if (entry.type === 'hit') await activateHit(entry.hit); else if (entry.type === 'remote') await activateRemote(entry.track); else { const isNav = ['eq', 'sleep', 'sources', 'backup', 'home', 'library', 'radio', 'settings'].includes(entry.cmd.id); close(!isNav); try { await entry.cmd.run(); } catch (e) { store.reportError(e, entry.cmd.label); } } };
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.nativeEvent.isComposing || composingRef.current || e.keyCode === 229) return;
    if (e.key === 'ArrowDown') { e.preventDefault(); setSelected((i) => navigable.length ? (i + 1) % navigable.length : -1); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); setSelected((i) => navigable.length ? (i <= 0 ? navigable.length - 1 : i - 1) : -1); }
    else if (e.key === 'Enter') { e.preventDefault(); void activate(navigable[selected] || navigable[0]); }
    else if (e.key === 'Escape') { e.preventDefault(); close(); }
  };
  const clearQuery = () => { setQuery(''); runFor(''); inputRef.current?.focus(); };
  const toggleMode = (m: 'all' | 'local' | 'online') => setMode(m);

  const saveQuery = async () => { if (!trimmed || commandMode) return; const name = await store.prompt({ title: '保存这条查询', label: '给它起个容易记住的名字', initial: trimmed, placeholder: '例如：深夜爵士', confirmLabel: '保存查询' }); if (!name) return; try { await store.rpc('search.saved.save', { name, query: trimmed }); await store.loadSearchAux(); store.toast({ kind: 'success', title: '查询已保存', body: `下次点一下「${name}」就能再次搜索。`, duration: 2600 }); } catch (e) { store.reportError(e, '保存查询'); } };
  const removeRecent = async (q: string) => { try { await store.rpc('search.history.remove', { query: q }); await store.loadSearchAux(); } catch (e) { store.reportError(e); } };
  const clearRecent = async () => { const ok = await store.confirm({ title: '清空最近搜索？', body: '只清除搜索历史，不会影响曲库、歌词或播放记录。', confirmLabel: '清空历史' }); if (!ok) return; try { await store.rpc('search.history.clear'); await store.loadSearchAux(); } catch (e) { store.reportError(e); } };
  const deleteSaved = async (id: string) => { try { await store.rpc('search.saved.delete', { id }); await store.loadSearchAux(); } catch (e) { store.reportError(e); } };

  const localTotalShown = local ? (kind === 'all' ? local.items.length : localItems.length) : 0;
  const counts = local?.counts; const showLocal = mode !== 'online' && !commandMode; const showRemote = mode !== 'local' && effectiveOnline && !commandMode && onlineAvailable && !!trimmed;
  const remotePending = remote.pending.length > 0 || (!remote.done && !!trimmed && effectiveOnline);
  const cancelRemote = () => { const rid = remote.requestId; if (rid) { store.rpc('search.aggregate.cancel', { requestId: rid }).catch(() => {}); } };
  let navIndex = -1;

  return (
    <div className="search-overlay" role="dialog" aria-modal="true" aria-label="全域搜索">
      <div className="search-scrim" onMouseDown={(e) => { if (e.target === e.currentTarget) close(); }} />
      <section className="search-surface">
        <header className="search-head">
          <div className="search-input-row">
            <span className="search-big-ico"><Icon name={commandMode ? 'zap' : 'search'} size={25} /></span>
            <input ref={inputRef} id="aero-search-input" className="search-input" role="combobox" aria-expanded="true" aria-controls="search-results" aria-autocomplete="list" aria-activedescendant={selected >= 0 ? `search-opt-${selected}` : undefined} aria-label="搜索曲目、艺人、专辑、流派、歌单或输入命令" type="text" value={query} onChange={onInputChange} onKeyDown={onKeyDown} onCompositionStart={onCompositionStart} onCompositionEnd={onCompositionEnd} placeholder="搜索曲目、艺人、专辑、流派、歌单… 支持拼音与首字母" autoComplete="off" autoCorrect="off" spellCheck={false} maxLength={160} enterKeyHint="search" />
            {query ? <button className="search-clear" aria-label="清空搜索" onClick={clearQuery}><Icon name="x" size={17} /></button> : null}
            <button className="search-esc mono" onClick={() => close()}>ESC</button>
          </div>
          <div className="search-subbar">
            {commandMode ? <div className="search-mode-label"><Icon name="zap" size={15} /><span>命令面板</span><small className="mono">COMMAND DECK</small></div> : (
              <div className="search-modes" role="group" aria-label="搜索范围">
                {effectiveOnline ? <button className={cx('search-mode', mode === 'all' && 'is-active')} onClick={() => toggleMode('all')}><span>综合</span><small className="mono">ALL</small></button> : null}
                <button className={cx('search-mode', (mode === 'local' || !effectiveOnline) && 'is-active')} onClick={() => toggleMode('local')}><span>本地曲库</span><small className="mono">LOCAL</small></button>
                {effectiveOnline ? <button className={cx('search-mode', mode === 'online' && 'is-active')} onClick={() => toggleMode('online')}><span>在线来源</span><small className="mono">ONLINE</small></button> : null}
              </div>
            )}
            <div className="search-sub-actions">
              {trimmed && !commandMode ? <><span className="mono search-tip-inline">输入 <b>&gt;</b> 打开命令面板</span>{local && <span className="mono search-timing">{local.tookMs} ms · {local.fuzzyApplied ? '已启用容错' : local.normalizedQuery && local.normalizedQuery !== trimmed.toLowerCase() ? `规范为「${local.normalizedQuery}」` : '实时索引'}</span>}<button className="search-save" onClick={() => void saveQuery()}><Icon name="plus" size={14} />保存查询</button></> : null}
            </div>
          </div>
        </header>

        <div className="search-body" id="search-results" role="listbox" aria-label="搜索结果" ref={listRef}>
          {!trimmed ? (
            <div className="search-idle">
              <div className="search-idle-col">
                <div className="search-col-head"><span className="kicker">RECENT / 最近搜索</span>{s.searchHistory.length ? <button className="link-btn mono" onClick={() => void clearRecent()}>清空</button> : null}</div>
                {s.searchHistory.length ? <ul className="recent-list">{s.searchHistory.slice(0, 8).map((h) => <li key={h.query}><button className="recent-main" onClick={() => setQueryAndRun(h.query)}><Icon name="history" size={16} /><span>{h.query}</span><small className="mono">{h.resultCount} 条</small></button><button className="ic-btn sm" aria-label={`移除最近搜索 ${h.query}`} onClick={() => void removeRecent(h.query)}><Icon name="x" size={13} /></button></li>)}</ul> : <div className="search-idle-empty"><Icon name="history" size={24} strokeWidth={1.4} /><p>还没有搜索记录。<br />输入中文、拼音，甚至只输首字母试试。</p></div>}
              </div>
              <div className="search-idle-col search-saved-col">
                <div className="search-col-head"><span className="kicker">SAVED QUERIES / 保存的查询</span><span className="mono">{String(s.savedSearches.length).padStart(2, '0')}</span></div>
                {s.savedSearches.length ? <ul className="saved-list">{s.savedSearches.map((sv) => <li key={sv.id}><button className="saved-main" onClick={() => setQueryAndRun(sv.query)}><Icon name="flag" size={15} /><span><b>{sv.name}</b><small className="mono">{sv.query}</small></span></button><button className="ic-btn sm" aria-label={`删除保存的查询 ${sv.name}`} onClick={() => void deleteSaved(sv.id)}><Icon name="trash" size={14} /></button></li>)}</ul> : <div className="search-idle-empty"><Icon name="flag" size={24} strokeWidth={1.4} /><p>搜索后点右上角「保存查询」，<br />常听的搜索就能一键复用。</p></div>}
                <div className="search-method-card"><div className="kicker">HOW TO SEARCH / 检索方法</div><ul><li><b>全拼与首字母</b><span>「yè háng」或 <kbd className="mono">yh</kbd> 都能找到《夜航手册》</span></li><li><b>中英混合 · 容错</b><span>拼错一点也有建议，不编造不存在的结果</span></li><li><b>命令面板</b><span>输入 <kbd className="mono">&gt;</kbd> 调用切主题、切歌、均衡器等快捷命令</span></li></ul></div>
              </div>
              <div className="search-idle-mark" aria-hidden="true"><span className="display">FIND</span><span className="display">THE</span><span className="display">SIGNAL</span><i>+</i></div>
            </div>
          ) : commandMode ? (
            <div className="command-list"><div className="search-section-head"><span className="kicker">COMMANDS / 快捷指令</span><span className="mono">{shownCommands.length} AVAILABLE</span></div>
              {shownCommands.length ? shownCommands.map((cmd, i) => <div key={cmd.id} id={`search-opt-${i}`} ref={(el) => { if (el) rowRefs.current.set(i, el); else rowRefs.current.delete(i); }} role="option" aria-selected={selected === i} className={cx('command-row', selected === i && 'is-selected')} onMouseEnter={() => setSelected(i)} onClick={() => void activate({ type: 'cmd', cmd })}><span className="command-ico"><Icon name={cmd.icon} size={18} /></span><span className="command-label">{cmd.label}</span><span className="command-hint mono">{cmd.hint}</span><span className="command-enter"><Icon name="chevronRight" size={15} /></span></div>) : <div className="search-noresult"><div className="noresult-glyph">?</div><h3>没有匹配的指令</h3><p>直接输入功能名称试试，例如「夜航」「均衡器」「备份」「离线」。</p></div>}
              <p className="command-foot"><Icon name="info" size={13} /> 命令面板只调用真实功能；离开输入框后恢复普通搜索。</p>
            </div>
          ) : (
            <>
              {showLocal ? (
                <section className="search-local" aria-label="本地曲库结果">
                  <div className="search-section-head"><span className="kicker">LOCAL INDEX / 本地曲库</span><div className="local-kind-chips">{<button className={cx('kind-chip', kind === 'all' && 'is-active')} onClick={() => setKind('all')}>全部 <b className="mono">{local?.total ?? '–'}</b></button>}{(['track', 'artist', 'album', 'genre', 'playlist'] as KindFilter[]).map((k) => { if (k === 'all') return null; const c = counts ? (k === 'track' ? counts.tracks : k === 'artist' ? counts.artists : k === 'album' ? counts.albums : k === 'genre' ? counts.genres : counts.playlists) : 0; if (!c) return null; return <button key={k} className={cx('kind-chip', kind === k && 'is-active')} onClick={() => setKind(k)}>{KIND_LABEL[k]} <b className="mono">{c}</b></button>; })}</div>{localLoading && !local ? <span className="local-loading"><span className="mini-spin spin" />检索中…</span> : null}</div>
                  {localError ? <div className="inline-error" role="alert"><Icon name="alert" size={17} /><span>{errorCopy(localError).title}：{localError?.message}</span><button className="btn btn-sm" onClick={() => runFor(query)}><Icon name="refresh" size={14} />重试</button></div> : null}
                  {local && localItems.length === 0 && kind === 'all' ? (
                    <div className="search-noresult"><div className="noresult-glyph">∅</div><div><h3>本地曲库没有找到「{trimmed}」</h3><p>{local.suggestions?.length ? '你是在找：' : '试试更短的关键词、检查错别字，或换用在线来源。'} {local.suggestions?.map((sg) => <button key={sg} className="suggest-btn" onClick={() => setQueryAndRun(sg)}>{sg}</button>)}</p>{effectiveOnline ? <small>在线来源的结果正在下方独立追加，本地未命中不影响它们。</small> : <small>当前为纯离线模式，没有向任何来源发送请求。</small>}</div></div>
                  ) : local && localItems.length === 0 && kind !== 'all' ? <div className="search-kind-empty">没有符合条件的「{KIND_LABEL[kind]}」结果。<button className="link-btn" onClick={() => setKind('all')}>查看全部 {local.total} 条</button></div>
                    : localItems.map((hit) => { navIndex++; const idx = navIndex; if (hit.kind === 'track') { const tr = s.samples.find((x) => x.id === hit.id); return <div key={`t-${hit.id}`} id={`search-opt-${idx}`} ref={(el) => { if (el) rowRefs.current.set(idx, el); else rowRefs.current.delete(idx); }} role="option" aria-selected={selected === idx} className={cx('search-track-row', selected === idx && 'is-selected')} onMouseEnter={() => setSelected(idx)} onClick={() => void activate({ type: 'hit', hit })}><span className="str-cover">{tr ? <Cover cover={tr.cover} title={tr.title} seed={tr.id} /> : <span className="str-cover-fallback"><Icon name="record" size={20} /></span>}</span><span className="str-text"><span className="str-title"><Highlight text={hit.title} ranges={hit.highlights?.[0]?.field === 'title' ? hit.highlights[0].ranges : highlightQuery(hit.title, local.normalizedQuery || trimmed)} />{matchedLabel(hit) ? <em className="match-badge">{matchedLabel(hit)}</em> : null}</span><span className="str-sub">{hit.subtitle || '本地曲目'}</span></span><span className="str-kind mono">本地 · {tr?.format?.toUpperCase() || 'TRACK'}</span><span className="str-dur mono">{fmtTime(tr?.durationMs || 0)}</span><span className="str-go"><Icon name="play" size={16} /></span></div>; }
                    return <div key={`${hit.kind}-${hit.id}`} id={`search-opt-${idx}`} ref={(el) => { if (el) rowRefs.current.set(idx, el); else rowRefs.current.delete(idx); }} role="option" aria-selected={selected === idx} className={cx('search-entity-row', selected === idx && 'is-selected')} onMouseEnter={() => setSelected(idx)} onClick={() => void activate({ type: 'hit', hit })}><span className="ser-ico"><Icon name={KIND_ICON[hit.kind] || 'record'} size={17} /></span><span className="str-text"><span className="str-title"><Highlight text={hit.title} ranges={hit.highlights?.[0]?.ranges || highlightQuery(hit.title, trimmed)} /></span><span className="str-sub">{hit.subtitle || KIND_LABEL[hit.kind]}</span></span><span className="str-kind mono">{KIND_LABEL[hit.kind]}</span><span className="str-go"><Icon name="chevronRight" size={15} /></span></div>;
                  })}
                  {local && local.items.length > 0 && kind === 'all' ? <div className="local-footer mono">显示 {local.items.length} / {local.total} 条本地命中 · {local.tookMs} ms · {local.fuzzyApplied ? 'FUZZY ON' : 'EXACT INDEX'}</div> : null}
                </section>
              ) : null}

              {showRemote ? (
                <section className="search-remote" aria-label="在线来源结果">
                  <div className="search-section-head remote-head"><span className="kicker">ONLINE SOURCES / 在线来源 <i className="live-pip" /></span><div className="remote-head-right">{remotePending ? <span className="remote-stream-state"><span className="mini-spin spin" />结果边到边追加…</span> : remote.done ? <span className="mono remote-done-label">{remote.cancelled ? '已取消剩余来源' : `汇流完成 · ${remote.merged?.length ?? 0} 条去重后 · ${Math.round(remote.tookMs || 0)} ms`}</span> : <span className="remote-stream-state"><span className="mini-spin spin" />{effectiveOnline ? '准备调度来源…' : '纯离线模式'}</span>}{remotePending && remote.requestId ? <button className="btn btn-sm btn-quiet remote-cancel" onClick={cancelRemote}>取消剩余来源</button> : null}</div></div>
                  <div className="source-lanes">{Object.keys(remote.sources).length ? Object.entries(remote.sources).map(([sid, st]) => { const info = s.sources.find((x) => x.id === sid); const name = info?.name || sid; return <div key={sid} className={cx('source-lane', `is-${st.status}`)} title={st.error ? `${name} · ${st.error.message || st.error.code}${st.error.retryAfterMs ? ` · ${Math.ceil(st.error.retryAfterMs / 1000)} 秒后可重试` : ''}` : undefined}><span className="lane-dot">{st.status === 'pending' ? <span className="mini-spin spin" /> : st.status === 'ok' ? <Icon name="check" size={12} /> : st.status === 'cancelled' ? <Icon name="minus" size={12} /> : <Icon name="x" size={12} />}</span><span className="lane-name">{name}</span><span className="lane-info mono">{st.status === 'pending' ? '查询中' : st.status === 'ok' ? `${st.items?.length ?? 0} 首 · ${st.fromCache ? '缓存命中 ' : '首次 '}${Math.round(st.tookMs || 0)} ms` : SKIP_SHORT[st.error?.code || ''] || st.error?.code || '失败'}</span></div>; }) : <div className="source-lanes-placeholder mono">{effectiveOnline ? 'LOCAL FIRST · REMOTE STREAMS IN' : 'OFFLINE · ZERO OUTBOUND REQUESTS'}</div>}</div>
                  {Object.entries(remote.sources).filter(([, st]) => st.status === 'error' && !remote.skipped.some((x) => x.sourceId === st.error?.code)).map(([sid, st]) => { const code = st.error?.code || ''; if (remote.skipped.some((x) => x.sourceId === sid)) return null; const info = s.sources.find((x) => x.id === sid); const copy = errorCopy({ code: 'track_unavailable', details: { sourceError: st.error } }); const se = st.error; const msg = code === 'rate_limited' ? `请求太频繁${se?.retryAfterMs ? `，约 ${Math.ceil(se.retryAfterMs / 1000)} 秒后可重试` : ''}` : code === 'timeout' ? '响应超时，其它来源不受影响' : code === 'network_error' ? '网络未接通' : code === 'auth_required' ? '未登录，已跳过' : code === 'session_expired' ? '会话已过期，请重新登录' : code === 'network_error' || code === 'rate_limited' || code === 'auth_required' || code === 'session_expired' ? copy.body : (se?.message || '来源暂时不可用'); return <div key={sid} className="remote-error-line"><Icon name="alert" size={14} /><b>{info?.name || sid}</b><span>{msg}</span>{se?.retryable ? <small>可重试</small> : null}</div>; })}
                  {remote.skipped.filter((x) => !['offline_mode'].includes(x.reason)).length ? <div className="remote-skipped-line">{remote.skipped.map((x) => <span key={x.sourceId}><b>{s.sources.find((so) => so.id === x.sourceId)?.name || x.sourceId}</b> · {SKIP_COPY[x.reason] || x.reason}</span>)}</div> : null}
                  {remoteList.length === 0 && remote.done && !remote.cancelled && Object.values(remote.sources).some((x) => x.status === 'ok') ? <div className="search-kind-empty">在线来源已回复，但没有找到相关曲目。可以尝试换一个关键词，或仅查看本地结果。</div> : null}
                  {remoteList.map((tr) => { if (navIndex < -1) return null; navIndex++; const idx = navIndex; const sourceName = s.sources.find((x) => x.id === tr.sourceId)?.name || tr.sourceId; const busy = remoteBusyId === tr.id; return (
                    <div key={`${tr.sourceId}-${tr.id}`} id={`search-opt-${idx}`} ref={(el) => { if (el) rowRefs.current.set(idx, el); else rowRefs.current.delete(idx); }} role="option" aria-selected={selected === idx} aria-disabled={!tr.playable} className={cx('remote-row', selected === idx && 'is-selected', !tr.playable && 'is-unplayable', busy && 'is-busy')} onMouseEnter={() => setSelected(idx)} onClick={() => void activateRemote(tr)}>
                      <span className="remote-cover"><RemoteCover track={tr} /><span className="remote-play-ico">{busy ? <span className="mini-spin spin" /> : <Icon name="play" size={17} />}</span></span>
                      <span className="remote-text"><span className="remote-title" title={tr.title}><Highlight text={tr.title} ranges={highlightQuery(tr.title, trimmed)} />{tr.explicit ? <em className="explicit mono">E</em> : null}</span><span className="remote-sub" title={tr.artists?.join(' / ')}><Highlight text={tr.artists?.join(' / ') || '未知艺术家'} ranges={highlightQuery(tr.artists?.join(' / ') || '', trimmed)} />{tr.album ? <i> — {tr.album}</i> : null}</span><span className="remote-badges"><span className="tag solid-navy remote-src-tag">{sourceName}</span>{tr.streamKind === 'preview' ? <span className="tag gold">官方预览 · 约 30 秒</span> : <span className="tag olive">完整曲目</span>}{tr.alsoFrom?.length ? <span className="also-from">其他来源也有：{tr.alsoFrom.map((id) => s.sources.find((x) => x.id === id)?.name || id).join('、')}</span> : null}{!tr.playable ? <span className="tag red">不可播放</span> : null}</span></span>
                      <span className="remote-right"><span className="mono remote-dur">{fmtTime(tr.durationMs)}</span>{tr.durationMs && tr.streamKind === 'preview' ? <small className="mono">完整 {fmtTime(tr.durationMs).replace(/^\d+:(\d\d:\d\d)$/, '$1')} · 可播约 0:30</small> : tr.formatHint ? <small className="mono">{tr.formatHint.toUpperCase()}{tr.bitrateKbps ? ` · ${tr.bitrateKbps}k` : ''}</small> : null}<span className="remote-play-label mono">{busy ? '正在解析音频…' : tr.playable ? '在线播放' : '无音频流'}<Icon name={busy ? 'clock' : 'arrowRight'} size={14} /></span></span>
                    </div>
                  ); })}
                  {!remote.done && effectiveOnline && remoteList.length === 0 && remotePending ? <div className="remote-wait"><span className="remote-wait-bars"><i /><i /><i /><i /></span><span>本地结果已就绪；正在等待各来源陆续回传，谁先返回就先展示谁。</span></div> : null}
                  {effectiveOnline && remote.merged?.some((t) => t.alsoFrom?.length) ? <p className="remote-footnote"><Icon name="info" size={13} /> 合并排序按来源内排名与来源优先级加权；「其他来源也有」表示同一录音在多个来源出现，播放时仍需遵守各来源的预览/授权限制。</p> : null}
                </section>
              ) : null}
              {!effectiveOnline && !commandMode && trimmed && mode !== 'local' ? <div className="search-offline-note"><Icon name="wifiOff" size={16} /><span>{onlineAvailable ? '纯离线模式已开启：只检索本地热索引，不向任何音乐来源发送请求。' : '设备离线引擎：只检索保存在本机的音乐，不联网。'}</span>{onlineAvailable ? <button className="link-btn" onClick={() => { close(false); store.navigate('/sources'); }}>管理在线来源</button> : null}</div> : null}
            </>
          )}
        </div>
        <footer className="search-foot"><div className="search-keys"><span><kbd>↑</kbd><kbd>↓</kbd> 选择</span><span><kbd>Enter</kbd> {commandMode ? '执行指令' : '播放最佳匹配'}</span><span><kbd>Esc</kbd> 关闭</span></div><div className="mono search-foot-brand">AERO UNIFIED SEARCH <i>/</i> LOCAL-FIRST <i>/</i> IME SAFE</div></footer>
      </section>
    </div>
  );
}
