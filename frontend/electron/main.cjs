// Aero Music — Electron desktop shell. The Renderer is sandboxed; all music
// authority stays in the Rust daemon reached through the local gateway.
const { app, BrowserWindow, ipcMain, dialog, shell, Tray, Menu, nativeImage, globalShortcut } = require('electron');
const path = require('node:path');
const fs = require('node:fs');
const { pathToFileURL } = require('node:url');

const gotLock = app.requestSingleInstanceLock();
if (!gotLock) app.quit();

const GPU_SAFE_FLAG_NAME = 'gpu-disabled-fallback.flag';
function gpuSafeFlagPath() {
  try {
    return path.join(parseDataDirArg() || app.getPath('userData'), GPU_SAFE_FLAG_NAME);
  } catch {
    return null;
  }
}
const hasExplicitGpuFlag = process.argv.includes('--disable-gpu');
const gpuFallbackActive = !hasExplicitGpuFlag && (() => {
  const fp = gpuSafeFlagPath();
  return Boolean(fp && fs.existsSync(fp));
})();
if (gpuFallbackActive) {
  app.disableHardwareAcceleration();
  app.commandLine.appendSwitch('disable-gpu');
}

let gpuCrashCount = 0;
let gpuFallbackRelaunching = false;
app.on('child-process-gone', (_event, details) => {
  if (!details || details.type !== 'GPU' || quitting || gpuFallbackRelaunching) return;
  if (details.reason === 'clean-exit') return;
  gpuCrashCount++;
  console.warn(`[aero-electron] GPU process gone (${details.reason}), count=${gpuCrashCount}`);
  if (gpuCrashCount >= 2 && !hasExplicitGpuFlag && !gpuFallbackActive) {
    gpuFallbackRelaunching = true;
    const fp = gpuSafeFlagPath();
    try {
      if (fp) {
        fs.mkdirSync(path.dirname(fp), { recursive: true });
        fs.writeFileSync(fp, JSON.stringify({ reason: details.reason, at: new Date().toISOString() }));
      }
    } catch {}
    const nextArgs = process.argv.slice(1).filter((a) => a !== '--disable-gpu');
    nextArgs.push('--disable-gpu');
    console.warn('[aero-electron] GPU crash detected; relaunching with --disable-gpu software rendering fallback');
    app.relaunch({ args: nextArgs });
    quitting = true;
    app.exit(0);
  }
});

let mainWindow = null;
let tray = null;
let gateway = null;
let quitting = false;

function parseDataDirArg() {
  const i = process.argv.indexOf('--data-dir');
  if (i > 0 && process.argv[i + 1]) return path.resolve(process.argv[i + 1]);
  const eq = process.argv.find((a) => a.startsWith('--data-dir='));
  if (eq) return path.resolve(eq.slice('--data-dir='.length));
  return undefined;
}

function projectRoot() {
  if (app.isPackaged) return process.resourcesPath;
  return path.resolve(__dirname, '..', '..');
}

function iconPath() {
  const candidates = [
    path.join(process.resourcesPath || '', 'aero.ico'),
    path.join(projectRoot(), 'assets', 'aero.ico'),
    path.join(__dirname, '..', 'public', 'icons', 'icon-512.png'),
    path.join(__dirname, '..', 'public', 'favicon.svg'),
  ];
  return candidates.find((p) => fs.existsSync(p));
}

function sendCommand(cmd) {
  if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send('aero:command', cmd);
}

function buildMenu() {
  const template = [
    { label: 'Aero Music', submenu: [
      { label: '关于 Aero Music', click: () => sendCommand('about') },
      { type: 'separator' },
      { label: '退出', accelerator: 'Alt+F4', click: () => { quitting = true; app.quit(); } },
    ] },
    { label: '导航', submenu: [
      { label: '首页', accelerator: 'Alt+1', click: () => sendCommand('nav:home') },
      { label: '曲库', accelerator: 'Alt+2', click: () => sendCommand('nav:library') },
      { label: '搜索', accelerator: 'Ctrl+K', click: () => sendCommand('search') },
      { label: '电台', accelerator: 'Alt+3', click: () => sendCommand('nav:radio') },
      { label: '设置', accelerator: 'Alt+4', click: () => sendCommand('nav:settings') },
      { type: 'separator' },
      { label: '后来播放 / 队列', accelerator: 'Ctrl+Q', click: () => sendCommand('queue') },
      { label: '正在播放', accelerator: 'Ctrl+Shift+P', click: () => sendCommand('nav:now') },
    ] },
    { label: '播放', submenu: [
      { label: '播放 / 暂停', accelerator: 'Space', click: () => sendCommand('playback:toggle') },
      { label: '下一首', accelerator: 'Ctrl+Right', click: () => sendCommand('playback:next') },
      { label: '上一首', accelerator: 'Ctrl+Left', click: () => sendCommand('playback:prev') },
      { label: '静音', accelerator: 'M', click: () => sendCommand('playback:mute') },
    ] },
    { label: '视图', submenu: [
      { label: '刷新', role: 'reload' },
      { label: '开发者工具', role: 'toggleDevTools' },
      { type: 'separator' },
      { label: '缩小', role: 'zoomOut' }, { label: '放大', role: 'zoomIn' }, { label: '重置缩放', role: 'resetZoom' },
      { label: '全屏', role: 'togglefullscreen' },
    ] },
  ];
  Menu.setApplicationMenu(Menu.buildFromTemplate(template));
}

function createTray() {
  try {
    const ip = iconPath();
    if (!ip) return;
    let image = nativeImage.createFromPath(ip);
    if (image.isEmpty()) return;
    tray = new Tray(image.resize({ width: 16, height: 16 }));
    tray.setToolTip('Aero Music · 航迹频率');
    tray.setContextMenu(Menu.buildFromTemplate([
      { label: '显示 Aero Music', click: () => { mainWindow?.show(); mainWindow?.focus(); } },
      { label: '播放 / 暂停', click: () => sendCommand('playback:toggle') },
      { label: '下一首', click: () => sendCommand('playback:next') },
      { type: 'separator' },
      { label: '退出', click: () => { quitting = true; app.quit(); } },
    ]));
    tray.on('double-click', () => { mainWindow?.show(); mainWindow?.focus(); });
  } catch { /* tray is an optional platform nicety */ }
}

async function boot() {
  const root = projectRoot();
  const { startGateway } = await import(pathToFileURL(path.join(__dirname, '..', 'server', 'gateway.mjs')).href);
  const distDir = path.join(__dirname, '..', 'dist');
  // Packaged layout: resources/app.asar (renderer + gateway + shell) and resources/aero-daemon.exe (extraResource).
  const desktopRes = path.join(process.resourcesPath || root, 'aero-daemon.exe');
  gateway = await startGateway({
    projectRoot: root, distDir, dataDir: parseDataDirArg(), desktop: true, quiet: false,
    daemonExe: process.env.AERO_DAEMON_EXE || (app.isPackaged ? desktopRes : undefined),
  });
  buildMenu();
  createTray();
  mainWindow = new BrowserWindow({
    width: 1480, height: 940, minWidth: 380, minHeight: 640, show: false,
    backgroundColor: '#F3EAD3', title: 'Aero Music', icon: iconPath(),
    titleBarStyle: process.platform === 'win32' ? 'hidden' : 'default',
    titleBarOverlay: process.platform === 'win32' ? { color: '#F3EAD3', symbolColor: '#211F1C', height: 38 } : undefined,
    webPreferences: { preload: path.join(__dirname, 'preload.cjs'), contextIsolation: true, nodeIntegration: false, sandbox: true, spellcheck: false, backgroundThrottling: true },
  });
  mainWindow.once('ready-to-show', () => { mainWindow.show(); });
  mainWindow.on('close', (e) => { if (!quitting) { /* real quit so daemon is drained cleanly */ } });
  mainWindow.webContents.setWindowOpenHandler(({ url }) => { if (/^https?:\/\//.test(url)) shell.openExternal(url); return { action: 'deny' }; });
  mainWindow.webContents.on('will-navigate', (e, url) => { if (!url.startsWith(gateway.baseUrl)) e.preventDefault(); });
  mainWindow.webContents.on('will-attach-webview', (e) => e.preventDefault());
  await mainWindow.loadURL(gateway.baseUrl);
  mainWindow.on('closed', () => { mainWindow = null; });
}

ipcMain.handle('aero:pickDirectory', async (_e, opts = {}) => {
  const r = await dialog.showOpenDialog(mainWindow, { title: opts.title || '选择音乐文件夹', properties: ['openDirectory'] });
  return r.canceled ? null : r.filePaths[0];
});
ipcMain.handle('aero:pickFile', async (_e, opts = {}) => {
  const r = await dialog.showOpenDialog(mainWindow, { title: opts.title || '选择文件', properties: ['openFile'], filters: opts.filters || [] });
  return r.canceled ? null : r.filePaths[0];
});
ipcMain.handle('aero:saveFile', async (_e, opts = {}) => {
  const r = await dialog.showSaveDialog(mainWindow, { title: opts.title || '保存文件', defaultPath: opts.defaultPath, filters: opts.filters || [] });
  return r.canceled ? null : r.filePath;
});
ipcMain.handle('aero:openExternal', async (_e, url) => { if (/^https?:\/\//.test(url)) await shell.openExternal(url); });
ipcMain.handle('aero:setOverlay', async (_e, { color, symbolColor }) => {
  try { mainWindow?.setTitleBarOverlay({ color, symbolColor, height: 38 }); } catch {}
});
ipcMain.handle('aero:window', async (_e, action) => {
  if (!mainWindow) return;
  if (action === 'minimize') mainWindow.minimize();
  if (action === 'maximize') mainWindow.isMaximized() ? mainWindow.unmaximize() : mainWindow.maximize();
  if (action === 'hide') mainWindow.hide();
});

if (process.platform === 'win32') app.setAppUserModelId('com.aeromusic.player');
app.on('second-instance', () => { if (mainWindow) { if (mainWindow.isMinimized()) mainWindow.restore(); mainWindow.show(); mainWindow.focus(); } });
app.whenReady().then(boot).catch((e) => { console.error('AERO_BOOT_FAILED', e); dialog.showErrorBox('Aero Music 启动失败', String(e?.message || e)); app.quit(); });
app.on('before-quit', async (e) => {
  if (gateway && !quitting) { quitting = true; }
  if (gateway && quitting) {
    // Drain the daemon once; Electron does not await before-quit, so perform it in will-quit.
  }
});
let drained = false;
app.on('will-quit', (e) => {
  globalShortcut.unregisterAll();
  if (gateway && !drained) { e.preventDefault(); drained = true; gateway.close().catch(() => {}).finally(() => app.quit()); }
});
app.on('window-all-closed', () => { if (process.platform !== 'darwin') app.quit(); });
app.on('activate', () => { if (BrowserWindow.getAllWindows().length === 0 && gateway) boot(); else mainWindow?.show(); });
