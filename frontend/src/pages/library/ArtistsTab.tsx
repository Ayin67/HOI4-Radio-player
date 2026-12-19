import { useEffect, useState } from 'react';
import { store, useAero } from '../../lib/store';
import { cx, fmtTimeLong, artistNames } from '../../lib/format';
import { Cover, FallbackArt } from '../../components/Cover';
import { Icon } from '../../components/Icon';
import { EmptyState, Spinner } from '../../components/Overlays';
import { PlaylistPicker } from '../../components/PlaylistPicker';
import { DetailRow } from './AlbumsTab';
import type { Album, Artist, Track } from '../../lib/types';

export function ArtistsTab({ artistId, onOpen, onBack }: { artistId?: string | null; onOpen: (id: string) => void; onBack: () => void }) {
  const s = useAero();
  if (artistId) return <ArtistDetail artistId={artistId} onBack={onBack} onOpenAlbum={(id) => store.navigate('/library?tab=albums&album=' + encodeURIComponent(id))} />;
  if (!s.artists.length) return <EmptyState icon="user" title="还没有识别到艺术家" body="音频里的艺术家标签会出现在这里；多歌手曲目会分别归入每位艺术家名下。" />;
  return (
    <div className="artists-tab">
      <div className="shelf-intro"><span className="kicker">THE ROSTER / 本期阵容</span><p>保留原始的多歌手关系，不把合作曲目拼成陌生的新名字。</p><span className="mono">{String(s.artists.length).padStart(2, '0')} ARTISTS</span></div>
      <div className="artist-grid">
        {s.artists.map((a, i) => {
          const related = s.albums.filter((al) => al.artists?.some((ar) => ar.id === a.id)); const cover = a.cover || related.find((r) => r.cover)?.cover;
          return (
            <button key={a.id} className={cx('artist-card', `artist-tone-${i % 4}`)} onClick={() => onOpen(a.id)} aria-label={`查看艺术家 ${a.name}`}>
              <div className="artist-portrait">{cover ? <Cover cover={cover} title={a.name} seed={a.id} /> : <FallbackArt seed={a.name} title={a.name} />}<span className="artist-monogram display" aria-hidden="true">{a.name.slice(0, 1).toUpperCase()}</span><span className="artist-order mono">NO. {String(i + 1).padStart(2, '0')}</span></div>
              <div className="artist-card-body"><h3>{a.name}</h3><div className="artist-counts mono"><span>{String(a.trackCount).padStart(2, '0')} TRACKS</span><i>·</i><span>{String(a.albumCount).padStart(2, '0')} ALBUMS</span></div><span className="artist-link">查看档案 <Icon name="arrowRight" size={15} /></span></div>
            </button>
          );
        })}
      </div>
    </div>
  );
}

function ArtistDetail({ artistId, onBack, onOpenAlbum }: { artistId: string; onBack: () => void; onOpenAlbum: (id: string) => void }) {
  const s = useAero(); const [data, setData] = useState<{ artist: Artist; albums: Album[]; tracks: Track[] } | null>(null); const [error, setError] = useState<any>(null); const [pick, setPick] = useState<Track[] | null>(null);
  useEffect(() => { let alive = true; setData(null); setError(null); store.rpc('library.getArtist', { artistId }).then((r) => { if (alive) setData(r); }).catch((e) => { if (alive) setError(e); }); return () => { alive = false; }; }, [artistId]);
  if (error) return <EmptyState icon="alert" title="没有找到这位艺术家" action={<button className="btn btn-sm" onClick={onBack}>返回阵容</button>} />;
  if (!data) return <div className="detail-loading"><Spinner label="正在读取艺术家档案…" /></div>;
  const { artist: a, albums, tracks } = data; const ids = tracks.filter((t) => t.availability === 'available').map((t) => t.id); const totalMs = tracks.reduce((n, t) => n + t.durationMs, 0);
  const onPlay = async (t: Track) => { if (t.availability !== 'available') { store.toast({ title: '这个音频文件暂时不可用', body: '可使用“整理与修复”重新定位。' }); return; } const ix = ids.indexOf(t.id); if (ix >= 0) await store.playIds(ids, ix); };
  const toggleFav = async (t: Track) => { const fav = await store.toggleFavorite(t.id); if (fav != null) setData((d) => d ? { ...d, tracks: d.tracks.map((x) => x.id === t.id ? { ...x, favorite: fav } : x) } : d); };
  const playingId = s.app?.playback.status === 'playing' && !s.app?.playback.remote ? s.app?.playback.trackId : null;
  return (
    <div className="artist-detail">
      <button className="detail-back" onClick={onBack}><Icon name="chevronLeft" size={17} />本期阵容 <span className="mono">/ ARTIST</span></button>
      <section className="artist-hero">
        <div className="artist-hero-mono" aria-hidden="true">{a.name.slice(0, 1).toUpperCase()}</div>
        <div className="artist-hero-copy"><div className="kicker">ARTIST DOSSIER / 艺术家档案</div><h1>{a.name}</h1><p>{a.albumCount} 张专辑 · {a.trackCount} 首曲目 · {fmtTimeLong(totalMs)}。所有统计来自你的本地曲库与真实播放记录。</p><div className="detail-actions"><button className="btn btn-primary btn-lg" disabled={!ids.length} onClick={() => void store.playIds(ids, 0)}><Icon name="play" size={18} />播放全部</button><button className="btn btn-lg" disabled={!ids.length} onClick={() => void store.addToQueue(ids)}><Icon name="queue" size={17} />全部加入队列</button></div></div>
      </section>
      {albums.length ? <section className="artist-albums"><div className="section-rule">参与专辑 · {albums.length}</div><div className="artist-album-row">{albums.map((al) => <button key={al.id} onClick={() => onOpenAlbum(al.id)} className="artist-album-tile"><span className="artist-album-cover"><Cover cover={al.cover} title={al.name} seed={al.id} /></span><b>{al.name}</b><small>{al.year || '—'} · {al.trackCount} 首</small></button>)}</div></section> : null}
      <section className="detail-tracklist"><div className="detail-list-head"><span className="kicker">TRACKS / 曲目</span><span className="mono">{String(tracks.length).padStart(2, '0')} CUTS</span></div>{tracks.map((t, i) => <DetailRow key={t.id} t={t} index={i} playing={playingId === t.id} onPlay={() => void onPlay(t)} onFav={() => void toggleFav(t)} onPick={() => setPick([t])} disabledQueue={!!s.app?.playback.remote} />)}</section>
      <PlaylistPicker tracks={pick} onClose={() => setPick(null)} />
    </div>
  );
}
