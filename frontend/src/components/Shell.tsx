import { useEffect } from 'react';
import { store, useAero, type RouteName } from '../lib/store';
import { cx } from '../lib/format';
import { useLivePosition } from '../lib/hooks';
import { AeroMark, Icon, type IconName } from './Icon';
import { Cover, RemoteCover } from './Cover';
import { currentLocalTrack } from './PlayerDock';
import { SceneTopControl } from './SceneDeck';

const TOPMETA: Record<RouteName, { n: string; zh: string; en: string }> = {
  home: { n: '01', zh: '今日航报', en: 'Daily Orbit' }, library: { n: '02', zh: '曲库索引', en: 'Library Index' }, radio: { n: '03', zh: '轨道电台', en: 'Orbital Radio' },
  archive: { n: '04', zh: '聆听周刊', en: 'Listening Almanac' }, sources: { n: '05', zh: '来源档案', en: 'Source Ledger' }, settings: { n: '06', zh: '飞行控制台', en: 'Flight Config' }, now: { n: '07', zh: '正在播放', en: 'Now Transmitting' },
};

const NAV: { name: RouteName | 'search'; label: string; en: string; icon: IconName; n: string }[] = [
  { name: 'home', label: '首页', en: 'Front Page', icon: 'home', n: '01' },
  { name: 'search', label: '搜索', en: 'Search All', icon: 'search', n: '02' },
  { name: 'library', label: '曲库', en: 'Library', icon: 'record', n: '03' },
  { name: 'radio', label: '电台', en: 'Radio', icon: 'radio', n: '04' },
  { name: 'archive', label: '周刊', en: 'Almanac', icon: 'history', n: '05' },
  { name: 'sources', label: '来源', en: 'Sources', icon: 'globe', n: '06' },
];

export function Sidebar() {
  const s = useAero(); const collapsed = s.ui.sidebarCollapsed;
  useEffect(() => { try { localStorage.setItem('aero.sidebar', collapsed ? '1' : '0'); } catch {} }, [collapsed]);
  const go = (name: string) => { if (name === 'search') store.openSearch(); else store.navigate('/' + (name === 'home' ? '' : name)); };
  return (
    <aside className={cx('sidebar', collapsed && 'collapsed')} aria-label="主导航">
      <div className="side-brand">
        <button className="brand-btn" onClick={() => store.navigate('/')} aria-label="Aero Music 首页">
          <AeroMark size={collapsed ? 38 : 42} />
          {!collapsed ? <div className="brand-type"><div className="brand-word display">AERO</div><div className="brand-sub"><span>航迹频率</span><i>MUSIC PRESS</i></div></div> : null}
        </button>
        {!collapsed ? <div className="brand-issue"><span className="mono">VOL. 04</span><span className="brand-issue-line" /><span className="mono">2026</span></div> : null}
      </div>
      <div className="side-rule">{!collapsed ? <span className="kicker">INDEX / 刊物目录</span> : <span className="side-dot" />}</div>
      <nav className="side-nav" aria-label="主要页面">
        {NAV.map((item) => {
          const active = s.route.name === item.name;
          return (
            <button key={item.name} className={cx('nav-item', active && 'active')} aria-current={active ? 'page' : undefined} onClick={() => go(item.name)} title={collapsed ? item.label : undefined}>
              <span className="nav-n mono">{item.n}</span><span className="nav-ic"><Icon name={item.icon} size={20} /></span><span className="nav-label">{item.label}</span>{!collapsed ? <span className="nav-en mono">{item.en}</span> : null}
              {item.name === 'search' && !collapsed ? <kbd className="nav-kbd mono">Ctrl K</kbd> : null}
              {item.name === 'library' && s.stats?.tracks ? <span className="nav-badge mono">{s.stats.tracks}</span> : null}
            </button>
          );
        })}
      </nav>
      <div className="side-rule side-rule-space">{!collapsed ? <span className="kicker">ON THIS SHELF / 本期</span> : <span className="side-dot" />}</div>
      {!collapsed ? (
        <div className="side-now">
          {s.stats && s.stats.tracks > 0 ? (
            <>
              <div className="side-now-label"><span className="mono">NOW IN PRINT</span><span className="side-live-dot" /></div>
              <div className="side-now-title">{s.albums[0]?.name || s.favorites[0]?.title || '你的第一张唱片'}</div>
              <div className="side-now-meta">{s.albums[0]?.albumArtist || s.albums[0]?.artists?.[0]?.name || '等待你的收藏'} · {s.stats.albums} 张专辑</div>
              <button className="side-go mono" onClick={() => store.navigate('/library?tab=albums')}>翻开曲库 <Icon name="arrowRight" size={13} /></button>
            </>
          ) : (
            <><div className="side-now-label"><span className="mono">PRESS ROOM IDLE</span></div><div className="side-now-title">等一首歌<br />把版面点亮</div><div className="side-now-meta">添加音乐目录，开始排版你的曲库。</div></>
          )}
        </div>
      ) : null}
      <div className="side-bottom">
        <button className="nav-item side-settings" onClick={() => store.navigate('/settings')} title={collapsed ? '设置' : undefined}>
          <span className="nav-ic"><Icon name="sliders" size={20} /></span><span className="nav-label">设置</span>{!collapsed ? <span className="nav-en mono">Settings</span> : null}
        </button>
        <div className="side-foot">
          {!collapsed ? <><div className="side-foot-row"><span className="side-status-dot" data-online={s.connection === 'ready'} /><span className="mono">{s.transportKind === 'device' ? 'DEVICE ENGINE' : 'LOCAL ENGINE'} · {s.runtimeInfo?.version || '0.5.0'}</span></div><div className="side-foot-device">{s.transportKind === 'device' ? '设备本地 · 完全离线' : (s.info?.audioDevice || s.caps?.audio?.deviceName || '共享音频输出')}</div></> : null}
          <button className="side-collapse ic-btn tip" onClick={() => store.toggleSidebar()} aria-label={collapsed ? '展开侧栏' : '收起侧栏'} data-tip={collapsed ? '展开侧栏' : '收起侧栏'}><Icon name={collapsed ? 'chevronRight' : 'chevronLeft'} size={16} /></button>
        </div>
      </div>
    </aside>
  );
}

export function Topbar() {
  const s = useAero(); const meta = TOPMETA[s.route.name];
  const resolved = (typeof document !== 'undefined' && document.documentElement.dataset.theme) || 'light';
  const isDevice = s.transportKind === 'device';
  const connText = isDevice ? '设备离线引擎' : s.connection === 'ready' ? '引擎在线 · 本机' : s.connection === 'reconnecting' ? '重连中' : '已断开';
  const toggleTheme = () => void store.setTheme({ mode: resolved === 'dark' ? 'light' : 'dark' });
  return (
    <header className="topbar">
      <div className="topbar-mobile-brand"><AeroMark size={28} /><span className="display">AERO</span><span className="mono">航迹频率</span></div>
      <div className="topbar-title">
        <span className="topbar-num display">{meta.n}</span>
        <span className="topbar-divider" aria-hidden="true" />
        <div className="topbar-titles"><h1>{meta.zh}</h1><span className="kicker">{meta.en} <i>/</i> AERO MUSIC</span></div>
      </div>
      <div className="topbar-actions">
        <SceneTopControl />
        <span className={cx('conn-chip mono', s.connection !== 'ready' && 'is-offline')} title={connText}><span className="conn-dot" />{connText}</span>
        <button className="topbar-search" onClick={() => store.openSearch()} aria-label="打开全域搜索"><Icon name="search" size={16} /><span>搜索音乐、歌手、专辑…</span><kbd className="mono">Ctrl K</kbd></button>
        <button className="ic-btn topbar-theme tip" onClick={toggleTheme} aria-label={resolved === 'dark' ? '切换到日间纸本主题' : '切换到深空夜航主题'} data-tip={resolved === 'dark' ? '日间纸本' : '深空夜航'}><Icon name={resolved === 'dark' ? 'sun' : 'moon'} size={19} /></button>
        <button className="ic-btn topbar-queue tip" onClick={() => store.toggleQueue()} aria-label="打开播放队列" data-tip="播放队列"><Icon name="queue" size={19} /></button>
      </div>
    </header>
  );
}

export function MobileNav() {
  const s = useAero(); const isDevice = s.transportKind === 'device';
  const pb = s.app?.playback; const local = currentLocalTrack(pb, s.app?.queue, s.samples); const remote = pb?.remote; const live = useLivePosition(pb);
  const hasTrack = !!(remote || local || pb?.trackId); const playing = pb?.status === 'playing';
  const tabs: { key: string; label: string; icon: IconName; active: boolean; onClick: () => void }[] = [
    { key: 'home', label: '首页', icon: 'home', active: s.route.name === 'home', onClick: () => store.navigate('/') },
    { key: 'search', label: '搜索', icon: 'search', active: s.route.name === 'library' && s.ui.search.open, onClick: () => store.openSearch() },
    { key: 'library', label: '曲库', icon: 'record', active: s.route.name === 'library' && !s.ui.search.open, onClick: () => store.navigate('/library') },
    isDevice
      ? { key: 'now', label: '正在播放', icon: 'mic', active: s.route.name === 'now', onClick: () => store.navigate('/now') }
      : { key: 'radio', label: '电台', icon: 'radio', active: s.route.name === 'radio', onClick: () => store.navigate('/radio') },
    { key: 'mine', label: '我的', icon: 'user', active: s.route.name === 'settings' || s.route.name === 'sources', onClick: () => store.navigate('/settings?tab=appearance') },
  ];
  if (s.route.name === 'now') return null;
  return (
    <div className="mobile-bottom">
      {hasTrack ? (
        <div className={cx('mini-player', playing && 'is-playing')} role="region" aria-label="迷你播放器">
          <div className="mini-progress" aria-hidden="true"><span style={{ width: `${pb?.durationMs ? Math.min(100, (live / pb.durationMs) * 100) : 0}%` }} /></div>
          <button className="mini-main" onClick={() => store.navigate('/now')} aria-label={`打开正在播放：${remote ? remote.title : local?.title || ''}`}>
            <span className="mini-cover">{remote ? <RemoteCover track={{ ...remote, coverRef: (s.ui as any).remoteTrack?.coverRef }} /> : local ? <Cover cover={local.cover} title={local.title} seed={local.id} /> : null}</span>
            <span className="mini-text"><span className="mini-title">{remote ? remote.title : local?.title || '正在播放'}</span><span className="mini-artist">{remote ? remote.artists.join(' / ') + (remote.preview ? ' · 预览' : ' · 在线') : local ? (local.artists.map((a) => a.name).join(' / ') || '未知艺术家') : ''}</span></span>
          </button>
          <button className="mini-btn mini-play" aria-label={playing ? '暂停' : '播放'} onClick={() => { if (playing) void store.pause(); else void store.togglePlayback(); }}><Icon name={playing ? 'pause' : 'play'} size={20} /></button>
          <button className="mini-btn" aria-label="播放队列" onClick={() => store.toggleQueue()}><Icon name="queue" size={20} /></button>
        </div>
      ) : null}
      <nav className="mobile-tabs" aria-label="移动端主导航">
        {tabs.map((t) => <button key={t.key} className={cx('mobile-tab', t.active && 'active')} aria-current={t.active ? 'page' : undefined} onClick={t.onClick}><Icon name={t.icon} size={22} strokeWidth={t.active ? 2.1 : 1.7} /><span>{t.label}</span></button>)}
      </nav>
    </div>
  );
}
