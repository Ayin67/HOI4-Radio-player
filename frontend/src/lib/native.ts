import { store } from './store';

type DesktopBridge = {
  isElectron?: boolean; platform?: string;
  pickDirectory?: (opts?: any) => Promise<string | null>;
  pickFile?: (opts?: any) => Promise<string | null>;
  saveFile?: (opts?: any) => Promise<string | null>;
  openExternal?: (url: string) => Promise<void>;
  setOverlayTheme?: (opts: any) => Promise<void>;
  windowAction?: (a: string) => Promise<void>;
  onCommand?: (fn: (cmd: string) => void) => () => void;
};
export function desktop(): DesktopBridge | undefined { return (window as any).aeroDesktop; }
export function isDesktop(): boolean { return !!desktop()?.isElectron; }

export async function chooseDirectory(title = '选择文件夹'): Promise<string | null> {
  const d = desktop();
  if (d?.pickDirectory) return await d.pickDirectory({ title });
  return await store.prompt({ title, label: '文件夹的完整路径', placeholder: '例如 D:\\Music', hint: '浏览器无法直接读取任意磁盘路径，请填写本机绝对路径；桌面版可使用系统文件夹选择器。', confirmLabel: '使用这个目录' });
}
export async function chooseFile(title = '选择文件', filters?: { name: string; extensions: string[] }[]): Promise<string | null> {
  const d = desktop();
  if (d?.pickFile) return await d.pickFile({ title, filters });
  return await store.prompt({ title, label: '文件的完整路径', placeholder: '例如 D:\\Music\\song.mp3', confirmLabel: '使用这个文件' });
}
export async function chooseSavePath(title: string, defaultPath?: string, filters?: { name: string; extensions: string[] }[]): Promise<string | null> {
  const d = desktop(); if (d?.saveFile) return await d.saveFile({ title, defaultPath, filters });
  return null;
}
export function downloadText(filename: string, content: string, mime = 'text/plain;charset=utf-8') {
  const blob = new Blob([content], { type: mime }); const url = URL.createObjectURL(blob); const a = document.createElement('a'); a.href = url; a.download = filename; a.style.display = 'none'; document.body.appendChild(a); a.click(); setTimeout(() => { URL.revokeObjectURL(url); a.remove(); }, 800);
}
export function downloadBlob(filename: string, blob: Blob) {
  const url = URL.createObjectURL(blob); const a = document.createElement('a'); a.href = url; a.download = filename; a.style.display = 'none'; document.body.appendChild(a); a.click(); setTimeout(() => { URL.revokeObjectURL(url); a.remove(); }, 1200);
}
export async function openExternal(url?: string) { if (!url) return; const d = desktop(); if (d?.openExternal) await d.openExternal(url); else window.open(url, '_blank', 'noopener,noreferrer'); }
