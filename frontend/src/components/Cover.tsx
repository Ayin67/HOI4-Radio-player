import { memo, useEffect, useState } from 'react';
import { store } from '../lib/store';
import { hashStr } from '../lib/format';
import type { CoverRef } from '../lib/types';

const MAX = 160;
const cache = new Map<string, Promise<string | null>>();
function touch(key: string, val: Promise<string | null>) {
  cache.delete(key); cache.set(key, val);
  if (cache.size > MAX) { const first = cache.keys().next().value; if (first) cache.delete(first); }
}
function fetchCover(coverId: string): Promise<string | null> {
  const hit = cache.get(coverId); if (hit) { touch(coverId, hit); return hit; }
  const p = store.rpc('library.getCover', { coverId }).then((r: any) => `data:${r.mime || 'image/jpeg'};base64,${r.dataBase64}`).catch(() => null);
  touch(coverId, p); return p;
}

const REMOTE_COVER_CONCURRENCY = 2;
let remoteActive = 0;
const remoteQueue: Array<{
  sourceId: string;
  coverRef: string;
  signal?: AbortSignal;
  resolve: (v: string | null) => void;
}> = [];

function pumpRemoteQueue() {
  while (remoteActive < REMOTE_COVER_CONCURRENCY && remoteQueue.length > 0) {
    const job = remoteQueue.shift()!;
    if (job.signal?.aborted) {
      job.resolve(null);
      continue;
    }
    remoteActive++;
    const key = `remote:${job.sourceId}:${job.coverRef}`;
    const p = store
      .rpc('source.cover', { sourceId: job.sourceId, coverRef: job.coverRef })
      .then((r: any) => `data:${r.mime || 'image/jpeg'};base64,${r.dataBase64}`)
      .catch(() => null);
    touch(key, p);
    p.then((val) => job.resolve(val)).finally(() => {
      remoteActive--;
      pumpRemoteQueue();
    });
  }
}

export function fetchRemoteCover(sourceId: string, coverRef: string, signal?: AbortSignal): Promise<string | null> {
  const key = `remote:${sourceId}:${coverRef}`;
  const hit = cache.get(key);
  if (hit) {
    touch(key, hit);
    return hit;
  }
  if (signal?.aborted) return Promise.resolve(null);
  return new Promise<string | null>((resolve) => {
    remoteQueue.push({ sourceId, coverRef, signal, resolve });
    pumpRemoteQueue();
  });
}
export function useCoverUrl(cover?: CoverRef | null): string | null {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let alive = true;
    if (!cover?.id) { setUrl(null); return; }
    const cached = cache.get(cover.id);
    if (cached) { cached.then((u) => { if (alive) setUrl(u); }); return () => { alive = false; }; }
    setUrl(null); fetchCover(cover.id).then((u) => { if (alive) setUrl(u); });
    return () => { alive = false; };
  }, [cover?.id]);
  return url;
}

/** Original deterministic geometric cover used when no artwork exists / is unavailable. */
export const FallbackArt = memo(function FallbackArt({ seed, title, subtitle, className = '' }: { seed?: string; title?: string; subtitle?: string; className?: string }) {
  const h = hashStr(seed || title || 'aero');
  const variants = ['orbit', 'horizon', 'gate', 'signal', 'constellation'] as const;
  const v = variants[h % variants.length];
  const palettes = [
    ['#1D3442', '#A6402D', '#F3EAD3', '#D2B16B'], ['#E8DFCC', '#C49A52', '#A6402D', '#211F1C'], ['#536B78', '#F3EAD3', '#D2B16B', '#1D3442'], ['#211F1C', '#A6402D', '#F3EAD3', '#536B78'], ['#DCE7EA', '#211F1C', '#A6402D', '#7C8A70'],
  ];
  const [bg, a, b, c] = palettes[h % palettes.length];
  const idx = String((h % 89) + 10).padStart(2, '0');
  return (
    <svg viewBox="0 0 200 200" className={`cover-fallback ${className}`} role="img" aria-label={title ? `${title} · 原创几何封面` : 'Aero 原创几何封面'} preserveAspectRatio="xMidYMid slice">
      <rect width="200" height="200" fill={bg} />
      {v === 'orbit' && <><circle cx="104" cy="98" r="52" fill={a} /><ellipse cx="104" cy="98" rx="84" ry="26" fill="none" stroke={b} strokeWidth="3" transform="rotate(-24 104 98)" /><ellipse cx="104" cy="98" rx="78" ry="36" fill="none" stroke={c} strokeWidth="1.8" transform="rotate(32 104 98)" /><path d="M20 152 180 116" stroke={b} strokeWidth="3" /><path d="M156 34h12M162 28v12M36 58h8M40 54v8" stroke={b} strokeWidth="1.8" /></>}
      {v === 'horizon' && <><circle cx="118" cy="78" r="47" fill={a} /><rect x="20" y="90" width="160" height="6" fill={bg} /><rect x="20" y="104" width="160" height="5" fill={bg} /><rect x="20" y="116" width="160" height="4" fill={bg} /><rect x="0" y="140" width="200" height="60" fill={c} /><path d="M24 160h48M88 160h28" stroke={b} strokeWidth="2.5" /><path d="M24 28h60M24 36h34" stroke={a} strokeWidth="3" /></>}
      {v === 'gate' && <><rect x="20" y="22" width="46" height="156" fill={a} /><rect x="82" y="22" width="98" height="24" fill={b} /><rect x="82" y="62" width="98" height="18" fill={c} /><rect x="82" y="96" width="64" height="18" fill={b} /><rect x="82" y="130" width="98" height="48" fill={c} /><path d="M34 46v108" stroke={bg} strokeWidth="2" /></>}
      {v === 'signal' && <><rect x="0" y="0" width="200" height="42" fill={a} /><circle cx="128" cy="116" r="48" fill={b} /><path d="M80 152a66 66 0 0 0 96-2M97 126a42 42 0 0 1 62-1" fill="none" stroke={c} strokeWidth="3" /><path d="M18 72h126" stroke={b} strokeWidth="4" /><path d="M18 186h164" stroke={a} strokeWidth="4" /></>}
      {v === 'constellation' && <><path d="m34 56 46 34 34-46 40 56 22 52-58-20-48 28-36-48Z" fill="none" stroke={a} strokeWidth="2" />{[ [34,56],[80,90],[114,44],[154,100],[176,152],[118,132],[70,160],[34,112] ].map(([x,y],i) => <circle key={i} cx={x} cy={y} r={i%3===0?4.5:2.8} fill={i%2?c:a} />)}<rect x="144" y="156" width="34" height="28" fill={c} /><path d="M18 22h54" stroke={a} strokeWidth="3" /></>}
      <rect x="10" y="10" width="180" height="180" fill="none" stroke={b} strokeOpacity=".45" strokeWidth="1" />
      <text x="16" y="188" fill={b} fontFamily="IBM Plex Mono, monospace" fontSize="8" letterSpacing="1.4">AERO ARCHIVE / {idx}</text>
    </svg>
  );
});

export const Cover = memo(function Cover({ cover, title, subtitle, seed, className = '', alt, eager = false }: { cover?: CoverRef | null; title?: string; subtitle?: string; seed?: string; className?: string; alt?: string; eager?: boolean }) {
  const url = useCoverUrl(cover);
  if (cover && url) return <img src={url} alt={alt ?? (title ? `${title} 封面` : '封面')} className={`cover-img ${className}`} draggable={false} decoding="async" loading={eager ? 'eager' : 'lazy'} />;
  if (cover && url === null) return <FallbackArt seed={seed || cover.id} title={title} subtitle={subtitle} className={className} />;
  return <FallbackArt seed={seed || title} title={title} subtitle={subtitle} className={className} />;
});

export const RemoteCover = memo(function RemoteCover({ track, className = '', alt }: { track: { sourceId: string; coverRef?: string; title?: string; artists?: string[] }; className?: string; alt?: string }) {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let alive = true; setUrl(null);
    if (track?.coverRef) fetchRemoteCover(track.sourceId, track.coverRef).then((u) => { if (alive) setUrl(u); });
    return () => { alive = false; };
  }, [track?.sourceId, track?.coverRef]);
  if (url) return <img src={url} alt={alt ?? `${track.title || '远程曲目'} 封面`} className={`cover-img ${className}`} draggable={false} decoding="async" loading="lazy" />;
  return <FallbackArt seed={`${track?.sourceId}:${track?.title || ''}`} title={track?.title} className={className} />;
});
