// Round-5 unit tests for the pure logic behind the five new clever features.
import test from 'node:test'; import assert from 'node:assert/strict'; import fs from 'node:fs'; import path from 'node:path'; import { fileURLToPath } from 'node:url';
import { BEACON_BARS, beaconGate, beaconStatus, easeBar, isLowBattery, normalizeSpectrum } from '../src/lib/beacon.ts';
import { ORBIT_MAX_ARTISTS, ORBIT_VIEW, orbitPercent, orbitSlots, rankArtists } from '../src/lib/orbit.ts';
import { addLocalWeeks, buildAlmanacEdition, fmtListenLong, fmtListenShort, fmtMinutesSeconds, isoWeekInfo, metaFromTrack, startOfWeekLocal } from '../src/lib/almanac.ts';
import { ALMANAC_PALETTES, almanacFilename, buildAlmanacSvg } from '../src/lib/almanacPoster.ts';
import { buildTagChanges, draftFromOriginal, formatSnapshotValue, snapshotFromTrack, splitTags } from '../src/lib/tagErrata.ts';
import { contrast } from '../src/lib/theme.ts';
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

test('beacon: only real playing + visible + supported + wanted + allowed motion/battery opens the gate', () => {
  const base = { enabled: true, supported: true, playing: true, visible: true, reduceMotion: false, lowBattery: false };
  assert.equal(beaconGate(base), true);
  for (const k of ['enabled', 'supported', 'playing', 'visible']) assert.equal(beaconGate({ ...base, [k]: false }), false, k + ' must close the gate');
  assert.equal(beaconGate({ ...base, reduceMotion: true }), false, 'reduce motion must close the gate'); assert.equal(beaconGate({ ...base, lowBattery: true }), false, 'low battery must close the gate');
  assert.equal(beaconStatus({ ...base, supported: false }), 'unsupported'); assert.equal(beaconStatus({ ...base, enabled: false }), 'off');
  assert.equal(beaconStatus({ ...base, reduceMotion: true }), 'reduced'); assert.equal(beaconStatus({ ...base, lowBattery: true }), 'battery');
  assert.equal(beaconStatus({ ...base, playing: false }), 'standby'); assert.equal(beaconStatus({ ...base, visible: false }), 'standby'); assert.equal(beaconStatus(base), 'connecting');
  assert.equal(isLowBattery(false, 0.2), true); assert.equal(isLowBattery(true, 0.1), false); assert.equal(isLowBattery(false, 0.21), false); assert.equal(isLowBattery(false, 0.05, false), false);
});

test('beacon: log-band folding uses real magnitudes, never invents energy, and handles empty/stale frames', () => {
  assert.equal(normalizeSpectrum([], []).length, BEACON_BARS); assert.ok(normalizeSpectrum([], null).every((v) => v === 0), 'no magnitudes → silent');
  const freqs = Array.from({ length: 1024 }, (_, i) => i * 23.4375); const mags = new Array(1024).fill(-20);
  const bands = normalizeSpectrum(mags, freqs); assert.equal(bands.length, 32); assert.ok([...bands].every((v) => v > 0.9 && v <= 1), 'uniform -20 dBFS fills every band, including sub-bin low bands');
  const quiet = normalizeSpectrum(new Array(1024).fill(-200), freqs); assert.ok([...quiet].every((v) => v === 0));
  const tones = new Array(1024).fill(-140); for (let k = 100; k < 160; k++) tones[k] = -8; const shaped = normalizeSpectrum(tones, freqs); assert.ok(Math.max(...shaped) > 0.9); assert.ok(shaped[0] < 0.1 || shaped[20] < 0.1, 'energy stays local to its real frequency band');
  assert.ok([...normalizeSpectrum(new Array(64).fill(-15), null)].every((v) => v >= 0 && v <= 1));
});

test('beacon: bar smoothing rises fast, decays calmly and never overshoots', () => {
  let v = 0; for (let i = 0; i < 20; i++) { const n = easeBar(v, 1, 16); assert.ok(n >= v && n <= 1); v = n; } assert.ok(v > 0.9);
  let d = 1; for (let i = 0; i < 4; i++) { const n = easeBar(d, 0, 16); assert.ok(n <= d && n >= 0); d = n; } assert.ok(d > 0.4 && d < 1, 'decay is gradual rather than flicker'); assert.equal(easeBar(0.5, 0.5001, 16), 0.5001);
});

test('orbit map: deterministic slots stay inside the chart, never overlap, and cycle pigments', () => {
  assert.deepEqual(orbitSlots(0), []); const six = orbitSlots(6); assert.equal(six.length, 6); const eight = orbitSlots(ORBIT_MAX_ARTISTS); assert.equal(eight.length, 8);
  for (const s of eight) { assert.ok(s.x > 20 && s.x < ORBIT_VIEW.w - 20 && s.y > 20 && s.y < ORBIT_VIEW.h - 20, `slot ${s.index} out of bounds ${s.x},${s.y}`); assert.ok(s.rx > s.ry); }
  for (let i = 0; i < eight.length; i++) for (let j = i + 1; j < eight.length; j++) assert.ok(Math.hypot(eight[i].x - eight[j].x, eight[i].y - eight[j].y) > 60, `slots ${i},${j} too close`);
  assert.deepEqual(orbitSlots(6).map((s) => s.tone), [0, 1, 2, 3, 4, 5]); assert.deepEqual(orbitPercent({ x: 500, y: 280 }), { left: '50%', top: '50%' });
});

test('orbit map: ranks real artists by catalogue weight, stable tie-breaks and honest rest count', () => {
  const arts = [{ id: 'a', name: '乙', trackCount: 2, albumCount: 1 }, { id: 'b', name: '甲', trackCount: 5, albumCount: 2 }, { id: 'c', name: '丙', trackCount: 2, albumCount: 3 }, { id: 'd', name: '丁', trackCount: 2, albumCount: 1 }];
  const r = rankArtists(arts, 2); assert.deepEqual(r.shown.map((a) => a.id), ['b', 'c']); assert.equal(r.rest, 2); assert.equal(r.total, 4); assert.equal(rankArtists(arts).shown.length, 4);
});

test('almanac: local-week boundaries, ISO week numbers and real history aggregation', () => {
  const now = new Date(2026, 11, 18, 1, 30).getTime(); const ws = startOfWeekLocal(now); assert.equal(new Date(ws).getDay(), 1); assert.equal(new Date(ws).getHours(), 0); assert.equal(addLocalWeeks(ws, -1), startOfWeekLocal(new Date(2026, 11, 7).getTime()));
  assert.deepEqual(isoWeekInfo(new Date(2026, 11, 14)), { year: 2026, week: 51 }); assert.deepEqual(isoWeekInfo(new Date(2024, 11, 30)), { year: 2025, week: 1 });
  const t = (d, h, m) => new Date(2026, 11, d, h, m).getTime();
  const entries = [
    { trackId: 't1', startedAtMs: t(14, 9, 0), listenedMs: 180000, completed: true }, { trackId: 't1', startedAtMs: t(15, 21, 10), listenedMs: 60000, completed: false },
    { trackId: 't2', startedAtMs: t(18, 0, 10), listenedMs: 120000, completed: true }, { trackId: 't3', startedAtMs: t(13, 23, 59), listenedMs: 999999, completed: true }, { trackId: 't4', startedAtMs: t(21, 0, 1), listenedMs: 888888, completed: true },
  ];
  const meta = { t1: { title: '晨间曲', artists: ['甲', '乙'], genres: ['电子'], album: '专辑A' }, t2: { title: '午夜曲', artists: ['甲'], genres: ['氛围'], album: '专辑B' } };
  const ed = buildAlmanacEdition(entries, meta, ws, now); assert.equal(ed.weekNo, 51); assert.equal(ed.rangeLabel, '12.14 — 12.20'); assert.equal(ed.sessions, 3); assert.equal(ed.completedSessions, 2); assert.equal(ed.listenedMs, 360000); assert.equal(ed.uniqueTracks, 2); assert.equal(ed.daysActive, 3);
  assert.deepEqual(ed.days.map((d) => d.listenedMs), [180000, 60000, 0, 0, 120000, 0, 0]); assert.equal(ed.hourlyMs[9], 180000); assert.equal(ed.hourlyMs[21], 60000); assert.equal(ed.hourlyMs[0], 120000); assert.equal(ed.peakHour, 9); assert.equal(ed.busiestDay, 0);
  assert.equal(ed.topTracks[0].title, '晨间曲'); assert.equal(ed.topTracks[0].listenedMs, 240000); assert.equal(ed.topArtists[0].name, '甲'); assert.equal(ed.topArtists[0].listenedMs, 360000); assert.equal(ed.topGenres[0].name, '电子');
  assert.equal(fmtMinutesSeconds(360000), '6:00'); assert.equal(fmtMinutesSeconds(640711), '10:40'); assert.equal(fmtListenShort(0), '0″'); assert.equal(fmtListenShort(240000), '4′'); assert.equal(fmtListenLong(360000), '6 分钟'); assert.equal(fmtListenShort(3720000), '1时2分');
  assert.deepEqual(metaFromTrack({ title: 'x', artists: [{ name: 'A' }], genres: [{ name: 'G' }], album: { name: 'Al' } }), { title: 'x', artists: ['A'], genres: ['G'], album: 'Al' });
});

test('almanac: an empty week stays honestly zero and late entries belong to their own week', () => {
  const ws = startOfWeekLocal(new Date(2026, 11, 18).getTime()); const empty = buildAlmanacEdition([], {}, ws); assert.equal(empty.sessions, 0); assert.equal(empty.listenedMs, 0); assert.equal(empty.peakHour, null); assert.equal(empty.busiestDay, null); assert.deepEqual(empty.topTracks, []); assert.deepEqual(empty.topArtists, []); assert.equal(empty.days.length, 7); assert.ok(empty.days.every((d) => d.sessions === 0 && d.listenedMs === 0));
  const old = buildAlmanacEdition([{ trackId: 't1', startedAtMs: ws - 1, listenedMs: 5000 }], {}, ws); assert.equal(old.sessions, 0); const next = buildAlmanacEdition([{ trackId: 't1', startedAtMs: ws + 7 * 86400000, listenedMs: 5000 }], {}, ws); assert.equal(next.sessions, 0);
});

test('almanac poster: three print palettes meet AA on their own grounds and avoid gradients/blur/neon', () => {
  for (const p of ALMANAC_PALETTES) {
    for (const [fg, bg, role] of [[p.ink, p.bg, 'ink/bg'], [p.sub, p.bg, 'sub/bg'], [p.panelInk, p.panel, 'panelInk/panel'], [p.accentInk, p.accent, 'accentInk/accent'], [p.gold, p.bg, 'gold/bg'], [p.ink, p.soft, 'ink/soft']]) assert.ok(contrast(fg, bg) >= 4.5, `${p.id} ${role} ${contrast(fg, bg).toFixed(2)}`);
    const s = buildAlmanacSvg(buildAlmanacEdition([], {}, startOfWeekLocal(new Date(2026, 11, 18).getTime())), p, 1797524470814);
    assert.ok(s.startsWith('<svg') && s.endsWith('</svg>')); assert.ok(!/Gradient|filter\s*=|backdrop|feGaussian/i.test(s), p.id + ' has forbidden effect'); assert.ok(!/href="https?:/i.test(s));
  }
  const p = ALMANAC_PALETTES[0]; const ws = startOfWeekLocal(new Date(2026, 11, 18).getTime()); const ed = buildAlmanacEdition([{ trackId: 'x', startedAtMs: ws + 36000000, listenedMs: 425000, completed: true }], { x: { title: '星轨<&>', artists: ['顾北 & 引力诗社'], genres: ['电子'] } }, ws);
  const svg = buildAlmanacSvg(ed, p, 1797524470814); assert.ok(svg.includes('7:05') && svg.includes('顾北 &amp; 引力诗社') && svg.includes('星轨&lt;&amp;&gt;') && svg.includes('聆听周刊') && svg.includes('2026') && svg.includes('W-51')); assert.ok(!svg.includes('星轨<&>'), 'raw markup must be escaped');
  const emptySvg = buildAlmanacSvg(buildAlmanacEdition([], {}, ws), ALMANAC_PALETTES[1]); assert.ok(emptySvg.includes('0:00') && emptySvg.includes('本周还没有真实的聆听记录') && emptySvg.includes('NO SIGNAL'));
  assert.equal(almanacFilename(ed, 'press', 'png'), 'aero-listening-almanac-2026-W51-press.png');
});

test('errata: diff builder sends only genuinely changed fields, validates and supports clearing', () => {
  const track = { title: '旧标题', artists: [{ name: '甲' }, { name: '乙' }], genres: [{ name: '电子' }, { name: '氛围' }], album: { name: '旧专辑' }, albumArtist: '合辑', year: 2024, trackNo: 3, discNo: 1 };
  const orig = snapshotFromTrack(track); const draft = draftFromOriginal(orig); assert.deepEqual(buildTagChanges(orig, draft), { changes: {}, errors: [] });
  let r = buildTagChanges(orig, { ...draft, title: '  新标题  ' }); assert.deepEqual(r.changes, { title: '新标题' }); assert.deepEqual(r.errors, []);
  r = buildTagChanges(orig, { ...draft, artists: '甲，乙', genres: '电子、氛围', year: '2024', trackNo: '3' }); assert.deepEqual(r.changes, {}, 'equivalent separators/numbers are not changes');
  r = buildTagChanges(orig, { ...draft, artists: '甲、丙、丙', album: '', albumArtist: '', year: '', trackNo: '', discNo: '2', genres: '电子、氛围、独立' }); assert.deepEqual(r.changes, { artists: ['甲', '丙'], genres: ['电子', '氛围', '独立'], album: null, albumArtist: null, year: null, trackNo: null, discNo: 2 }); assert.deepEqual(r.errors, []);
  r = buildTagChanges(orig, { ...draft, title: '   ', artists: ' , 、 ', year: 'abc', trackNo: '0', discNo: '-2' }); assert.equal(Object.keys(r.changes).length, 0); assert.equal(r.errors.length, 5); assert.ok(r.errors.every((e) => /[\u4e00-\u9fff]/.test(e)));
  r = buildTagChanges(orig, { ...draft, title: '旧标题', album: '新专辑', year: '2026', discNo: '' }); assert.deepEqual(r.changes, { album: '新专辑', year: 2026, discNo: null });
  assert.deepEqual(splitTags('a,b，c、d；e; a\n'), ['a', 'b', 'c', 'd', 'e']); assert.equal(formatSnapshotValue('artists', { artists: [] }), '未填写'); assert.equal(formatSnapshotValue('title', { title: 'x' }), 'x'); assert.equal(formatSnapshotValue('year', { year: null }), '未填写');
});

test('round-5 package metadata is versioned 0.5.0 and new sources are present', () => {
  const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8')); assert.equal(pkg.version, '0.5.0');
  for (const f of ['src/components/LineArt.tsx', 'src/components/SignalBeacon.tsx', 'src/pages/library/OrbitMap.tsx', 'src/components/SceneDeck.tsx', 'src/pages/Archive.tsx', 'src/pages/library/TagDesk.tsx', 'src/styles/round5.css']) assert.ok(fs.existsSync(path.join(root, f)), f);
});
