import { useEffect, useState } from 'react';
import { store, useAero } from '../../lib/store';
import { cx, fmtTimeLong } from '../../lib/format';
import { Icon, type IconName } from '../../components/Icon';
import { TracksTab } from './TracksTab';
import { AlbumsTab } from './AlbumsTab';
import { ArtistsTab } from './ArtistsTab';
import { GenresTab } from './GenresTab';
import { FoldersTab } from './FoldersTab';
import { PlaylistsTab } from './PlaylistsTab';
import { SmartTab } from './SmartTab';
import { ToolsTab } from './ToolsTab';
import { OrbitMap } from './OrbitMap';
import { TagDesk } from './TagDesk';

type TabKey = 'tracks' | 'albums' | 'artists' | 'orbit' | 'genres' | 'folders' | 'playlists' | 'smart' | 'tags' | 'tools';
const TABS: { key: TabKey; label: string; en: string; icon: IconName }[] = [
  { key: 'tracks', label: '歌曲', en: 'Tracks', icon: 'list' }, { key: 'albums', label: '专辑', en: 'Albums', icon: 'disc' }, { key: 'artists', label: '艺人', en: 'Artists', icon: 'user' },
  { key: 'orbit', label: '轨道图', en: 'Orbit Map', icon: 'satellite' },
  { key: 'genres', label: '流派', en: 'Genres', icon: 'layers' }, { key: 'folders', label: '文件夹', en: 'Folders', icon: 'folder' }, { key: 'playlists', label: '歌单', en: 'Playlists', icon: 'playlist' },
  { key: 'smart', label: '智能歌单', en: 'Smart Rules', icon: 'sparkles' }, { key: 'tools', label: '整理与修复', en: 'Repair Desk', icon: 'shield' },
  { key: 'tags', label: '标签勘误', en: 'Errata Desk', icon: 'edit' },
];

export function LibraryPage() {
  const s = useAero(); const q = new URLSearchParams(window.location.search);
  const requested = (s.route.tab || q.get('tab') || 'tracks') as TabKey; const tab: TabKey = TABS.some((t) => t.key === requested) ? requested : 'tracks';
  const albumId = q.get('album'); const artistId = q.get('artist'); const playlistId = q.get('playlist'); const genreId = q.get('genre'); const genreName = q.get('gname') || '流派'; const isDevice = s.transportKind === 'device';
  const [busyPlay, setBusyPlay] = useState(false); const [busyRadio, setBusyRadio] = useState(false);
  useEffect(() => { document.title = '曲库索引 · AERO'; }, []);
  useEffect(() => { const wrap = document.querySelector('.library-tabs-wrap') as HTMLElement | null; const el = document.querySelector('.lib-tab.is-active') as HTMLElement | null; if (!wrap || !el) return; const wr = wrap.getBoundingClientRect(); const er = el.getBoundingClientRect(); if (er.left < wr.left + 8 || er.right > wr.right - 8) wrap.scrollLeft += er.left - wr.left - (wrap.clientWidth - er.width) / 2; }, [tab]);
  const goto = (patch: Record<string, string | null>) => { const next = new URLSearchParams(window.location.search); for (const [k, v] of Object.entries(patch)) { if (v == null) next.delete(k); else next.set(k, v); } const rt = next.get('runtime'); const clean = new URLSearchParams(); for (const [k, v] of next.entries()) if (k !== 'runtime') clean.set(k, v); let url = '/library' + (clean.toString() ? '?' + clean.toString() : ''); if (rt) url += (url.includes('?') ? '&' : '?') + 'runtime=' + rt; store.navigate(url); };
  const playAll = async () => { setBusyPlay(true); try { const r = await store.rpc('library.listTracks', { limit: 500, sort: 'title', order: 'asc' }); const ids = (r.items || []).filter((t: any) => t.availability === 'available').map((t: any) => t.id); if (ids.length) await store.playIds(ids, 0); else store.toast({ title: '曲库里还没有可播放的曲目' }); } catch (e) { store.reportError(e, '播放全部'); } finally { setBusyPlay(false); } };
  const radioRoam = async () => { setBusyRadio(true); try { const r = await store.rpc('radio.start', { kind: 'library', limit: 80, play: true }); store.toast({ kind: 'success', title: '曲库漫游已启程', body: '从可用曲目洗牌并切到随机播放。', duration: 2400 }); } catch (e) { store.reportError(e, '随机漫游'); } finally { setBusyRadio(false); } };
  const counts: Partial<Record<TabKey, number | undefined>> = { tracks: s.stats?.tracks, albums: s.stats?.albums, artists: s.stats?.artists, genres: new Set(s.samples.flatMap((t) => (t.genres || []).map((g) => g.id))).size, folders: s.roots.length, playlists: s.playlists.length };
  const detailOpen = (tab === 'albums' && albumId) || (tab === 'artists' && artistId) || (tab === 'playlists' && playlistId) || (tab === 'genres' && genreId);
  const visibleTabs = TABS.filter((t) => !(isDevice && (t.key === 'smart' || t.key === 'tools' || t.key === 'orbit' || t.key === 'tags')));
  return (
    <div className="page library-page">
      <header className="library-hero">
        <div className="library-hero-copy">
          <div className="kicker">THE ARCHIVE / 曲库索引 <span className="mono">· {s.transportKind === 'device' ? 'ON-DEVICE EDITION' : 'LOCAL EDITION'}</span></div>
          <h1>{isDevice ? '随身的唱片册' : '你的唱片档案馆'}<span className="hero-period">.</span></h1>
          <p>{s.stats?.tracks ? <>共 <b className="mono">{s.stats.tracks}</b> 首曲目，<b className="mono">{s.stats.albums}</b> 张专辑，<b className="mono">{s.stats.artists}</b> 位艺术家，总时长 <b>{fmtTimeLong(s.stats.totalDurationMs)}</b>。{s.stats.missingTracks || s.stats.offlineTracks ? <span className="library-warn"><Icon name="alert" size={14} />{s.stats.offlineTracks} 首离线 · {s.stats.missingTracks} 首失效</span> : null}</> : '这里会收纳你的全部音乐。添加音乐目录后，Aero 为你整理标签、封面与索引。'}</p>
        </div>
        <div className="library-hero-actions">
          <button className="btn btn-primary" onClick={() => void playAll()} disabled={busyPlay || !s.stats?.availableTracks}><Icon name={busyPlay ? 'clock' : 'play'} size={17} />{busyPlay ? '正在起播…' : '播放全部'}</button>
          {!isDevice && s.caps?.personalization ? <button className="btn btn-gold" onClick={() => void radioRoam()} disabled={busyRadio || !s.stats?.availableTracks}><Icon name="shuffle" size={16} />{busyRadio ? '正在洗牌…' : '随机漫游'}</button> : null}
        </div>
        <div className="library-hero-deco" aria-hidden="true"><span className="lh-num display">{String(s.stats?.tracks ?? 0).padStart(2, '0')}</span><span className="lh-label mono">TITLES<br />CATALOGUED</span><span className="lh-ring" /></div>
      </header>
      <div className="library-tabs-wrap">
        <nav className="library-tabs" role="tablist" aria-label="曲库分类">
          {visibleTabs.map((t) => { const active = tab === t.key; return <button key={t.key} role="tab" aria-selected={active} className={cx('lib-tab', active && 'is-active')} onClick={() => goto({ tab: t.key, album: null, artist: null, playlist: null, genre: null, gname: null })}><Icon name={t.icon} size={16} /><span>{t.label}</span>{counts[t.key] != null ? <span className="lib-tab-n mono">{String(counts[t.key]).padStart(2, '0')}</span> : null}</button>; })}
        </nav>
      </div>
      <div className={cx('library-body', detailOpen && 'is-detail')} role="tabpanel">
        {tab === 'tracks' ? <TracksTab /> : null}
        {tab === 'albums' ? <AlbumsTab albumId={albumId} onOpen={(id) => goto({ album: id })} onBack={() => goto({ album: null })} /> : null}
        {tab === 'artists' ? <ArtistsTab artistId={artistId} onOpen={(id) => goto({ artist: id })} onBack={() => goto({ artist: null })} /> : null}
        {tab === 'orbit' && !isDevice ? <OrbitMap /> : null}
        {tab === 'genres' ? (genreId ? <div className="genre-tracks"><button className="detail-back" onClick={() => goto({ genre: null, gname: null })}><Icon name="chevronLeft" size={17} />风格索引 <span className="mono">/ {genreName}</span></button><div className="genre-detail-head"><span className="kicker">GENRE IN FOCUS</span><h2>{genreName}</h2></div><TracksTab genre={{ id: genreId, name: genreName }} onClearGenre={() => goto({ genre: null, gname: null })} /></div> : <GenresTab onOpen={(id, name) => goto({ genre: id, gname: name })} />) : null}
        {tab === 'folders' ? <FoldersTab /> : null}
        {tab === 'playlists' ? <PlaylistsTab playlistId={playlistId} onOpen={(id) => goto({ playlist: id })} onBack={() => goto({ playlist: null })} /> : null}
        {tab === 'smart' && !isDevice ? <SmartTab /> : null}
        {tab === 'tools' && !isDevice ? <ToolsTab /> : null}
        {tab === 'tags' && !isDevice ? <TagDesk /> : null}
      </div>
    </div>
  );
}
