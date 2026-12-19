import { useCallback, useEffect, useRef, useState } from 'react';
import { store, useAero } from '../lib/store';
import { useLivePosition } from '../lib/hooks';
import { fmtTime, artistNames, cx, clamp, firstArtist } from '../lib/format';
import type { PlaybackState, Track } from '../lib/types';
import { Cover, RemoteCover } from './Cover';
import { Icon, type IconName } from './Icon';

export function currentLocalTrack(pb?: PlaybackState | null, queue?: { items: { track?: Track }[]; currentIndex?: number | null; currentUid?: number | null }, samples?: Track[]): Track | undefined {
  if (!pb || pb.remote) return undefined;
  if (queue) {
    if (queue.currentUid != null) { const byUid = queue.items.find((i: any) => i.uid === queue.currentUid)?.track; if (byUid) return byUid; }
    if (queue.currentIndex != null) { const t = queue.items[queue.currentIndex]?.track; if (t) return t; }
  }
  return samples?.find((t) => t.id === pb.trackId);
}
export function modeLabel(mode: string) { return mode === 'shuffle' ? '随机播放' : mode === 'repeatOne' ? '单曲循环' : mode === 'repeatAll' ? '列表循环' : '顺序播放'; }
export function modeIcon(mode: string): IconName { return mode === 'shuffle' ? 'shuffle' : mode === 'repeatOne' ? 'repeatOne' : mode === 'repeatAll' ? 'repeat' : 'arrowRight'; }

export function Slider({ value, max, onChange, onCommit, label, className = '', disabled, step = 1, min = 0, format }: { value: number; max: number; onChange: (v: number) => void; onCommit: (v: number) => void; label: string; className?: string; disabled?: boolean; step?: number; min?: number; format?: (v: number) => string }) {
  const [drag, setDrag] = useState<number | null>(null); const dragRef = useRef<number | null>(null);
  const shown = drag ?? value; const p = max > min ? clamp(((shown - min) / (max - min)) * 100, 0, 100) : 0;
  const commit = () => { if (dragRef.current != null) { const v = dragRef.current; dragRef.current = null; setDrag(null); onCommit(v); } };
  return (
    <div className={cx('range-wrap', className)}>
      <input type="range" className="range" aria-label={label} aria-valuetext={format ? format(shown) : undefined} min={min} max={max} step={step} value={clamp(shown, min, max)} disabled={disabled}
        style={{ ['--fill' as any]: `${p}%` }}
        onChange={(e) => { const v = Number(e.target.value); dragRef.current = v; setDrag(v); onChange(v); }}
        onPointerUp={commit} onKeyUp={commit} onBlur={commit} onTouchEnd={commit} />
    </div>
  );
}

export function PlayerDock() {
  const s = useAero(); const pb = s.app?.playback; const queue = s.app?.queue;
  const local = currentLocalTrack(pb, queue, s.samples); const remote = pb?.remote;
  const title = remote ? remote.title : local?.title || ''; const artist = remote ? remote.artists.join(' / ') : local ? artistNames(local) : '';
  const live = useLivePosition(pb); const [dragMs, setDragMs] = useState<number | null>(null); const dragRef = useRef<number | null>(null);
  const duration = pb?.durationMs || local?.durationMs || 0; const shown = dragMs ?? live;
  const [volume, setVolume] = useState<number>(pb?.volume ?? 0.8); const volDragging = useRef(false);
  useEffect(() => { if (!volDragging.current && pb) setVolume(pb.volume); }, [pb?.volume]);
  const playing = pb?.status === 'playing'; const hasTrack = !!(remote || local || pb?.trackId);
  const mode = pb?.mode || 'sequential';
  const queueIdx = queue?.items?.findIndex((i) => i.track?.id === local?.id) ?? -1;

  const toggle = useCallback(() => {
    if (!s.app) return;
    if (pb?.status === 'playing') void store.pause(); else if (pb?.status === 'paused') void store.resume(); else if (hasTrack) void store.togglePlayback(); else if (s.samples.length) void store.playTrack(s.samples[0], s.samples.map((t) => t.id));
  }, [pb?.status, hasTrack, s.samples]);

  // Keep desktop controls reachable through documented keyboard shortcuts.
  useEffect(() => {
    const isTyping = (t: EventTarget | null) => { const el = t as HTMLElement | null; return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable); };
    const h = (e: KeyboardEvent) => { if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || isTyping(e.target)) return; if (e.code === 'Space') { const el = e.target as HTMLElement; if (el?.tagName === 'BUTTON' || el?.getAttribute?.('role') === 'menuitem') return; e.preventDefault(); toggle(); } else if (e.key === 'm' || e.key === 'M') { if (s.app) void store.setMuted(!pb?.muted); } };
    window.addEventListener('keydown', h); return () => window.removeEventListener('keydown', h);
  }, [toggle, pb?.muted, s.app]);

  const commitSeek = () => { const v = dragRef.current; dragRef.current = null; setDragMs(null); if (v != null && pb && (pb.status === 'playing' || pb.status === 'paused')) void store.seek(v); };
  const onVolumeInput = (v: number) => { volDragging.current = true; setVolume(v); void store.setVolume(v); };
  const onVolumeCommit = (v: number) => { volDragging.current = false; void store.setVolume(v); };
  const openNow = () => { if (s.route.name !== 'now') store.navigate('/now'); };

  return (
    <footer className={cx('player-dock', !hasTrack && 'is-idle', s.remoteBusyId && 'is-buffering')} aria-label="常驻播放控制" data-playing={playing ? 'true' : 'false'}>
      <div className="dock-rule" aria-hidden="true" />
      <div className="dock-left">
        <button className="dock-cover" onClick={openNow} aria-label={hasTrack ? `打开正在播放：${title}` : '打开正在播放'} title="正在播放">
          {remote ? <RemoteCover track={remote} /> : local ? <Cover cover={local.cover} title={local.title} seed={local.id} eager /> : <div className="dock-cover-empty"><Icon name="record" size={26} /></div>}
          {playing ? <span className="dock-now-bars" aria-hidden="true"><i /><i /><i /></span> : null}
        </button>
        <div className="dock-info">
          <button className="dock-title" onClick={openNow} title={title || '尚未播放'}>{hasTrack ? title : '等待起播 · 让今晚有声音'}</button>
          <div className="dock-sub">
            {remote ? <><span className="tag solid-gold dock-src">{remote.preview ? '在线预览 · 约30秒' : '在线完整'}</span><span className="dock-artist">{artist}</span></> : local ? <><span className="dock-artist">{artist}</span></> : <span className="dock-artist">{s.samples.length ? '点击播放，从曲库第一首开始' : '先添加一个音乐文件夹'}</span>}
          </div>
        </div>
        {local ? <button className={cx('ic-btn dock-like', local.favorite && 'is-liked')} aria-label={local.favorite ? '取消收藏当前曲目' : '收藏当前曲目'} aria-pressed={local.favorite} data-tip={local.favorite ? '取消收藏' : '收藏'} onClick={() => void store.toggleFavorite(local.id)}><Icon name={local.favorite ? 'heartFill' : 'heart'} size={18} /></button> : null}
      </div>
      <div className="dock-center">
        <div className="dock-transport">
          <button className={cx('ic-btn tip', mode !== 'sequential' && 'is-active')} aria-label={`切换播放模式，当前：${modeLabel(mode)}`} data-tip={`模式 · ${modeLabel(mode)}`} onClick={() => void store.cycleMode()}><Icon name={modeIcon(mode)} size={18} /></button>
          <button className="ic-btn tip" aria-label="上一首" data-tip="上一首" disabled={!hasTrack && !queue?.items.length} onClick={() => void store.prevTrack()}><Icon name="skipBack" size={20} /></button>
          <button className={cx('dock-play', playing && 'is-playing')} aria-label={playing ? '暂停' : '播放'} title={playing ? '暂停 (Space)' : '播放 (Space)'} onClick={toggle} disabled={s.remoteBusyId != null}>
            {s.remoteBusyId ? <span className="dock-spin spin" aria-hidden="true" /> : <Icon name={playing ? 'pause' : 'play'} size={24} />}
          </button>
          <button className="ic-btn tip" aria-label="下一首" data-tip="下一首" disabled={!queue?.items?.length && !hasTrack} onClick={() => void store.nextTrack()}><Icon name="skipForward" size={20} /></button>
          <button className={cx('ic-btn tip dock-eq', s.eq?.enabled && !s.eq.bypassed && 'is-active')} aria-label="均衡器" data-tip={s.eq ? `均衡器 · ${s.eq.enabled && !s.eq.bypassed ? '开启' : '关闭'}` : '均衡器'} onClick={() => store.navigate('/settings?tab=audio')}><Icon name="sliders" size={18} /></button>
        </div>
        <div className="dock-progress">
          <span className="mono dock-time">{fmtTime(shown)}</span>
          <Slider className="progress-range" value={shown} max={Math.max(1, duration)} min={0} step={250} disabled={!hasTrack || !(pb?.status === 'playing' || pb?.status === 'paused')} label="播放进度" format={(v) => `${fmtTime(v)} / ${fmtTime(duration)}`}
            onChange={(v) => { dragRef.current = v; setDragMs(v); }} onCommit={commitSeek} />
          <span className="mono dock-time dock-duration">{fmtTime(duration)}</span>
        </div>
      </div>
      <div className="dock-right">
        {remote ? <span className="mono dock-remote-mark">REMOTE / {remote.sourceId.toUpperCase()}</span> : null}
        <button className="ic-btn tip" aria-label={pb?.muted ? '取消静音' : '静音'} data-tip={pb?.muted ? '取消静音 (M)' : '静音 (M)'} onClick={() => void store.setMuted(!pb?.muted)}><Icon name={pb?.muted || volume === 0 ? 'mute' : volume < 0.45 ? 'volumeLow' : 'volume'} size={19} /></button>
        <Slider className="volume-range" value={pb?.muted ? 0 : volume} min={0} max={1} step={0.01} label="音量" format={(v) => `${Math.round(v * 100)}%`} onChange={onVolumeInput} onCommit={onVolumeCommit} />
        <span className="mono dock-vol-num">{Math.round((pb?.muted ? 0 : volume) * 100)}</span>
        <span className="dock-sep" aria-hidden="true" />
        <button className="ic-btn tip" aria-label="歌词与正在播放" data-tip="正在播放 · 歌词" onClick={openNow} disabled={!hasTrack}><Icon name="mic" size={19} /></button>
        <button className={cx('ic-btn tip dock-queue-btn', s.ui.queueOpen && 'is-active')} aria-label={`播放队列，${queue?.items?.length || 0} 首`} aria-expanded={s.ui.queueOpen} data-tip={`队列 · ${queue?.items?.length || 0} 首`} onClick={() => store.toggleQueue()}><Icon name="queue" size={20} /><span className="dock-count mono">{queue?.items?.length || 0}</span></button>
      </div>
    </footer>
  );
}
