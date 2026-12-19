import { useEffect, useMemo, useState } from 'react';
import { store, useAero } from '../lib/store';
import { cx, fmtTime, fmtTimeLong, fmtDate, artistNames, firstArtist, hashStr } from '../lib/format';
import { useVisibility } from '../lib/hooks';
import { Cover } from '../components/Cover';
import { Icon } from '../components/Icon';
import { EmptyState } from '../components/Overlays';
import { DeviceImportButton } from '../components/DeviceImport';
import { SceneStrip } from '../components/SceneDeck';
import type { Album, ThemeDescriptor, Track } from '../lib/types';

const WEEK = ['星期日', '星期一', '星期二', '星期三', '星期四', '星期五', '星期六'];
const THEME_ORDER = ['nightVoyage', 'morningOrbit', 'focusFlow', 'retroSignal'];

function pickTheme(themes: ThemeDescriptor[]): ThemeDescriptor | null {
  if (!themes.length) return null;
  const h = new Date().getHours(); const want = h >= 5 && h < 12 ? 'morningOrbit' : h >= 12 && h < 18 ? 'focusFlow' : h >= 18 && h < 23 ? 'retroSignal' : 'nightVoyage';
  return themes.find((t) => t.id === want && t.trackCount > 0) || themes.find((t) => t.trackCount > 0) || themes.find((t) => t.id === want) || themes[0];
}
export async function playAlbum(album: Album) {
  try {
    const d = await store.rpc('library.getAlbum', { albumId: album.id });
    const ids = (d.tracks || []).filter((t: Track) => t.availability === 'available').map((t: Track) => t.id);
    if (!ids.length) { store.toast({ title: '这张专辑里暂时没有可播放的曲目' }); return; }
    await store.playIds(ids, 0);
  } catch (e) { store.reportError(e, '播放专辑'); }
}
export async function playPlaylistById(id: string) {
  try { const d = await store.rpc('playlist.get', { playlistId: id }); const ids = (d.items || []).map((i: any) => i.track).filter((t: Track | undefined) => t && t.availability === 'available').map((t: Track) => t.id); if (!ids.length) { store.toast({ title: '这个歌单暂时没有可播放的曲目' }); return; } await store.playIds(ids, 0); } catch (e) { store.reportError(e, '播放歌单'); }
}

export function Home() {
  const s = useAero(); const stats = s.stats; const albums = s.albums; const playing = s.app?.playback.status === 'playing'; const visible = useVisibility();
  const [busyHero, setBusyHero] = useState(false); const [busyTheme, setBusyTheme] = useState(false);
  const featured = useMemo(() => { if (!albums.length) return null; return [...albums].sort((a, b) => b.trackCount - a.trackCount || (a.name.length - b.name.length))[0]; }, [albums]);
  const featuredTracks = useMemo(() => s.samples.filter((t) => t.album?.id === featured?.id).slice(0, 4), [s.samples, featured?.id]);
  const theme = useMemo(() => pickTheme(s.themes), [s.themes]);
  const now = new Date();
  const featuredTitle = featured?.name || ''; const titleParts = featuredTitle.length >= 4 ? [featuredTitle.slice(0, Math.ceil(featuredTitle.length / 2)), featuredTitle.slice(Math.ceil(featuredTitle.length / 2))] : [featuredTitle];
  const currentId = s.app?.playback.remote ? null : s.app?.playback.trackId;
  const samples = useMemo(() => [...s.samples].sort((a, b) => (b.dateAddedMs || 0) - (a.dateAddedMs || 0) || a.title.localeCompare(b.title, 'zh-CN')).slice(0, 6), [s.samples]);
  const history = s.history.filter((h) => h.track).slice(0, 4);
  const [busyAlbum, setBusyAlbum] = useState<string | null>(null);

  useEffect(() => { document.title = '今日航报 · AERO / 航迹频率'; }, []);
  if (!s.booted) return null;
  if (stats && stats.tracks === 0 && s.roots.length === 0) return <HomeEmpty />;
  if (stats && stats.tracks === 0 && s.scan.running) return <HomeScanning />;

  const openAlbum = (id: string) => store.navigate('/library?tab=albums&album=' + encodeURIComponent(id));
  const heroPlay = async () => { if (!featured) return; setBusyHero(true); try { await playAlbum(featured); } finally { setBusyHero(false); } };
  const themePlay = async () => {
    if (!theme) return; setBusyTheme(true); try { const r = await store.rpc('personalize.themeTracks', { themeId: theme.id, play: true, limit: 30 }); store.toast({ kind: 'success', title: `主题电台已启动 · ${r.theme?.name || theme.name}`, body: `${r.items?.length || 0} 首来自你的本地曲库${r.items?.[0]?.reasons?.[0] ? ' · ' + r.items[0].reasons[0] : ''}`, duration: 3200 }); } catch (e) { store.reportError(e, '启动主题电台'); } finally { setBusyTheme(false); } };
  const albumQuick = async (a: Album) => { setBusyAlbum(a.id); try { await playAlbum(a); } finally { setBusyAlbum(null); } };
  const pctPlayed = stats && stats.tracks ? Math.round(((stats.availableTracks || 0) / stats.tracks) * 100) : 100;

  return (
    <div className="page home-page" data-playing={playing && visible ? 'true' : 'false'}>
      <div className="home-mast">
        <div className="mast-left"><span className="kicker">AERO DAILY · 今日航报</span><span className="mast-slash">/</span><span className="mono">{fmtDate(now.getTime())} · {WEEK[now.getDay()]}</span></div>
        <div className="mast-right mono"><span>ISSUE 004</span><span className="mast-dot" /><span>航迹频率编辑部</span></div>
      </div>

      <section className="home-hero" aria-label="本期封面故事">
        <div className="hero-poster">
          <div className="hero-grid-lines" aria-hidden="true" />
          <div className="hero-orbit" aria-hidden="true"><span className="orbit-ring r1" /><span className="orbit-ring r2" /><span className="orbit-planet" /><span className="orbit-cross c1">+</span><span className="orbit-cross c2">+</span><span className="orbit-cross c3">+</span><span className="sputnik"><i /></span></div>
          {featured ? (
            <>
              <div className="hero-copy">
                <div className="hero-kicker"><span className="hero-kicker-bar" />封面故事 · COVER STORY <span className="mono">/ 01</span></div>
                <h1 className="hero-title">{titleParts.map((p, i) => <span key={i}>{p}</span>)}</h1>
                <div className="hero-byline"><span className="hero-artist">{featured.albumArtist || artistNames(featured as any)}</span><span className="hero-byline-slash">//</span><span>{featured.year || '—'} · {featured.trackCount} 首 · {fmtTimeLong(featured.durationMs)}</span></div>
                <p className="hero-desc">把整张专辑交给此刻。{theme ? `与「${theme.name}」同一频率，` : ''}让声音从第一首开始，沿着轨道一路播完。</p>
                <div className="hero-actions">
                  <button className="hero-play" onClick={() => void heroPlay()} disabled={busyHero || !featured.trackCount}><span className="hero-play-ico"><Icon name={busyHero ? 'clock' : 'play'} size={22} /></span><span><b>{busyHero ? '正在起播…' : '播放整张专辑'}</b><small className="mono">PLAY ALBUM · {featured.trackCount} TRACKS</small></span></button>
                  <button className="hero-link" onClick={() => openAlbum(featured.id)}>翻看曲目 <Icon name="arrowRight" size={16} /></button>
                </div>
                {featuredTracks.length ? <ol className="hero-tracklist">{featuredTracks.slice(0, 3).map((t, i) => <li key={t.id}><button onClick={() => void store.playTrack(t, (featuredTracks.length ? s.samples.filter((x) => x.album?.id === featured.id).map((x) => x.id) : [t.id]))}><span className="mono">0{i + 1}</span><span>{t.title}</span><em className="mono">{fmtTime(t.durationMs)}</em></button></li>)}</ol> : null}
              </div>
              <div className="hero-art">
                <div className="hero-cover-frame"><Cover cover={featured.cover} title={featured.name} seed={featured.id} eager /></div>
                <div className="hero-stamp" aria-hidden="true"><span className="display">AERO</span><span className="mono">封面主打</span><span className="mono">NO. 004</span></div>
                <div className="hero-vertical display" aria-hidden="true">FREQUENCY OF THE NIGHT</div>
                <div className="sputnik-status mono" aria-hidden="true"><i />SPUTNIK TRANSIT {playing && visible ? '● LIVE' : '○ STANDBY'}</div>
              </div>
            </>
          ) : <div className="hero-placeholder"><h1 className="hero-title"><span>等待</span><span>起播</span></h1></div>}
        </div>

        <aside className="hero-side">
          <div className="side-poster">
            <div className="side-poster-head"><span className="kicker">TONIGHT'S FREQUENCY</span><span className="mono">AUTO / {now.getHours().toString().padStart(2, '0')}:{now.getMinutes().toString().padStart(2, '0')}</span></div>
            {theme ? (
              <>
                <div className="theme-big display">{(theme.name.length >= 4 ? [theme.name.slice(0, Math.ceil(theme.name.length / 2)), theme.name.slice(Math.ceil(theme.name.length / 2))] : [theme.name]).map((part, i) => <span key={i}>{part}</span>)}</div>
                <div className="theme-label"><span className="tag solid-navy">此刻推荐</span><b>{theme.name}</b></div>
                <p>{theme.description}</p>
                <div className="theme-foot"><span className="mono">{theme.trackCount} TRACKS MATCHED</span><button className="theme-btn" onClick={() => void themePlay()} disabled={busyTheme || theme.trackCount === 0}>{busyTheme ? '正在选曲…' : theme.trackCount === 0 ? '暂无匹配曲目' : '开启电台'} <Icon name="arrowRight" size={15} /></button></div>
              </>
            ) : <div className="theme-empty"><p>给曲库添几首带流派或标签的歌，这里就会出现属于此刻的电台。</p></div>}
            <div className="side-poster-art" aria-hidden="true"><span /><span /><span /></div>
          </div>
          <div className="side-stats">
            <div className="stat-main"><span className="stat-main-num display">{String(stats?.tracks ?? 0).padStart(2, '0')}</span><div><b>在架曲目</b><span className="mono">TRACKS IN ORBIT</span></div></div>
            <div className="stat-grid">
              <div><b className="display">{String(stats?.albums ?? 0).padStart(2, '0')}</b><span>张专辑</span></div>
              <div><b className="display">{String(stats?.artists ?? 0).padStart(2, '0')}</b><span>位艺术家</span></div>
              <div><b className="display">{fmtTimeLong(stats?.totalDurationMs || 0).replace(' ', '')}</b><span>总时长</span></div>
              <div><b className="display">{String(stats?.favorites ?? 0).padStart(2, '0')}</b><span>枚收藏</span></div>
            </div>
            <div className="stat-meter"><div className="stat-meter-head"><span className="mono">LIBRARY READINESS</span><span className="mono">{pctPlayed}%</span></div><div className="meter-track"><span style={{ width: `${pctPlayed}%` }} /></div></div>
          </div>
        </aside>
      </section>

      <SceneStrip />

      <section className="home-section home-albums">
        <header className="section-head">
          <div><div className="kicker">NEW ARRIVALS / 入库新声</div><h2>新到唱片 <span className="display">New Pressings</span></h2></div>
          <button className="section-more" onClick={() => store.navigate('/library?tab=albums')}>全部唱片 <span className="mono">{String(albums.length).padStart(2, '0')}</span> <Icon name="arrowRight" size={16} /></button>
        </header>
        <div className="album-row">
          {albums.slice(0, 6).map((a, i) => (
            <article key={a.id} className={cx('album-tile', `tile-${i % 6}`)}>
              <div className="album-tile-art">
                <button className="album-tile-cover" onClick={() => openAlbum(a.id)} aria-label={`查看专辑 ${a.name}`}><Cover cover={a.cover} title={a.name} seed={a.id} /></button>
                <button className="album-tile-play" aria-label={`播放专辑 ${a.name}`} onClick={() => void albumQuick(a)} disabled={busyAlbum === a.id}>{busyAlbum === a.id ? <span className="mini-spin spin" /> : <Icon name="play" size={19} />}</button>
                <span className="album-tile-no mono">{String(i + 1).padStart(2, '0')}</span>
              </div>
              <button className="album-tile-info" onClick={() => openAlbum(a.id)}><span className="album-tile-name">{a.name}</span><span className="album-tile-artist">{a.albumArtist || a.artists?.[0]?.name || '未知艺术家'} <i>·</i> {a.year || '—'}</span><span className="album-tile-track mono">{a.trackCount} TRACKS · {fmtTimeLong(a.durationMs)}</span></button>
            </article>
          ))}
        </div>
      </section>

      <section className="home-lower">
        <div className="home-picks">
          <header className="section-head compact"><div><div className="kicker">FROM THE ARCHIVE / 曲库精选</div><h2>从架子上取一张 <span className="display">Spin Picks</span></h2></div><button className="section-more" onClick={() => store.navigate('/library?tab=tracks')}>全部曲目 <Icon name="arrowRight" size={15} /></button></header>
          <div className="pick-list">
            {samples.map((t, i) => {
              const isCur = currentId === t.id; const isPlaying = isCur && playing;
              return (
                <div key={t.id} className={cx('pick-row', isCur && 'is-current')}>
                  <span className="pick-no mono">{isPlaying ? <span className="playing-bars"><i /><i /><i /></span> : String(i + 1).padStart(2, '0')}</span>
                  <button className="pick-main" onClick={() => void store.playTrack(t, s.samples.map((x) => x.id))} aria-label={`播放 ${t.title}`}>
                    <span className="pick-cover"><Cover cover={t.cover} title={t.album?.name || t.title} seed={t.id} /></span>
                    <span className="pick-text"><span className="pick-title">{t.title}</span><span className="pick-artist">{artistNames(t)} · {t.album?.name || '单曲'}</span></span>
                  </button>
                  <span className="pick-genre tag ink">{t.genres?.[0]?.name || t.format.toUpperCase()}</span>
                  <span className="pick-dur mono">{fmtTime(t.durationMs)}</span>
                  <button className={cx('ic-btn pick-fav', t.favorite && 'is-liked')} aria-label={t.favorite ? `取消收藏 ${t.title}` : `收藏 ${t.title}`} aria-pressed={t.favorite} onClick={() => void store.toggleFavorite(t.id)}><Icon name={t.favorite ? 'heartFill' : 'heart'} size={16} /></button>
                  <button className="pick-play ic-btn" aria-label={`播放 ${t.title}`} onClick={() => void store.playTrack(t, s.samples.map((x) => x.id))}><Icon name={isPlaying ? 'pause' : 'play'} size={15} /></button>
                </div>
              );
            })}
          </div>
        </div>
        <div className="home-journal">
          <header className="section-head compact"><div><div className="kicker">AIRPLAY LOG / 聆听记录</div><h2>刚刚听过 <span className="display">On Rotation</span></h2></div></header>
          {history.length ? (
            <ol className="journal-list">
              {history.map((h, i) => {
                const t = h.track!; return <li key={h.id}><button onClick={() => void store.playTrack(t, s.samples.map((x) => x.id))}><span className="journal-time mono">{new Date(h.startedAtMs).toTimeString().slice(0, 5)}</span><span className="journal-mark" aria-hidden="true" /><span className="journal-text"><b>{t.title}</b><span>{artistNames(t)} · {h.completed ? '完整聆听' : `听到 ${fmtTime(h.listenedMs)}`}</span></span><Icon name="arrowRight" size={14} /></button></li>;
              })}
            </ol>
          ) : (
            <div className="journal-empty"><div className="journal-record" aria-hidden="true"><span /><span /></div><h3>唱片还在转，故事等开始</h3><p>真正播放过的曲目才会出现在这里。挑一首上面的精选，记录第一张聆听印记。</p><button className="btn btn-sm btn-dark" disabled={!samples.length} onClick={() => samples[0] && void store.playTrack(samples[0], s.samples.map((x) => x.id))}><Icon name="play" size={13} />从第一首开始</button></div>
          )}
          {s.favorites.length ? <div className="journal-favs"><span className="kicker">收藏夹 · FAVORITES</span><div className="journal-fav-chips">{s.favorites.slice(0, 4).map((t) => <button key={t.id} onClick={() => void store.playTrack(t, s.favorites.map((x) => x.id))}><Icon name="heartFill" size={11} />{t.title}</button>)}</div></div> : null}
        </div>
      </section>
      <footer className="home-colophon"><span>AERO MUSIC · 航迹频率</span><span className="mono">今日的版面，由你的曲库实时排印 · {fmtDate(now.getTime())}</span><span>END OF FRONT PAGE</span></footer>
    </div>
  );
}

function HomeEmpty() {
  const s = useAero(); const device = s.transportKind === 'device';
  return (
    <div className="page home-page home-empty-page">
      <div className="home-mast"><div className="mast-left"><span className="kicker">AERO DAILY · 今日航报</span><span className="mast-slash">/</span><span className="mono">{fmtDate(Date.now())}</span></div><div className="mast-right mono"><span>ISSUE 004</span><span className="mast-dot" /><span>{device ? '随身离线版' : '创刊号'}</span></div></div>
      <div className="empty-poster">
        <div className="empty-poster-copy"><div className="kicker">{device ? 'ON-DEVICE EDITION / 随身离线版' : 'ISSUE ZERO / 创刊号'}</div>{device ? <h1><span>把本机音乐</span><span>收进来。</span></h1> : <h1><span>这里还没有</span><span>唱片。</span></h1>}<p>{device ? '选择这台设备上的音频文件。Aero 会把副本、标签与封面存入本机应用的私有空间，全程不联网、不需要电脑。原始文件保持只读，不会上传任何地方。' : '你的音乐不会被上传、搬移或改写。Aero 只在原地为它们排好版，让每一首都触手可及。'}</p><div className="empty-poster-actions">{device ? <DeviceImportButton className="btn btn-gold btn-lg" label="选择本机音乐导入" /> : <button className="btn btn-gold btn-lg" onClick={() => { try { localStorage.removeItem('aero.onboarding.done.v1'); } catch {} store.setOnboarding(false); }}><Icon name="folder" size={18} />添加音乐文件夹</button>}<button className="btn btn-lg btn-quiet empty-ghost" onClick={() => store.navigate('/settings?tab=diagnostics')}>{device ? '查看离线引擎说明' : '先看看设置'}</button></div><div className="empty-poster-foot mono">{device ? 'ON-DEVICE STORAGE ONLY · ZERO NETWORK · NO DESKTOP REQUIRED' : 'LOCAL FILES ONLY · READ-ONLY SOURCE · SHARED AUDIO'}</div></div>
        <div className="empty-poster-art" aria-hidden="true"><span className="ep-circle" /><span className="ep-bar ep-bar1" /><span className="ep-bar ep-bar2" /><span className="ep-star ep-star1">+</span><span className="ep-star ep-star2">+</span><span className="ep-num display">00</span><span className="ep-cap mono">TRACKS<br />ON ORBIT</span></div>
      </div>
      {device ? <div className="empty-steps"><div><span className="display">01</span><b>从设备选择音频</b><p>支持 MP3、FLAC、M4A、AAC、OGG、Opus、WAV；浏览器会真实解析标签与内嵌封面。</p></div><div><span className="display">02</span><b>存入应用私有空间</b><p>元数据、封面与音频副本写入 IndexedDB；刷新或重新打开仍可离线使用。</p></div><div><span className="display">03</span><b>搜索、播放、整理</b><p>拼音检索、队列、收藏、歌单与历史都在本机完成，不向任何服务器发请求。</p></div></div> : <div className="empty-steps"><div><span className="display">01</span><b>选择音乐目录</b><p>支持 MP3、FLAC、M4A、AAC、OGG、Opus、WAV；原文件只读。</p></div><div><span className="display">02</span><b>自动识别标签与封面</b><p>内嵌封面、外置歌词、多歌手、多碟专辑都会被妥善归档。</p></div><div><span className="display">03</span><b>一键起播</b><p>本地搜索、队列、均衡器与歌词，全程离线可用。</p></div></div>}
    </div>
  );
}
function HomeScanning() {
  const s = useAero(); const p = s.scan;
  return <div className="page"><div className="scan-hero"><div className="kicker">SCANNING / 正在建立索引</div><h1>正在为你的唱片<br />编排版面<span className="blink-cursor">_</span></h1><div className="scan-progress-big"><span style={{ width: `${p.total ? Math.min(100, ((p.scanned || 0) / p.total) * 100) : 8}%` }} /></div><div className="scan-stats mono"><span>已检查 {p.scanned ?? 0}{p.total ? ` / ${p.total}` : ''}</span><span>新增 {p.added ?? 0}</span><span>更新 {p.updated ?? 0}</span></div>{p.currentPath ? <div className="scan-file mono">{p.currentPath}</div> : null}<button className="btn btn-quiet" onClick={() => void store.cancelScan()}>取消扫描</button></div></div>;
}
