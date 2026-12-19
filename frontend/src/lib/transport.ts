import type { RpcErrorShape } from './types';

export type AeroEvent = { event: string; data: any; seq?: number; tsMs?: number };
export type EventHandler = (ev: AeroEvent) => void;
export type StatusHandler = (status: {
  backend: 'ready' | 'disconnected' | 'connecting';
  error?: string | null;
  backendFatal?: string | null;
  corruptDb?: boolean;
  autoReconnectHalted?: boolean;
  hasCliRecover?: boolean;
}) => void;

export class AeroError extends Error {
  code: string; details?: Record<string, unknown>; retryable: boolean;
  constructor(e: RpcErrorShape) {
    super(e.message || e.code);
    this.name = 'AeroError';
    this.code = e.code;
    this.details = e.details;
    this.retryable = !!e.retryable;
  }
}

export interface Transport {
  kind: 'daemon' | 'device';
  rpc<T = any>(method: string, params?: Record<string, any>): Promise<T>;
  onEvent(handler: EventHandler): () => void;
  onStatus(handler: StatusHandler): () => void;
  peekStatus(): {
    backend: 'ready' | 'disconnected' | 'connecting';
    error?: string | null;
    backendFatal?: string | null;
    corruptDb?: boolean;
    autoReconnectHalted?: boolean;
    hasCliRecover?: boolean;
  };
  dispose(): void;
}

// Events defined by contracts v1–v3 that the UI listens to.
export const EVENT_NAMES = [
  'state.changed', 'playback.progress', 'playback.error', 'scan.progress', 'scan.completed', 'library.changed', 'notice',
  'playback.transition', 'playback.lyricLine', 'playback.sleep',
  'search.remote.results', 'search.remote.error', 'search.remote.done',
  'remote.playbackStarted', 'remote.playbackEnded', 'remote.playbackError',
] as const;

export class DaemonTransport implements Transport {
  readonly kind = 'daemon' as const;
  private handlers = new Set<EventHandler>();
  private statusHandlers = new Set<StatusHandler>();
  private es: EventSource | null = null;
  private status: {
    backend: 'ready' | 'disconnected' | 'connecting';
    error?: string | null;
    backendFatal?: string | null;
    corruptDb?: boolean;
    autoReconnectHalted?: boolean;
    hasCliRecover?: boolean;
  } = { backend: 'connecting' };
  private reconnectTimer: number | null = null;
  private rtt = new Map<string, number>();
  lastRttMs: number | null = null;
  gatewayMs: number | null = null;

  constructor(private base = '') { this.openStream(); }

  private openStream() {
    if (this.es) { this.es.close(); this.es = null; }
    const es = new EventSource(`${this.base}/api/events`);
    this.es = es;
    es.onopen = () => { /* gateway.status event carries the real backend status */ };
    es.onerror = () => {
      this.setStatus({ backend: 'disconnected', error: '无法连接本地 Aero 网关，正在重试…' });
      // EventSource reconnects automatically; no polling loop.
    };
    for (const name of EVENT_NAMES) {
      es.addEventListener(name, (m: MessageEvent) => {
        try {
          const frame = JSON.parse(m.data);
          const ev: AeroEvent = { event: name, data: frame.data, seq: frame.seq, tsMs: frame.tsMs };
          for (const h of this.handlers) h(ev);
        } catch { /* malformed frame ignored */ }
      });
    }
    es.addEventListener('gateway.status', (m: MessageEvent) => {
      try {
        const s = JSON.parse(m.data);
        this.setStatus({
          backend: s.backend === 'ready' ? 'ready' : 'disconnected',
          error: s.error || null,
          backendFatal: s.backendFatal || null,
          corruptDb: !!s.corruptDb,
          autoReconnectHalted: !!s.autoReconnectHalted,
          hasCliRecover: !!s.hasCliRecover,
        });
      } catch { /* ignore */ }
    });
  }

  private setStatus(s: {
    backend: 'ready' | 'disconnected' | 'connecting';
    error?: string | null;
    backendFatal?: string | null;
    corruptDb?: boolean;
    autoReconnectHalted?: boolean;
    hasCliRecover?: boolean;
  }) {
    const same =
      this.status.backend === s.backend &&
      this.status.error === s.error &&
      this.status.backendFatal === s.backendFatal &&
      !!this.status.corruptDb === !!s.corruptDb &&
      !!this.status.autoReconnectHalted === !!s.autoReconnectHalted;
    this.status = s;
    if (!same) for (const h of this.statusHandlers) h(s);
  }

  async rpc<T = any>(method: string, params: Record<string, any> = {}): Promise<T> {
    const res = await fetch(`${this.base}/api/rpc`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ method, params }), cache: 'no-store' });
    if (!res.ok) throw new AeroError({ code: 'gateway_error', message: `本地网关返回 HTTP ${res.status}`, retryable: true });
    const reply = await res.json();
    const rtt = res.headers.get('X-Aero-Rtt-Ms');
    if (rtt) this.lastRttMs = Number(rtt);
    if (!reply.ok) throw new AeroError(reply.error || { code: 'internal', message: '未知错误' });
    return reply.result as T;
  }

  onEvent(h: EventHandler) { this.handlers.add(h); return () => { this.handlers.delete(h); }; }
  onStatus(h: StatusHandler) { this.statusHandlers.add(h); return () => { this.statusHandlers.delete(h); }; }
  peekStatus() { return this.status; }
  dispose() { if (this.reconnectTimer) window.clearTimeout(this.reconnectTimer); this.es?.close(); this.handlers.clear(); this.statusHandlers.clear(); }
}

export async function fetchRuntimeInfo(base = ''): Promise<{ mode: string; platform: string; version: string; apiVersion: string; dataDir?: string } | null> {
  try {
    const r = await fetch(`${base}/api/runtime`, { cache: 'no-store' });
    if (!r.ok) return null;
    return await r.json();
  } catch { return null; }
}
