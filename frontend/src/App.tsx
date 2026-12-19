import { Component, useEffect, useState, type ErrorInfo, type ReactNode } from 'react';
import { store, useAero } from './lib/store';
import { cx, fmtBytes, fmtDate } from './lib/format';
import { Sidebar, Topbar, MobileNav } from './components/Shell';
import { PlayerDock } from './components/PlayerDock';
import { QueueDrawer } from './components/QueueDrawer';
import { ToastHost, ConfirmHost, PromptHost } from './components/Overlays';
import { AeroMark, Icon } from './components/Icon';
import { SputnikArt } from './components/LineArt';
import { SceneModal } from './components/SceneDeck';
import { Home } from './pages/Home';
import { LibraryPage } from './pages/library/Library';
import { SearchOverlay } from './pages/SearchOverlay';
import { NowPlayingPage } from './pages/NowPlaying';
import { RadioPage } from './pages/RadioHub';
import { ArchivePage } from './pages/Archive';
import { SourcesPage } from './pages/SourcesPage';
import { SettingsPage } from './pages/settings/Settings';
import { Onboarding } from './pages/Onboarding';

class ErrorBoundary extends Component<{ children: ReactNode }, { error: Error | null }> {
  state = { error: null as Error | null };
  static getDerivedStateFromError(error: Error) { return { error }; }
  componentDidCatch(error: Error, info: ErrorInfo) { console.error('[Aero UI boundary]', error, info.componentStack); }
  render() { if (this.state.error) return <div className="crash-screen"><AeroMark size={52} /><div className="kicker">AERO SAFETY STOP / 界面保护</div><h1>这一页没有排好版。</h1><p>你的曲库与播放仍在后端安全运行。可以重新载入界面；若反复出现，请到诊断页复制版本信息反馈。</p><pre className="mono">{String(this.state.error?.message || this.state.error)}</pre><div><button className="btn btn-gold" onClick={() => this.setState({ error: null })}>重新渲染界面</button><button className="btn" onClick={() => { window.location.href = '/'; }}>回到首页</button></div></div>; return this.props.children; }
}

function Splash() {
  return <div className="boot-splash"><div className="boot-poster"><span className="boot-orbit o1" /><span className="boot-orbit o2" /><span className="boot-planet" /><div className="boot-sputnik" aria-hidden="true"><SputnikArt title="" /></div><AeroMark size={64} /><div className="boot-word display">AERO</div><div className="boot-cn">航迹频率 · 正在预热印刷机</div><div className="boot-bar"><span /></div><div className="boot-meta mono">LOADING THE FRONT PAGE · LOCAL ENGINE</div></div></div>;
}

function OfflineScreen({ error }: { error: string | null }) {
  const s = useAero();
  const [health, setHealth] = useState<any | null>(null);
  const [recovering, setRecovering] = useState(false);
  const [recoverErr, setRecoverErr] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    void store.refreshGatewayHealth().then((h) => { if (alive && h) setHealth(h); });
    return () => { alive = false; };
  }, [s.corruptDb, s.backendFatal, s.autoReconnectHalted]);

  const isCorrupt = s.corruptDb || !!health?.corruptDb;
  const backups: any[] = Array.isArray(health?.backups) ? health.backups : [];
  const latestBackup = backups[0] || null;
  const retry = () => { setRecoverErr(null); void store.refreshGatewayHealth(); void store.resync(); };
  const recoverNow = async () => {
    setRecovering(true);
    setRecoverErr(null);
    const res = await store.recoverLatestBackupFromGateway();
    setRecovering(false);
    if (!res.ok) {
      setRecoverErr(res.error || '未能从备份恢复');
      const h = await store.refreshGatewayHealth();
      if (h) setHealth(h);
    }
  };
  return (
    <div className="offline-screen">
      <div className="offline-card">
        <div className="offline-art" aria-hidden="true"><AeroMark size={44} /><span className="of-ring" /><span className="of-cross">×</span></div>
        <div className="kicker">{isCorrupt ? 'DATABASE RECOVERY / 数据库受损保护' : 'SIGNAL INTERRUPTED / 信号暂时中断'}</div>
        <h1>{isCorrupt ? '曲库主数据库无法打开，已暂停重启循环。' : '没有连上 Aero 的本地引擎。'}</h1>
        <p>{isCorrupt
          ? '检测到本地 SQLite 主库（aero.sqlite）损坏或格式异常。为保护你的数据，已自动停止后台重试；原始音频文件完全不受影响。恢复前会自动保留受损主库的取证副本。'
          : (error || '桌面网关或后端守护进程尚未就绪。界面不会用假数据代替真实曲库，正在等待重新连接。')}</p>
        {error ? <pre className="mono" style={{ maxHeight: 110, overflow: 'auto', fontSize: 12, padding: '8px 10px', background: 'rgba(0,0,0,0.06)', borderRadius: 6, textAlign: 'left' }}>{error}</pre> : null}
        {recoverErr ? <div className="inline-error" role="alert"><Icon name="alert" size={16} /><span>{recoverErr}</span></div> : null}
        <div className="offline-steps">
          {isCorrupt ? (
            <>
              <div><span className="display">01</span><b>{latestBackup ? `发现 ${backups.length} 份已校验安全备份` : '检查备份目录'}</b><small>{latestBackup ? `最新备份：${latestBackup.id}（${fmtDate(latestBackup.createdAtMs, { withTime: true })} · ${fmtBytes(latestBackup.byteSize)}）` : `未在 ${health?.dataDir || '数据目录'}\\backups 找到可用备份。`}</small></div>
              <div><span className="display">02</span><b>一键安全恢复（保留原库副本）</b><small>会先保存受损 aero.sqlite 的 pre-restore 取证副本，校验 SHA-256 与完整性后再恢复并重启引擎。</small></div>
              <div><span className="display">03</span><b>或使用离线 CLI 恢复</b><small>停止 Aero 后运行：resources\aero.exe --data-dir &quot;{health?.dataDir || '<dataDir>'}&quot; recover</small></div>
            </>
          ) : (
            <>
              <div><span className="display">01</span><b>稍等片刻再试</b><small>引擎启动通常只需几百毫秒，界面会自动重连。</small></div>
              <div><span className="display">02</span><b>确认桌面应用在运行</b><small>开发模式请先运行网关：在 frontend 目录执行 npm run gateway。</small></div>
              <div><span className="display">03</span><b>或在设备上离线使用</b><small>不连接电脑也可切换到本机离线引擎，导入手机或本机音频。</small></div>
            </>
          )}
        </div>
        <div className="offline-actions">
          {isCorrupt && latestBackup ? (
            <button className="btn btn-gold btn-lg" onClick={() => void recoverNow()} disabled={recovering}><Icon name="history" size={17} />{recovering ? '正在校验备份并恢复引擎…' : '从最近安全备份恢复并重启引擎'}</button>
          ) : null}
          <button className={isCorrupt && latestBackup ? 'btn btn-lg' : 'btn btn-gold btn-lg'} onClick={retry} disabled={recovering}><Icon name="refresh" size={17} />重新连接后端</button>
          <button className="btn btn-lg offline-device-btn" onClick={() => { window.location.href = '/?runtime=device'; }} disabled={recovering}>打开设备离线模式</button>
        </div>
      </div>
    </div>
  );
}

export default function App() {
  const s = useAero();
  useEffect(() => { void store.init(); }, []);
  useEffect(() => {
    const desktop = (window as any).aeroDesktop; if (desktop?.isElectron) document.documentElement.dataset.desktop = 'true';
    const off = desktop?.onCommand?.((cmd: string) => {
      if (cmd.startsWith('nav:')) store.navigate('/' + (cmd.slice(4) === 'home' ? '' : cmd.slice(4)));
      else if (cmd === 'search') store.openSearch(); else if (cmd === 'queue') store.toggleQueue(); else if (cmd === 'about') store.navigate('/settings?tab=diagnostics');
      else if (cmd === 'playback:toggle') { if (store.state.app?.playback.status === 'playing') void store.pause(); else void store.togglePlayback(); }
      else if (cmd === 'playback:next') void store.nextTrack(); else if (cmd === 'playback:prev') void store.prevTrack(); else if (cmd === 'playback:mute') void store.setMuted(!store.state.app?.playback.muted);
    });
    const typing = (t: EventTarget | null) => { const el = t as HTMLElement | null; return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable); };
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); if (store.state.ui.search.open) store.closeSearch(); else store.openSearch(); return; }
      if (typing(e.target) || e.ctrlKey || e.metaKey || e.altKey) return;
      if (e.key === '/' && !store.state.ui.search.open) { e.preventDefault(); store.openSearch(); return; }
      const st = store.state; if (e.key.toLowerCase() === 'n' && !st.ui.search.open && st.route.name !== 'now' && !st.ui.queueOpen && st.app) { e.preventDefault(); store.navigate('/now'); }
    };
    window.addEventListener('keydown', onKey);
    return () => { window.removeEventListener('keydown', onKey); off?.(); };
  }, []);
  if (!s.booted) return <Splash />;
  if (!s.app) return <OfflineScreen error={s.backendError} />;
  const now = s.route.name === 'now';
  const showOnboarding = s.transportKind === 'daemon' && !!s.stats && s.stats.tracks === 0 && !s.ui.onboardingDismissed && !now;
  return (
    <ErrorBoundary>
      <div className={cx('app-shell', s.ui.sidebarCollapsed && 'is-collapsed', now && 'is-now', !!s.ui.remoteTrack && false && 'remote-cover')}>
        <Sidebar />
        <div className="app-frame">
          <Topbar />
          <main id="main-scroll" className="app-main" aria-label="页面内容">
            {now ? <NowPlayingPage /> : s.route.name === 'home' ? <Home /> : s.route.name === 'library' ? <LibraryPage /> : s.route.name === 'radio' ? <RadioPage /> : s.route.name === 'archive' ? <ArchivePage /> : s.route.name === 'sources' ? <SourcesPage /> : <SettingsPage />}
          </main>
        </div>
        {!now ? <PlayerDock /> : null}
        {!now ? <MobileNav /> : null}
        <QueueDrawer />
        <SearchOverlay />
        <SceneModal />
        {showOnboarding ? <Onboarding /> : null}
        <ToastHost />
        <ConfirmHost />
        <PromptHost />
        {s.connection === 'reconnecting' && !now ? <div className="reconnect-banner" role="status"><span className="mini-spin spin" /><span>本地引擎正在重连，当前版面暂时保留…</span></div> : null}
        {!s.apiCompatible ? <div className="compat-banner" role="alert"><Icon name="alert" size={15} />后端 API 版本与当前前端不完全匹配，部分功能可能不可用。请确认后端与前端来自同一版本。</div> : null}
      </div>
    </ErrorBoundary>
  );
}
