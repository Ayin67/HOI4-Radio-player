import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { progressSignal } from './bus';
import type { PlaybackState } from './types';

/** Presentation-only clock interpolation between authoritative progress frames. */
export function useLivePosition(pb: PlaybackState | undefined | null): number {
  const frame = useSyncExternalStore(progressSignal.subscribe, progressSignal.get, progressSignal.get);
  const [, force] = useState(0);
  useEffect(() => {
    if (pb?.status !== 'playing') return;
    const t = window.setInterval(() => force((n) => n + 1), 250);
    return () => window.clearInterval(t);
  }, [pb?.status]);
  if (!pb) return 0;
  if (pb.status !== 'playing') return pb.positionMs || 0;
  let base = pb.positionMs || 0;
  if (frame.playing && frame.trackId && frame.trackId === pb.trackId) {
    base = frame.positionMs + Math.max(0, performance.now() - frame.at);
  }
  const dur = pb.durationMs || frame.durationMs || 0;
  return Math.max(0, Math.min(dur > 0 ? dur : Number.MAX_SAFE_INTEGER, base));
}

export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => typeof window !== 'undefined' && window.matchMedia(query).matches);
  useEffect(() => { const m = window.matchMedia(query); const h = () => setMatches(m.matches); h(); m.addEventListener('change', h); return () => m.removeEventListener('change', h); }, [query]);
  return matches;
}

export function useVisibility(): boolean {
  const [visible, setVisible] = useState(() => !document.hidden);
  useEffect(() => { const h = () => setVisible(!document.hidden); document.addEventListener('visibilitychange', h); return () => document.removeEventListener('visibilitychange', h); }, []);
  return visible;
}

export function useInterval(fn: () => void, ms: number | null) {
  const saved = useRef(fn); saved.current = fn;
  useEffect(() => { if (ms == null) return; const t = window.setInterval(() => saved.current(), ms); return () => window.clearInterval(t); }, [ms]);
}

export function useClickOutside<T extends HTMLElement>(onAway: () => void) {
  const ref = useRef<T>(null); const saved = useRef(onAway); saved.current = onAway;
  useEffect(() => { const h = (e: PointerEvent) => { if (ref.current && !ref.current.contains(e.target as Node)) saved.current(); }; document.addEventListener('pointerdown', h, true); return () => document.removeEventListener('pointerdown', h, true); }, []);
  return ref;
}
