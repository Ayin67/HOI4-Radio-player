const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('aeroDesktop', Object.freeze({
  platform: process.platform,
  isElectron: true,
  pickDirectory: (opts) => ipcRenderer.invoke('aero:pickDirectory', opts || {}),
  pickFile: (opts) => ipcRenderer.invoke('aero:pickFile', opts || {}),
  saveFile: (opts) => ipcRenderer.invoke('aero:saveFile', opts || {}),
  openExternal: (url) => ipcRenderer.invoke('aero:openExternal', url),
  setOverlayTheme: (opts) => ipcRenderer.invoke('aero:setOverlay', opts),
  windowAction: (action) => ipcRenderer.invoke('aero:window', action),
  onCommand: (fn) => { const h = (_e, cmd) => fn(cmd); ipcRenderer.on('aero:command', h); return () => ipcRenderer.removeListener('aero:command', h); },
}));
