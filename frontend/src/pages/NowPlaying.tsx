import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { store, useAero } from '../lib/store';
import { cx, fmtTime, fmtTimeLong, artistNames, fmtDate, errorCopy, clamp } from '../lib/format';
import { useLivePosition, useVisibility } from '../lib/hooks';
import { currentLocalTrack, modeIcon, modeLabel, Slider } from '../components/PlayerDock';
import { Cover, RemoteCover, FallbackArt } from '../components/Cover';
import { Icon } from '../components/Icon';
import { Modal, Spinner } from '../components/Overlays';
import { PlaylistPicker } from '../components/PlaylistPicker';
import { CassiniArt, SputnikArt } from '../components/LineArt';
import { SignalBeacon } from '../components/SignalBeacon';
import type { LyricLine, Lyrics, OnlineLyrics, Track } from '../lib/types';

const FONT_STEPS = [1.0, 1.15, 1.32, 1.52];
const LS_FONT = 'aero.lyrics.fontStep'; const LS_BI = 'aero.lyrics.bilingual'; const LS_CONTRAST = 'aero.lyrics.contrast';
function readLS<T>(key: string, fallback: T): T { try { const v = localStorage.getItem(key); return v == null ? fallback : JSON.parse(v) as T; } catch { return fallback; } }
function writeLS(key: string, v: any) { try { localStorage.setItem(key, JSON.stringify(v)); } catch { /* optional */ } }

export function NowPlayingPage() {
  const s = useAero(); const pb = s.app?.playback; const local = currentLocalTrack(pb, s.app?.queue, s.samples); const remote = pb?.remote; const hasTrack = !!(local || remote);
  const live = useLivePosition(pb); const visible = useVisibility(); const playing = pb?.status === 'playing';
  const [dragMs, setDragMs] = useState<number | null>(null); const dragRef = useRef<number | null>(null); const shown = dragMs ?? live; const duration = pb?.durationMs || local?.durationMs || 0;
  const [lyrics, setLyrics] = useState<Lyrics | null>(null); const [lyricsLoading, setLyricsLoading] = useState(false); const [lyricsError, setLyricsError] = useState<string | null>(null);
  const [online, setOnline] = useState<OnlineLyrics | null>(null); const [useOnline, setUseOnline] = useState(false); const [onlineLoading, setOnlineLoading] = useState(false);
  const [fontStep, setFontStep] = useState(() => readLS(LS_FONT, 1)); const [showBi, setShowBi] = useState(() => readLS(LS_BI, true)); const [contrast, setContrast] = useState(() => readLS(LS_CONTRAST, false));
  const [focusMode, setFocusMode] = useState(false); const [offsetBusy, setOffsetBusy] = useState(false); const [sleepOpen, setSleepOpen] = useState(false); const [pick, setPick] = useState<Track[] | null>(null);
  const [sessionOffset, setSessionOffset] = useState(0);
  const lyricBoxRef = useRef<HTMLDivElement>(null); const lineRefs = useRef(new Map<number, HTMLButtonElement>()); const userScrollUntil = useRef(0);
  useEffect(() => { writeLS(LS_FONT, fontStep); }, [fontStep]); useEffect(() => { writeLS(LS_BI, showBi); }, [showBi]); useEffect(() => { writeLS(LS_CONTRAST, contrast); }, [contrast]);
  const trackId = local?.id; const isDevice = s.transportKind === 'device';
  useEffect(() => { document.title = hasTrack ? `${remote?.title || local?.title} · 正在播放` : '正在播放 · AERO'; }, [local?.title, remote?.title, hasTrack]);

  // Load local lyrics whenever the authoritative current track changes.
  useEffect(() => {
    let alive = true; setOnline(null); setUseOnline(false); setLyrics(null); setLyricsError(null); setSessionOffset(0);
    if (!trackId) { setLyricsLoading(false); return; }
    setLyricsLoading(true); store.rpc<Lyrics>('library.getLyrics', { trackId }).then((r) => { if (alive) setLyrics(r); }).catch((e) => { if (alive) setLyricsError(e?.message || '歌词读取失败'); }).finally(() => { if (alive) setLyricsLoading(false); });
    return () => { alive = false; };
  }, [trackId]);

  const activeLyrics: LyricLine[] = useMemo(() => { if (useOnline && online?.found) return online.lines || []; return lyrics?.lines || []; }, [useOnline, online, lyrics]);
  const translationMap = useMemo(() => { const m = new Map<number, string>(); if (!useOnline && lyrics) { for (const t of lyrics.translations || []) if (t.timeMs != null) m.set(t.timeMs, t.text); for (const l of lyrics.lines || []) if (l.translation && l.timeMs != null) m.set(l.timeMs, l.translation); } return m; }, [lyrics, useOnline]);
  const synced = !!pb && (useOnline ? !!online?.synced : !!lyrics?.synced);
  const effectivePos = Math.max(0, (pb?.status === 'playing' ? live : (pb?.status === 'paused' ? live : 0)) + sessionOffset);
  const currentIndex = useMemo(() => { if (!synced || !activeLyrics.length) return -1; let lo = 0, hi = activeLyrics.length - 1, ans = -1; while (lo <= hi) { const mid = (lo + hi) >> 1; const tm = activeLyrics[mid].timeMs; if (tm != null && tm <= effectivePos) { ans = mid; lo = mid + 1; } else hi = mid - 1; } return ans; }, [activeLyrics, effectivePos, synced]);
  const translationCount = useMemo(() => (!useOnline ? lyrics?.translations?.length || lyrics?.lines?.some((l) => l.translation) : false), [lyrics, useOnline]);
  const canBi = !!translationCount;

  // Follow the real output clock without fighting manual reading.
  useEffect(() => {
    if (!currentIndex || currentIndex < 0) return; if (Date.now() < userScrollUntil.current) return;
    const el = lineRefs.current.get(currentIndex); const box = lyricBoxRef.current; if (!el || !box) return;
    const reduce = s.app?.settings.ui.reduceMotion || window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    const top = el.offsetTop - box.clientHeight * 0.36 + Math.min(el.clientHeight, 120) * 0.3;
    box.scrollTo({ top: Math.max(0, top), behavior: reduce ? 'auto' : 'smooth' });
  }, [currentIndex]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (lyricBoxRef.current) lyricBoxRef.current.scrollTop = 0; userScrollUntil.current = 0; }, [trackId, useOnline]);

  const togglePlay = useCallback(() => { if (!pb) return; if (pb.status === 'playing') void store.pause(); else if (pb.status === 'paused') void store.resume(); else void store.togglePlayback(); }, [pb?.status]);
  useEffect(() => {
    const typing = (t: EventTarget | null) => { const el = t as HTMLElement | null; return !!el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable); };
    const h = (e: KeyboardEvent) => { if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || typing(e.target)) return; if (e.code === 'Space') { if ((e.target as HTMLElement)?.tagName === 'BUTTON') return; e.preventDefault(); togglePlay(); } else if (e.key === 'Escape') { setFocusMode(false); } else if (e.key === 'm' || e.key === 'M') { void store.setMuted(!pb?.muted); } }; window.addEventListener('keydown', h); return () => window.removeEventListener('keydown', h);
  }, [togglePlay, pb?.muted]);
  const commitSeek = () => { const v = dragRef.current; dragRef.current = null; setDragMs(null); if (v != null && pb && (pb.status === 'playing' || pb.status === 'paused')) void store.seek(v); };
  const gainText = lyrics?.encoding ? `编码 ${lyrics.encoding.toUpperCase()}` : '';
  const [vol, setVol] = useState(pb?.volume ?? 0.8); const volDrag = useRef(false); useEffect(() => { if (!volDrag.current && pb) setVol(pb?.muted ? 0 : pb.volume); }, [pb?.volume, pb?.muted]);

  // ---- online lyrics (never overwrites local LRC) ----
  const fetchOnline = async () => {
    if (!hasTrack) return; setOnlineLoading(true);
    try {
      const params: Record<string, any> = local ? { trackId: local.id } : { title: remote?.title || '', artist: remote?.artists?.[0] || '', album: remote?.album || '' };
      const r = await store.rpc<OnlineLyrics>('lyrics.searchOnline', params);
      setOnline(r); if (r.found) { setUseOnline(true); if (!r.synced) store.toast({ title: '已找到 LRCLIB 歌词，但只有纯文本', body: '不会逐行同步，可继续查看本地歌词。', duration: 3000 }); else store.toast({ kind: 'success', title: '已找到 LRCLIB 同步歌词', body: '仅本次查看，不写入或覆盖本地 LRC 文件。', duration: 2800 }); } else { setUseOnline(false); store.toast({ title: 'LRCLIB 没有找到匹配歌词', body: '本地歌词保持不变。' }); }
    } catch (e: any) { const c = errorCopy(e); store.toast({ kind: 'error', title: `联网歌词 · ${c.title}`, body: [c.body, c.hint].filter(Boolean).join(' ') }); } finally { setOnlineLoading(false); }
  };
  const switchSource = (toOnline: boolean) => { if (toOnline && !online?.found) { void fetchOnline(); return; } setUseOnline(toOnline); if (lyricBoxRef.current) lyricBoxRef.current.scrollTop = 0; };
  const adjustOffset = async (deltaMs: number) => {
    if (remote) { setSessionOffset((v) => clamp(v + deltaMs, -600000, 600000)); return; }
    if (!local) return; const cur = lyrics?.offsetMs || 0; const next = clamp(cur + deltaMs, -600000, 600000); setOffsetBusy(true); const r = await store.setLyricsOffset(local.id, next); if (r) setLyrics((prev) => ({ ...(prev || { source: 'none', synced: false, lines: [] }), ...r })); setOffsetBusy(false);
  };
  const resetOffset = async () => { if (remote) { setSessionOffset(0); return; } if (!local || !lyrics) return; if (!lyrics.offsetMs) return; setOffsetBusy(true); const r = await store.setLyricsOffset(local.id, 0); if (r) setLyrics((prev) => ({ ...(prev || { source: 'none', synced: false, lines: [] }), ...r })); setOffsetBusy(false); };
  const offsetValue = remote ? sessionOffset : (lyrics?.offsetMs || 0);
  const onLineClick = (line: LyricLine) => { if (line.timeMs == null || !synced) return; if (pb?.status === 'playing' || pb?.status === 'paused') { const target = Math.max(0, line.timeMs - sessionOffset); userScrollUntil.current = Date.now() + 1200; void store.seek(target); } };
  const sourceLabel = useOnline && online?.found ? `LRCLIB · ${online.synced ? '同步歌词' : '纯文本'}` : lyrics?.synced ? `${lyrics.source === 'sidecar' ? '外挂 LRC' : lyrics.source === 'embedded' ? '内嵌歌词' : lyrics.source} · 同步歌词${gainText ? ' · ' + gainText : ''}` : lyrics?.lines?.length ? '纯文本歌词（不逐行同步）' : '暂无本地歌词';
  const sleep = s.sleep; const sleepActive = !!sleep?.armed; const sleepLeft = sleep?.remainingMs != null ? sleep.remainingMs : sleep?.firesAtMs ? Math.max(0, sleep.firesAtMs - Date.now()) : undefined;
  const localQueueRest = local ? (s.app?.queue?.items || []).slice((s.app?.queue?.currentIndex ?? 0) + 1, (s.app?.queue?.currentIndex ?? 0) + 4) : [];

  return (
    <div className={cx('now-page', focusMode && 'is-focus', `lyric-step-${fontStep}`, contrast && 'is-high-contrast', remote && 'is-remote', isDevice && 'is-device')} data-playing={playing && visible ? 'true' : 'false'}>
      <header className="now-top">
        <button className="now-back" onClick={() => store.back('/')}><Icon name="chevronLeft" size={19} /><span>返回</span><span className="mono">BACK</span></button>
        <div className="now-flag"><span className="now-flag-dot" /><span className="kicker">NOW TRANSMITTING / 正在播放</span></div>
        <div className="now-top-actions">
          {hasTrack ? <button className={cx('now-text-btn', focusMode && 'is-active')} onClick={() => setFocusMode((v) => !v)} title="F 专注歌词"><Icon name={focusMode ? 'expand' : 'focus'} size={17} /><span>{focusMode ? '退出专注' : '专注歌词'}</span></button> : null}
          <button className="ic-btn now-theme-btn" aria-label="切换主题" title="切换日间 / 夜间" onClick={() => void store.setTheme({ mode: (document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark') })}><Icon name={document.documentElement.dataset.theme === 'dark' ? 'sun' : 'moon'} size={18} /></button>
        </div>
      </header>

      {!hasTrack ? (
        <div className="now-empty"><div className="now-empty-art"><FallbackArt seed="silence" title="暂无曲目" /></div><div><span className="kicker">STANDBY / 等待信号</span><h1>此刻，还没有<br />正在传播的声音。</h1><p>从曲库挑一首歌，或让 Aero 从第一首开始。</p><div className="now-empty-actions"><button className="btn btn-gold btn-lg" onClick={() => { if (s.samples[0]) void store.playTrack(s.samples[0], s.samples.map((x) => x.id)); }} disabled={!s.samples.length}><Icon name="play" size={18} />从第一首开始</button><button className="btn btn-lg now-empty-ghost" onClick={() => store.navigate('/library')}>去曲库选歌</button></div></div></div>
      ) : (
        <>
          <div className="now-grid">
            <section className="np-stage" aria-label="正在播放的唱片">
              <div className="np-stage-deco" aria-hidden="true"><span className="np-big-ring" /><span className="np-big-cross">+</span><span className="np-index mono">AERO / {local ? 'LOCAL MASTER' : 'REMOTE SIGNAL'} / {String(pb?.trackId || '00').slice(-6).toUpperCase()}</span><span className="np-vertical display">SIDE A · TRANSMISSION IN PROGRESS</span><div className="np-sputnik-orbit"><span /></div></div>
              <div className={cx('np-la-art', playing && visible && 'is-live')} aria-hidden="true"><SputnikArt title="" /></div>
              <div className="np-art-wrap">
                <div className="np-art-shadow" aria-hidden="true" />
                <div className="np-art">{remote ? <RemoteCover track={{ ...remote, coverRef: (s.ui as any).remoteTrack?.coverRef }} eager /> : local ? <Cover cover={local.cover} title={local.title} seed={local.id} eager /> : null}</div>
                <div className="np-art-stamp" aria-hidden="true"><span className="display">AERO</span><span className="mono">HQ AUDIO</span></div>
                {playing && visible ? <div className="np-pulse" aria-hidden="true"><span /><span /><span /><span /><span /></div> : null}
              </div>
              <div className="np-info">
                <div className="np-info-kicker kicker">{remote ? `REMOTE BROADCAST · ${remote.sourceId.toUpperCase()}` : local?.album?.name ? `FROM THE ALBUM · ${local.album.name}` : 'SINGLE TRANSMISSION'}</div>
                <h1 className="np-title">{remote ? remote.title : local?.title}</h1>
                <div className="np-artist-line"><span className="np-artist">{remote ? remote.artists.join(' / ') : artistNames(local)}</span>{local?.year ? <><i>·</i><span>{local.year}</span></> : null}{local?.album?.name ? <><i>·</i><span>{local.album.name}</span></> : null}</div>
                <div className="np-tags">
                  {remote ? <><span className={cx('tag', remote.preview ? 'solid-gold' : 'olive')}>{remote.preview ? '官方预览 · 约 30 秒' : '在线完整曲目'}</span><span className="tag on-dark">来源 · {s.sources.find((x) => x.id === remote.sourceId)?.name || remote.sourceId}</span>{remote.album ? <span className="tag on-dark">{remote.album}</span> : null}</> : local ? <><span className="tag on-dark">{local.format.toUpperCase()}</span>{local.bitrateKbps ? <span className="tag on-dark">{local.bitrateKbps} KBPS</span> : null}{local.sampleRateHz ? <span className="tag on-dark">{(local.sampleRateHz / 1000).toFixed(1)} KHZ</span> : null}<span className="tag on-dark">{local.availability === 'available' ? '文件可用' : '文件异常'}</span>{local.favorite ? <span className="tag solid-gold"><Icon name="heartFill" size={11} />已收藏</span> : null}</> : null}
                </div>
                <div className="np-info-actions">
                  {local ? <button className={cx('np-fav', local.favorite && 'is-liked')} onClick={() => void store.toggleFavorite(local.id)} aria-pressed={local.favorite}><Icon name={local.favorite ? 'heartFill' : 'heart'} size={17} /><span>{local.favorite ? '已收藏' : '收藏这首'}</span></button> : null}
                  {local ? <button className="np-info-btn" onClick={() => setPick([local])}><Icon name="playlist" size={16} /><span>加入歌单</span></button> : null}
                  {local ? <button className="np-info-btn" onClick={() => void store.addToQueue([local.id])}><Icon name="queue" size={16} /><span>稍后播放</span></button> : <span className="np-remote-note"><Icon name="info" size={14} /> 在线曲目不写入本地历史与播放次数</span>}
                </div>
              </div>
              <SignalBeacon />
            </section>

            <section className="np-lyrics" aria-label="歌词">
              <header className="lyrics-head">
                <div className="lyrics-head-title"><span className="kicker">LYRICS / 歌词</span><div className="lyrics-source-row"><span className={cx('lyrics-source-badge', synced ? 'is-synced' : '')}>{sourceLabel}</span>{useOnline && lyrics?.lines?.length ? <button className="lyrics-local-back" onClick={() => switchSource(false)}>切回本地歌词</button> : null}</div></div>
                <div className="lyrics-tools" role="toolbar" aria-label="歌词显示设置">
                  {online?.found && lyrics?.lines?.length ? <button className={cx('lyric-tool-btn', !useOnline && 'is-active')} onClick={() => switchSource(!useOnline)}>{useOnline ? '本地歌词' : '已载入联网歌词'}</button> : null}
                  {canBi ? <button className={cx('lyric-tool-btn', showBi && 'is-active')} aria-pressed={showBi} onClick={() => setShowBi((v) => !v)} title="显示或隐藏译文"><Icon name="layers" size={14} /><span>双语</span></button> : null}
                  <div className="lyric-font-ctl" role="group" aria-label="歌词字号"><button aria-label="减小歌词字号" disabled={fontStep === 0} onClick={() => setFontStep((v) => Math.max(0, v - 1))}>A<small>−</small></button><span className="mono">{fontStep + 1}/{FONT_STEPS.length}</span><button aria-label="增大歌词字号" disabled={fontStep === FONT_STEPS.length - 1} onClick={() => setFontStep((v) => Math.min(FONT_STEPS.length - 1, v + 1))}>A<small>+</small></button></div>
                  <button className={cx('lyric-tool-btn icon-only', contrast && 'is-active')} aria-pressed={contrast} onClick={() => setContrast((v) => !v)} title="提高歌词对比度"><Icon name="eye" size={16} /><span>高对比</span></button>
                </div>
              </header>
              <div className="lyric-offset-row">
                <div className="offset-group"><span className="kicker">OFFSET / 歌词偏移</span><button disabled={offsetBusy || !synced && !lyrics?.lines?.length} onClick={() => void adjustOffset(-500)} aria-label="歌词提前 0.5 秒">−0.5s</button><span className={cx('offset-val mono', offsetValue !== 0 && 'is-changed')}>{offsetValue > 0 ? '+' : ''}{offsetValue} ms</span><button disabled={offsetBusy || !synced && !lyrics?.lines?.length} onClick={() => void adjustOffset(500)} aria-label="歌词延后 0.5 秒">+0.5s</button><button className="offset-reset mono" disabled={offsetValue === 0 || offsetBusy} onClick={() => void resetOffset()}>归零</button></div>
                <div className="lyrics-online-actions">{!isDevice && s.caps?.online?.onlineLyrics ? <button className="lyrics-online-btn" disabled={onlineLoading} onClick={() => void fetchOnline()}><Icon name={onlineLoading ? 'clock' : 'globe'} size={14} />{onlineLoading ? '正在查询 LRCLIB…' : online?.found ? '重新查询联网歌词' : '联网歌词 · LRCLIB'}</button> : null}<span className="offset-note">{remote ? '在线曲目偏移仅本次会话有效' : '每首曲目独立记忆 · 只写应用数据库'}</span></div>
              </div>
              <div className={cx('lyrics-scroll', synced && 'is-synced')} ref={lyricBoxRef} onWheel={() => { userScrollUntil.current = Date.now() + 4200; }} onTouchMove={() => { userScrollUntil.current = Date.now() + 4200; }} tabIndex={0} aria-label="滚动歌词">
                {lyricsLoading ? <div className="lyrics-state"><Spinner label="正在读取歌词…" /></div> : lyricsError ? <div className="lyrics-state"><div className="lyrics-state-glyph">!</div><h3>歌词没有读到</h3><p>{lyricsError}</p><button className="btn btn-sm" onClick={() => trackId && (setLyricsLoading(true), store.rpc<Lyrics>('library.getLyrics', { trackId }).then((r) => setLyrics(r)).catch(() => {}).finally(() => setLyricsLoading(false)))}>再试一次</button></div>
                  : activeLyrics.length ? <>
                    {synced && currentIndex < 0 ? <div className="lyric-preline mono">前奏 · INSTRUMENTAL INTRO</div> : null}
                    {activeLyrics.map((line, i) => { const cur = synced && i === currentIndex; const near = synced && Math.abs(i - currentIndex) === 1; const passed = synced && currentIndex >= 0 && i < currentIndex; const trText = showBi && line.timeMs != null ? translationMap.get(line.timeMs) : undefined; return (
                      <button key={`${i}-${line.timeMs ?? 'p'}`} ref={(el) => { if (el) lineRefs.current.set(i, el); else lineRefs.current.delete(i); }} className={cx('lyric-line', cur && 'is-current', near && 'is-near', passed && 'is-passed', !synced && 'is-plain')} aria-current={cur ? 'true' : undefined} disabled={!synced || line.timeMs == null} onClick={() => onLineClick(line)} tabIndex={cur || !synced ? 0 : -1}>
                        {synced ? <span className="lyric-time mono">{fmtTime(line.timeMs)}</span> : null}<span className="lyric-text-wrap"><span className="lyric-text">{line.text || '♪'}</span>{trText ? <span className="lyric-trans">{trText}</span> : null}</span>{cur && playing && visible ? <span className="lyric-now-mark" aria-hidden="true"><i /><i /><i /></span> : null}
                      </button>
                    ); })}
                    <div className="lyrics-tail" aria-hidden="true"><span className="mono">END OF TRANSMISSION · {useOnline ? 'LRCLIB' : lyrics?.source?.toUpperCase() || 'AERO'}</span></div>
                  </> : (
                    <div className="lyrics-state lyrics-empty-state"><div className="lyrics-state-glyph"><Icon name="quote" size={36} strokeWidth={1.3} /></div><h3>{isDevice ? '离线模式，安静听歌' : '这首歌还没有歌词'}</h3><p>{isDevice ? '设备本地曲库只读取音频内的标签与封面；歌词时间轴属于桌面完整引擎。音乐仍可完整播放、收藏与整理。' : local?.lyricsAvailable ? '本地歌词内容为空或格式无法识别。可以尝试从 LRCLIB 获取联网歌词，或检查同目录的 .lrc 文件。' : remote ? '在线曲目不会读取桌面本地歌词。可以尝试按歌名与歌手向 LRCLIB 查询同步歌词。' : '把同名 .lrc 文件放在音频旁边，或写入内嵌歌词后重新扫描。也可以试试联网歌词。'}</p>{!isDevice && s.caps?.online?.onlineLyrics && local ? <button className="btn btn-dark btn-sm" disabled={onlineLoading} onClick={() => void fetchOnline()}><Icon name="globe" size={15} />{onlineLoading ? '正在查询…' : '从 LRCLIB 查找歌词'}</button> : null}{!isDevice && local && localQueueRest.length ? <div className="lyrics-next-up"><span className="kicker">UP NEXT / 接下来</span>{localQueueRest.map((it) => it.track ? <button key={it.uid} onClick={() => void store.jumpQueue((s.app?.queue?.currentIndex ?? 0) + 1 + localQueueRest.indexOf(it))}><span>{it.track.title}</span><small>{artistNames(it.track)}</small></button> : null)}</div> : null}</div>
                  )}
              </div>
            </section>
          </div>

          <footer className="np-controls" aria-label="播放控制">
            <div className="np-progress-row"><span className="mono np-time">{fmtTime(shown)}</span><Slider className="np-progress-range" value={shown} max={Math.max(1, duration)} min={0} step={250} label="播放进度" format={(v) => `${fmtTime(v)} / ${fmtTime(duration)}`} disabled={!(pb?.status === 'playing' || pb?.status === 'paused')} onChange={(v) => { dragRef.current = v; setDragMs(v); }} onCommit={commitSeek} /><span className="mono np-time np-time-total">{fmtTime(duration)}</span></div>
            <div className="np-controls-row">
              <div className="np-side-left"><button className={cx('np-side-btn', (pb?.mode || 'sequential') !== 'sequential' && 'is-active')} onClick={() => void store.cycleMode()} aria-label={`播放模式：${modeLabel(pb?.mode || 'sequential')}，点击切换`} title="切换播放模式"><Icon name={modeIcon(pb?.mode || 'sequential')} size={18} /><span>{modeLabel(pb?.mode || 'sequential')}</span></button></div>
              <div className="np-transport"><button className="np-prev-next" aria-label="上一首" onClick={() => void store.prevTrack()}><Icon name="skipBack" size={25} /></button><button className={cx('np-play-big', playing && 'is-playing')} aria-label={playing ? '暂停' : '播放'} onClick={togglePlay}><Icon name={playing ? 'pause' : 'play'} size={31} /></button><button className="np-prev-next" aria-label="下一首" onClick={() => void store.nextTrack()}><Icon name="skipForward" size={25} /></button></div>
              <div className="np-side-right"><div className="np-volume"><button className="ic-btn on-dark-zone tip" aria-label={pb?.muted ? '取消静音' : '静音'} data-tip={pb?.muted ? '取消静音' : '静音'} onClick={() => void store.setMuted(!pb?.muted)}><Icon name={pb?.muted || vol === 0 ? 'mute' : vol < 0.45 ? 'volumeLow' : 'volume'} size={18} /></button><Slider className="np-vol-range" value={pb?.muted ? 0 : vol} min={0} max={1} step={0.01} label="音量" onChange={(v) => { volDrag.current = true; setVol(v); void store.setVolume(v); }} onCommit={(v) => { volDrag.current = false; void store.setVolume(v); }} /></div><button className={cx('np-sleep-btn', sleepActive && 'is-active')} onClick={() => setSleepOpen(true)}><Icon name="moon" size={17} /><span>{sleepActive ? `谢幕 ${sleepLeft != null ? fmtTime(sleepLeft) : ''}` : '睡眠定时'}</span>{sleepActive ? <i className="np-sleep-dot" /> : null}</button><button className={cx('ic-btn on-dark-zone tip np-queue-btn', s.ui.queueOpen && 'is-active')} aria-label="播放队列" data-tip="播放队列" onClick={() => store.toggleQueue()}><Icon name="queue" size={19} /><span className="mono">{s.app?.queue?.items?.length || 0}</span></button></div>
            </div>
          </footer>
        </>
      )}
      <SleepModal open={sleepOpen} onClose={() => setSleepOpen(false)} />
      <PlaylistPicker tracks={pick} onClose={() => setPick(null)} />
    </div>
  );
}

function SleepModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  const s = useAero(); const sleep = s.sleep; const [minutes, setMinutes] = useState(30); const [fadeSec, setFadeSec] = useState(60); const [mode, setMode] = useState<'duration' | 'endOfTrack'>('duration'); const [busy, setBusy] = useState(false);
  const presets = [1, 15, 30, 60, 90];
  const start = async () => { setBusy(true); try { const params = mode === 'duration' ? { action: 'duration', durationMs: Math.max(1, minutes) * 60000, fadeOutMs: Math.max(0, fadeSec) * 1000 } : { action: 'endOfTrack', fadeOutMs: Math.max(0, fadeSec) * 1000 }; const r = await store.sleepCall('set', params); if (r?.armed) { store.toast({ kind: 'success', title: mode === 'duration' ? `卡西尼式谢幕已设定 · ${minutes} 分钟后渐弱停止` : '卡西尼式谢幕已设定 · 当前曲目自然结束时淡出', body: fadeSec > 0 ? `最后 ${fadeSec} 秒由引擎真实渐弱输出；不会修改你的音量设置。` : '到点将直接停止输出。', duration: 3200 }); onClose(); } } finally { setBusy(false); } };
  const cancel = async () => { setBusy(true); try { const r = await store.sleepCall('cancel'); if (r?.phase === 'cancelled' || !r?.armed) { store.toast({ title: '睡眠定时已取消', duration: 2000 }); onClose(); } } finally { setBusy(false); } };
  return (
    <Modal open={open} title="卡西尼式谢幕" kicker="CASSINI WIND-DOWN / 睡眠定时" onClose={onClose} width={600}
      footer={<><button className="btn btn-quiet" onClick={onClose}>关闭</button>{sleep?.armed ? <button className="btn btn-danger" onClick={() => void cancel()} disabled={busy}><Icon name="x" size={15} />取消谢幕</button> : null}<button className="btn btn-primary" onClick={() => void start()} disabled={busy || !s.app?.playback?.trackId}><Icon name="moon" size={15} />{sleep?.armed ? '替换为新的谢幕' : '启动谢幕'}</button></>}>
      <div className="sleep-copy"><div className="sleep-art" aria-hidden="true"><CassiniArt title="" /></div><p>像卡西尼号驶入大气层前那样，让今晚的音乐慢慢退场。渐弱由真实音频引擎作用于输出，<b>不会改写你的音量设置</b>；停止后不自动切歌。</p></div>
      {sleep?.phase && sleep.phase !== 'idle' && sleep.phase !== 'cancelled' ? <div className={cx('sleep-status', `is-${sleep.phase}`)}><span className="kicker">CURRENT STATUS</span><b>{sleep.phase === 'armed' ? '已布防 · 等待谢幕' : sleep.phase === 'fading' ? '正在渐弱退场…' : sleep.phase === 'fired' ? '谢幕已完成 · 播放已停止' : '已取消'}</b>{sleep.remainingMs != null ? <span className="mono">剩余约 {fmtTimeLong(sleep.remainingMs)}</span> : null}</div> : null}
      <div className="sleep-mode"><div className="seg" role="group" aria-label="谢幕触发方式"><button className={cx('seg-btn', mode === 'duration' && 'is-active')} aria-pressed={mode === 'duration'} onClick={() => setMode('duration')}>定时谢幕</button><button className={cx('seg-btn', mode === 'endOfTrack' && 'is-active')} aria-pressed={mode === 'endOfTrack'} onClick={() => setMode('endOfTrack')}>播完本曲后谢幕</button></div></div>
      {mode === 'duration' ? <div className="sleep-field"><span className="field-label">距离谢幕还有多久</span><div className="sleep-chips">{presets.map((m) => <button key={m} className={cx('sleep-chip', minutes === m && 'is-active')} onClick={() => setMinutes(m)}><b className="display">{m}</b><span>分钟</span></button>)}</div><div className="sleep-custom"><label htmlFor="sleep-min" className="mono">CUSTOM / 分钟</label><input id="sleep-min" className="input" type="number" min={1} max={1440} value={minutes} onChange={(e) => setMinutes(clamp(Number(e.target.value) || 1, 1, 1440))} /></div></div> : <div className="sleep-endnote"><Icon name="record" size={16} /><span>当当前曲目自然播放结束，引擎会停止输出而不是进入下一首。手动停止播放也会取消本次谢幕。</span></div>}
      <div className="sleep-field"><span className="field-label">渐弱时长（Fade out）</span><div className="sleep-fades">{[0, 15, 30, 60, 120, 300].map((sec) => <button key={sec} className={cx('pill', fadeSec === sec && 'is-active')} aria-pressed={fadeSec === sec} onClick={() => setFadeSec(sec)}>{sec === 0 ? '不渐弱' : sec < 60 ? `${sec} 秒` : `${sec / 60} 分钟`}</button>)}</div><p className="field-hint">渐弱在倒计时结束前开始，至设定时刻输出降为静音并停止。定时与现实输出时钟绑定，暂停期间仍会按时谢幕。</p></div>
    </Modal>
  );
}
