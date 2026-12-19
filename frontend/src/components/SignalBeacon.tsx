// SIGNAL BEACON / 信号信标 — real FFT from the authoritative audio output (Round 5 #8).
// Polls the Rust engine's final-mix FFT only while Now Playing is mounted, playback is
// actually running, the window is visible, the user wants it and motion/battery allow.
// Bars are painted imperatively from real magnitudes; nothing here synthesises motion.
import { useCallback, useEffect, useRef, useState } from 'react';
import { store, useAero } from '../lib/store';
import { cx } from '../lib/format';
import { useVisibility } from '../lib/hooks';
import { BEACON_BARS, beaconGate, beaconStatus, isLowBattery, normalizeSpectrum, easeBar, type BeaconStatus } from '../lib/beacon';
import type { Spectrum } from '../lib/types';
import { Icon } from './Icon';

const LS_KEY = 'aero.beacon.v1';
function readPref(): boolean { try { return localStorage.getItem(LS_KEY) !== '0'; } catch { return true; } }
/** Release the daemon's on-demand FFT even during a hard page unload (keepalive survives navigation). */
function releaseSpectrum() {
  const payload = JSON.stringify({ method: 'spectrum.setEnabled', params: { enabled: false } });
  try { if (navigator.sendBeacon?.('/api/rpc', new Blob([payload], { type: 'application/json' }))) return; } catch { /* fall through to fetch */ }
  try { void fetch('/api/rpc', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: payload, keepalive: true }).catch(() => {}); } catch { /* ignore */ }
}

const STATUS_COPY: Record<BeaconStatus, string> = {
  off: '已关闭 · 不计算 FFT', unsupported: '仅桌面完整引擎提供真实 FFT', reduced: '减少动态效果已开启 · 信标停驻',
  battery: '低电量保护 · 信标已暂停', standby: 'STANDBY · 等待真实音频输出', connecting: '正在接入输出分析…', live: 'LIVE · 真实输出 FFT', unavailable: '分析通道暂不可用 · 稍后自动重试',
};

export function SignalBeacon({ className = '' }: { className?: string }) {
  const s = useAero(); const visible = useVisibility();
  const supported = s.transportKind === 'daemon' && s.caps?.dsp?.fftAnalysis === true;
  const playing = s.app?.playback.status === 'playing';
  const reduceMotion = !!s.app?.settings.ui.reduceMotion;
  const [pref, setPref] = useState(readPref);
  const [lowBattery, setLowBattery] = useState(false);
  const [status, setStatus] = useState<BeaconStatus>(() => beaconStatus({ enabled: pref, supported, playing, visible, reduceMotion, lowBattery: false }));
  const statusRef = useRef(status); statusRef.current = status;
  const barsRef = useRef<(HTMLElement | null)[]>([]);
  const targetRef = useRef(new Float32Array(BEACON_BARS));
  const shownRef = useRef(new Float32Array(BEACON_BARS));
  const metaRef = useRef({ sampleRateHz: 0, fftSize: 0 });
  const runRef = useRef(false);
  useEffect(() => {
    const onPageHide = () => { if (runRef.current) releaseSpectrum(); };
    const onVisibility = () => { if (document.visibilityState === 'hidden' && runRef.current) releaseSpectrum(); };
    window.addEventListener('pagehide', onPageHide);
    window.addEventListener('beforeunload', onPageHide);
    document.addEventListener('visibilitychange', onVisibility);
    return () => { window.removeEventListener('pagehide', onPageHide); window.removeEventListener('beforeunload', onPageHide); document.removeEventListener('visibilitychange', onVisibility); };
  }, []);

  // Optional battery guard: pause automatically on low, unplugged devices when the API exists.
  useEffect(() => {
    let alive = true; let bat: any = null;
    const update = () => { if (alive && bat) setLowBattery(isLowBattery(!!bat.charging, Number(bat.level) || 0)); };
    const nav: any = navigator as any;
    if (typeof nav.getBattery === 'function') {
      nav.getBattery().then((b: any) => { if (!alive) return; bat = b; update(); b.addEventListener?.('levelchange', update); b.addEventListener?.('chargingchange', update); }).catch(() => {});
    }
    return () => { alive = false; bat?.removeEventListener?.('levelchange', update); bat?.removeEventListener?.('chargingchange', update); };
  }, []);

  const gateInput = { enabled: pref, supported, playing, visible, reduceMotion, lowBattery };
  const run = beaconGate(gateInput);
  runRef.current = run;
  const desired = beaconStatus(gateInput);
  useEffect(() => { if (statusRef.current !== desired && !(run && (statusRef.current === 'live' || statusRef.current === 'connecting' || statusRef.current === 'unavailable'))) { statusRef.current = desired; setStatus(desired); } else if (!run) { statusRef.current = desired; setStatus(desired); } }, [desired, run]);

  const resetBars = useCallback(() => {
    targetRef.current.fill(0); shownRef.current.fill(0);
    for (const el of barsRef.current) if (el) el.style.transform = 'scaleY(0.035)';
  }, []);

  // Poll real FFT frames only while the gate is open; always release the engine flag on park/unmount.
  useEffect(() => {
    if (!run) { resetBars(); return; }
    let cancelled = false; let timer = 0; let raf = 0; let started = false; let fails = 0; let lastSeq = -1; let lastPaint = 0;
    let lastAt = performance.now();
    const paint = (now: number) => {
      if (cancelled) return; const dt = Math.min(96, Math.max(0, now - lastAt)); lastAt = now;
      const target = targetRef.current; const shown = shownRef.current;
      for (let i = 0; i < BEACON_BARS; i++) {
        shown[i] = easeBar(shown[i], target[i], dt);
        const el = barsRef.current[i]; if (el) el.style.transform = `scaleY(${Math.max(0.035, shown[i]).toFixed(3)})`;
      }
      lastPaint = now; raf = requestAnimationFrame(paint);
    };
    raf = requestAnimationFrame(paint);
    const setStat = (v: BeaconStatus) => { if (statusRef.current !== v) { statusRef.current = v; setStatus(v); } };
    setStat('connecting');
    const tick = async () => {
      if (cancelled) return;
      try {
        if (!started) { await store.rpc('spectrum.setEnabled', { enabled: true }); started = true; if (cancelled) { releaseSpectrum(); return; } }
        const sp = await store.rpc<Spectrum>('spectrum.get');
        if (cancelled) return;
        if (sp?.active && sp.magnitudesDb?.length) {
          targetRef.current.set(normalizeSpectrum(sp.magnitudesDb, sp.frequenciesHz, BEACON_BARS));
          metaRef.current = { sampleRateHz: sp.sampleRateHz || 0, fftSize: sp.fftSize || 0 };
          fails = 0;
          if (sp.sequence !== lastSeq) { lastSeq = sp.sequence ?? -1; setStat('live'); }
          else if (nowSince(lastPaint) > 1400) setStat('standby');
        } else {
          targetRef.current.fill(0);
          setStat('standby');
        }
      } catch {
        fails++;
        if (!cancelled) { targetRef.current.fill(0); setStat(fails >= 3 ? 'unavailable' : 'standby'); }
      }
      if (!cancelled) timer = window.setTimeout(() => { void tick(); }, fails >= 3 ? 1800 : 55);
    };
    void tick();
    return () => {
      cancelled = true; window.clearTimeout(timer); cancelAnimationFrame(raf);
      resetBars();
      if (started) releaseSpectrum();
    };
  }, [run, resetBars]);

  // If the user turns the beacon off (or it was never running) keep the static baseline immediately.
  useEffect(() => { if (!run) resetBars(); }, [run, resetBars]);

  const toggle = () => { setPref((p) => { const n = !p; try { localStorage.setItem(LS_KEY, n ? '1' : '0'); } catch { /* optional */ } return n; }); };
  const live = run && status === 'live';
  const showToggle = supported && !reduceMotion;
  return (
    <div className={cx('np-beacon', className)} data-status={status} data-running={run ? 'true' : 'false'} data-enabled={pref ? 'true' : 'false'} data-live={live ? 'true' : 'false'}>
      <div className="beacon-head">
        <span className="kicker">SIGNAL BEACON <i>/</i> 信号信标</span>
        <span className="beacon-status mono" aria-live="polite">{STATUS_COPY[status]}</span>
        {showToggle ? <button type="button" className="beacon-toggle mono" aria-pressed={pref} aria-label={pref ? '关闭真实频谱信号信标' : '开启真实频谱信号信标'} onClick={toggle}><Icon name="wave" size={12} />{pref ? '关闭' : '开启'}</button> : null}
      </div>
      <div className="beacon-bars" role="img" aria-label={live ? '由真实音频输出 FFT 驱动的信号信标' : '信号信标待机中'}>
        {Array.from({ length: BEACON_BARS }, (_, i) => <span key={i} className={cx('beacon-bar', i < 10 ? 'tone-gold' : i < 21 ? 'tone-red' : 'tone-mist')}><i ref={(el) => { barsRef.current[i] = el; }} /></span>)}
        <span className="beacon-rule" aria-hidden="true" />
      </div>
      <div className="beacon-foot mono" aria-hidden="true"><span>40 Hz</span><span>真实输出混音 · HANN FFT {metaRef.current.fftSize || 2048}{metaRef.current.sampleRateHz ? ` · ${(metaRef.current.sampleRateHz / 1000).toFixed(0)} kHz` : ''}</span><span>16 kHz</span></div>
    </div>
  );
}
function nowSince(origin: number) { return performance.now() - origin; }
