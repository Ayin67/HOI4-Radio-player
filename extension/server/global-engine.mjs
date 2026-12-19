// Aero Music · global (fixed-drive) music discovery engine. Local only, read-only.
// Finds real music folders/files while skipping Windows/system/dev/cache/vendor
// trees and sound-effect directories. No path or search result leaves this PC.
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';

const AUDIO = new Set(['.mp3', '.flac', '.m4a', '.aac', '.ogg', '.oga', '.opus', '.wav']);
const COMPRESSED = new Set(['.mp3', '.flac', '.m4a', '.aac', '.ogg', '.oga', '.opus']);
const sha1 = (s) => crypto.createHash('sha1').update(String(s).toLowerCase()).digest('hex').slice(0, 12);
const low = (s) => String(s || '').replace(/\\/g, '/').toLowerCase();
const MUSIC_DIR_RE = /^(music|musics|music library|music_library|mymusic|my music|我的音乐|音乐|歌曲|songs?|albums?|soundtracks?|ost|original soundtrack|cloudmusic|cloud music|qqmusic|qq音乐|kugou|kugoumusic|酷狗音乐|kuwo|酷我音乐|neteasemusic|netease cloud music|网易云音乐|applemusic|apple music|itunes|spotify|spotifymusic|musicbee|foobar2000|电台|钢4电台|收藏|歌单|歌单音乐|本地音乐|music collection|music library)$/i;
const SKIP_DIR = new Set([
  // Windows / system / boot / recovery
  'windows', 'winnt', 'program files', 'program files (x86)', 'programdata', '$recycle.bin', '$windows.~bt', '$windows.~ws', 'system volume information', 'recovery', 'perflogs', 'msocache', 'config.msi', 'boot', 'efi', 'documents and settings', 'intel', 'amd', 'nvidia', 'drivers', 'driverstore', 'winsxs', 'windowsapps', 'installer', 'servicing', 'assembly', 'microsoft.net', 'packages', 'application data', 'local settings', 'templates', 'cookies', 'netcache', 'recent', 'sendto', 'start menu', 'зroaming',
  // Runtime/dev/caches
  'appdata', 'node_modules', '.git', '.svn', '.hg', '.cache', '.gradle', '.m2', '.nuget', '.npm', '.vscode', '.idea', '.conda', 'conda', 'anaconda3', 'miniconda3', 'packages', 'site-packages', 'dist', 'build', 'target', '__pycache__', 'temp', 'tmp', 'cache', 'caches', 'cachestorage', 'code cache', 'gpucache', 'dawncache', 'dawn_graphitecache', 'dawngraphitecache', 'grshadercache', 'shadercache', 'service worker', 'blob_storage', 'local storage', 'session storage', 'indexeddb', 'backups', 'logs', 'crashpad', 'crashdumps', 'wer', 'telemetry', 'pip', 'cargo', 'rustup', 'scoop', 'chocolatey', 'winget', 'dsh', 'devtools', 'git', 'recraft', 'recycle', 'huorong', 'windows.old', 'prefetch', 'fontcache', 'containers', 'wudownloadcache', 'software distribution',
  // Game runtimes / sound-effect containers
  'steamapps', 'steamui', 'steam', 'steamlibrary', 'epic games', 'riot games', 'battlenet', 'battle.net', 'ubisoft game launcher', 'ea games', 'origin games', 'gog galaxy', 'wegame', 'hearts of iron iv', 'hoi4 music player-win32-x64', 'hoi4 music player', 'aero music player-win32-x64', 'aeromusic', 'aaudio', 'aero music 0.5.1'
]);
const SKIP_SPECIAL_DIR = new Set(['sound', 'sounds', 'sfx', 'voice', 'voices', 'voiceover', 'vo', 'animations', 'audiofiles', 'soundeffects', 'audio assets', 'sound assets', 'ui_sounds', 'menusound']);
const SFX_NAME_RE = /(^|[_\-\s.])(sfx|sound\s*effect|click|button|hover|key|keyboard|mouse|alert|warning|notif(?:y|ication)?|error|success|whoosh|swoosh|pop|beep|buzz|jingle|bell|chime|ding|ui|hud|menu|footstep|gunshot|gun|explosion|rifle|pistol|bullet|shot|bomb|hit|damage|voice|vo|announcer|horn|siren|ringtone|notification)([_\-\s.0-9]|$)/i;
const SFX_EXT_NAME_RE = /(^|[_\-\s.])(click|hover|alert|notify|notification|ui|hud|menu|whoosh|beep|buzz|jingle|bell|ding|ai_|vm_|amb_|wpn_|wpn|explosion|gunshot|rifle|pistol|footstep|impact|coin|jump|warning)([_\-.\s0-9]|$)/i;

function humanize(file) {
  let out = path.basename(file).replace(/\.[^.]+$/, '').replace(/_+/g, ' ').replace(/\s*-\s*/g, ' - ').replace(/\s+/g, ' ').trim();
  out = out.replace(/^\d{1,3}[\s._-]+/, ''); return out || '未命名曲目';
}
function escapeRe(s) { return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'); }

function knownRoots() {
  const out = []; const add = (p) => { if (!p) return; try { const x = path.resolve(p); if (fs.statSync(x).isDirectory()) out.push(x); } catch {} };
  add(path.join(os.homedir(), 'Music')); add(path.join(os.homedir(), '音乐'));
  if (process.env.PUBLIC) { add(path.join(process.env.PUBLIC, 'Music')); add(path.join(process.env.PUBLIC, '音乐')); }
  // Shell "My Music" may be redirected to another drive on Chinese/modified Windows profiles.
  try { const outStr = execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', "[Console]::OutputEncoding=[Text.Encoding]::UTF8; [Environment]::GetFolderPath('MyMusic')"], { windowsHide: true, encoding: 'utf8', timeout: 5000 }).trim(); if (outStr) add(outStr); } catch {}
  return [...new Map(out.map((p) => [low(p), p])).values()];
}

function fixedDrives() {
  try {
    const out = execFileSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', "Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | ForEach-Object { $_.DeviceID }"], { windowsHide: true, encoding: 'utf8', timeout: 7000 });
    const ds = out.split(/\r?\n/).map((s) => s.trim()).filter((s) => /^[A-Za-z]:$/.test(s));
    if (ds.length) return ds;
  } catch {}
  return 'CDEFGHIJ'.split('').filter((c) => { try { return fs.statSync(c + ':\\').isDirectory(); } catch { return false; } }).map((c) => c + ':');
}

function shouldSkipDir(name) { const l = name.toLowerCase(); return SKIP_DIR.has(l) || SKIP_SPECIAL_DIR.has(l) || l.startsWith('.') || l.startsWith('$') || l === 'system32' || l === 'syswow64'; }

function audioIn(dir, opts, out, stats) {
  let ents; try { ents = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
  if (Date.now() > opts.deadline) { stats.timedOut = true; return; }
  for (const e of ents) {
    if (Date.now() > opts.deadline) { stats.timedOut = true; return; }
    if (e.isSymbolicLink()) continue; const full = path.join(dir, e.name);
    if (e.isDirectory()) { if (shouldSkipDir(e.name)) continue; audioIn(full, opts, out, stats); continue; }
    if (!e.isFile()) continue; const ext = path.extname(e.name).toLowerCase(); if (!AUDIO.has(ext)) continue;
    let st; try { st = fs.statSync(full); } catch { continue; }
    const min = ext === '.wav' ? 400 * 1024 : 120 * 1024;
    if (st.size < min) { stats.skippedShortOrSmall++; continue; }
    const stem = path.basename(e.name, ext);
    if (SFX_NAME_RE.test(stem) || SFX_EXT_NAME_RE.test(stem)) { stats.skippedSfxNamed++; continue; }
    out.push({ id: sha1(full), title: humanize(full), path: full, ext, size: st.size, mtimeMs: st.mtimeMs || 0 });
  }
}

export function scanGlobalMusic({ extraRoots = [], timeBudgetMs = 22000, maxDirs = 45000, maxDepth = 7, maxTracks = 8000 } = {}) {
  const t0 = Date.now(); const opts = { deadline: t0 + Math.max(3000, Math.min(60000, timeBudgetMs)) };
  const stats = { dirsVisited: 0, dirsSkipped: 0, skippedSmallOrShort: 0, skippedSfxNamed: 0, skippedBanned: 0, timedOut: false, capped: false };
  const drives = fixedDrives();
  const known = knownRoots();
  const candidateGroups = new Map(); const excludedRoots = new Set();
  const skipRoot = (p) => { const l = low(path.resolve(p)).replace(/\/+$/, ''); return l.startsWith(low(os.homedir()) + '/appdata') || l === low(os.homedir()) + '/appdata'; };
  // Register a discovered music directory as a group root.
  const register = (dir, reason) => {
    const key = low(path.resolve(dir)); if (candidateGroups.has(key)) return;
    const tracks = []; audioIn(dir, opts, tracks, stats);
    if (!tracks.length) return;
    tracks.sort((a, b) => a.title.localeCompare(b.title, 'zh-Hans-CN')); candidateGroups.set(key, { dir: path.resolve(dir), name: path.basename(dir), reason, tracks });
  };
  // Always include known personal music folders first.
  for (const r of known) register(r, 'user-music-folder');
  // User can also include explicitly authorised extra folders (e.g. an external music disk) if supplied.
  for (const r of extraRoots) { try { if (fs.statSync(r).isDirectory() && !shouldSkipDir(path.basename(r))) register(r, 'user-folder'); } catch {} }

  // BFS over fixed drives. Real music directories usually live at shallow depth; do not walk inside them again.
  const queue = [];
  for (const d of drives) { queue.push({ dir: d + path.sep, depth: 0, inheritedHint: null }); }
  // Do not begin broad drive walk inside already registered folders.
  const inRegistered = (p) => { const l = low(p).replace(/\/+$/, ''); for (const k of candidateGroups.keys()) if (l === k || l.startsWith(k + '/')) return true; return false; };
  let qi = 0;
  while (qi < queue.length) {
    if (Date.now() > opts.deadline) { stats.timedOut = true; break; }
    if (stats.dirsVisited >= maxDirs) { stats.capped = true; break; }
    const cur = queue[qi++]; const dir = cur.dir;
    if (skipRoot(dir) || inRegistered(dir)) continue;
    let ents; try { ents = fs.readdirSync(dir, { withFileTypes: true }); } catch { continue; }
    stats.dirsVisited++;
    // Loose tracks stored directly in this directory (not a music-named folder)
    const loose = [];
    for (const e of ents) {
      if (e.isSymbolicLink()) continue; const full = path.join(dir, e.name);
      if (e.isFile()) {
        const ext = path.extname(e.name).toLowerCase(); if (!AUDIO.has(ext)) continue;
        let st; try { st = fs.statSync(full); } catch { continue; }
        const min = ext === '.wav' ? 1024 * 1024 : 350 * 1024; if (st.size < min) { stats.skippedSmallOrShort++; continue; }
        const stem = path.basename(e.name, ext); if (SFX_NAME_RE.test(stem) || SFX_EXT_NAME_RE.test(stem)) { stats.skippedSfxNamed++; continue; }
        loose.push({ id: sha1(full), title: humanize(full), path: full, ext, size: st.size, mtimeMs: st.mtimeMs || 0 });
      }
    }
    if (loose.length && cur.depth >= 1) {
      const key = low(path.resolve(dir)); if (!candidateGroups.has(key)) { loose.sort((a, b) => a.title.localeCompare(b.title, 'zh-Hans-CN')); const reason = cur.inheritedHint ? 'inside-category-folder' : 'loose-audio-folder'; candidateGroups.set(key, { dir: path.resolve(dir), name: path.basename(dir), reason, tracks: loose }); }
    }
    if (cur.depth >= maxDepth) { stats.dirsSkipped++; continue; }
    for (const e of ents) {
      if (!e.isDirectory() || e.isSymbolicLink()) continue; const name = e.name; const l = name.toLowerCase(); const full = path.join(dir, name);
      if (shouldSkipDir(name) || skipRoot(full)) { stats.dirsSkipped++; continue; }
      if (inRegistered(full)) { stats.dirsSkipped++; continue; }
      // Same-drive drive-root special: skip Aero location and apps likely huge/noisy.
      if (MUSIC_DIR_RE.test(name.trim())) { register(full, 'music-named-folder'); continue; }
      queue.push({ dir: full, depth: cur.depth + 1, inheritedHint: cur.inheritedHint || null });
    }
  }
  let groups = [...candidateGroups.values()];
  // Drop nested groups (child of another group) to avoid duplicate tracks; prefer the outer music library.
  groups.sort((a, b) => a.dir.length - b.dir.length || a.dir.localeCompare(b.dir));
  const kept = []; const seenTrack = new Set();
  for (const g of groups) { if (kept.some((k) => low(g.dir).startsWith(low(k.dir) + '/'))) continue; const tracks = []; for (const t of g.tracks) { const k = low(t.path); if (seenTrack.has(k)) continue; seenTrack.add(k); tracks.push(t); } if (tracks.length) kept.push({ id: 'global:' + sha1(g.dir), name: g.name, dir: g.dir, reason: g.reason, trackCount: tracks.length, totalBytes: tracks.reduce((n, t) => n + t.size, 0), tracks }); }
  let all = kept; let capped = stats.capped || stats.timedOut; let count = 0; const limited = [];
  for (const g of all) { if (count >= maxTracks) { capped = true; break; } const remain = maxTracks - count; const tr = g.tracks.slice(0, remain); count += tr.length; limited.push({ ...g, tracks: tr, trackCount: tr.length }); }
  limited.sort((a, b) => b.trackCount - a.trackCount || a.name.localeCompare(b.name, 'zh-Hans-CN'));
  const result = { generatedAt: Date.now(), drives, knownMusicFolders: known, groups: limited, partial: capped, tookMs: Date.now() - t0, stats: { ...stats, groups: limited.length, tracks: count, totalBytes: limited.reduce((n, g) => n + g.totalBytes, 0) } };
  return result;
}
export function findGlobalGroup(scan, id) { return scan && scan.groups.find((g) => g.id === id) || null; }
export function globalSummaryText(scan) { return `${scan.stats.groups} 个音乐文件夹 · ${scan.stats.tracks} 首音乐 · ${(scan.stats.totalBytes / 1048576).toFixed(0)} MiB`; }
