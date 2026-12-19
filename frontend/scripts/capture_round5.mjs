// Real-render evidence pack for Aero Music Round 5 「印刷轨道 · 第五卷」.
// Requires the local gateway at :47820 serving the synthetic review library (same isolated data as Round 4).
// Usage from frontend/: node scripts/capture_round5.mjs
import { chromium } from 'playwright-core'; import fs from 'node:fs'; import path from 'node:path'; import { fileURLToPath, pathToFileURL } from 'node:url';
const __dirname = path.dirname(fileURLToPath(import.meta.url)); const frontend = path.resolve(__dirname, '..'); const project = path.resolve(frontend, '..');
const out = path.join(project, 'docs', 'evidence', 'round5', 'screenshots'); fs.mkdirSync(out, { recursive: true });
const BASE = 'http://127.0.0.1:47820'; const EDGE = 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
async function rpc(method, params = {}, base = `${BASE}/api/rpc`) { const r = await fetch(base, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ method, params }) }); const j = await r.json(); if (!j.ok) throw new Error(`${method}: ${JSON.stringify(j.error)}`); return j.result; }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const browser = await chromium.launch({ executablePath: EDGE, headless: true, args: ['--no-sandbox', '--disable-gpu', '--autoplay-policy=no-user-gesture-required'] });
const consoleErrors = []; const shots = [];
const attach = (page, tag) => { page.on('console', (m) => { if (m.type() === 'error' && !/favicon|ServiceWorker|sw\.js/i.test(m.text())) consoleErrors.push(`${tag}: ${m.text()}`); }); page.on('pageerror', (e) => consoleErrors.push(`${tag} PAGEERROR ${e.message}`)); };
async function snap(page, name, opts = {}) { if (opts.scroll != null) { await page.locator(opts.sel || '#main-scroll').evaluate((el, v) => { el.scrollTop = v; }, opts.scroll); await sleep(380); } if (opts.before) await opts.before(); if (opts.scrollEl) { await page.locator(opts.scrollEl).first().scrollIntoViewIfNeeded(); await sleep(380); } await page.screenshot({ path: path.join(out, name + '.png') }); const stats = fs.statSync(path.join(out, name + '.png')); shots.push({ file: name + '.png', bytes: stats.size, width: opts.width || 1480 }); console.log('shot', name, stats.size); }
const tracks = (await rpc('library.listTracks', { limit: 500 })).items; const byTitle = (t) => tracks.find((x) => x.title === t);
async function cueTelegraph(pos = 36500) { const target = byTitle('凌晨两点的电报'); await rpc('playback.play', { trackIds: [target.id, ...['同步轨道', '深空回声', 'Low Orbit Lullaby'].map((t) => byTitle(t).id)], startIndex: 0 }); await sleep(650); try { await rpc('playback.seek', { positionMs: pos }); } catch { await sleep(500); await rpc('playback.seek', { positionMs: pos }); } await sleep(650); }
await rpc('sleep.cancel').catch(() => {}); await rpc('playback.stop').catch(() => {}); await rpc('playback.setVolume', { volume: 0.8 });
const light = { mode: 'light', accent: '#A6402D', reduceMotion: false }, dark = { mode: 'dark', accent: '#A6402D', reduceMotion: false };
const dc = await browser.newContext({ viewport: { width: 1480, height: 940 }, deviceScaleFactor: 1 }); const d = await dc.newPage(); attach(d, 'desktop');
async function go(page, p, wait = 1300) { await page.goto(BASE + p, { waitUntil: 'domcontentloaded' }); await page.waitForTimeout(wait); }

// ================= Desktop · light =================
await rpc('ui.setTheme', light); await cueTelegraph();
await go(d, '/', 2100); await snap(d, 'n01-desktop-light-home');
await snap(d, 'n02-desktop-light-home-scenes', { scrollEl: '.home-scenes' });
await d.locator('.topbar-scene').first().click(); await d.waitForSelector('.scene-grid-modal'); await sleep(450); await snap(d, 'n03-desktop-light-scene-panel'); await d.keyboard.press('Escape'); await sleep(300);
await go(d, '/now', 2600); await snap(d, 'n04-desktop-light-now-beacon');
await go(d, '/library?tab=tracks', 1500); await snap(d, 'n05-desktop-light-library-tracks');
await go(d, '/library?tab=albums', 1300); await snap(d, 'n06-desktop-light-library-albums');
await go(d, '/library?tab=playlists', 1300); await snap(d, 'n07-desktop-light-playlists');
await go(d, '/library?tab=artists', 1200); await snap(d, 'n08-desktop-light-library-artists');
await go(d, '/library?tab=orbit', 2300); await snap(d, 'n09-desktop-light-orbit-map', { before: async () => { await d.locator('.orbit-node').nth(1).hover(); await sleep(450); } });
await d.locator('.orbit-dossier').scrollIntoViewIfNeeded(); await sleep(300); await snap(d, 'n10-desktop-light-orbit-dossier');
await go(d, '/library?tab=tags', 2000); await snap(d, 'n11-desktop-light-tag-desk-idle');
await d.locator('.tag-track-row').first().click(); await sleep(650); await d.locator('.tag-field').nth(0).locator('input').fill('把窗户打开（校样）'); await d.getByRole('button', { name: '预演改动' }).click(); await d.waitForSelector('.tag-diff-row'); await sleep(500); await snap(d, 'n12-desktop-light-tag-desk-preview');
await d.locator('.tag-proof').scrollIntoViewIfNeeded(); await sleep(300); await snap(d, 'n13-desktop-light-tag-desk-proof');
await go(d, '/radio', 2600); await snap(d, 'n14-desktop-light-radio-tuner');
await snap(d, 'n15-desktop-light-radio-voyager', { scrollEl: '.voyager-card' });
await snap(d, 'n16-desktop-light-radio-ledger', { scrollEl: '.ledger-poster-wrap' });
await go(d, '/archive', 3300); await snap(d, 'n17-desktop-light-almanac-night-ink');
await d.locator('.almanac-palette').nth(1).click(); await sleep(600); await snap(d, 'n18-desktop-light-almanac-letterpress');
await d.locator('.almanac-palette').nth(2).click(); await sleep(600); await snap(d, 'n19-desktop-light-almanac-telemetry');
await d.locator('.almanac-palette').nth(0).click(); await sleep(500); await snap(d, 'n20-desktop-light-almanac-facts', { scrollEl: '.almanac-facts' });
await d.locator('.almanac-week-step').first().click(); await sleep(900); await snap(d, 'n21-desktop-light-almanac-quiet-week', { scrollEl: '.almanac-poster-frame' }); await d.getByRole('button', { name: '回到本周' }).click(); await sleep(500);
await go(d, '/sources', 1700); await snap(d, 'n22-desktop-light-sources');
await go(d, '/settings?tab=appearance', 1400); await snap(d, 'n23-desktop-light-appearance');
await go(d, '/settings?tab=audio', 1500); await snap(d, 'n24-desktop-light-audio', { scroll: 250 });
await go(d, '/settings?tab=diagnostics', 1400); await snap(d, 'n25-desktop-light-diagnostics');
await go(d, '/', 1000); await d.keyboard.press('Control+k'); await sleep(250); await d.locator('#aero-search-input').pressSequentially('yh', { delay: 70 }); await sleep(2800); await snap(d, 'n26-desktop-light-search'); await d.keyboard.press('Escape'); await sleep(250);
await d.locator('.topbar-queue').click(); await sleep(600); await snap(d, 'n27-desktop-light-queue'); await d.keyboard.press('Escape');

// ================= Desktop · dark =================
await rpc('ui.setTheme', dark); await cueTelegraph(22800); await sleep(400);
await go(d, '/', 2000); await snap(d, 'n28-desktop-dark-home');
await snap(d, 'n29-desktop-dark-home-scenes', { scrollEl: '.home-scenes' });
await go(d, '/now', 2600); await snap(d, 'n30-desktop-dark-now-beacon');
await go(d, '/library?tab=orbit', 2300); await snap(d, 'n31-desktop-dark-orbit-map', { before: async () => { await d.locator('.orbit-node').nth(3).hover(); await sleep(450); } });
await go(d, '/radio', 2500); await snap(d, 'n32-desktop-dark-radio-tuner');
await go(d, '/archive', 3300); await snap(d, 'n33-desktop-dark-almanac', { before: async () => { await d.locator('.almanac-palette').nth(2).click(); await sleep(600); } });
await go(d, '/library?tab=tags', 2000); await d.locator('.tag-track-row').nth(2).click(); await sleep(650); await d.locator('.tag-field').nth(0).locator('input').fill((await d.locator('.tag-field').nth(0).locator('input').inputValue()) + ' · 夜校'); await d.getByRole('button', { name: '预演改动' }).click(); await d.waitForSelector('.tag-diff-row'); await sleep(500); await snap(d, 'n34-desktop-dark-tag-desk-preview');
await go(d, '/', 1000); await d.keyboard.press('Control+k'); await sleep(250); await d.locator('#aero-search-input').pressSequentially('夜航', { delay: 80 }); await sleep(1800); await snap(d, 'n35-desktop-dark-search'); await d.keyboard.press('Escape');
// Active scene ritual: enter from the light original, then one-click exit.
await rpc('ui.setTheme', light); await sleep(300); await go(d, '/', 1800); await d.locator('.home-scenes [data-scene="night"] .scene-go').click(); await sleep(2100); await snap(d, 'n36-desktop-scene-night-active'); await d.locator('.topbar-scene.is-active').click(); await sleep(1700); await rpc('playback.pause').catch(() => {});

// ================= Mobile · same real daemon =================
await rpc('ui.setTheme', light); await cueTelegraph(19400); await sleep(300);
const mc = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1, isMobile: true, hasTouch: true }); const m = await mc.newPage(); attach(m, 'mobile');
const mg = async (p, wait = 1500) => { await m.goto(BASE + p, { waitUntil: 'domcontentloaded' }); await m.waitForTimeout(wait); };
await mg('/', 2100); await snap(m, 'm01-mobile-light-home', { width: 390 });
await m.locator('.home-scenes').scrollIntoViewIfNeeded(); await sleep(500); await snap(m, 'm02-mobile-light-home-scenes', { width: 390 });
await m.locator('#main-scroll').evaluate((el) => { el.scrollTop += 300; }); await sleep(450); await snap(m, 'm03-mobile-light-home-scenes-lower', { width: 390 });
await mg('/now', 2600); await snap(m, 'm04-mobile-light-now-beacon', { width: 390 });
await mg('/radio', 2600); await snap(m, 'm05-mobile-light-radio-tuner', { width: 390 });
await snap(m, 'm06-mobile-light-radio-voyager', { width: 390, scrollEl: '.voyager-card' });
await snap(m, 'm07-mobile-light-radio-ledger', { width: 390, scrollEl: '.ledger-poster-wrap' });
await mg('/library?tab=orbit', 2300); await snap(m, 'm08-mobile-light-orbit-map', { width: 390 });
await m.locator('.orbit-dossier').scrollIntoViewIfNeeded(); await sleep(450); await snap(m, 'm09-mobile-light-orbit-dossier', { width: 390 });
await mg('/archive', 3300); await snap(m, 'm10-mobile-light-almanac', { width: 390 });
await m.locator('.almanac-facts').scrollIntoViewIfNeeded(); await sleep(500); await snap(m, 'm11-mobile-light-almanac-facts', { width: 390 });
await mg('/library?tab=tags', 2000); await snap(m, 'm12-mobile-light-tag-desk', { width: 390 });
await m.locator('.tag-track-row').first().click(); await sleep(650); await m.locator('.tag-field').nth(0).locator('input').fill('把窗户打开（校样）'); await m.getByRole('button', { name: '预演改动' }).click(); await m.waitForSelector('.tag-diff-row'); await sleep(500); await m.locator('.tag-proof').scrollIntoViewIfNeeded(); await sleep(450); await snap(m, 'm13-mobile-light-tag-desk-proof', { width: 390 });
await rpc('ui.setTheme', dark); await cueTelegraph(25200); await mg('/', 2000); await snap(m, 'm14-mobile-dark-home', { width: 390 });
await mg('/now', 2600); await snap(m, 'm15-mobile-dark-now-beacon', { width: 390 });
await mg('/library?tab=orbit', 2300); await snap(m, 'm16-mobile-dark-orbit-map', { width: 390 });
await mg('/library?tab=albums', 1600); await snap(m, 'm17-mobile-dark-library-albums', { width: 390 });
await mg('/settings?tab=appearance', 1400); await snap(m, 'm18-mobile-dark-appearance', { width: 390 });
await mg('/', 900); await m.locator('.mobile-tab').nth(1).click(); await sleep(350); await m.locator('#aero-search-input').pressSequentially('夜航', { delay: 80 }); await m.waitForTimeout(1100); await snap(m, 'm19-mobile-dark-search', { width: 390 });
await mc.close();

// ================= Device offline edition (PWA runtime) =================
await rpc('ui.setTheme', light);
const dc2 = await browser.newContext({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 1, isMobile: true, hasTouch: true }); const md = await dc2.newPage(); attach(md, 'device');
await md.goto(`${BASE}/?runtime=device`, { waitUntil: 'domcontentloaded' }); await md.waitForTimeout(1900); await snap(md, 'm20-device-empty-offline', { width: 390 });
const root = path.join(project, '.tmp', 'round4', 'music'); const files = []; for (const dir of fs.readdirSync(root)) { const full = path.join(root, dir); if (fs.statSync(full).isDirectory()) for (const f of fs.readdirSync(full)) if (f.endsWith('.mp3')) files.push(path.join(full, f)); }
await md.locator('[data-aero-device-import]').first().setInputFiles(files.sort()); await md.waitForTimeout(9500);
await md.locator('.hero-play').click(); await md.waitForTimeout(2200); await snap(md, 'm21-device-home-loaded', { width: 390 });
await md.locator('.mini-main').click(); await md.waitForTimeout(1800); await snap(md, 'm22-device-now', { width: 390 });
await md.locator('.now-top .now-back').click(); await md.waitForTimeout(500); await md.locator('.mobile-tab').nth(1).click(); await md.waitForTimeout(350); await md.locator('#aero-search-input').pressSequentially('yh', { delay: 110 }); await md.waitForTimeout(1500); await snap(md, 'm23-device-search-pinyin', { width: 390 });
await md.keyboard.press('Escape'); await md.reload({ waitUntil: 'domcontentloaded' }); await md.waitForTimeout(2500); const persisted = await md.locator('.stat-main-num').innerText().catch(() => '?'); console.log('device persisted track count after reload =', persisted);
await dc2.close();

// ================= First launch / empty / backend unavailable =================
const emptyDir = path.join(project, '.tmp', 'round5', 'onboarding-data'); fs.rmSync(emptyDir, { recursive: true, force: true });
const { startGateway } = await import(pathToFileURL(path.join(frontend, 'server', 'gateway.mjs')).href);
const gw = await startGateway({ projectRoot: project, distDir: path.join(frontend, 'dist'), dataDir: emptyDir, port: 47822, quiet: true });
const ec = await browser.newContext({ viewport: { width: 1480, height: 940 }, deviceScaleFactor: 1 }); const e = await ec.newPage(); attach(e, 'onboard');
await e.goto('http://127.0.0.1:47822/', { waitUntil: 'domcontentloaded' }); await e.waitForTimeout(2300); await snap(e, 'n37-desktop-light-onboarding-first-launch');
await e.locator('.ob-skip').click(); await e.waitForTimeout(1300); await snap(e, 'n38-desktop-light-empty-library');
await e.goto('http://127.0.0.1:47822/?runtime=daemon', { waitUntil: 'domcontentloaded' }).catch(() => {}); await e.waitForTimeout(1600); if (await e.locator('.offline-screen').count()) await snap(e, 'n39-desktop-light-backend-unavailable');
await ec.close(); await gw.close();

await rpc('ui.setTheme', light); await sleep(300);
const packaged = ['p01-packaged-first-launch-onboarding.png', 'p02-packaged-clean-install-home.png', 'p03-packaged-now-playing-beacon.png'].filter((f) => fs.existsSync(path.join(out, f))).map((f) => ({ file: f, bytes: fs.statSync(path.join(out, f)).size, packagedElectron: true }));
const manifest = { generatedAt: new Date().toISOString(), runtime: 'Edge Chromium headless via playwright-core against production dist served by local gateway + real aero-daemon 0.3.0 (device screenshots use the PWA offline runtime; packaged shots come from AeroMusic.exe 0.5.0 over CDP)', viewportDesktop: '1480x940', viewportMobile: '390x844 @1x', shots: [...shots, ...packaged], consoleErrors };
fs.writeFileSync(path.join(project, 'docs', 'evidence', 'round5', 'screenshots-manifest.json'), JSON.stringify(manifest, null, 2));
console.log('TOTAL shots', manifest.shots.length, 'consoleErrors', JSON.stringify(consoleErrors.slice(0, 12)));
await browser.close();
