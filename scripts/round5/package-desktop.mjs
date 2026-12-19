// Aero Music · Round 5 desktop release packaging (portable Windows x64 distribution).
// Stages ONLY production runtime files, packs them into app.asar with @electron/packager,
// injects the real Rust daemon + original icon as resources, and writes VERSION.json.
// Usage: node scripts/round5/package-desktop.mjs
import fs from 'node:fs'; import fsp from 'node:fs/promises'; import path from 'node:path'; import crypto from 'node:crypto'; import { fileURLToPath, pathToFileURL } from 'node:url';
const __dirname = path.dirname(fileURLToPath(import.meta.url)); const root = path.resolve(__dirname, '..', '..'); const frontend = path.join(root, 'frontend');
const pkg = JSON.parse(fs.readFileSync(path.join(frontend, 'package.json'), 'utf8')); const VERSION = pkg.version; if (VERSION !== '0.5.0') throw new Error('Unexpected frontend version ' + VERSION);
const { default: packager } = await import(pathToFileURL(path.join(frontend, 'node_modules', '@electron', 'packager', 'dist', 'index.js')).href);
const work = path.join(root, '.tmp', 'round5', 'package'); const stage = path.join(work, 'app-stage'); const out = path.join(work, 'out'); const finalParent = path.join(root, 'dist', 'desktop'); const folderName = `AeroMusic-${VERSION}-win-x64`; const finalDir = path.join(finalParent, folderName);
const daemon = path.join(root, 'target', 'release', 'aero-daemon.exe'); const cli = path.join(root, 'target', 'release', 'aero.exe'); const icon = path.join(root, 'assets', 'aero.ico');
for (const f of [path.join(frontend, 'dist', 'index.html'), path.join(frontend, 'electron', 'main.cjs'), path.join(frontend, 'electron', 'preload.cjs'), path.join(frontend, 'server', 'gateway.mjs'), daemon, cli, icon]) if (!fs.existsSync(f)) throw new Error('Missing build input: ' + f);
await fsp.rmSync(stage, { recursive: true, force: true }); await fsp.rmSync(out, { recursive: true, force: true }); await fsp.mkdir(path.join(stage, 'electron'), { recursive: true }); await fsp.mkdir(path.join(stage, 'server'), { recursive: true });
// Minimal package.json for the packed application: no dev dependencies, no build scripts.
const runtimePkg = { name: 'aero-music', productName: 'Aero Music', version: VERSION, description: 'Aero Music · 航迹频率 — local-first music player', main: 'electron/main.cjs', private: true, license: 'MIT', author: 'Aero Music Team', dependencies: {} };
fs.writeFileSync(path.join(stage, 'package.json'), JSON.stringify(runtimePkg, null, 2));
fs.copyFileSync(path.join(frontend, 'electron', 'main.cjs'), path.join(stage, 'electron', 'main.cjs')); fs.copyFileSync(path.join(frontend, 'electron', 'preload.cjs'), path.join(stage, 'electron', 'preload.cjs')); fs.copyFileSync(path.join(frontend, 'server', 'gateway.mjs'), path.join(stage, 'server', 'gateway.mjs'));
await fsp.cp(path.join(frontend, 'dist'), path.join(stage, 'dist'), { recursive: true }); fs.copyFileSync(path.join(root, 'LICENSE'), path.join(stage, 'LICENSE'));
console.log('[package] staging', stage, '→ packager');
const built = await packager({ dir: stage, out, overwrite: true, platform: 'win32', arch: 'x64', name: 'AeroMusic', executableName: 'AeroMusic', appVersion: VERSION, buildVersion: VERSION, icon, asar: true, prune: false, derefSymlinks: true, quiet: false, overwrite: true, extraResource: [daemon, icon], win32metadata: { CompanyName: 'Aero Music', FileDescription: 'Aero Music · 航迹频率', ProductName: 'Aero Music', OriginalFilename: 'AeroMusic.exe', InternalName: 'AeroMusic', LegalCopyright: 'Copyright © 2026 Aero Music · MIT License' }, download: { mirrorOptions: {} } }).catch((e) => { console.error('[package] packager failed', e); throw e; });
const builtDir = Array.isArray(built) ? built[0] : built; console.log('[package] built', builtDir);
await fsp.rmSync(finalDir, { recursive: true, force: true }); await fsp.mkdir(finalParent, { recursive: true }); await fsp.cp(builtDir, finalDir, { recursive: true });
const resources = path.join(finalDir, 'resources'); const files = fs.readdirSync(resources);
// @electron/packager copies extraResource entries directly into resources/. Accept both flat and folder variants defensively.
if (!fs.existsSync(path.join(resources, 'aero-daemon.exe'))) throw new Error('aero-daemon.exe missing from resources: ' + files.join(', ')); if (!fs.existsSync(path.join(resources, 'app.asar'))) throw new Error('app.asar missing');
if (!fs.existsSync(path.join(resources, 'aero.ico'))) fs.copyFileSync(icon, path.join(resources, 'aero.ico'));
// Remove files that are not needed at runtime to keep the portable package lean.
for (const junk of ['LICENSES.chromium.html']) { /* keep Electron license notices for compliance */ }
const sha256 = (file) => crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
const exe = path.join(finalDir, 'AeroMusic.exe'); if (!fs.existsSync(exe)) throw new Error('AeroMusic.exe missing');
const sizeOf = (p) => { let s = 0; for (const e of fs.readdirSync(p, { withFileTypes: true })) { const f = path.join(p, e.name); s += e.isDirectory() ? sizeOf(f) : fs.statSync(f).size; } return s; };
const versionInfo = { name: 'Aero Music · 航迹频率', productName: 'AeroMusic', version: VERSION, release: 'Round 5 release candidate', form: 'Windows x64 portable distribution (unsigned)', platform: 'win32-x64', builtAt: new Date().toISOString(), electron: JSON.parse(fs.readFileSync(path.join(frontend, 'node_modules', 'electron', 'package.json'), 'utf8')).version, backend: { exe: 'resources/aero-daemon.exe', version: '0.3.0', sha256: sha256(path.join(resources, 'aero-daemon.exe')) }, executable: { file: 'AeroMusic.exe', sha256: sha256(exe), bytes: fs.statSync(exe).size }, asar: { file: 'resources/app.asar', sha256: sha256(path.join(resources, 'app.asar')), bytes: fs.statSync(path.join(resources, 'app.asar')).size }, icon: { file: 'resources/aero.ico', sha256: sha256(path.join(resources, 'aero.ico')) }, unpackedBytes: sizeOf(finalDir), files: fs.readdirSync(finalDir), resources: files };
fs.writeFileSync(path.join(finalDir, 'VERSION.json'), JSON.stringify(versionInfo, null, 2)); fs.writeFileSync(path.join(finalParent, 'VERSION.json'), JSON.stringify(versionInfo, null, 2));
console.log('[package] final', finalDir, 'unpacked MB', (versionInfo.unpackedBytes / 1048576).toFixed(1)); console.log('[package] exe sha256', versionInfo.executable.sha256);
