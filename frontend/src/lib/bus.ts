// High-frequency signals kept outside React's coarse store so a 4 Hz progress
// frame never re-renders the entire application tree.
type Listener<T> = (value: T) => void;

export class Signal<T> {
  private listeners = new Set<Listener<T>>();
  constructor(public value: T) {}
  set(v: T) { this.value = v; for (const l of this.listeners) l(v); }
  subscribe = (l: Listener<T>) => { this.listeners.add(l); return () => { this.listeners.delete(l); }; };
  get = () => this.value;
}

export interface ProgressFrame { trackId?: string; positionMs: number; durationMs: number; at: number; playing: boolean }
export const progressSignal = new Signal<ProgressFrame>({ positionMs: 0, durationMs: 0, at: performance.now(), playing: false });
export const searchEventSignal = new Signal<{ event: string; data: any } | null>(null);
export const busListeners = new Map<string, Set<(data: any) => void>>();

export function emitBus(name: string, data?: any) {
  const s = busListeners.get(name);
  if (s) for (const l of s) { try { l(data); } catch { /* listener errors stay isolated */ } }
}
export function onBus(name: string, l: (data: any) => void): () => void {
  let s = busListeners.get(name);
  if (!s) { s = new Set(); busListeners.set(name, s); }
  s.add(l);
  return () => { s!.delete(l); };
}

// Device-runtime audio element progress feeds this signal too.
export function publishProgress(trackId: string | undefined, positionMs: number, durationMs: number, playing: boolean) {
  progressSignal.set({ trackId, positionMs, durationMs, at: performance.now(), playing });
}
