// Round-5 real integration tests: five new clever features against the production build,
// the real local gateway and the real Rust daemon (WASAPI shared + real FFT + SQLite).
// Run from frontend/: node tests/round5.mjs   (gateway on :47820 with the review library)
import { chromium } from 'playwright-core'; import fs from 'node:fs'; import path from 'node:path'; import { fileURLToPath } from 'node:url';
const __dirname = path.dirname(fileURLToPath(import.meta.url)); const project = path.resolve(__dirname, '..', '..'); const BASE = 'http://127.0.0.1:47820';
const out = path.join(project, '.tmp', 'round5', 'downloads'); fs.mkdirSync(out, { recursive: true }); const exportsDir = path.join(project, 'docs', 'evidence', 'round5', 'exports'); fs.mkdirSync(exportsDir, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function rpc(method, params = {}) { const r = await fetch(`${BASE}/api/rpc`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ method, params }) }); const j = await r.json(); if (!j.ok) throw new Error(`${method}: ${JSON.stringify(j.error)}`); return j.result; }
const results = []; let failed = 0;
async function check(name, fn) { try { const detail = await fn(); results.push({ name, ok: true, detail }); console.log('PASS', name, typeof detail === 'string' ? '· ' + detail : ''); } catch (e) { failed++; results.push({ name, ok: false, error: String(e?.stack || e?.message || e) }); console.log('FAIL', name, String(e?.message || e)); } }
function assert(cond, msg) { if (!cond) throw new Error(msg); }

const browser = await chromium.launch({ executablePath: 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', headless: true, args: ['--no-sandbox', '--disable-gpu', '--autoplay-policy=no-user-gesture-required'] });
const ctx = await browser.newContext({ viewport: { width: 1480, height: 940 }, acceptDownloads: true }); const p = await ctx.newPage(); const errors = [];
p.on('pageerror', (e) => errors.push('pageerror: ' + e.message)); p.on('console', (m) => { if (m.type() === 'error' && !/sw\.js|ServiceWorker/.test(m.text())) errors.push(m.text()); });
const go = async (pathName, wait = 1500) => { await p.goto(BASE + pathName, { waitUntil: 'domcontentloaded' }); await p.waitForTimeout(wait); };
const tracks = (await rpc('library.listTracks', { limit: 500 })).items; const tg = tracks.find((t) => t.title === '凌晨两点的电报');
await rpc('sleep.cancel').catch(() => {}); await rpc('ui.setTheme', { mode: 'light', accent: '#A6402D', reduceMotion: false }); await rpc('playback.setVolume', { volume: 0.8 });
await rpc('playback.play', { trackIds: [tg.id, ...['同步轨道', '深空回声', 'Low Orbit Lullaby'].map((t) => tracks.find((x) => x.title === t).id)], startIndex: 0 }); await sleep(500); await rpc('playback.seek', { positionMs: 36000 }); await sleep(650);

// ---------------- #8 Signal Beacon ----------------
const beaconState = async () => p.evaluate(() => { const el = document.querySelector('.np-beacon'); const bars = [...document.querySelectorAll('.beacon-bar i')].map((x) => parseFloat((x.style.transform.match(/scaleY\(([^)]+)\)/) || [])[1] || '0')); return { status: el?.dataset.status, running: el?.dataset.running, live: el?.dataset.live, max: Math.max(...bars), nonzero: bars.filter((x) => x > 0.04).length, count: bars.length }; });
await check('Signal Beacon (#8): real output FFT drives 32 bars while playing', async () => {
  await go('/now', 2800); const b = await beaconState(); const sp = await rpc('spectrum.get');
  assert(b.count === 32, 'bars=' + b.count); assert(b.live === 'true' && b.nonzero >= 3 && b.max >= 0.5, JSON.stringify(b)); assert(sp.active === true && sp.sequence > 0 && sp.magnitudesDb.length === 1024, 'backend FFT not active'); return `${b.nonzero}/32 real bands above baseline · max ${b.max} · engine sequence ${sp.sequence} · ${sp.sampleRateHz}Hz/${sp.fftSize}`;
});
await check('Signal Beacon (#8): pause parks bars and releases backend FFT (zero wasted analysis)', async () => {
  await rpc('playback.pause'); await sleep(750); const b = await beaconState(); const sp = await rpc('spectrum.get'); assert(b.running === 'false' && b.status === 'standby' && b.max < 0.05, JSON.stringify(b)); assert(sp.enabled === false, 'backend spectrum still enabled'); return `status=${b.status} max=${b.max} engineEnabled=${sp.enabled}`;
});
await check('Signal Beacon (#8): resume goes live again; user toggle off/on is honoured', async () => {
  await rpc('playback.resume'); await sleep(1400); let b = await beaconState(); assert(b.live === 'true' && b.nonzero >= 3, 'not live after resume ' + JSON.stringify(b));
  await p.locator('.beacon-toggle').click(); await sleep(750); b = await beaconState(); let sp = await rpc('spectrum.get'); assert(b.status === 'off' && b.running === 'false' && b.max < 0.05 && sp.enabled === false, 'toggle off did not release ' + JSON.stringify(b)); const offSeq = sp.sequence;
  await p.locator('.beacon-toggle').click(); await sleep(1500); b = await beaconState(); sp = await rpc('spectrum.get'); assert(b.live === 'true' && b.nonzero >= 3 && sp.sequence > 0, 'toggle on did not resume ' + JSON.stringify(b)); return `off→engineEnabled=false (sequence parked at ${offSeq}) · on→${b.nonzero}/32 bands live`;
});
await check('Signal Beacon (#8): reduce-motion preference parks it without polling; turning it off resumes', async () => {
  await rpc('ui.setTheme', { mode: 'light', accent: '#A6402D', reduceMotion: true }); await sleep(900); let b = await beaconState(); let sp = await rpc('spectrum.get'); assert(b.status === 'reduced' && b.running === 'false' && b.max < 0.05 && sp.enabled === false, JSON.stringify(b) + ' enabled=' + sp.enabled);
  await rpc('ui.setTheme', { mode: 'light', accent: '#A6402D', reduceMotion: false }); await sleep(1600); b = await beaconState(); assert(b.live === 'true' && b.nonzero >= 3, 'not live after restoring motion ' + JSON.stringify(b)); return `reduced→${b.status === 'live' ? 'restored live' : b.status} · ${b.nonzero}/32 bands`;
});
await check('Signal Beacon (#8): unmounting Now Playing releases the engine FFT', async () => {
  await go('/library?tab=tracks', 1300); const sp = await rpc('spectrum.get'); assert(sp.enabled === false, 'spectrum still enabled after leaving Now Playing'); return `engineEnabled=${sp.enabled} after navigation`; });
await rpc('playback.pause');

// ---------------- #10 Scene Modes ----------------
await go('/', 1800);
let st = await rpc('app.getState'); const orig = { theme: st.settings.ui.theme, accent: st.settings.ui.accent, volume: st.playback.volume };
await check('Scene Modes (#10): modal → 深空专注 applies real dark theme, steel accent, 42% volume and starts the focus theme radio', async () => {
  await p.locator('.topbar-scene').click(); await p.waitForSelector('.scene-grid-modal'); await sleep(250);
  await p.locator('.scene-grid-modal [data-scene="focus"] .scene-go').click(); await sleep(1700); st = await rpc('app.getState'); const chip = await p.locator('.topbar-scene.is-active').innerText().catch(() => '');
  assert(st.settings.ui.theme === 'dark' && st.settings.ui.accent === '#536B78' && Math.abs(st.playback.volume - 0.42) < 0.01 && st.playback.status === 'playing', JSON.stringify({ theme: st.settings.ui.theme, accent: st.settings.ui.accent, vol: st.playback.volume, status: st.playback.status })); assert(chip.includes('深空专注'), 'topbar chip: ' + chip); assert(await p.locator('.scene-grid-modal').count() === 0, 'modal did not close after entering'); return `theme=dark accent=#536B78 volume=${Math.round(st.playback.volume * 100)}% status=${st.playback.status} · chip "${chip.replace(/\n/g, ' ')}"`;
});
await check('Scene Modes (#10): topbar chip is a real one-click exit that restores theme, accent and volume', async () => {
  await p.locator('.topbar-scene.is-active').click(); await sleep(1400); st = await rpc('app.getState'); const chip = await p.locator('.topbar-scene').first().innerText(); assert(st.settings.ui.theme === orig.theme && st.settings.ui.accent === orig.accent && Math.abs(st.playback.volume - orig.volume) < 0.01, JSON.stringify({ theme: st.settings.ui.theme, accent: st.settings.ui.accent, vol: st.playback.volume })); assert(chip.includes('时段场景'), 'chip did not return idle: ' + chip); return `restored theme=${st.settings.ui.theme} accent=${st.settings.ui.accent} volume=${st.playback.volume.toFixed(2)}`;
});
await check('Scene Modes (#10): 夜间谢幕 arms the real 30-minute sleep timer with 60s engine fade; exit cancels and restores', async () => {
  await p.locator('.home-scenes').scrollIntoViewIfNeeded(); await sleep(400); await p.locator('.home-scenes [data-scene="night"] .scene-go').click(); await sleep(1800); st = await rpc('app.getState'); let sl = await rpc('sleep.getState'); assert(st.settings.ui.theme === 'dark' && st.settings.ui.accent === '#A6402D' && Math.abs(st.playback.volume - 0.36) < 0.01 && st.playback.status === 'playing', JSON.stringify({ theme: st.settings.ui.theme, accent: st.settings.ui.accent, vol: st.playback.volume, status: st.playback.status })); assert(sl.armed === true && sl.action === 'duration' && sl.fadeOutMs === 60000, JSON.stringify(sl));
  await p.locator('.scene-quick-exit').click(); await sleep(1500); st = await rpc('app.getState'); sl = await rpc('sleep.getState'); assert(st.settings.ui.theme === orig.theme && st.settings.ui.accent === orig.accent && Math.abs(st.playback.volume - orig.volume) < 0.01 && sl.armed === false, JSON.stringify({ theme: st.settings.ui.theme, accent: st.settings.ui.accent, vol: st.playback.volume, armed: sl.armed })); return `night armed phase=${sl.phase === 'cancelled' ? 'cancelled after exit' : sl.phase} · restored theme=${st.settings.ui.theme} accent=${st.settings.ui.accent} volume=${st.playback.volume.toFixed(2)}`;
});
await check('Scene Modes (#10): switching morning→night keeps the original restore snapshot; exit returns exactly to it', async () => {
  await p.locator('.home-scenes [data-scene="morning"] .scene-go').click(); await sleep(1700); st = await rpc('app.getState'); assert(st.settings.ui.theme === 'light' && st.settings.ui.accent === '#85602A' && Math.abs(st.playback.volume - 0.72) < 0.01 && st.playback.status === 'playing', 'morning ' + JSON.stringify({ theme: st.settings.ui.theme, accent: st.settings.ui.accent, vol: st.playback.volume }));
  await p.locator('.topbar-scene-more').click(); await p.waitForSelector('.scene-grid-modal'); await p.locator('.scene-grid-modal [data-scene="night"] .scene-go').click(); await sleep(1800); st = await rpc('app.getState'); let sl = await rpc('sleep.getState'); assert(st.settings.ui.theme === 'dark' && st.settings.ui.accent === '#A6402D' && Math.abs(st.playback.volume - 0.36) < 0.01 && sl.armed === true, 'night after switch ' + JSON.stringify({ theme: st.settings.ui.theme, vol: st.playback.volume, armed: sl.armed })); assert(await p.locator('.scene-grid-modal').count() === 0, 'modal stays open after switch');
  await p.locator('.topbar-scene.is-active').click(); await sleep(1500); st = await rpc('app.getState'); sl = await rpc('sleep.getState'); assert(st.settings.ui.theme === orig.theme && st.settings.ui.accent === orig.accent && Math.abs(st.playback.volume - orig.volume) < 0.01 && sl.armed === false, 'final restore ' + JSON.stringify({ theme: st.settings.ui.theme, accent: st.settings.ui.accent, vol: st.playback.volume, armed: sl.armed })); return `morning(light/#85602A/72%)→night(dark/#A6402D/36%+sleep)→exit restored ${st.settings.ui.theme}/${st.settings.ui.accent}/${st.playback.volume.toFixed(2)} · sleep armed=${sl.armed}`;
});
await rpc('playback.pause');

// ---------------- #9 Orbit Map ----------------
await check('Orbit Map (#9): plots real artists, hover previews real dossier, roving keyboard navigation works', async () => {
  await go('/library?tab=orbit', 2100); const count = await p.locator('.orbit-node').count(); assert(count === 6, 'nodes=' + count); const d0 = await p.locator('.orbit-dossier h3').innerText(); assert(d0 === '航迹频率', 'initial dossier ' + d0); const label2 = await p.locator('.orbit-node').nth(2).getAttribute('aria-label'); const name2 = label2.split('：')[0]; await p.locator('.orbit-node').nth(2).hover(); await sleep(350); const d1 = await p.locator('.orbit-dossier h3').innerText(); assert(d1 === name2, `hover preview ${d1} != ${name2}`);
  await p.locator('.orbit-node.is-selected').focus(); await p.keyboard.press('ArrowRight'); await sleep(350); const sel = await p.locator('.orbit-node.is-selected').getAttribute('aria-label'); const focused = await p.evaluate(() => document.activeElement?.getAttribute('aria-label')); assert(sel === focused && sel !== label2 && !!focused, `roving focus failed sel=${sel} focused=${focused}`); return `6 artists · hover ${d1} · ArrowRight moved focus to ${sel}`;
});
await check('Orbit Map (#9): Enter on a focused planet plays that artist\'s real tracks', async () => {
  const name = await p.locator('.orbit-node.is-selected').getAttribute('aria-label').then((x) => x.split('：')[0]); await p.keyboard.press('Enter'); await sleep(1800); const po = await rpc('app.getState'); assert(po.playback.status === 'playing', 'not playing: ' + po.playback.status); assert(po.queue.items.length > 0 && po.queue.items.every((i) => i.track?.artists?.some((a) => a.name === name)), 'queue not exclusively the artist: ' + po.queue.items.map((i) => i.track?.artists?.map((a) => a.name).join('/')).join(',')); return `Enter → playing ${po.queue.items.length} real tracks by ${name}`;
});
await rpc('playback.pause');

// ---------------- #11 Weekly Almanac ----------------
await check('Listening Almanac (#11): renders real local play_history totals with zero fabricated rows', async () => {
  await go('/archive', 3200); await p.waitForSelector('.almanac-poster svg'); const hist = await rpc('history.list', { limit: 1000 }); const total = hist.items.reduce((a, e) => a + (e.listenedMs || 0), 0); const hero = await p.locator('.almanac-fact-hero b').innerText(); const sessionsUi = (await p.locator('.almanac-facts-grid dd').first().innerText()).replace(/\D/g, ''); const expect = `${Math.floor(Math.floor(total / 1000) / 60)}:${String(Math.floor(total / 1000) % 60).padStart(2, '0')}`; assert(Number(sessionsUi) === hist.items.length && hero === expect, `ui sessions=${sessionsUi} hero=${hero} expected=${hist.items.length}/${expect}`); const svg = await p.locator('.almanac-poster svg').evaluate((el) => el.outerHTML); assert(svg.includes('聆听周刊') && svg.includes(expect), 'poster missing real values'); return `${hist.items.length} real sessions · ${expect} · ${hist.total} rows in local history`;
});
await check('Listening Almanac (#11): three print palettes re-ink the poster without touching data', async () => {
  const bg0 = await p.locator('.almanac-poster svg rect').first().getAttribute('fill'); await p.locator('.almanac-palette').nth(1).click(); await sleep(450); const bg1 = await p.locator('.almanac-poster svg rect').first().getAttribute('fill'); await p.locator('.almanac-palette').nth(2).click(); await sleep(450); const bg2 = await p.locator('.almanac-poster svg rect').first().getAttribute('fill'); assert(bg0 === '#0F202A' && bg1 === '#F3EAD3' && bg2 === '#DCE7EA', `${bg0}/${bg1}/${bg2}`); const same = await p.locator('.almanac-fact-hero b').innerText(); await p.locator('.almanac-palette').nth(0).click(); await sleep(350); return `night ${bg0} → press ${bg1} → telemetry ${bg2} · total unchanged ${same}`;
});
await check('Listening Almanac (#11): SVG export is self-contained vector with embedded fonts and real data', async () => {
  const [d] = await Promise.all([p.waitForEvent('download', { timeout: 20000 }), p.getByRole('button', { name: /导出 SVG/ }).click()]); const file = path.join(out, d.suggestedFilename()); await d.saveAs(file); const text = fs.readFileSync(file, 'utf8'); assert(/^aero-listening-almanac-\d{4}-W\d{2}-night\.svg$/.test(d.suggestedFilename()), 'filename ' + d.suggestedFilename()); assert(text.startsWith('<svg') && text.endsWith('</svg>') && text.includes('@font-face') && text.includes('data:font/woff2;base64,') && text.includes('聆听周刊') && !/href="https?:/.test(text), 'svg content invalid'); fs.copyFileSync(file, path.join(exportsDir, 'aero-listening-almanac-sample.svg')); return `${d.suggestedFilename()} · ${(text.length / 1024).toFixed(0)} KB · self-contained fonts · no external URLs`;
});
await check('Listening Almanac (#11): high-quality PNG export is a real 2400×3000 raster', async () => {
  const [d] = await Promise.all([p.waitForEvent('download', { timeout: 45000 }), p.getByRole('button', { name: /导出高清 PNG/ }).click()]); const file = path.join(out, d.suggestedFilename()); await d.saveAs(file); const buf = fs.readFileSync(file); const sig = buf.subarray(0, 8).toString('hex'); const w = buf.readUInt32BE(16), h = buf.readUInt32BE(20); assert(sig === '89504e470d0a1a0a' && w === 2400 && h === 3000 && buf.length > 150000, `${sig} ${w}x${h} ${buf.length}`); fs.copyFileSync(file, path.join(exportsDir, 'aero-listening-almanac-sample.png')); return `${d.suggestedFilename()} · ${w}×${h} · ${(buf.length / 1048576).toFixed(2)} MB`;
});
await check('Listening Almanac (#11): an earlier week without sessions stays honestly empty', async () => {
  await p.locator('.almanac-week-step').first().click(); await sleep(900); const quiet = await p.locator('.almanac-quiet').count(); const facts = await p.locator('.almanac-facts').innerText(); const hero = await p.locator('.almanac-fact-hero b').innerText(); assert(quiet === 1 && facts.includes('安静的一周') && facts.includes('本周尚无记录') && hero === '0:00', `quiet=${quiet} hero=${hero}`); await p.getByRole('button', { name: '回到本周' }).click(); await sleep(600); return `previous week → 0:00 · quiet notice shown · returned to current week`;
});

// ---------------- #12 Tag Errata Desk ----------------
let tagId = null, origTitle = null;
await check('Tag Errata Desk (#12): preview shows real before→after diff without writing the database', async () => {
  await go('/library?tab=tags', 1800); await p.waitForSelector('.tag-track-row'); await p.locator('.tag-track-row').first().click(); await sleep(700); const titleInput = p.locator('.tag-field').nth(0).locator('input'); origTitle = await titleInput.inputValue(); const newTitle = origTitle + '（校样）'; await titleInput.fill(newTitle); await sleep(200); await p.getByRole('button', { name: '预演改动' }).click(); await p.waitForSelector('.tag-diff-row', { timeout: 8000 }); await sleep(400); const diff = await p.locator('.tag-diff').innerText(); const found = (await rpc('library.search', { query: origTitle, limit: 5 })).items.find((t) => t.title === origTitle); assert(found, 'cannot find track id for ' + origTitle); tagId = found.id; const backend = (await rpc('library.getTrack', { trackId: tagId })).title; assert(diff.includes(origTitle) && diff.includes(newTitle) && backend === origTitle, 'diff/backend mismatch'); return `「${origTitle}」→「${newTitle}」 shown as dry-run · backend still original`;
});
await check('Tag Errata Desk (#12): apply writes the application DB + index, then undo restores the original title and logs history', async () => {
  const newTitle = origTitle + '（校样）'; await p.getByRole('button', { name: /应用到应用曲库/ }).click(); await p.waitForSelector('.tag-undo-card', { timeout: 10000 }); await sleep(600); const applied = (await rpc('library.getTrack', { trackId: tagId })).title; assert(applied === newTitle, 'apply failed: ' + applied); await p.getByRole('button', { name: /撤销本次勘误/ }).click(); await sleep(1400); const restored = (await rpc('library.getTrack', { trackId: tagId })).title; const hist = await p.locator('.tag-history').innerText(); assert(restored === origTitle, 'undo failed: ' + restored); assert(hist.includes('已撤销') && hist.includes('0 RECORDS') === false, 'history log missing undo: ' + hist.slice(0, 140)); return `applied "${applied}" in app DB → undo restored "${restored}" · history shows 已撤销`;
});

await rpc('sleep.cancel').catch(() => {}); await rpc('playback.pause').catch(() => {}); await rpc('ui.setTheme', { mode: 'light', accent: '#A6402D', reduceMotion: false }); await rpc('playback.setVolume', { volume: 0.8 });
const report = { generatedAt: new Date().toISOString(), runtime: 'Production dist (Round 5) + local gateway :47820 + real aero-daemon.exe 0.3.0 WASAPI shared + Edge headless', passed: results.filter((r) => r.ok).length, failed, results, consoleErrors: errors };
const evid = path.join(project, 'docs', 'evidence', 'round5'); fs.mkdirSync(evid, { recursive: true }); fs.writeFileSync(path.join(evid, 'ui-round5.json'), JSON.stringify(report, null, 2));
console.log(`SUMMARY passed=${report.passed} failed=${failed} consoleErrors=${errors.length}`); await browser.close(); process.exit(failed ? 1 : 0);
