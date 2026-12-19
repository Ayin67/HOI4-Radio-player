// Aero Music · HOI4 music-library adapter (Round 8 community music fix).
// Pure Node built-ins only. All game/mod files are treated read-only.
// Recognises real HOI4 music stations/assets and music mods; never indexes SFX
// folders (sound/, steamui/sounds, sound/animations, sound/super_events, ...).
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';

const AUDIO = new Set(['.ogg', '.oga', '.opus', '.mp3', '.wav', '.flac', '.m4a', '.aac']);
const SKIP_MOD_DIRS = new Set(['.git', '.svn', '.hg', 'node_modules', '__macosx', 'gfx', 'fonts', 'interface', 'common', 'history', 'events', 'decisions', 'missions', 'characters', 'countries', 'technologies', 'units', 'ai', 'map', 'portraits', 'flags', 'leaders', 'previewer_assets', 'sound', 'music_dlc', 'integrated_dlc', 'dlc', 'documentation', 'tools']);
const MUSIC_HINT = /(music|radio|soundtrack|ost|音乐|电台|原声|歌曲|唱片)/i;
const TAG_HINT = /(^music$|music|soundtrack|radio|ost|音频|音乐|电台|原声)/i;
const sha1 = (s) => crypto.createHash('sha1').update(String(s).toLowerCase()).digest('hex').slice(0, 12);
const slash = (s) => String(s || '').replace(/\\/g, '/');
const low = (s) => slash(s).toLowerCase();
const stat = (p) => { try { return fs.statSync(p); } catch { return null; } };
const isDir = (p) => { const s = stat(p); return !!s && s.isDirectory(); };
const isFile = (p) => { const s = stat(p); return !!s && s.isFile(); };
const readText = (p, max = 8 * 1024 * 1024) => { try { const s = fs.statSync(p); if (s.size > max) return fs.readFileSync(p).subarray(0, max).toString('utf8'); return fs.readFileSync(p, 'utf8'); } catch { return ''; } };

function tokenize(text) {
  const out = []; const s = String(text || ''); let i = 0;
  while (i < s.length) {
    const c = s[i];
    if (c === '\ufeff' || /\s/.test(c)) { i++; continue; }
    if (c === '#' || (c === '/' && s[i + 1] === '/')) { while (i < s.length && s[i] !== '\n') i++; continue; }
    if (c === '/' && s[i + 1] === '*') { i += 2; while (i < s.length && !(s[i] === '*' && s[i + 1] === '/')) i++; i += 2; continue; }
    if (c === '{' || c === '}' || c === '=') { out.push(c); i++; continue; }
    if (c === '"') { i++; let v = ''; while (i < s.length) { const d = s[i]; if (d === '\\' && i + 1 < s.length) { const n = s[i + 1]; if (n === '"' || n === '\\') { v += n; i += 2; continue; } v += d; i++; continue; } if (d === '"') { i++; break; } v += d; i++; } out.push(v); continue; }
    let v = ''; while (i < s.length && !/[\s{}=#]/.test(s[i])) { if (s[i] === '/' && (s[i + 1] === '/' || s[i + 1] === '*')) break; v += s[i]; i++; } if (v) out.push(v); else i++;
  }
  return out;
}

function parseBlock(tokens, start) {
  const r = {}; let i = start, depth = 1;
  while (i < tokens.length && depth > 0) {
    const t = tokens[i];
    if (t === '{') { depth++; i++; continue; }
    if (t === '}') { depth--; i++; continue; }
    if (depth === 1 && i + 2 < tokens.length && tokens[i + 1] === '=') {
      const key = tokens[i].toLowerCase();
      if (tokens[i + 2] === '{') { let d = 1, j = i + 3; const vals = []; while (j < tokens.length && d > 0) { if (tokens[j] === '{') d++; else if (tokens[j] === '}') d--; else if (d === 1) vals.push(tokens[j]); j++; } r[key] = vals; i = j; continue; }
      r[key] = tokens[i + 2]; i += 3; continue;
    }
    i++;
  }
  return r;
}

function blocksOf(text, key) {
  const tok = tokenize(text); const out = [];
  for (let i = 0; i < tok.length - 2; i++) {
    if (tok[i].toLowerCase() === key && tok[i + 1] === '=' && tok[i + 2] === '{') { out.push(parseBlock(tok, i + 3)); i += 2; }
  }
  return out;
}

function cleanText(v) { return String(v || '').replace(/§[A-Za-z0-9!]/g, '').replace(/£[A-Za-z0-9_]+/g, '').replace(/\\"/g, '"').replace(/\\n/gi, ' ').replace(/^["']|["']$/g, '').replace(/\s+/g, ' ').trim(); }
function humanize(v) {
  let out = cleanText(v).replace(/\.(ogg|oga|opus|mp3|wav|flac|m4a|aac)$/i, '').replace(/^(?:tno_song_|tfr_mu_|tfr_music_|music_|song_|radio_|md_)+/i, '').replace(/_+/g, ' ').replace(/\s*-\s*/g, ' - ').replace(/\s+/g, ' ').trim();
  out = out.replace(/^\d{1,3}[\s._-]+/, ''); if (!out) out = '未命名曲目';
  if (/^[a-z0-9 -]+$/i.test(out) && out === out.toLowerCase()) out = out.replace(/\b([a-z])/g, (m) => m.toUpperCase());
  return out;
}

function walk(dir, { maxDepth = 12, exts = null, skip = new Set(['.git', '.svn', '__macosx']) } = {}) {
  const out = []; const stack = [{ dir, depth: 0 }];
  while (stack.length) {
    const cur = stack.pop(); let ents; try { ents = fs.readdirSync(cur.dir, { withFileTypes: true }); } catch { continue; }
    for (const e of ents) {
      const full = path.join(cur.dir, e.name);
      if (e.isSymbolicLink()) continue;
      if (e.isDirectory()) { if (cur.depth < maxDepth && !skip.has(e.name.toLowerCase())) stack.push({ dir: full, depth: cur.depth + 1 }); continue; }
      if (!e.isFile()) continue;
      const ext = path.extname(e.name).toLowerCase();
      if (exts && !exts.has(ext)) continue;
      out.push(full);
    }
  }
  return out;
}

function childDir(parent, wanted) { try { return fs.readdirSync(parent, { withFileTypes: true }).find((e) => e.isDirectory() && e.name.toLowerCase() === wanted)?.name || null; } catch { return null; } }
function resolveAsset(assetFile, modDir, musicDir, raw, byPath, byBase) {
  const r = slash(raw).replace(/^\/+/, ''); if (!r) return null;
  const candidates = [path.resolve(path.dirname(assetFile), r), path.resolve(modDir, r), path.resolve(musicDir, r), path.resolve(path.dirname(assetFile), path.basename(r)), path.resolve(musicDir, path.basename(r))];
  for (const c of candidates) { const hit = byPath.get(low(c)); if (hit) return hit; }
  const b = byBase.get(path.basename(r).toLowerCase()); return b && b.length === 1 ? b[0] : null;
}

function loadLocalisation(modDir, wantedKeys) {
  const names = new Map(); if (!wantedKeys.size) return names;
  const locName = childDir(modDir, 'localisation') || childDir(modDir, 'localization'); if (!locName) return names;
  const dir = path.join(modDir, locName);
  const files = walk(dir, { maxDepth: 5, exts: new Set(['.yml', '.yaml']), skip: new Set(['.git', '.svn', 'node_modules']) });
  const rank = (f) => { const n = path.basename(f).toLowerCase(); if (/_l_simp_chinese\.ya?ml$/.test(n) || n.includes('simp_chinese')) return 0; if (/_l_english\.ya?ml$/.test(n)) return 1; if (n.includes('music') || n.includes('radio')) return 2; return 5; };
  files.sort((a, b) => rank(a) - rank(b));
  const remain = new Set(wantedKeys);
  for (const f of files) {
    if (!remain.size) break; let text; try { const st = fs.statSync(f); if (st.size > 12 * 1024 * 1024) continue; text = fs.readFileSync(f).toString('utf8'); } catch { continue; }
    for (const line of text.split(/\r?\n/)) {
      if (!line || line.trimStart().startsWith('#')) continue;
      const m = line.match(/^\s*([^\s:#]+)\s*:\d*\s*"((?:[^"\\]|\\.)*)"/); if (!m) continue;
      const k = m[1].toLowerCase(); if (!remain.has(k)) continue;
      const v = cleanText(m[2].replace(/^\\"|\\"$/g, '').replace(/\\"/g, '"')); if (v) { names.set(k, v); remain.delete(k); }
    }
  }
  return names;
}

function parseDescriptor(text) {
  const tok = tokenize(text); const d = {};
  for (let i = 0; i < tok.length - 2; i++) {
    if (tok[i + 1] !== '=') continue; const k = tok[i].toLowerCase();
    if (tok[i + 2] === '{') { let depth = 1, j = i + 3; const vals = []; while (j < tok.length && depth > 0) { if (tok[j] === '{') depth++; else if (tok[j] === '}') depth--; else if (depth === 1) vals.push(tok[j]); j++; } d[k] = vals; i = j - 1; } else { d[k] = tok[i + 2]; i += 2; }
  }
  return d;
}

function findMusicDirs(dir) {
  const direct = childDir(dir, 'music'); if (direct) return [path.join(dir, direct)];
  const found = []; const stack = [{ dir, depth: 0 }];
  while (stack.length) {
    const cur = stack.pop(); let ents; try { ents = fs.readdirSync(cur.dir, { withFileTypes: true }); } catch { continue; }
    for (const e of ents) {
      if (!e.isDirectory() || e.isSymbolicLink()) continue; const l = e.name.toLowerCase(); const full = path.join(cur.dir, e.name);
      if (l === 'music') { found.push(full); continue; }
      if (!SKIP_MOD_DIRS.has(l) && cur.depth < 2) stack.push({ dir: full, depth: cur.depth + 1 });
    }
  }
  return found;
}

export function scanModDir(modDir, { titleLanguage = 'simp_chinese' } = {}) {
  const dir = path.resolve(modDir); const descPath = ['descriptor.mod', 'descriptor.MOD'].map((n) => path.join(dir, n)).find(isFile);
  const descriptor = descPath ? parseDescriptor(readText(descPath, 1024 * 1024)) : {};
  const name = cleanText(Array.isArray(descriptor.name) ? descriptor.name.join(' ') : descriptor.name) || path.basename(dir);
  const tags = Array.isArray(descriptor.tags) ? descriptor.tags.map(String) : [];
  const nameHint = MUSIC_HINT.test(name); const tagHint = tags.some((t) => TAG_HINT.test(t));
  const musicDirs = findMusicDirs(dir);
  let fixedRoot = null;
  // Paradox mod folder inside a launcher: descriptor path may point at a data folder; use its own dir.
  if (!musicDirs.length) {
    for (const d of ['music', 'soundtrack']) { const c = childDir(dir, d); if (c) { fixedRoot = path.join(dir, c); break; } }
  }
  const rootsToScan = musicDirs.length ? musicDirs : (fixedRoot ? [fixedRoot] : []);
  let audio = [];
  if (rootsToScan.length) for (const md of rootsToScan) audio.push(...walk(md, { maxDepth: 12, exts: AUDIO, skip: new Set(['.git', '.svn', '__macosx']) }));
  else if (tagHint || nameHint) audio = walk(dir, { maxDepth: 3, exts: AUDIO, skip: SKIP_MOD_DIRS });
  audio = [...new Set(audio.map((p) => path.resolve(p)))]; if (!audio.length) return null;
  const byPath = new Map(audio.map((p) => [low(p), p])); const byBase = new Map();
  for (const p of audio) { const b = path.basename(p).toLowerCase(); if (!byBase.has(b)) byBase.set(b, []); byBase.get(b).push(p); }
  const assetFiles = rootsToScan.length ? rootsToScan.flatMap((md) => walk(md, { maxDepth: 12, exts: new Set(['.asset']), skip: new Set(['.git', '.svn']) })) : walk(dir, { maxDepth: 3, exts: new Set(['.asset']), skip: SKIP_MOD_DIRS });
  const info = new Map(); let order = 0; const needed = new Set();
  for (const f of [...new Set(assetFiles)]) {
    const blocks = blocksOf(readText(f, 8 * 1024 * 1024), 'music');
    for (const b of blocks) {
      if (!b.file || typeof b.file !== 'string') continue;
      const hit = resolveAsset(f, dir, rootsToScan[0] || dir, b.file, byPath, byBase); if (!hit) continue; const k = low(hit);
      const rawName = cleanText(b.name); const vol = Number(b.volume);
      if (!info.has(k)) { info.set(k, { name: rawName, volume: Number.isFinite(vol) ? vol : 1, order: order++, assetFile: f }); if (rawName) needed.add(rawName.toLowerCase()); }
    }
  }
  const loc = loadLocalisation(dir, needed);
  const tracks = audio.map((p) => { const k = low(p); const i = info.get(k); let title; if (i && i.name) { title = loc.get(i.name.toLowerCase()) || (/[\u0080-\uffff]/.test(i.name) || /\s/.test(i.name) ? cleanText(i.name) : humanize(i.name)); } else title = humanize(path.basename(p)); const st = stat(p) || { size: 0, mtimeMs: 0 }; return { id: sha1(p), title, path: p, relPath: slash(path.relative(dir, p)), ext: path.extname(p).toLowerCase(), size: st.size, mtimeMs: st.mtimeMs || 0, order: i ? i.order : 1e6, volume: i ? i.volume : 1, assetName: i?.name || null, hasMetadata: !!i }; }).sort((a, b) => a.order - b.order || a.relPath.localeCompare(b.relPath, 'zh-Hans-CN')).map((t, idx) => ({ ...t, index: idx }));
  return { id: sha1(dir), name, dir, musicDir: rootsToScan[0] || dir, musicDirs: rootsToScan, descriptorPath: descPath || null, tags, assetCount: assetFiles.length, tracks };
}

export function scanVanilla(gameDir) {
  const dir = path.resolve(gameDir); const music = path.join(dir, 'music'); if (!isDir(music)) return null;
  const stations = [];
  const addStation = (id, name, tracks) => { const seen = new Set(); const uniq = tracks.filter((t) => t && isFile(t.path) && !seen.has(low(t.path)) && seen.add(low(t.path))).map((t, idx) => ({ ...t, exists: true, order: idx, path: slash(path.relative(music, t.path)), resolvedPath: t.path, sourceFile: t.sourceFile || slash(music) })); if (uniq.length) stations.push({ id, name, sourceFile: uniq[0].sourceFile, tracks: uniq }); };
  // Root music.asset + legacy hoi2/hoi3 asset files.
  const assetDirs = [music, path.join(music, 'hoi2'), path.join(music, 'hoi3')].filter(isDir);
  const assets = new Map(); const byName = new Map(); let ord = 0;
  for (const ad of assetDirs) {
    const files = fs.readdirSync(ad).filter((n) => n.toLowerCase().endsWith('.asset'));
    for (const f of files) for (const b of blocksOf(readText(path.join(ad, f), 4 * 1024 * 1024), 'music')) {
      if (!b.file || typeof b.file !== 'string') continue; const fpath = [path.resolve(ad, b.file), path.resolve(ad, path.basename(b.file))].find(isFile); if (!fpath) continue;
      const item = { path: fpath, id: sha1(fpath), title: humanize(b.name || path.basename(fpath)), ext: path.extname(fpath).toLowerCase(), volume: Number.isFinite(Number(b.volume)) ? Number(b.volume) : 1, order: ord++, sourceFile: slash(path.join(ad, f)), assetName: cleanText(b.name), exists: true }; assets.set(low(fpath), item); if (b.name) byName.set(cleanText(b.name).toLowerCase(), item);
    }
  }
  // _songs.txt (base station), hoi3/hoi2 soundtrack text lists (classic station merged in gameplay order).
  const stationFiles = [['base_music', path.join(music, '_songs.txt'), [path.join(music, 'music.asset')]], ['classic', path.join(music, 'hoi3', 'hoi3_soundtrack.txt'), [path.join(music, 'hoi3', 'hoi3_music.asset')]], ['classic', path.join(music, 'hoi2', 'hoi2_soundtrack.txt'), [path.join(music, 'hoi2', 'hoi2_music.asset')]]];
  const byStation = new Map(); const used = new Set();
  for (const [sid, songFile, assetPaths] of stationFiles) {
    if (!isFile(songFile)) continue; const blocks = blocksOf(readText(songFile, 4 * 1024 * 1024), 'music');
    const local = new Map();
    for (const af of assetPaths) for (const b of blocksOf(readText(af, 4 * 1024 * 1024), 'music')) { if (b.name && b.file) local.set(cleanText(b.name).toLowerCase(), b); }
    for (const b of blocks) { const song = cleanText(b.song).toLowerCase(); if (!song) continue; let item = byName.get(song); if (!item && local.has(song)) { const bb = local.get(song); const fp = [path.resolve(path.dirname(assetPaths[0]), bb.file), path.resolve(music, bb.file), path.resolve(music, path.basename(bb.file))].find(isFile); if (fp) item = assets.get(low(fp)); } if (!item) continue; used.add(low(item.path)); if (!byStation.has(sid)) byStation.set(sid, []); byStation.get(sid).push({ ...item, sourceFile: slash(songFile) }); }
  }
  const names = { base_music: 'Default Soundtrack · 原版主歌单', classic: 'Classics · 经典合集' };
  for (const [sid, list] of byStation) addStation('hoi4:' + sid, names[sid] || sid, list);
  // Include any additional asset-declared music in root that is not in the base station (e.g. unused/bonus tracks).
  const extra = [...assets.values()].filter((x) => !used.has(low(x.path)) && low(x.path).includes(low(music + path.sep)) && !low(x.path).includes('\\hoi2\\') && !low(x.path).includes('\\hoi3\\'));
  if (extra.length) addStation('hoi4:bonus', '原版 · 附加曲目', extra);
  // DLC music folders (only directories actually named music; never sound/).
  let allGameDirs = [];
  const top = fs.readdirSync(dir, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => path.join(dir, e.name));
  for (const branch of top.filter((p) => /^(dlc|integrated_dlc)$/i.test(path.basename(p)))) {
    const stack = [{ d: branch, depth: 0 }];
    while (stack.length) { const c = stack.pop(); let es; try { es = fs.readdirSync(c.d, { withFileTypes: true }); } catch { continue; } for (const e of es) { if (!e.isDirectory() || e.isSymbolicLink()) continue; const full = path.join(c.d, e.name); if (e.name.toLowerCase() === 'music') { allGameDirs.push(full); continue; } if (c.depth < 2 && !['gfx', 'sound', 'interface', 'portraits'].includes(e.name.toLowerCase())) stack.push({ d: full, depth: c.depth + 1 }); } }
  }
  for (const md of [...new Set(allGameDirs)].sort()) {
    const title = path.basename(path.dirname(md)).replace(/^dlc\d+_/i, '').replace(/_/g, ' ').trim();
    const files = walk(md, { maxDepth: 3, exts: AUDIO }).sort((a, b) => a.localeCompare(b));
    let localAssets = new Map();
    for (const af of walk(md, { maxDepth: 2, exts: new Set(['.asset']) })) for (const b of blocksOf(readText(af, 4 * 1024 * 1024), 'music')) { if (!b.file) continue; const fp = [path.resolve(md, b.file), path.resolve(md, path.basename(b.file)), path.resolve(path.dirname(af), b.file)].find(isFile); if (fp) localAssets.set(low(fp), { title: humanize(b.name), volume: Number.isFinite(Number(b.volume)) ? Number(b.volume) : 1, sourceFile: slash(af) }); }
    const list = files.map((p, idx) => { const a = localAssets.get(low(p)); return { path: p, id: sha1(p), title: a?.title || humanize(path.basename(p)), ext: path.extname(p).toLowerCase(), volume: a?.volume ?? 1, order: idx, sourceFile: a?.sourceFile || slash(md), exists: true }; });
    if (list.length) { const slug = sha1(md); addStation('hoi4:dlc:' + slug, 'DLC 原版 · ' + (title || 'Music Pack'), list); }
  }
  // Bonus soundtrack folder shipped with some editions (mp3/flac) is vanilla too.
  const st = path.join(dir, 'soundtrack');
  if (isDir(st)) { const files = walk(st, { maxDepth: 4, exts: AUDIO }).sort((a, b) => a.localeCompare(b)); if (files.length) addStation('hoi4:soundtrack_bonus', '原版 · Soundtrack 附赠', files.map((p, idx) => ({ path: p, id: sha1(p), title: humanize(path.basename(p)), ext: path.extname(p).toLowerCase(), volume: 1, order: idx, sourceFile: slash(p), exists: true }))); }
  return { gameDir: dir, stations };
}

function looksLikeGameDir(p) { return isDir(path.join(p, 'music')) && (isFile(path.join(p, 'hoi4.exe')) || isFile(path.join(p, 'launcher-settings.json'))); }
function looksLikeModDir(p) { return isDir(path.join(p, 'music')) && (fs.existsSync(path.join(p, 'descriptor.mod')) || fs.existsSync(path.join(p, '.metadata')) || /^\d+$/.test(path.basename(p))); }

function discoverFromRoot(root, acc, depth = 0) {
  const p = path.resolve(root); if (!isDir(p)) return;
  const l = low(p);
  if (looksLikeGameDir(p)) { acc.games.set(l, p); return; }
  if (looksLikeModDir(p)) { acc.mods.set(l, p); return; }
  const base = path.basename(p).toLowerCase();
  const steamapps = childDir(p, 'steamapps');
  if (steamapps && depth === 0) {
    const game = path.join(p, steamapps, 'common', 'Hearts of Iron IV'); if (looksLikeGameDir(game)) acc.games.set(low(game), game);
    const ws = path.join(p, steamapps, 'workshop', 'content', '394360'); if (isDir(ws)) discoverFromRoot(ws, acc, depth + 1);
    return;
  }
  if (base === '394360' || base === 'mod' || base === 'mods' || base === 'hoi4' || /launcher/i.test(base) || /workshop|hoi4|mod/.test(base)) {
    // Try direct children as mods first; otherwise descend bounded.
  }
  let ents; try { ents = fs.readdirSync(p, { withFileTypes: true }); } catch { return; }
  if (depth > 6) return;
  // A folder full of .mod stubs: resolve targets / local folders.
  for (const e of ents) {
    if (!e.isFile() || !e.name.toLowerCase().endsWith('.mod')) continue;
    const d = parseDescriptor(readText(path.join(p, e.name), 512 * 1024)); let target = cleanText(d.path);
    if (target) { target = target.replace(/^\/+/, ''); let cand = path.isAbsolute(target) ? target : path.resolve(p, target); if (!isDir(cand)) cand = path.resolve(p, '..', target); if (looksLikeModDir(cand)) acc.mods.set(low(cand), cand); }
  }
  for (const e of ents) {
    if (!e.isDirectory() || e.isSymbolicLink()) continue; const n = e.name.toLowerCase(); if (['.git', 'node_modules', 'gfx', 'sound', 'sounds', 'soundtrack', 'music', 'dlc', 'integrated_dlc', 'common', 'events', 'history', 'map', 'localisation', 'interface', 'gfx', 'fonts', 'previewer_assets'].includes(n)) continue; const full = path.join(p, e.name);
    if (looksLikeModDir(full)) { acc.mods.set(low(full), full); continue; }
    if (looksLikeGameDir(full)) { acc.games.set(low(full), full); continue; }
    if (depth <= 4 && (depth <= 2 || base === '394360' || base === 'mod' || base === 'mods' || base === 'hoi4' || /launcher/i.test(base))) discoverFromRoot(full, acc, depth + 1);
    else if (depth <= 2) {
      // e.g. workshop/content/394360/<numeric mod>: numeric folders already matched; other containers descend one level.
      const sub = fs.readdirSync(full, { withFileTypes: true }).filter((x) => x.isDirectory());
      if (sub.some((x) => looksLikeModDir(path.join(full, x.name)))) for (const x of sub) if (looksLikeModDir(path.join(full, x.name))) acc.mods.set(low(path.join(full, x.name)), path.join(full, x.name));
    }
  }
}

function regQuery(key, value) { try { const out = execFileSync('reg.exe', ['query', key, '/v', value], { windowsHide: true, encoding: 'utf8', timeout: 4000, stdio: ['ignore', 'pipe', 'ignore'] }); const line = out.split(/\r?\n/).find((l) => l.includes(value)); const m = line && line.match(new RegExp(value + '\\s+REG_[A-Z_]+\\s+(.+)$', 'i')); return m ? m[1].trim() : null; } catch { return null; } }
export function autoDetectRoots() {
  const roots = []; const steam = regQuery('HKCU\\Software\\Valve\\Steam', 'SteamPath') || regQuery('HKLM\\SOFTWARE\\WOW6432Node\\Valve\\Steam', 'InstallPath') || regQuery('HKLM\\SOFTWARE\\Valve\\Steam', 'InstallPath');
  const libs = new Set();
  if (steam) { const sp = path.resolve(slash(steam)); libs.add(low(sp)); for (const v of [path.join(sp, 'steamapps', 'libraryfolders.vdf'), path.join(sp, 'config', 'libraryfolders.vdf')]) { const text = readText(v, 1024 * 1024); let m; const re = /"path"\s+"((?:\\.|[^"\\])*)"/gi; while ((m = re.exec(text))) libs.add(low(path.resolve(m[1].replace(/\\\\/g, '\\').replace(/\\"/g, '"')))); } }
  for (const lib of libs) { const g = path.join(lib, 'steamapps', 'common', 'Hearts of Iron IV'); if (looksLikeGameDir(g)) roots.push(g); const ws = path.join(lib, 'steamapps', 'workshop', 'content', '394360'); if (isDir(ws)) roots.push(ws); }
  // User Documents (Paradox local mods). Check usual profile + redirected Documents from registry.
  const docsCandidates = [path.join(os.homedir(), 'Documents')];
  try { const up = regQuery('HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders', 'Personal'); if (up) docsCandidates.push(expandEnv(up)); } catch {}
  for (const docs of docsCandidates) { const local = path.join(docs, 'Paradox Interactive', 'Hearts of Iron IV', 'mod'); if (isDir(local)) { roots.push(local); break; } }
  return [...new Map(roots.map((p) => [low(path.resolve(p)), path.resolve(p)])).values()];
}
function expandEnv(s) { return String(s).replace(/%([^%]+)%/g, (_, k) => process.env[k] || ''); }

export function scanLibrary({ roots = [], excludeVanilla = false, extraRoots = [], titleLanguage = 'simp_chinese', includeDebug = false } = {}) {
  const t0 = Date.now(); const acc = { games: new Map(), mods: new Map() };
  const auto = autoDetectRoots();
  for (const r of [...auto, ...roots, ...extraRoots]) { if (r) discoverFromRoot(r, acc); }
  // Also auto-register known launcher copies found in existing roots: store by direct mod dirs when discovered.
  const mods = []; const seenTracks = new Set(); const diagnostics = [];
  for (const d of [...acc.mods.values()].sort((a, b) => a.localeCompare(b))) {
    try { const m = scanModDir(d, { titleLanguage }); if (!m || !m.tracks.length) continue; mods.push(m); for (const t of m.tracks) seenTracks.add(low(t.path)); } catch (e) { diagnostics.push({ level: 'warn', message: '无法识别模组 ' + path.basename(d) + ': ' + (e.message || e) }); }
  }
  mods.sort((a, b) => a.name.localeCompare(b.name, 'zh-Hans-CN'));
  let vanilla = null; const games = [...acc.games.values()]; if (games.length) { const g = games.sort()[0]; try { vanilla = scanVanilla(g); } catch (e) { diagnostics.push({ level: 'warn', message: '原版歌单解析失败: ' + (e.message || e) }); } }
  const result = { generatedAt: Date.now(), gamePath: vanilla?.gameDir || games[0] || null, vanilla: excludeVanilla ? null : vanilla, vanillaHidden: !!(excludeVanilla && vanilla), vanillaSummary: vanilla ? { stations: vanilla.stations.length, tracks: vanilla.stations.reduce((n, s) => n + s.tracks.length, 0) } : { stations: 0, tracks: 0 }, mods, rootsUsed: [...new Set([...auto, ...roots, ...extraRoots])], diagnostics, tookMs: Date.now() - t0 };
  result.summary = { mods: mods.length, modTracks: mods.reduce((n, m) => n + m.tracks.length, 0), vanillaStations: result.vanillaSummary.stations, vanillaTracks: result.vanillaSummary.tracks, visibleTracks: mods.reduce((n, m) => n + m.tracks.length, 0) + (result.vanilla ? result.vanilla.stations.reduce((n, s) => n + s.tracks.length, 0) : 0) };
  return result;
}

function adapterStation(stId, name, sourceFile, tracks) {
  return { id: stId, name, sourceFile: sourceFile || '', tracks: tracks.map((t, idx) => ({ exists: isFile(t.resolvedPath || t.path), order: idx, path: t.relPath || t.path, resolvedPath: t.resolvedPath || t.path, sourceFile: t.sourceFile || sourceFile || '', title: t.title, volume: t.volume ?? 1 })) };
}
export function toAdapter(result) {
  const collections = [];
  if (result.vanilla && result.vanilla.stations.length) collections.push({ id: 'hoi4c_vanilla_' + sha1(result.gamePath), name: 'Hearts of Iron IV · 原版音乐', root: result.gamePath, stations: result.vanilla.stations.map((st) => ({ ...st, id: st.id, sourceFile: slash(st.sourceFile || ''), tracks: st.tracks.map((t, idx) => ({ ...t, order: idx, resolvedPath: t.path })) })) });
  for (const m of result.mods) { const sid = 'hoi4mod:' + m.id; collections.push({ id: 'hoi4c_mod_' + m.id, name: m.name, root: m.dir, stations: [adapterStation(sid, m.name + ' · 全部曲目', m.descriptorPath || m.dir, m.tracks)] }); }
  return { adapter: 'hoi4', collections, diagnostics: result.diagnostics || [], scannedAtMs: result.generatedAt };
}

export function findStationInResult(result, stationId) {
  const all = [];
  if (result.vanilla) for (const st of result.vanilla.stations) all.push({ id: st.id, name: st.name, sourceFile: st.sourceFile, tracks: st.tracks.map((t) => ({ title: t.title, resolvedPath: t.path, path: t.relPath || t.path, exists: true, volume: t.volume, sourceFile: t.sourceFile })) });
  for (const m of result.mods) all.push({ id: 'hoi4mod:' + m.id, name: m.name + ' · 全部曲目', sourceFile: m.descriptorPath || m.dir, tracks: m.tracks.map((t) => ({ title: t.title, resolvedPath: t.path, path: t.relPath || t.path, exists: isFile(t.path), volume: t.volume, sourceFile: t.assetFile || m.descriptorPath || t.path })) });
  return all.find((s) => s.id === stationId) || null;
}

export function recognizedMusicDirs(result) { return [...new Set(result.mods.flatMap((m) => m.musicDirs || [m.musicDir]).filter(Boolean).map((p) => path.resolve(p)))]; }
