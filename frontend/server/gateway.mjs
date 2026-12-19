#!/usr/bin/env node
// Aero Music — local gateway between the browser UI and the real Rust daemon.
// It deliberately holds no library / queue / playback / account state: every
// command is forwarded verbatim to aero-daemon over its authenticated JSONL
// loopback socket, and every event is forwarded back in real time over SSE.

import http from 'node:http';
import net from 'node:net';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function defaultDataDir() {
  if (process.env.AERO_DATA_DIR) return path.resolve(process.env.AERO_DATA_DIR);
  const base = process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
  return path.join(base, 'AeroMusic', 'data');
}

function findDaemon(projectRoot, explicit) {
  const candidates = [
    explicit,
    process.env.AERO_DAEMON_EXE,
    path.join(projectRoot, 'resources', 'backend', 'aero-daemon.exe'),
    path.join(projectRoot, 'target', 'release', 'aero-daemon.exe'),
    path.join(projectRoot, 'target', 'debug', 'aero-daemon.exe'),
    path.join(projectRoot, 'dist', 'aero-music-backend-0.3.0-windows-x64', 'bin', 'aero-daemon.exe'),
  ].filter(Boolean);
  for (const c of candidates) if (fs.existsSync(c)) return c;
  throw new Error('aero-daemon executable not found. Build it with scripts/cargo.ps1 or set AERO_DAEMON_EXE.');
}

function findCliExe(projectRoot, daemonExe) {
  const daemonDir = path.dirname(daemonExe);
  const candidates = [
    process.env.AERO_CLI_EXE,
    path.join(daemonDir, 'aero.exe'),
    path.join(projectRoot, 'resources', 'aero.exe'),
    path.join(projectRoot, 'resources', 'backend', 'aero.exe'),
    path.join(projectRoot, 'target', 'release', 'aero.exe'),
    path.join(projectRoot, 'target', 'debug', 'aero.exe'),
  ].filter(Boolean);
  for (const c of candidates) if (fs.existsSync(c)) return c;
  return null;
}

function isFatalStorageError(msg) {
  const s = String(msg || '').toLowerCase();
  return (
    s.includes('file is not a database') ||
    s.includes('database disk image is malformed') ||
    s.includes('sqlite error') ||
    s.includes('open database') ||
    s.includes('cannot open online source hub') ||
    s.includes('migration') ||
    s.includes('corrupt')
  );
}

async function listBackupsOffline(dataDir) {
  const backupsDir = path.join(dataDir, 'backups');
  try {
    const entries = await fsp.readdir(backupsDir);
    const items = [];
    for (const name of entries) {
      if (!name.endsWith('.manifest.json')) continue;
      try {
        const raw = JSON.parse(await fsp.readFile(path.join(backupsDir, name), 'utf8'));
        const b = raw?.backup;
        if (b && b.id && b.fileName && fs.existsSync(path.join(backupsDir, b.fileName))) {
          items.push(b);
        }
      } catch {}
    }
    items.sort((a, b) => (b.createdAtMs || 0) - (a.createdAtMs || 0) || String(b.id).localeCompare(String(a.id)));
    return items;
  } catch {
    return [];
  }
}

function isAllowedHostHeader(hostHeader, actualPort) {
  if (!hostHeader || typeof hostHeader !== 'string') return false;
  const h = hostHeader.trim().toLowerCase();
  const allowed = new Set([
    `127.0.0.1:${actualPort}`,
    `localhost:${actualPort}`,
    `[::1]:${actualPort}`,
  ]);
  if (actualPort === 80) {
    allowed.add('127.0.0.1');
    allowed.add('localhost');
    allowed.add('[::1]');
  }
  return allowed.has(h);
}

function originFromHeader(originOrReferer) {
  if (!originOrReferer || typeof originOrReferer !== 'string') return null;
  try {
    const u = new URL(originOrReferer);
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return 'invalid';
    return `${u.protocol}//${u.host.toLowerCase()}`;
  } catch {
    return 'invalid';
  }
}

function isAllowedOrigin(originHeader, refererHeader, actualPort) {
  const allowed = new Set([
    `http://127.0.0.1:${actualPort}`,
    `http://localhost:${actualPort}`,
    `http://[::1]:${actualPort}`,
  ]);
  if (actualPort === 80) {
    allowed.add('http://127.0.0.1');
    allowed.add('http://localhost');
    allowed.add('http://[::1]');
  }
  if (originHeader !== undefined) {
    const parsed = originFromHeader(originHeader);
    return parsed !== null && parsed !== 'invalid' && allowed.has(parsed);
  }
  if (refererHeader !== undefined) {
    const parsed = originFromHeader(refererHeader);
    return parsed !== null && parsed !== 'invalid' && allowed.has(parsed);
  }
  return true;
}

function hasJsonContentType(req) {
  const ct = String(req.headers['content-type'] || '').split(';')[0].trim().toLowerCase();
  return ct === 'application/json';
}

function connectSocket(port, token) {
  return new Promise((resolve, reject) => {
    const socket = net.createConnection({ host: '127.0.0.1', port });
    socket.setNoDelay(true);
    let buffer = Buffer.alloc(0);
    let authed = false;
    const fail = (e) => reject(e instanceof Error ? e : new Error(String(e)));
    const timer = setTimeout(() => { socket.destroy(); fail(new Error('daemon authentication timed out')); }, 8000);
    socket.once('error', fail);
    socket.on('data', (chunk) => {
      buffer = buffer.length === 0 ? chunk : Buffer.concat([buffer, chunk]);
      let idx;
      let start = 0;
      while ((idx = buffer.indexOf(0x0a, start)) >= 0) {
        const line = buffer.subarray(start, idx).toString('utf8').trim();
        start = idx + 1;
        if (!line) continue;
        let msg;
        try { msg = JSON.parse(line); } catch { continue; }
        if (!authed) {
          clearTimeout(timer);
          if (msg.ok) { authed = true; socket.removeListener('error', fail); resolve(socket); }
          else { socket.destroy(); reject(new Error('daemon rejected gateway token')); }
        } else if (onFrame) onFrame(msg);
      }
      if (start > 0) {
        buffer = start < buffer.length ? Buffer.from(buffer.subarray(start)) : Buffer.alloc(0);
      }
    });
    let onFrame = null;
    socket.on('connect', () => {
      socket.write(JSON.stringify({ id: 'gateway-auth', method: 'session.authenticate', params: { token } }) + '\n');
    });
    // Published for the socket 'data' handler above.
    socket.__setFrameHandler = (fn) => { onFrame = fn; };
  });
}

const MIME = {
  '.html': 'text/html; charset=utf-8', '.js': 'text/javascript; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8', '.json': 'application/json; charset=utf-8', '.svg': 'image/svg+xml',
  '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.webp': 'image/webp', '.ico': 'image/x-icon',
  '.woff2': 'font/woff2', '.woff': 'font/woff', '.ttf': 'font/ttf', '.map': 'application/json', '.webmanifest': 'application/manifest+json',
  '.txt': 'text/plain; charset=utf-8', '.wasm': 'application/wasm',
};

export async function startGateway(options = {}) {
  const projectRoot = options.projectRoot || path.resolve(__dirname, '..', '..');
  const distDir = options.distDir || path.join(__dirname, '..', 'dist');
  const dataDir = options.dataDir || defaultDataDir();
  const host = options.host || '127.0.0.1';
  const port = options.port ?? Number(process.env.AERO_GATEWAY_PORT || 47820);
  const quiet = options.quiet ?? false;
  const log = (...a) => { if (!quiet) console.log('[aero-gateway]', ...a); };
  const daemonExe = options.daemonExe || findDaemon(projectRoot, options.daemonExe);
  const cliExe = options.cliExe || findCliExe(projectRoot, daemonExe);
  await fsp.mkdir(dataDir, { recursive: true });

  let child = null;
  let ownedDaemon = false;
  let socket = null;
  let ready = false;
  let backendError = null;
  let backendFatal = null;
  let corruptDb = false;
  let autoReconnectHalted = false;
  let consecutiveQuickFailures = 0;
  let recovering = false;
  let seq = 0;
  let reconnectAttempts = 0;
  let closing = false;
  const pending = new Map();
  const sseClients = new Set();
  const stats = { rpcCount: 0, rpcErrors: 0, eventCount: 0, startedAtMs: Date.now(), rpcTimings: [] };

  function broadcast(event, data) {
    const payload = `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`;
    for (const res of sseClients) {
      try { res.write(payload); } catch { sseClients.delete(res); }
    }
  }
  async function currentBackups() {
    return corruptDb || backendFatal ? await listBackupsOffline(dataDir) : [];
  }
  function statusSnapshot() {
    return {
      backend: ready ? 'ready' : 'disconnected',
      error: backendError,
      backendFatal,
      corruptDb,
      autoReconnectHalted,
      ownedDaemon,
      hasCliRecover: Boolean(cliExe),
    };
  }
  function broadcastStatus() {
    broadcast('gateway.status', statusSnapshot());
  }
  function handleFrame(msg) {
    if (msg.event) {
      stats.eventCount++;
      broadcast(msg.event, msg);
      return;
    }
    if (msg.id && pending.has(msg.id)) {
      const { resolve, timer } = pending.get(msg.id);
      pending.delete(msg.id);
      clearTimeout(timer);
      resolve(msg);
    }
  }
  function rejectPending(reason) {
    for (const [, p] of pending) { clearTimeout(p.timer); p.resolve({ id: p.id, ok: false, error: { code: 'backend_disconnected', message: reason, retryable: true } }); }
    pending.clear();
  }

  async function attachToExistingRuntime() {
    const runtimePath = path.join(dataDir, 'runtime.json');
    try {
      const rt = JSON.parse(await fsp.readFile(runtimePath, 'utf8'));
      if (!rt.pid || !rt.port || !rt.token) return null;
      try { process.kill(rt.pid, 0); } catch { return null; }
      return rt;
    } catch { return null; }
  }

  async function connectWithRuntime(rt) {
    const s = await connectSocket(rt.port, rt.token);
    s.__setFrameHandler(handleFrame);
    s.on('close', () => { if (socket === s) { socket = null; ready = false; rejectPending('Aero 后端连接已断开'); broadcastStatus(); if (!closing && !autoReconnectHalted) scheduleReconnect(); } });
    s.on('error', () => {});
    socket = s;
    ready = true; backendError = null; backendFatal = null; corruptDb = false; autoReconnectHalted = false; consecutiveQuickFailures = 0; reconnectAttempts = 0;
    log(`attached to daemon pid=${rt.pid} port=${rt.port}`);
    broadcastStatus();
  }

  let reconnectTimer = null;
  function scheduleReconnect() {
    if (closing || reconnectTimer || autoReconnectHalted || recovering) return;
    const delay = Math.min(2000, 150 + reconnectAttempts++ * 250);
    reconnectTimer = setTimeout(async () => {
      reconnectTimer = null;
      if (closing || autoReconnectHalted || recovering) return;
      try {
        const rt = await attachToExistingRuntime();
        if (rt) { await connectWithRuntime(rt); return; }
        await spawnDaemon();
        const rt2 = await waitForRuntime();
        await connectWithRuntime(rt2);
      } catch (e) {
        backendError = String(e.message || e);
        if (isFatalStorageError(backendError)) {
          corruptDb = true;
          backendFatal = backendError;
          autoReconnectHalted = true;
        }
        broadcastStatus();
        if (!autoReconnectHalted) scheduleReconnect();
      }
    }, delay);
  }

  async function spawnDaemon() {
    if (child) return;
    const spawnedAt = Date.now();
    const args = ['--data-dir', dataDir, '--transport', 'tcp', '--port', '0', '--log-level', 'warn'];
    child = spawn(daemonExe, args, { windowsHide: true, stdio: ['ignore', 'ignore', 'pipe'] });
    ownedDaemon = true;
    let errTail = '';
    child.stderr.on('data', (d) => { errTail = (errTail + d.toString()).slice(-2000); });
    child.on('exit', (code) => {
      log(`daemon exited code=${code}`);
      if (socket) { try { socket.destroy(); } catch {} }
      child = null; ready = false; rejectPending('Aero 后端进程已退出');
      if (!closing) {
        const msg = errTail.trim() || `daemon exited (${code})`;
        backendError = msg;
        const quickExit = Date.now() - spawnedAt < 5000 && code !== 0;
        if (isFatalStorageError(msg)) {
          corruptDb = true;
          backendFatal = msg;
          autoReconnectHalted = true;
          log('halting daemon auto-restart: fatal storage/database error detected');
        } else if (quickExit) {
          consecutiveQuickFailures++;
          if (consecutiveQuickFailures >= 3) {
            backendFatal = msg;
            autoReconnectHalted = true;
            log('halting daemon auto-restart after consecutive immediate exits');
          }
        }
        broadcastStatus();
        if (!autoReconnectHalted) scheduleReconnect();
      }
    });
    log('spawned daemon', daemonExe, 'dataDir=', dataDir);
  }

  async function waitForRuntime(timeoutMs = 15000) {
    const started = Date.now();
    while (Date.now() - started < timeoutMs) {
      if (!child) throw new Error(backendError || 'daemon process exited before becoming ready');
      try {
        const rt = JSON.parse(await fsp.readFile(path.join(dataDir, 'runtime.json'), 'utf8'));
        if (rt.pid && rt.port && rt.token) return rt;
      } catch {}
      await sleep(50);
    }
    throw new Error('timed out waiting for daemon runtime.json');
  }

  async function bringUp() {
    const existing = await attachToExistingRuntime();
    if (existing) { try { await connectWithRuntime(existing); return; } catch (e) { log('existing runtime not attachable:', e.message); } }
    await spawnDaemon();
    const rt = await waitForRuntime();
    await connectWithRuntime(rt);
  }

  function rpc(method, params = {}, timeoutMs = 120000) {
    return new Promise((resolve) => {
      if (!socket || !ready) { resolve({ id: null, ok: false, error: { code: 'backend_disconnected', message: backendError || 'Aero 后端尚未就绪', retryable: true } }); return; }
      const id = `ui-${++seq}`;
      const timer = setTimeout(() => { pending.delete(id); resolve({ id, ok: false, error: { code: 'timeout', message: `后端在 ${timeoutMs} ms 内未响应 ${method}`, retryable: true } }); }, timeoutMs);
      pending.set(id, { id, resolve, timer });
      stats.rpcCount++;
      socket.write(JSON.stringify({ id, method, params: params ?? {} }) + '\n', (err) => {
        if (err) { pending.delete(id); clearTimeout(timer); resolve({ id, ok: false, error: { code: 'backend_disconnected', message: '发送到后端失败', retryable: true } }); }
      });
    });
  }

  // Wait for the real backend before accepting traffic.
  try { await bringUp(); } catch (e) { backendError = String(e.message || e); log('initial attach failed:', backendError); scheduleReconnect(); }

  async function readBody(req, limit = 80 * 1024 * 1024) {
    const chunks = []; let size = 0;
    for await (const chunk of req) { size += chunk.length; if (size > limit) throw new Error('payload too large'); chunks.push(chunk); }
    return Buffer.concat(chunks).toString('utf8');
  }

  async function serveStatic(req, res, pathname) {
    if (!fs.existsSync(distDir)) {
      res.writeHead(503, { 'Content-Type': 'text/plain; charset=utf-8' });
      res.end('Aero Music frontend is not built yet. Run `npm run build` in frontend/.');
      return;
    }
    let rel = decodeURIComponent(pathname);
    if (rel === '/' || rel === '') rel = '/index.html';
    let filePath = path.resolve(distDir, '.' + rel);
    if (!filePath.startsWith(path.resolve(distDir) + path.sep) && filePath !== path.resolve(distDir)) { res.writeHead(403); res.end('forbidden'); return; }
    let stat;
    try { stat = await fsp.stat(filePath); } catch { stat = null; }
    if (!stat || stat.isDirectory()) {
      // SPA fallback for extension-less routes; missing assets stay 404.
      if (path.extname(rel) && rel !== '/index.html') { res.writeHead(404, { 'Content-Type': 'text/plain' }); res.end('not found'); return; }
      filePath = path.join(distDir, 'index.html');
      try { stat = await fsp.stat(filePath); } catch { res.writeHead(404); res.end('not found'); return; }
    }
    const ext = path.extname(filePath).toLowerCase();
    const headers = {
      'Content-Type': MIME[ext] || 'application/octet-stream',
      'Content-Length': stat.size,
      'Cache-Control': rel === '/index.html' || rel === '/' || rel === '/sw.js' || ext === '.webmanifest' ? 'no-cache' : 'public, max-age=31536000, immutable',
      'X-Content-Type-Options': 'nosniff',
      'Referrer-Policy': 'no-referrer',
      'X-Frame-Options': 'DENY',
    };
    if (ext === '.html') headers['Content-Security-Policy'] = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; media-src 'self' blob: data:; worker-src 'self' blob:; object-src 'none'; base-uri 'self'; form-action 'self'";
    if (rel === '/sw.js') headers['Service-Worker-Allowed'] = '/';
    res.writeHead(200, headers);
    fs.createReadStream(filePath).pipe(res);
  }

  async function recoverLatestOffline() {
    if (recovering) throw new Error('recovery already in progress');
    if (child || ready) {
      throw new Error('daemon is currently active; stop daemon before offline recovery');
    }
    const existingRt = await attachToExistingRuntime();
    if (existingRt) {
      throw new Error('external daemon process is running for this data directory');
    }
    if (!cliExe) {
      throw new Error('aero.exe offline recovery CLI not found');
    }
    recovering = true;
    try {
      if (reconnectTimer) { clearTimeout(reconnectTimer); reconnectTimer = null; }
      // Remove stale runtime.json if no live daemon owns it (verified above).
      try { await fsp.unlink(path.join(dataDir, 'runtime.json')); } catch {}
      const out = await new Promise((resolve, reject) => {
        const cli = spawn(cliExe, ['--data-dir', dataDir, '--json', 'recover'], {
          windowsHide: true,
          stdio: ['ignore', 'pipe', 'pipe'],
        });
        let stdout = '';
        let stderr = '';
        cli.stdout.on('data', (d) => { stdout += d.toString('utf8'); });
        cli.stderr.on('data', (d) => { stderr += d.toString('utf8'); });
        cli.on('error', reject);
        cli.on('exit', (code) => {
          if (code === 0) {
            try { resolve(JSON.parse(stdout || '{}')); } catch { resolve({ raw: stdout.trim() }); }
          } else {
            reject(new Error(stderr.trim() || stdout.trim() || `aero recover exited (${code})`));
          }
        });
      });
      corruptDb = false;
      backendFatal = null;
      backendError = null;
      autoReconnectHalted = false;
      consecutiveQuickFailures = 0;
      reconnectAttempts = 0;
      await bringUp();
      return out;
    } finally {
      recovering = false;
    }
  }

  let actualPort = port;

  const server = http.createServer(async (req, res) => {
    const started = performance.now();
    try {
      if (!isAllowedHostHeader(req.headers.host, actualPort)) {
        res.writeHead(403, { 'Content-Type': 'application/json; charset=utf-8' });
        res.end(JSON.stringify({ ok: false, error: { code: 'forbidden', message: 'invalid Host header' } }));
        return;
      }
      if (!isAllowedOrigin(req.headers.origin, req.headers.referer, actualPort)) {
        res.writeHead(403, { 'Content-Type': 'application/json; charset=utf-8' });
        res.end(JSON.stringify({ ok: false, error: { code: 'forbidden', message: 'cross-origin request rejected' } }));
        return;
      }
      const url = new URL(req.url || '/', 'http://localhost');
      const p = url.pathname;
      // Defence in depth for no-Origin/no-Referer browser probes: Fetch
      // Metadata is forbidden-header territory for web content, so a
      // cross-site/same-site value is trustworthy signal. Keep top-level
      // navigation to the SPA working; protect every API endpoint and every
      // non-GET request. Local tools without Sec-Fetch-* headers are unaffected.
      const fetchSite = String(req.headers['sec-fetch-site'] || '').toLowerCase();
      if ((fetchSite === 'cross-site' || fetchSite === 'same-site') && (p.startsWith('/api/') || req.method !== 'GET')) {
        res.writeHead(403, { 'Content-Type': 'application/json; charset=utf-8' });
        res.end(JSON.stringify({ ok: false, error: { code: 'forbidden', message: 'cross-site fetch metadata rejected' } }));
        return;
      }
      if (req.method === 'POST' && p === '/api/rpc') {
        if (!hasJsonContentType(req)) {
          res.writeHead(403, { 'Content-Type': 'application/json; charset=utf-8' });
          res.end(JSON.stringify({ ok: false, error: { code: 'forbidden', message: 'Content-Type must be application/json' } }));
          return;
        }
        const raw = await readBody(req);
        let body;
        try { body = JSON.parse(raw || '{}'); } catch { res.writeHead(400, { 'Content-Type': 'application/json' }); res.end(JSON.stringify({ ok: false, error: { code: 'invalid_request', message: 'bad gateway JSON' } })); return; }
        if (typeof body.method !== 'string' || body.method === 'session.authenticate') { res.writeHead(400, { 'Content-Type': 'application/json' }); res.end(JSON.stringify({ ok: false, error: { code: 'invalid_params', message: 'method is required' } })); return; }
        const timeout = body.method.startsWith('search.aggregate') || body.method === 'remote.play' || body.method.startsWith('data.') || body.method.startsWith('source.') ? 180000 : 60000;
        const t0 = performance.now();
        const reply = await rpc(body.method, body.params || {}, timeout);
        const ms = +(performance.now() - t0).toFixed(3);
        if (!reply.ok) stats.rpcErrors++;
        stats.rpcTimings.push({ method: body.method, ms, at: Date.now() });
        if (stats.rpcTimings.length > 240) stats.rpcTimings.splice(0, stats.rpcTimings.length - 240);
        res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store', 'X-Aero-Rtt-Ms': String(ms), 'X-Aero-Gateway-Ms': String(+(performance.now() - started).toFixed(3)) });
        res.end(JSON.stringify(reply));
        return;
      }
      if (req.method === 'POST' && p === '/api/recover-latest') {
        if (!hasJsonContentType(req)) {
          res.writeHead(403, { 'Content-Type': 'application/json; charset=utf-8' });
          res.end(JSON.stringify({ ok: false, error: { code: 'forbidden', message: 'Content-Type must be application/json' } }));
          return;
        }
        try {
          const report = await recoverLatestOffline();
          res.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store' });
          res.end(JSON.stringify({ ok: true, result: report }));
        } catch (e) {
          res.writeHead(500, { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store' });
          res.end(JSON.stringify({ ok: false, error: { code: 'recovery_failed', message: String(e.message || e) } }));
        }
        return;
      }
      if (req.method === 'GET' && p === '/api/events') {
        res.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8', 'Cache-Control': 'no-cache, no-transform', Connection: 'keep-alive', 'X-Accel-Buffering': 'no' });
        res.write(`retry: 1200\n`);
        res.write(`event: gateway.status\ndata: ${JSON.stringify(statusSnapshot())}\n\n`);
        sseClients.add(res);
        const ka = setInterval(() => { try { res.write(': ka\n\n'); } catch {} }, 15000);
        req.on('close', () => { clearInterval(ka); sseClients.delete(res); });
        return;
      }
      if (req.method === 'GET' && p === '/api/health') {
        const backups = await currentBackups();
        const health = {
          gateway: 'ok',
          backend: ready ? 'ready' : 'disconnected',
          error: backendError,
          backendFatal,
          corruptDb,
          autoReconnectHalted,
          hasCliRecover: Boolean(cliExe),
          backups,
          ownedDaemon,
          dataDir,
          pid: process.pid,
          daemonPid: child?.pid ?? null,
          uptimeMs: Date.now() - stats.startedAtMs,
          stats: { rpcCount: stats.rpcCount, rpcErrors: stats.rpcErrors, eventCount: stats.eventCount },
        };
        res.writeHead(200, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }); res.end(JSON.stringify(health)); return;
      }
      if (req.method === 'GET' && p === '/api/runtime') {
        const runtime = { mode: options.desktop ? 'desktop' : 'web', platform: process.platform, version: '0.5.0', apiVersion: '3.0', builtAt: new Date().toISOString(), dataDir, backendExe: path.basename(daemonExe), cliExe: cliExe ? path.basename(cliExe) : null };
        res.writeHead(200, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' }); res.end(JSON.stringify(runtime)); return;
      }
      if (req.method === 'GET' || req.method === 'HEAD') { await serveStatic(req, res, p); return; }
      res.writeHead(405, { 'Content-Type': 'text/plain' }); res.end('method not allowed');
    } catch (e) {
      if (!res.headersSent) { res.writeHead(500, { 'Content-Type': 'application/json' }); res.end(JSON.stringify({ ok: false, error: { code: 'gateway_error', message: String(e.message || e) } })); }
      else { try { res.end(); } catch {} }
    }
  });

  await new Promise((resolve, reject) => { server.once('error', reject); server.listen(port, host, resolve); });
  const address = server.address();
  actualPort = typeof address === 'object' && address ? address.port : port;
  const baseUrl = `http://${host === '0.0.0.0' ? '127.0.0.1' : host}:${actualPort}`;
  log(`listening ${baseUrl} → ${path.basename(daemonExe)} @ ${dataDir}`);

  async function close() {
    closing = true;
    if (reconnectTimer) clearTimeout(reconnectTimer);
    for (const res of sseClients) { try { res.end(); } catch {} }
    sseClients.clear();
    // app.shutdown only acknowledges the request; the daemon still has to stop
    // audio/scanner threads and remove its own runtime.json. Wait for that
    // graceful exit instead of terminating the child as soon as the reply
    // arrives (which raced cleanup and left a stale runtime.json on window
    // close). Only force-kill if the grace period expires.
    let exitedGracefully = !child || child.exitCode !== null;
    if (ownedDaemon && socket && ready) {
      try { await Promise.race([rpc('app.shutdown', {}, 2500), sleep(3000)]); } catch {}
    }
    if (child && child.exitCode === null) {
      exitedGracefully = await new Promise((resolve) => {
        let settled = false;
        const finish = (value) => { if (settled) return; settled = true; clearTimeout(timer); resolve(value); };
        const timer = setTimeout(() => finish(child.exitCode !== null), 4000);
        child.once('exit', () => finish(true));
      });
    }
    try { socket?.destroy(); } catch {}
    await new Promise((resolve) => server.close(resolve));
    if (child && child.exitCode === null && !exitedGracefully) { try { child.kill(); } catch {} }
  }

  return { server, port: actualPort, baseUrl, dataDir, daemonExe, cliExe, close, rpc, recoverLatestOffline, getStats: () => ({ ...stats, ready, ownedDaemon, corruptDb, backendFatal, autoReconnectHalted }) };
}

// CLI mode
const isMain = process.argv[1] && path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url));
if (isMain) {
  const arg = (name) => { const i = process.argv.indexOf(name); return i > 0 ? process.argv[i + 1] : undefined; };
  const gw = await startGateway({ port: arg('--port') ? Number(arg('--port')) : undefined, dataDir: arg('--data-dir'), host: arg('--host') });
  console.log(`[aero-gateway] ready at ${gw.baseUrl}`);
  const stop = async () => { await gw.close(); process.exit(0); };
  process.on('SIGINT', stop); process.on('SIGTERM', stop);
  // If the daemon could not be started and no child owns the process, stay alive & retry; otherwise child exit handled.
}
