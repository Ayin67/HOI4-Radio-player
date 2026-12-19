// Time-of-day Scenes UI: home band cards + global modal + topbar trigger (Round 5 #10).
import { useMemo, useState } from 'react';
import { store, useAero } from '../lib/store';
import { cx } from '../lib/format';
import { SCENES, enterScene, exitScene, recommendedScene, sceneById, sceneInPeriod, useActiveScene, type SceneDef, type SceneId } from '../lib/scenes';
import { Icon } from './Icon';
import { CassiniArt, DongfanghongArt, SputnikArt } from './LineArt';
import { Modal } from './Overlays';

function SceneArt({ def }: { def: SceneDef }) {
  if (def.motif === 'dongfanghong') return <DongfanghongArt title="" />;
  if (def.motif === 'cassini') return <CassiniArt title="" />;
  return <SputnikArt title="" />;
}

function SceneCard({ def, now, compact = false }: { def: SceneDef; now: Date; compact?: boolean }) {
  const s = useAero(); const active = useActiveScene();
  const [busy, setBusy] = useState(false);
  const theme = s.themes.find((t) => t.id === def.themeId);
  const trackCount = theme?.trackCount ?? 0;
  const isActive = active?.id === def.id;
  const isRecommended = recommendedScene(now) === def.id;
  const inPeriod = sceneInPeriod(def, now);
  const run = async () => { if (busy) return; setBusy(true); try { if (isActive) { const done = await exitScene(); if (done && store.state.ui.sceneOpen) store.toggleScenes(false); } else { const r = await enterScene(def.id); if (r.ok && store.state.ui.sceneOpen) store.toggleScenes(false); } } finally { setBusy(false); } };
  return (
    <article className={cx('scene-card', `scene-${def.id}`, isActive && 'is-active', isRecommended && 'is-recommended', compact && 'is-compact')} data-scene={def.id}>
      <div className="scene-art" aria-hidden="true"><span className="scene-art-no display">{def.no}</span><SceneArt def={def} /></div>
      <div className="scene-body">
        <div className="scene-topline"><span className="mono">SCENE {def.no} · {def.period}</span>{isActive ? <span className="scene-flag is-on"><i />进行中</span> : isRecommended ? <span className="scene-flag is-rec">此刻推荐</span> : inPeriod ? <span className="scene-flag">时段内</span> : <span className="scene-flag is-ghost">备选</span>}</div>
        <h3 className="scene-name">{def.name}<span className="display">{def.en}</span></h3>
        <p className="scene-tagline">{def.tagline}</p>
        {!compact ? <p className="scene-desc">{def.description}</p> : null}
        <div className="scene-meta mono"><span>THEME · {def.themeName}</span><span>{trackCount ? `${trackCount} TRACKS READY` : 'THEME EMPTY'}</span></div>
        <div className="scene-foot">
          <ul className="scene-promises">{def.promises.map((p) => <li key={p}><Icon name="check" size={11} />{p}</li>)}</ul>
          <button type="button" className={cx('scene-go', isActive && 'is-exit')} disabled={busy || (!isActive && !trackCount)} onClick={() => void run()} aria-label={isActive ? `退出场景 ${def.name} 并恢复进入前的主题与音量` : `进入场景 ${def.name}`}>
            {busy ? <span className="mini-spin spin" /> : <Icon name={isActive ? 'logout' : def.icon} size={15} />}<span>{busy ? '正在切换…' : isActive ? '退出并恢复' : trackCount ? `进入${def.name}` : '主题暂无曲目'}</span>
          </button>
        </div>
      </div>
    </article>
  );
}

/** Home band under the front-page hero. Hidden on the device-only runtime or without real personalization. */
export function SceneStrip() {
  const s = useAero(); const active = useActiveScene();
  const now = useMemo(() => new Date(), [active?.id]);
  if (s.transportKind === 'device' || !s.caps?.personalization || !s.stats?.tracks) return null;
  const activeDef = sceneById(active?.id);
  const rec = recommendedScene(now);
  const recDef = sceneById(rec)!;
  return (
    <section className="home-scenes" aria-label="时段场景">
      <header className="scene-band-head">
        <div><div className="kicker">SCENES / 时段场景 <span className="mono">· 像换一张唱片一样换一个此刻</span></div><h2>给此刻，选一个频率。<span className="display">Set the Hour</span></h2></div>
        <div className="scene-band-side">
          <p>{activeDef ? <>正在「{activeDef.name}」中。退出后主题、强调色与音量会回到进入前的样子。</> : <>按本地时间推荐「{recDef.name}」，但不会擅自改变任何设置——由你按下开始。</>}</p>
          {active ? <button type="button" className="btn btn-sm btn-dark scene-quick-exit" onClick={() => void exitScene()}><Icon name="logout" size={14} />退出场景并恢复</button> : null}
        </div>
      </header>
      <div className="scene-grid">{SCENES.map((def) => <SceneCard key={def.id} def={def} now={now} />)}</div>
    </section>
  );
}

/** Global scene panel opened from the top bar / command palette. */
export function SceneModal() {
  const s = useAero(); const open = !!s.ui.sceneOpen; const active = useActiveScene(); const now = useMemo(() => new Date(), [open, active?.id]);
  const activeDef = sceneById(active?.id);
  if (!open) return null;
  const available = s.transportKind !== 'device' && !!s.caps?.personalization;
  return (
    <Modal open={open} title="时段场景" kicker="SCENES / 把此刻调成一个频率" onClose={() => store.toggleScenes(false)} width={940}
      footer={<><span className="scene-modal-note"><Icon name="shield" size={14} />场景只调用真实主题电台、主题、音量与谢幕定时；不改写曲库、歌单或任何音频文件。</span><button type="button" className="btn btn-quiet" onClick={() => store.toggleScenes(false)}>关闭</button>{active ? <button type="button" className="btn btn-danger" onClick={() => void exitScene()}><Icon name="logout" size={15} />退出场景并恢复</button> : null}</>}>
      {!available ? <div className="scene-unavailable"><Icon name="info" size={18} /><div><b>随身离线引擎不提供时段场景</b><p>场景依赖桌面完整引擎的真实主题电台与谢幕定时；设备离线版仍可完整听歌、搜索与整理。</p></div></div> : (
        <div className="scene-modal-body">
          <p className="scene-intro">{activeDef ? `「${activeDef.name}」正在进行。你可以直接退出恢复，或切换到另一个场景；原始的主题、强调色与音量快照会被保留。` : '选择一种属于此刻的收听仪式。进入后由真实引擎开播对应主题电台；随时一键退出，原主题、强调色与音量原样归还。'}</p>
          <div className="scene-grid scene-grid-modal">{SCENES.map((def) => <SceneCard key={def.id} def={def} now={now} compact />)}</div>
        </div>
      )}
    </Modal>
  );
}

/** Top bar trigger: idle opens the panel; while a scene runs the main chip is a real one-click exit. */
export function SceneTopControl() {
  const active = useActiveScene(); const def = sceneById(active?.id);
  if (def) return (
    <span className="topbar-scene-group">
      <button type="button" className="topbar-scene is-active" onClick={() => void exitScene()} aria-label={`当前场景：${def.name}。点击退出场景并恢复进入前的主题与音量`} title={`退出「${def.name}」并恢复原设置`}><Icon name={def.icon} size={15} /><span>{def.name}</span><em className="mono">退出</em><i className="scene-live-dot" /></button>
      <button type="button" className="topbar-scene-more" onClick={() => store.toggleScenes(true)} aria-label="打开时段场景面板，切换其他场景" title="切换其他场景"><Icon name="chevronDown" size={13} /></button>
    </span>
  );
  return <button type="button" className="topbar-scene" onClick={() => store.toggleScenes(true)} aria-label="打开时段场景面板" title="时段场景 · 晨间广播 / 深空专注 / 夜间谢幕"><Icon name="clock" size={15} /><span>时段场景</span></button>;
}
