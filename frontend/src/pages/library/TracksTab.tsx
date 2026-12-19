import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { store, useAero } from '../../lib/store';
import { cx, fmtTime, fmtDate, fmtBytes, artistNames, firstArtist } from '../../lib/format';
import { Cover } from '../../components/Cover';
import { Icon } from '../../components/Icon';
import { ActionMenu, FloatingMenu, type MenuItem } from '../../components/Menu';
import { EmptyState, Modal } from '../../components/Overlays';
import { PlaylistPicker } from '../../components/PlaylistPicker';
import { DeviceImportButton } from '../../components/DeviceImport';
import type { Track } from '../../lib/types';

const PAGE = 80; const ROW_H = 66;
const SORTS: { value: string; label: string }[] = [
  { value: 'title', label: '按标题' }, { value: 'artist', label: '按艺术家' }, { value: 'album', label: '按专辑' }, { value: 'dateAdded', label: '最近添加' },
  { value: 'playCount', label: '播放次数' }, { value: 'lastPlayed', label: '最近播放' }, { value: 'duration', label: '时长' },
];

const MEDIA_KINDS: { value: string; label: string }[] = [
  { value: 'all', label: '全部' }, { value: 'radio_music', label: '电台音乐' }, { value: 'mod_sfx', label: '模组音效' },
  { value: 'vanilla_sfx', label: '游戏原版音效' }, { value: 'personal_music', label: '个人音乐' },
];
const MEDIA_LABEL: Record<string, string> = { radio_music: '电台音乐', mod_sfx: '模组音效', vanilla_sfx: '游戏原版音效', personal_music: '个人音乐' };

function useTrackPager(opts: { sort: string; order: 'asc' | 'desc'; favoritesOnly?: boolean; genreId?: string; mediaKind?: string }) {
  const genRef = useRef(0); const loadingRef = useRef(new Set<number>());
  const [state, setState] = useState<{ total: number | null; chunks: Map<number, Track[]>; loading: Set<number>; error: any }>({ total: null, chunks: new Map(), loading: new Set(), error: null });
  const key = `${opts.sort}|${opts.order}|${opts.favoritesOnly ? 1 : 0}|${opts.genreId || ''}|${opts.mediaKind || 'all'}`;
  const fetchChunk = useCallback(async (ci: number, gen: number) => {
    if (loadingRef.current.has(ci)) return; loadingRef.current.add(ci);
    setState((p) => ({ ...p, loading: new Set(p.loading).add(ci) }));
    try {
      const filter: Record<string, any> = { includeUnavailable: false }; if (opts.favoritesOnly) filter.favoritesOnly = true; if (opts.genreId) filter.genreId = opts.genreId; if (opts.mediaKind && opts.mediaKind !== 'all') filter.mediaKind = opts.mediaKind;
      const r = await store.rpc('library.listTracks', { sort: opts.sort, order: opts.order, offset: ci * PAGE, limit: PAGE, filter });
      if (gen !== genRef.current) return;
      setState((p) => { const chunks = new Map(p.chunks); chunks.set(ci, r.items || []); const loading = new Set(p.loading); loading.delete(ci); return { total: r.total, chunks, loading, error: null }; });
    } catch (e) { if (gen === genRef.current) setState((p) => { const loading = new Set(p.loading); loading.delete(ci); return { ...p, loading, error: e }; }); }
    finally { if (gen === genRef.current) loadingRef.current.delete(ci); }
  }, [opts.sort, opts.order, opts.favoritesOnly, opts.genreId, opts.mediaKind]);
  useEffect(() => {
    const gen = ++genRef.current; loadingRef.current = new Set(); setState({ total: null, chunks: new Map(), loading: new Set(), error: null });
    if (opts.sort) void fetchChunk(0, gen);
    return () => { genRef.current++; };
  }, [key]); // eslint-disable-line react-hooks/exhaustive-deps
  const ensure = useCallback((ci: number) => { if (ci < 0) return; const st = state; if (st.total != null && ci * PAGE >= st.total) return; if (st.chunks.has(ci) || loadingRef.current.has(ci)) return; void fetchChunk(ci, genRef.current); }, [state, fetchChunk]);
  const patchTrack = useCallback((id: string, patch: Partial<Track>) => { setState((p) => { let changed = false; const chunks = new Map(p.chunks); for (const [k, arr] of chunks) { const ix = arr.findIndex((t) => t.id === id); if (ix >= 0) { if (!changed) { changed = true; } const next = arr.slice(); next[ix] = { ...next[ix], ...patch }; chunks.set(k, next); } } return changed ? { ...p, chunks } : p; }); }, []);
  const ordered = useCallback(() => { const keys = [...state.chunks.keys()].sort((a, b) => a - b); const out: Track[] = []; for (const k of keys) for (const t of state.chunks.get(k) || []) out.push(t); return out; }, [state.chunks]);
  const retry = useCallback(() => { loadingRef.current = new Set(); setState({ total: null, chunks: new Map(), loading: new Set(), error: null }); void fetchChunk(0, genRef.current); }, [fetchChunk]);
  return { ...state, ensure, patchTrack, ordered, retry };
}

export function TracksTab({ genre, onClearGenre }: { genre?: { id: string; name: string } | null; onClearGenre?: () => void }) {
  const s = useAero(); const [sort, setSort] = useState('title'); const [order, setOrder] = useState<'asc' | 'desc'>('asc'); const [favOnly, setFavOnly] = useState(false); const [mediaKind, setMediaKind] = useState('all');
  const pager = useTrackPager({ sort, order, favoritesOnly: favOnly, genreId: genre?.id, mediaKind });
  const [scrollTop, setScrollTop] = useState(0); const [vh, setVh] = useState(560); const viewRef = useRef<HTMLDivElement>(null);
  const [ctx, setCtx] = useState<{ x: number; y: number; track: Track } | null>(null); const [pick, setPick] = useState<Track[] | null>(null); const [info, setInfo] = useState<Track | null>(null);
  const pb = s.app?.playback; const playing = pb?.status === 'playing'; const remote = !!pb?.remote;
  useEffect(() => { const el = viewRef.current; if (!el) return; const ro = new ResizeObserver(() => setVh(el.clientHeight || 560)); ro.observe(el); setVh(el.clientHeight || 560); return () => ro.disconnect(); }, [pager.total]);
  const total = pager.total;
  const start = Math.max(0, Math.floor(scrollTop / ROW_H) - 4); const end = total == null ? 0 : Math.min(total, Math.ceil((scrollTop + vh) / ROW_H) + 6);
  useEffect(() => { if (total == null) return; for (let ci = Math.floor(start / PAGE); ci <= Math.floor(Math.max(start, end - 1) / PAGE); ci++) pager.ensure(ci); if (end < total) pager.ensure(Math.floor(end / PAGE)); }, [start, end, total]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { setScrollTop(0); if (viewRef.current) viewRef.current.scrollTop = 0; }, [sort, order, favOnly, genre?.id, mediaKind]);

  const playAt = async (t: Track) => {
    if (t.availability !== 'available') { store.toast({ kind: 'warn', title: t.availability === 'offline' ? '所在目录暂时离线' : '这个音频文件已失效', body: '歌单与收藏仍为你保留；可前往“曲库 › 整理与修复”重新定位文件。', actionLabel: '去修复', actionRun: () => { store.navigate('/library?tab=tools'); }, duration: 6000 }); return; }
    const isCur = !remote && pb?.trackId === t.id;
    if (isCur) { if (playing) await store.pause(); else if (pb?.status === 'paused') await store.resume(); else await store.togglePlayback(); return; }
    const list = pager.ordered(); const ids = list.map((x) => x.id); const ix = ids.indexOf(t.id);
    if (ix >= 0) await store.playIds(ids, ix); else await store.playTrack(t);
  };
  const toggleFav = async (t: Track) => { const fav = await store.toggleFavorite(t.id); if (fav != null) pager.patchTrack(t.id, { favorite: fav }); };
  const menuFor = (t: Track, close?: () => void): MenuItem[] => [
    { label: '立即播放', icon: 'play', onSelect: () => void playAt(t) },
    { label: '下一首播放', icon: 'arrowRight', disabled: t.availability !== 'available' || remote, onSelect: () => void store.playNext([t.id]) },
    { label: '稍后播放', icon: 'queue', disabled: remote, onSelect: () => void store.addToQueue([t.id]) },
    { label: '收藏 / 取消收藏', icon: t.favorite ? 'heartFill' : 'heart', onSelect: () => void toggleFav(t) },
    { label: '添加到歌单…', icon: 'playlist', onSelect: () => setPick([t]) },
    { divider: true },
    { label: '曲目信息', icon: 'info', onSelect: () => setInfo(t) },
  ];
  if (total === 0 && !pager.error) {
    return favOnly ? <EmptyState icon="heart" title="还没有收藏的曲目" body="点击曲目右侧的心形，或在播放时点亮收藏。它们会出现在这里。" action={<button className="btn btn-sm" onClick={() => setFavOnly(false)}>查看全部曲目</button>} /> : genre ? <EmptyState icon="record" title="这个流派里暂时没有曲目" action={<button className="btn btn-sm" onClick={onClearGenre}>返回全部流派</button>} /> : mediaKind !== 'all' ? <EmptyState icon="record" title={`没有归入“${MEDIA_LABEL[mediaKind] || mediaKind}”的曲目`} body="曲目类型按 HOI4 的电台/音效目录和模组定义归类。切换“全部”可查看其他类型。" action={<button className="btn btn-sm" onClick={() => setMediaKind('all')}>查看全部曲目</button>} /> : <EmptyState icon="record" title="曲库还是空的" body="添加一个包含音频文件的音乐目录，Aero 会扫描标签、封面与歌词。" action={s.transportKind === 'device' ? <DeviceImportButton className="btn btn-primary" label="导入本机音乐" /> : <button className="btn btn-primary" onClick={() => store.setOnboarding(false)}><Icon name="folder" size={16} />添加音乐目录</button>} />;
  }
  return (
    <div className="tracks-tab">
      <div className="list-toolbar">
        <div className="toolbar-left">
          <div className="media-kind-filter" role="group" aria-label="按音频角色筛选曲库" style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
            {MEDIA_KINDS.map((k) => { const n = k.value === 'all' ? s.stats?.tracks : s.stats?.mediaKinds?.[k.value]; return <button key={k.value} type="button" className={cx('pill', mediaKind === k.value && 'is-active')} aria-pressed={mediaKind === k.value} onClick={() => setMediaKind(k.value)}>{k.label}{n != null ? <span className="mono"> {n}</span> : null}</button>; })}
          </div>
          <button className={cx('pill', favOnly && 'is-active')} aria-pressed={favOnly} onClick={() => setFavOnly((v) => !v)}><Icon name="heart" size={14} />只看收藏</button>
          {genre ? <button className="toolbar-genre" onClick={onClearGenre}><span className="tag red">流派 · {genre.name}</span><Icon name="x" size={13} /></button> : null}
        </div>
        <div className="toolbar-right">
          <label className="sort-field"><span className="mono">SORT / 排序</span><select className="select select-compact" aria-label="曲目排序方式" value={sort} onChange={(e) => setSort(e.target.value)}>{SORTS.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}</select></label>
          <button className="ic-btn bordered tip" aria-label={order === 'asc' ? '当前升序，点击切换为降序' : '当前降序，点击切换为升序'} data-tip={order === 'asc' ? '升序' : '降序'} onClick={() => setOrder((v) => v === 'asc' ? 'desc' : 'asc')}><Icon name={order === 'asc' ? 'chevronUp' : 'chevronDown'} size={16} /></button>
          <span className="toolbar-count mono">{total == null ? '···' : String(total).padStart(2, '0')} 首</span>
        </div>
      </div>
      <div className="track-table" role="table" aria-label="曲目列表" aria-rowcount={total ?? undefined}>
        <div className="track-head" role="row">
          <span className="th th-no" role="columnheader">#</span><span className="th" role="columnheader" /><span className="th th-title" role="columnheader">标题 / 艺术家</span><span className="th th-album" role="columnheader">专辑</span><span className="th th-genre" role="columnheader">流派</span><span className="th th-plays" role="columnheader">播放</span><span className="th th-dur" role="columnheader">时长</span><span className="th" role="columnheader" /><span className="th" role="columnheader" />
        </div>
        {pager.error && total == null ? <div className="inline-error" role="alert"><Icon name="alert" size={18} /><span>读取曲目失败：{pager.error?.message || '未知错误'}</span><button className="btn btn-sm" onClick={pager.retry}><Icon name="refresh" size={14} />重试</button></div> : null}
        <div className="track-viewport" ref={viewRef} onScroll={(e) => setScrollTop((e.target as HTMLDivElement).scrollTop)}>
          <div className="virtual-canvas" style={{ height: (total ?? 12) * ROW_H }} role="rowgroup">
            {total == null ? Array.from({ length: Math.min(12, Math.ceil(vh / ROW_H)) }).map((_, i) => <div key={i} className="track-row skeleton-row" style={{ top: i * ROW_H, height: ROW_H }}><span className="skeleton sk-no" /><span className="skeleton sk-cover" /><span className="sk-lines"><span className="skeleton" style={{ width: `${45 + ((i * 17) % 32)}%` }} /><span className="skeleton" style={{ width: `${25 + ((i * 11) % 20)}%` }} /></span><span className="skeleton sk-album" /><span className="skeleton sk-dur" /></div>) : Array.from({ length: end - start }).map((_, k) => {
              const index = start + k; const chunk = pager.chunks.get(Math.floor(index / PAGE)); const t = chunk?.[index % PAGE];
              if (!t) return <div key={index} className="track-row skeleton-row" style={{ top: index * ROW_H, height: ROW_H }}><span className="skeleton sk-cover" /><span className="sk-lines"><span className="skeleton" style={{ width: '38%' }} /><span className="skeleton" style={{ width: '22%' }} /></span></div>;
              return <TrackRow key={t.id} track={t} index={index} height={ROW_H} current={!remote && pb?.trackId === t.id} playing={playing && !remote && pb?.trackId === t.id} streamStatus={pb?.status} onPlay={() => void playAt(t)} onFav={() => void toggleFav(t)} menu={menuFor(t)} onContext={(e) => { e.preventDefault(); setCtx({ x: e.clientX, y: e.clientY, track: t }); }} openMenuId={`track-menu-${t.id}`} />;
            })}
          </div>
        </div>
      </div>
      {ctx ? <FloatingMenu x={ctx.x} y={ctx.y} items={menuFor(ctx.track)} onClose={() => setCtx(null)} /> : null}
      <PlaylistPicker tracks={pick} onClose={() => setPick(null)} />
      {info ? <TrackInfoModal track={info} onClose={() => setInfo(null)} onPick={() => { setPick([info]); setInfo(null); }} /> : null}
    </div>
  );
}

function TrackRow({ track: t, index, height, current, playing, streamStatus, onPlay, onFav, menu, onContext, openMenuId }: { track: Track; index: number; height: number; current: boolean; playing: boolean; streamStatus?: string; onPlay: () => void; onFav: () => void; menu: MenuItem[]; onContext: (e: React.MouseEvent) => void; openMenuId: string }) {
  const unavailable = t.availability !== 'available';
  return (
    <div className={cx('track-row', current && 'is-current', playing && 'is-playing', unavailable && 'is-unavailable')} style={{ top: index * ROW_H, height }} role="row" aria-rowindex={index + 1} onContextMenu={onContext}>
      <div className="td td-no"><span className="row-index mono">{String(index + 1).padStart(2, '0')}</span><button className="row-play" aria-label={playing ? `暂停 ${t.title}` : `播放 ${t.title}`} onClick={onPlay}>{playing ? <span className="playing-bars"><i /><i /><i /></span> : <Icon name="play" size={16} />}</button></div>
      <div className="td td-thumb"><Cover cover={t.cover} title={t.album?.name || t.title} seed={t.id} /></div>
      <div className="td td-title" role="cell">
        <button className="row-title" onClick={onPlay} title={t.title}>{t.title}</button>
        <div className="row-sub"><span className="row-artist">{artistNames(t)}</span>{t.mediaKind ? <span className={cx('tag', t.mediaKind === 'radio_music' ? 'ink' : 'red')} title="曲库按真实来源判定，不由文件扩展名猜测">{MEDIA_LABEL[t.mediaKind] || t.mediaKind}</span> : null}{unavailable ? <span className="tag red row-bad"><Icon name="alert" size={10} />{t.availability === 'offline' ? '目录离线' : t.availability === 'missing' ? '文件失效' : '无法读取'}</span> : t.lyricsAvailable ? <span className="row-lyric-mark" title="含同步歌词"><Icon name="mic" size={11} /></span> : null}</div>
      </div>
      <div className="td td-album"><span>{t.album?.name || '—'}</span></div>
      <div className="td td-genre"><span className="tag ink">{t.genres?.[0]?.name || t.format.toUpperCase()}</span></div>
      <div className="td td-plays"><span className="mono">{t.playCount > 0 ? `${t.playCount} 次` : '—'}</span></div>
      <div className="td td-dur"><span className="mono">{fmtTime(t.durationMs)}</span></div>
      <div className="td td-fav"><button className={cx('ic-btn sm fav-btn', t.favorite && 'is-liked')} aria-label={t.favorite ? `取消收藏 ${t.title}` : `收藏 ${t.title}`} aria-pressed={t.favorite} onClick={onFav}><Icon name={t.favorite ? 'heartFill' : 'heart'} size={16} /></button></div>
      <div className="td td-more"><ActionMenu id={openMenuId} items={menu} label={`${t.title} 的更多操作`} size={18} /></div>
    </div>
  );
}

function TrackInfoModal({ track: t, onClose, onPick }: { track: Track; onClose: () => void; onPick: () => void }) {
  return (
    <Modal open title={t.title} kicker="TRACK RECORD / 曲目档案" onClose={onClose} width={600} footer={<><button className="btn btn-quiet" onClick={onClose}>关闭</button><button className="btn btn-dark" onClick={onPick}><Icon name="playlist" size={15} />加入歌单</button><button className="btn btn-primary" onClick={() => { onClose(); void store.playTrack(t, [t.id]); }} disabled={t.availability !== 'available'}><Icon name="play" size={15} />立即播放</button></>}>
      <div className="track-info">
        <div className="track-info-cover"><Cover cover={t.cover} title={t.album?.name || t.title} seed={t.id} eager /></div>
        <dl className="info-grid">
          <div><dt>艺术家</dt><dd>{artistNames(t)}</dd></div><div><dt>专辑</dt><dd>{t.album?.name || '—'}</dd></div>
          <div><dt>曲库类型</dt><dd>{MEDIA_LABEL[t.mediaKind || ''] || t.mediaKind || '未分类'}</dd></div><div><dt>归类依据</dt><dd>{t.mediaKind === 'radio_music' ? '电台/原声歌曲' : t.mediaKind === 'mod_sfx' ? '模组音效、事件提示音' : t.mediaKind === 'vanilla_sfx' ? '游戏原版音效' : '未标记为游戏资源的个人音频'}</dd></div>
          <div><dt>流派</dt><dd>{t.genres?.map((g) => g.name).join(' / ') || '—'}</dd></div><div><dt>格式 / 码率</dt><dd className="mono">{t.format?.toUpperCase()} · {t.bitrateKbps ? `${t.bitrateKbps} kbps` : '—'} · {(t.sampleRateHz ? t.sampleRateHz / 1000 : '—')} kHz</dd></div>
          <div><dt>时长 / 大小</dt><dd className="mono">{fmtTime(t.durationMs)} · {fmtBytes(t.fileSize)}</dd></div><div><dt>音轨 / 年份</dt><dd className="mono">{t.discNo ? `D${t.discNo} · ` : ''}{t.trackNo ? `T${t.trackNo}` : '—'} · {t.year || '—'}</dd></div>
          <div><dt>播放统计</dt><dd>{t.playCount} 次 · 累计 {fmtTime(t.playedMs)}</dd></div><div><dt>加入时间</dt><dd>{fmtDate(t.dateAddedMs, { withTime: true })}</dd></div>
          <div><dt>标签编码</dt><dd className="mono">{t.tagEncoding || '未声明'}</dd></div><div><dt>可用状态</dt><dd>{t.availability === 'available' ? '可用 · 文件只读' : t.availability === 'offline' ? '目录暂时离线' : t.availability === 'missing' ? '文件已失效' : '无法读取'}</dd></div>
          <div className="info-wide"><dt>源文件路径（只读）</dt><dd className="mono path-text">{t.filePath}</dd></div>
        </dl>
      </div>
    </Modal>
  );
}
