import { useEffect, useMemo, useState } from 'react';
import { store, useAero } from '../../lib/store';
import { cx, fmtTime, fmtTimeLong, artistNames } from '../../lib/format';
import { Cover } from '../../components/Cover';
import { Icon } from '../../components/Icon';
import { ActionMenu } from '../../components/Menu';
import { EmptyState, Spinner } from '../../components/Overlays';
import { PlaylistPicker } from '../../components/PlaylistPicker';
import { DeviceImportButton } from '../../components/DeviceImport';
import type { Album, Track } from '../../lib/types';

export function AlbumsTab({ albumId, onOpen, onBack }: { albumId?: string | null; onOpen: (id: string) => void; onBack: () => void }) {
  const s = useAero();
  if (albumId) return <AlbumDetail albumId={albumId} onBack={onBack} />;
  if (!s.albums.length) return <EmptyState icon="disc" title={s.stats?.tracks ? '这些曲目还没有专辑标签' : '唱片架上还没有专辑'} body={s.stats?.tracks ? '给音频补全专辑与专辑艺术家标签后重新扫描，它们会整齐地排在这里。' : '添加音乐目录后，Aero 会把同一张专辑的曲目归在一起。'} action={s.transportKind === 'device' ? <DeviceImportButton className="btn btn-primary" /> : <button className="btn btn-primary" onClick={() => store.setOnboarding(false)}><Icon name="folder" size={16} />添加音乐目录</button>} />;
  return (
    <div className="albums-tab">
      <div className="shelf-intro"><span className="kicker">LP SHELF / 唱片架</span><p>按专辑与专辑艺术家归并；多碟唱片是同一张专辑的不同碟。</p><span className="mono">{String(s.albums.length).padStart(2, '0')} ALBUMS</span></div>
      <div className="album-grid">
        {s.albums.map((a, i) => <AlbumCard key={a.id} album={a} index={i} onOpen={() => onOpen(a.id)} />)}
      </div>
    </div>
  );
}

function AlbumCard({ album: a, index, onOpen }: { album: Album; index: number; onOpen: () => void }) {
  const [busy, setBusy] = useState(false);
  const play = async (e: React.MouseEvent) => { e.stopPropagation(); setBusy(true); try { const d = await store.rpc('library.getAlbum', { albumId: a.id }); const ids = (d.tracks || []).filter((t: Track) => t.availability === 'available').map((t: Track) => t.id); if (ids.length) await store.playIds(ids, 0); else store.toast({ title: '这张专辑暂时没有可播放的曲目' }); } catch (err) { store.reportError(err, '播放专辑'); } finally { setBusy(false); } };
  return (
    <article className={cx('shelf-album', `acc-${index % 4}`)}>
      <div className="shelf-art">
        <button className="shelf-cover" onClick={onOpen} aria-label={`打开专辑 ${a.name}`}><Cover cover={a.cover} title={a.name} seed={a.id} /></button>
        <button className="shelf-play" aria-label={`播放专辑 ${a.name}`} onClick={(e) => void play(e)} disabled={busy}>{busy ? <span className="mini-spin spin" /> : <Icon name="play" size={22} />}</button>
        <span className="shelf-index mono">LP · {String(index + 1).padStart(2, '0')}</span>
      </div>
      <button className="shelf-info" onClick={onOpen}><h3>{a.name}</h3><p>{a.albumArtist || a.artists?.[0]?.name || '未知艺术家'}</p><div className="shelf-meta mono"><span>{a.year || '—'}</span><i>·</i><span>{a.trackCount} TRACKS</span><i>·</i><span>{fmtTimeLong(a.durationMs)}</span></div></button>
    </article>
  );
}

function AlbumDetail({ albumId, onBack }: { albumId: string; onBack: () => void }) {
  const s = useAero(); const [data, setData] = useState<{ album: Album; tracks: Track[] } | null>(null); const [error, setError] = useState<any>(null); const [loading, setLoading] = useState(true); const [pick, setPick] = useState<Track[] | null>(null); const [busy, setBusy] = useState(false);
  useEffect(() => { let alive = true; setLoading(true); setError(null); store.rpc('library.getAlbum', { albumId }).then((r) => { if (alive) setData(r); }).catch((e) => { if (alive) setError(e); }).finally(() => { if (alive) setLoading(false); }); return () => { alive = false; }; }, [albumId]);
  if (loading) return <div className="detail-loading"><Spinner label="正在翻开唱片…" /></div>;
  if (error || !data) return <EmptyState icon="alert" title="没有找到这张专辑" body="它可能已经被重命名，或曲库正在重新扫描。" action={<button className="btn btn-sm" onClick={onBack}>返回唱片架</button>} />;
  const { album: a, tracks } = data; const available = tracks.filter((t) => t.availability === 'available'); const ids = available.map((t) => t.id);
  const playAll = async (from = 0) => { if (!ids.length) return; if (from === 0) { setBusy(true); await store.playIds(ids, 0); setBusy(false); } else { await store.playIds(ids, from); } };
  const discs = useMemo(() => { const m = new Map<number, Track[]>(); for (const t of tracks) { const d = t.discNo || 1; if (!m.has(d)) m.set(d, []); m.get(d)!.push(t); } return [...m.entries()].sort((x, y) => x[0] - y[0]); }, [tracks]);
  const toggleFav = async (t: Track) => { const fav = await store.toggleFavorite(t.id); if (fav != null) setData((d) => d ? { ...d, tracks: d.tracks.map((x) => x.id === t.id ? { ...x, favorite: fav } : x) } : d); };
  return (
    <div className="album-detail">
      <button className="detail-back" onClick={onBack}><Icon name="chevronLeft" size={17} />唱片架 <span className="mono">/ ALBUM</span></button>
      <section className="detail-hero">
        <div className="detail-art"><div className="detail-art-shadow" aria-hidden="true" /><Cover cover={a.cover} title={a.name} seed={a.id} eager /><span className="detail-art-label mono">AERO PRESSING · {a.year || '—'}</span></div>
        <div className="detail-info">
          <div className="kicker">ALBUM / 专辑档案 <span className="mono">· LP-{a.id.slice(-4).toUpperCase()}</span></div>
          <h1>{a.name}</h1>
          <div className="detail-artist-row"><span className="detail-artist-mark" aria-hidden="true" /><b>{a.albumArtist || a.artists?.[0]?.name || '未知艺术家'}</b><span>{a.year || '年份未标注'} · {a.trackCount} 首 · {fmtTimeLong(a.durationMs)}</span></div>
          <p className="detail-blurb">整张专辑按碟号与音轨顺序排印。{a.discCount && a.discCount > 1 ? `这是一张 ${a.discCount} 碟装唱片。` : '原文件只读，Aero 只记录你的聆听与收藏。'}</p>
          <div className="detail-actions"><button className="btn btn-primary btn-lg" onClick={() => void playAll(0)} disabled={busy || !ids.length}><Icon name="play" size={18} />播放全部</button><button className="btn btn-lg" onClick={() => void store.playIds(ids, Math.floor(Math.random() * Math.max(1, ids.length)))} disabled={!ids.length}><Icon name="shuffle" size={17} />随机抽一首</button><button className="btn btn-lg btn-icon" onClick={() => void store.addToQueue(ids)} disabled={!ids.length} aria-label="把整张专辑加入稍后播放" title="把整张专辑加入稍后播放"><Icon name="queue" size={18} /></button></div>
          <div className="detail-meta-line mono"><span>FORMATS {[...new Set(tracks.map((t) => t.format.toUpperCase()))].join(' / ')}</span><span>·</span><span>{available.length === tracks.length ? 'ALL TRACKS AVAILABLE' : `${available.length} / ${tracks.length} AVAILABLE`}</span></div>
        </div>
      </section>
      <section className="detail-tracklist" aria-label="专辑曲目">
        <div className="detail-list-head"><span className="kicker">TRACK LIST / 曲目</span><span className="mono">{String(tracks.length).padStart(2, '0')} CUTS</span></div>
        {discs.map(([discNo, list]) => <div key={discNo}>{discs.length > 1 ? <div className="disc-heading"><span className="display">DISC {discNo}</span><span className="mono">{list.length} TRACKS</span></div> : null}{list.map((t, i) => <DetailRow key={t.id} t={t} index={tracks.indexOf(t)} playing={s.app?.playback.status === 'playing' && s.app?.playback.trackId === t.id && !s.app?.playback.remote} onPlay={() => void playAll(Math.max(0, ids.indexOf(t.id)))} onFav={() => void toggleFav(t)} onPick={() => setPick([t])} queue disabledQueue={!!s.app?.playback.remote} />)}</div>)}
      </section>
      <PlaylistPicker tracks={pick} onClose={() => setPick(null)} />
    </div>
  );
}

export function DetailRow({ t, index, playing, onPlay, onFav, onPick, queue, disabledQueue, extraMenu, onRemove }: { t: Track; index: number; playing: boolean; onPlay: () => void; onFav: () => void; onPick: () => void; queue?: boolean; disabledQueue?: boolean; extraMenu?: { label: string; icon?: any; danger?: boolean; onSelect: () => void }[]; onRemove?: () => void }) {
  const unavailable = t.availability !== 'available';
  const items: any[] = [
    { label: '立即播放', icon: 'play', onSelect: onPlay, disabled: unavailable },
    { label: '下一首播放', icon: 'arrowRight', onSelect: () => void store.playNext([t.id]), disabled: unavailable || disabledQueue },
    { label: '稍后播放', icon: 'queue', onSelect: () => void store.addToQueue([t.id]), disabled: disabledQueue },
    { label: t.favorite ? '取消收藏' : '收藏', icon: t.favorite ? 'heartFill' : 'heart', onSelect: onFav },
    { label: '添加到歌单…', icon: 'playlist', onSelect: onPick },
  ];
  if (extraMenu?.length) items.push({ divider: true }, ...extraMenu);
  if (onRemove) items.push({ divider: true }, { label: '从此列表移除', icon: 'x', danger: true, onSelect: onRemove });
  return (
    <div className={cx('detail-row', playing && 'is-current', unavailable && 'is-unavailable')}>
      <div className="detail-row-no">{playing ? <span className="playing-bars"><i /><i /><i /></span> : <button className="detail-play" aria-label={`播放 ${t.title}`} onClick={onPlay}>{String(index + 1).padStart(2, '0')}</button>}</div>
      <div className="detail-row-text"><button className="detail-row-title" onClick={() => { if (unavailable) { store.toast({ kind: 'warn', title: '这个音频文件暂时不可用', body: '可使用“整理与修复”重新定位原文件。', actionLabel: '去修复', actionRun: () => store.navigate('/library?tab=tools'), duration: 5000 }); } else onPlay(); }}>{t.title}</button><span className="detail-row-artist">{artistNames(t)}{t.availability !== 'available' ? <em className="tag red">文件失效</em> : null}</span></div>
      <span className="detail-row-album">{t.album?.name || '—'}</span>
      <span className="detail-row-plays mono">{t.playCount > 0 ? `${t.playCount} 次` : '—'}</span>
      <span className="detail-row-dur mono">{fmtTime(t.durationMs)}</span>
      <button className={cx('ic-btn sm detail-fav', t.favorite && 'is-liked')} aria-label={t.favorite ? '取消收藏' : '收藏'} aria-pressed={t.favorite} onClick={onFav}><Icon name={t.favorite ? 'heartFill' : 'heart'} size={16} /></button>
      <ActionMenu items={items} label={`${t.title} 的更多操作`} size={18} />
    </div>
  );
}
