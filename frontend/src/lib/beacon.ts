// Pure logic for the Signal Beacon (Round 5, clever feature #8).
// Everything here is deterministic and unit-testable without a DOM or daemon.
export const BEACON_BARS = 32;
export const BEACON_F_MIN = 40;
export const BEACON_F_MAX = 16000;
export const BEACON_FLOOR_DB = -82;
export const BEACON_CEIL_DB = -18;

export type BeaconStatus = 'off' | 'unsupported' | 'reduced' | 'battery' | 'standby' | 'connecting' | 'live' | 'unavailable';

export interface BeaconGateInput {
  /** user preference */
  enabled: boolean;
  /** daemon advertises dsp.fftAnalysis and we are on the real daemon runtime */
  supported: boolean;
  /** authoritative playback status is playing */
  playing: boolean;
  /** document.visibilityState is visible */
  visible: boolean;
  reduceMotion: boolean;
  lowBattery: boolean;
}

/** Whether the beacon may poll the real FFT right now. Any false condition parks it completely. */
export function beaconGate(g: BeaconGateInput): boolean {
  return !!(g.enabled && g.supported && g.playing && g.visible && !g.reduceMotion && !g.lowBattery);
}

/** Human status shown next to the beacon, in priority order. */
export function beaconStatus(g: BeaconGateInput): BeaconStatus {
  if (!g.supported) return 'unsupported';
  if (!g.enabled) return 'off';
  if (g.reduceMotion) return 'reduced';
  if (g.lowBattery) return 'battery';
  if (!g.playing || !g.visible) return 'standby';
  return 'connecting';
}

export function isLowBattery(charging: boolean, level: number, supported = true): boolean {
  return supported && !charging && level <= 0.2;
}

/**
 * Fold the engine's real linear FFT bins into `bars` logarithmic bands from 40 Hz to 16 kHz.
 * Each band averages *power* (not dB), then normalises the resulting dBFS value to 0..1.
 * Bands narrower than one FFT bin fall back to the nearest bin so no band is ever invented.
 */
export function normalizeSpectrum(magnitudesDb: ArrayLike<number>, frequenciesHz: ArrayLike<number> | null | undefined, bars = BEACON_BARS): Float32Array {
  const out = new Float32Array(bars);
  const n = magnitudesDb?.length || 0;
  if (!n || bars <= 0) return out;
  const freqs = frequenciesHz && frequenciesHz.length === n ? frequenciesHz : null;
  const nyquist = freqs ? Math.max(Number(freqs[n - 1]) || 24000, 8000) : 24000;
  const ratio = Math.pow(BEACON_F_MAX / BEACON_F_MIN, 1 / bars);
  const span = BEACON_CEIL_DB - BEACON_FLOOR_DB;
  for (let b = 0; b < bars; b++) {
    const lo = BEACON_F_MIN * Math.pow(ratio, b);
    const hi = BEACON_F_MIN * Math.pow(ratio, b + 1);
    let power = 0; let count = 0;
    for (let k = 0; k < n; k++) {
      const f = freqs ? Number(freqs[k]) : (k * nyquist) / n;
      if (f >= lo && f < hi) {
        const db = Number(magnitudesDb[k]);
        if (Number.isFinite(db)) { power += Math.pow(10, Math.max(-240, Math.min(40, db)) / 10); count++; }
      }
    }
    if (!count) {
      // Band narrower than FFT resolution: use the single nearest real bin, never a neighbour's average.
      const centre = Math.sqrt(lo * hi); let best = 0; let bestDist = Infinity;
      for (let k = 0; k < n; k++) {
        const f = freqs ? Number(freqs[k]) : (k * nyquist) / n;
        const d = Math.abs(f - centre); if (d < bestDist) { bestDist = d; best = k; }
      }
      const db = Number(magnitudesDb[best]); power = Number.isFinite(db) ? Math.pow(10, Math.max(-240, Math.min(40, db)) / 10) : 0; count = 1;
    }
    const avgDb = 10 * Math.log10(Math.max(power / count, 1e-24));
    out[b] = Math.max(0, Math.min(1, (avgDb - BEACON_FLOOR_DB) / span));
  }
  return out;
}

/** Decay/rise smoothing used by the render loop (kept pure for tests). */
export function easeBar(current: number, target: number, dtMs: number): number {
  const tau = target > current ? 42 : 160;
  const next = current + (target - current) * (1 - Math.exp(-Math.max(0, dtMs) / tau));
  return Math.abs(next - target) < 0.002 ? target : Math.max(0, Math.min(1, next));
}
