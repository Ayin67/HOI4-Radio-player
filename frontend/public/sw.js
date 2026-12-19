// Aero Music — offline app-shell service worker for the installable device edition.
// It only handles static same-origin GETs. /api requests are never intercepted or cached.
const VER = 'aero-shell-v5.0.0';
const CORE = ['/', '/index.html', '/manifest.webmanifest', '/favicon.svg', '/icons/icon-192.png', '/icons/icon-512.png'];
self.addEventListener('install', (event) => {
  event.waitUntil((async () => { const cache = await caches.open(VER); await Promise.allSettled(CORE.map(async (u) => { try { const r = await fetch(u, { cache: 'reload' }); if (r.ok) await cache.put(u, r); } catch { /* optional */ } })); await self.skipWaiting(); })());
});
self.addEventListener('activate', (event) => { event.waitUntil((async () => { for (const k of await caches.keys()) if (k !== VER) await caches.delete(k); await self.clients.claim(); })()); });
self.addEventListener('fetch', (event) => {
  const req = event.request; if (req.method !== 'GET') return;
  const url = new URL(req.url); if (url.origin !== self.location.origin || url.pathname.startsWith('/api/')) return;
  event.respondWith((async () => {
    const cache = await caches.open(VER);
    if (req.mode === 'navigate') {
      try { const fresh = await fetch(req); if (fresh.ok) { cache.put('/index.html', fresh.clone()).catch(() => {}); } return fresh; }
      catch { return (await cache.match('/index.html')) || (await cache.match('/')) || new Response('Aero Music 离线外壳尚未缓存，请在有网络时至少打开一次。', { status: 503, headers: { 'Content-Type': 'text/plain; charset=utf-8' } }); }
    }
    const hit = await cache.match(req, { ignoreSearch: false });
    if (hit) return hit;
    try {
      const res = await fetch(req);
      if (res.ok && (url.pathname.startsWith('/assets/') || url.pathname.startsWith('/icons/') || url.pathname === '/favicon.svg')) { cache.put(req, res.clone()).catch(() => {}); }
      return res;
    } catch { return new Response('', { status: 504 }); }
  })());
});
