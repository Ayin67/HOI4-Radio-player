// Real-render evidence pack for Aero Music Round 4.
// Requires the real gateway at :47820 with the synthetic review library.
// Usage (from frontend/): node scripts/capture_screenshots.mjs
import { chromium } from 'playwright-core';
import fs from 'node:fs'; import path from 'node:path'; import os from 'node:os'; import { fileURLToPath, pathToFileURL } from 'node:url';
const __dirname = path.dirname(fileURLToPath(import.meta.url)); const frontend = path.resolve(__dirname, '..'); const project = path.resolve(frontend, '..');
const out = path.join(project, 'docs', 'evidence', 'round4', 'screenshots'); fs.mkdirSync(out, { recursive: true });
const BASE = 'http://127.0.0.1:47820'; const EDGE = 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
async function rpc(method, params = {}, base = `${BASE}/api/rpc`) { const r = await fetch(base, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ method, params }) }); const j = await r.json(); if (!j.ok) throw new Error(`${method}: ${JSON.stringify(j.error)}`); return j.result; }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const browser = await chromium.launch({ executablePath: EDGE, headless: true, args: ['--no-sandbox', '--disable-gpu', '--autoplay-policy=no-user-gesture-required'] });
const consoleErrors = []; const shots = [];
const attach = (page, tag) => { page.on('console', (m) => { if (m.type() === 'error' && !/favicon|ServiceWorker|sw\.js/i.test(m.text())) consoleErrors.push(`${tag}: ${m.text()}`); }); page.on('pageerror', (e) => consoleErrors.push(`${tag} PAGEERROR ${e.message}`)); };
async function snap(page, name, opts = {}) { if (opts.scroll != null) { await page.locator('#main-scroll').evaluate((el, v) => { el.scrollTop = v; }, opts.scroll); await sleep(350); } await page.screenshot({ path: path.join(out, name + '.png') }); const stats = fs.statSync(path.join(out, name + '.png')); shots.push({ file: name + '.png', bytes: stats.size, width: opts.width || 1480 }); console.log('shot', name, stats.size); }
const tracks = (await rpc('library.listTracks', { limit: 500 })).items; const byTitle = (t) => tracks.find((x) => x.title === t);
async function cueTelegraph(pos = 36500) { const target = byTitle('凌晨两点的电报'); await rpc('playback.play', { trackIds: [target.id, ...['同步轨道', '深空回声', 'Low Orbit Lullaby'].map((t) => byTitle(t).id)], startIndex: 0 }); await sleep(650); try { await rpc('playback.seek', { positionMs: pos }); } catch { await sleep(500); await rpc('playback.seek', { positionMs: pos }); } await sleep(550); }
await rpc('playback.stop').catch(() => {});
const light = { mode: 'light', accent: '#A6402D', reduceMotion: false }, dark = { mode: 'dark', accent: '#A6402D', reduceMotion: false };

// ---------------- Desktop light ----------------
await rpc('ui.setTheme', light); await cueTelegraph();
const dc = await browser.newContext({ viewport: { width: 1480, height: 940 }, deviceScaleFactor: 1 }); const d = await dc.newPage(); attach(d, 'desktop');
async function go(page, p, wait = 1300) { await page.goto(BASE + p, { waitUntil: 'domcontentloaded' }); await page.waitForTimeout(wait); }
await go(d, '/', 1800); await snap(d, '01-desktop-light-home'); await snap(d, '02-desktop-light-home-lower', { scroll: 535 });
await go(d, '/now', 1800); await snap(d, '03-desktop-light-now-lyrics');
await go(d, '/library?tab=tracks', 1400); await snap(d, '04-desktop-light-library-tracks');
await go(d, '/library?tab=albums', 1200); await snap(d, '05-desktop-light-library-albums');
await go(d, '/library?tab=playlists', 1200); await snap(d, '06-desktop-light-playlists');
await go(d, '/library?tab=artists', 1100); await snap(d, '07-desktop-light-artists');
await go(d, '/radio', 2200); await snap(d, '08-desktop-light-radio');
await d.locator('.card-radio, .radio-duo').first().scrollIntoViewIfNeeded().catch(() => {}); await d.locator('.voyager-card').scrollIntoViewIfNeeded(); await sleep(500); await snap(d, '09-desktop-light-radio-voyager');
await d.locator('.ledger-poster-wrap').scrollIntoViewIfNeeded(); await sleep(500); await snap(d, '10-desktop-light-listening-poster');
await go(d, '/sources', 1700); await snap(d, '11-desktop-light-sources');
await go(d, '/settings?tab=appearance', 1300); await snap(d, '12-desktop-light-settings-appearance');
await go(d, '/settings?tab=audio', 1400); await snap(d, '13-desktop-light-settings-audio', { scroll: 250 });
await rpc('data.backup', { label: '界面评审 · 发布前' }).catch(() => {});
await go(d, '/settings?tab=data', 1200); await d.getByRole('button', { name: /完整性检查/ }).click(); await sleep(1000); await snap(d, '14-desktop-light-settings-data');
await go(d, '/settings?tab=diagnostics', 1300); await snap(d, '15-desktop-light-settings-diagnostics');
await go(d, '/', 1000); await d.keyboard.press('Control+k'); await sleep(250); await d.locator('#aero-search-input').pressSequentially('yh', { delay: 70 }); await sleep(2800); await snap(d, '16-desktop-light-search-local-remote');
// queue drawer
await d.keyboard.press('Escape'); await sleep(250); await d.locator('.topbar-queue').click(); await sleep(500); await snap(d, '17-desktop-light-queue'); await d.keyboard.press('Escape');

// ---------------- Desktop dark ----------------
await rpc('ui.setTheme', dark); await cueTelegraph(22800); await sleep(300);
await go(d, '/', 1700); await snap(d, '18-desktop-dark-home');
await go(d, '/now', 1700); await snap(d, '19-desktop-dark-now-lyrics');
await go(d, '/library?tab=tracks', 1200); await snap(d, '20-desktop-dark-library-tracks');
await go(d, '/radio', 1900); await snap(d, '21-desktop-dark-radio');
await go(d, '/settings?tab=audio', 1300); await snap(d, '22-desktop-dark-settings-audio', { scroll: 250 });
await go(d, '/', 900); await d.keyboard.press('Control+k'); await sleep(220); await d.locator('#aero-search-input').pressSequentially('夜航', { delay: 80 }); await sleep(1700); await snap(d, '23-desktop-dark-search'); await d.keyboard.press('Escape');

// ---------------- Mobile (same real daemon, responsive native shell) ----------------
await rpc('ui.setTheme', dark); await cueTelegraph(25200);
const mc = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1, isMobile: true, hasTouch: true }); const m = await mc.newPage(); attach(m, 'mobile');
const mg = async (p, wait = 1300) => { await m.goto(BASE + p, { waitUntil: 'domcontentloaded' }); await m.waitForTimeout(wait); };
await mg('/', 1800); await snap(m, '24-mobile-dark-home', { width: 390 }); await snap(m, '25-mobile-dark-home-lower', { width: 390, scroll: 470 });
await mg('/now', 1800); await snap(m, '26-mobile-dark-now-lyrics', { width: 390 });
await rpc('ui.setTheme', light); await cueTelegraph(19400); await mg('/', 1700); await snap(m, '27-mobile-light-home', { width: 390 });
await m.locator('.mini-player').tap().catch(async () => { await m.locator('.mini-main').click(); }); await m.waitForTimeout(1500); await snap(m, '28-mobile-light-now-lyrics', { width: 390 });
await mg('/library?tab=tracks', 1400); await snap(m, '29-mobile-light-library-tracks', { width: 390 });
await mg('/library?tab=albums', 1300); await snap(m, '30-mobile-light-library-albums', { width: 390 });
await mg('/settings?tab=appearance', 1200); await snap(m, '31-mobile-light-settings-appearance', { width: 390 });
await mg('/search'.replace('/search', '/'), 900); await m.locator('.mobile-tab').nth(1).click(); await m.waitForTimeout(300); await m.locator('#aero-search-input').pressSequentially('夜航', { delay: 80 }); await m.waitForTimeout(850); await snap(m, '32-mobile-light-search', { width: 390 });
await mc.close();

// ---------------- Device offline edition (PWA runtime, real IndexedDB + HTMLAudio) ----------------
const dc2 = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1, isMobile: true, hasTouch: true }); const md = await dc2.newPage(); attach(md, 'device');
await md.goto(`${BASE}/?runtime=device`, { waitUntil: 'domcontentloaded' }); await md.waitForTimeout(1700); await snap(md, '33-mobile-device-empty-offline', { width: 390 });
const root = path.join(project, '.tmp', 'round4', 'music'); const files = []; for (const dir of fs.readdirSync(root)) { const full = path.join(root, dir); if (fs.statSync(full).isDirectory()) for (const f of fs.readdirSync(full)) if (f.endsWith('.mp3')) files.push(path.join(full, f)); }
await md.locator('[data-aero-device-import]').first().setInputFiles(files.sort()); await md.waitForTimeout(9000);
await md.locator('.hero-play').click(); await md.waitForTimeout(2000); await snap(md, '34-mobile-device-home-loaded', { width: 390 });
await md.locator('.mini-main').click(); await md.waitForTimeout(1700); await snap(md, '35-mobile-device-now', { width: 390 });
await md.locator('.now-top .now-back').click(); await md.waitForTimeout(500); await md.locator('.mobile-tab').nth(1).click(); await md.waitForTimeout(350); await md.locator('#aero-search-input').pressSequentially('yh', { delay: 110 }); await md.waitForTimeout(1500); await snap(md, '36-mobile-device-search-pinyin', { width: 390 });
// Offline persistence: reload the device edition with no state restored from the desktop daemon.
await md.keyboard.press('Escape'); await md.reload({ waitUntil: 'domcontentloaded' }); await md.waitForTimeout(2500); const persisted = await md.locator('.stat-main-num').innerText().catch(() => '?'); console.log('device persisted track count after reload =', persisted);
await dc2.close();

// ---------------- Empty first launch: isolated data directory / onboarding ----------------
const emptyDir = path.join(project, '.tmp', 'round4', 'onboarding-data'); fs.rmSync(emptyDir, { recursive: true, force: true });
const { startGateway } = await import(pathToFileURL(path.join(frontend, 'server', 'gateway.mjs')).href);
const gw = await startGateway({ projectRoot: project, distDir: path.join(frontend, 'dist'), dataDir: emptyDir, port: 47822, quiet: true });
const ec = await browser.newContext({ viewport: { width: 1480, height: 940 }, deviceScaleFactor: 1 }); const e = await ec.newPage(); attach(e, 'onboard');
await e.goto('http://127.0.0.1:47822/', { waitUntil: 'domcontentloaded' }); await e.waitForTimeout(2200); await snap(e, '37-desktop-light-onboarding-first-launch');
await e.locator('.ob-skip').click(); await e.waitForTimeout(1200); await snap(e, '38-desktop-light-empty-library');
await e.locator('.ob-shell').count().catch(() => {});
await e.goto('http://127.0.0.1:47822/?runtime=daemon', { waitUntil: 'domcontentloaded' }).catch(() => {}); await e.waitForTimeout(1500); if (await e.locator('.offline-screen').count()) await snap(e, '39-desktop-light-backend-unavailable');
await ec.close(); await gw.close();

// Restore nice default for subsequent manual review.
await rpc('ui.setTheme', light); await sleep(350);
const manifest = { generatedAt: new Date().toISOString(), runtime: 'Edge Chromium via playwright-core against production build served by local gateway + real aero-daemon 0.3.0 (device screenshots use JS offline runtime)', viewportDesktop: '1480x940', viewportMobile: '390x844 @1x', shots, consoleErrors };
fs.writeFileSync(path.join(project, 'docs', 'evidence', 'round4', 'screenshots-manifest.json'), JSON.stringify(manifest, null, 2));
console.log('TOTAL shots', shots.length, 'consoleErrors', JSON.stringify(consoleErrors.slice(0, 10)));
await browser.close();
