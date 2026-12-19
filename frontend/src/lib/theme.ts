import type { AppSettings } from './types';

export interface AccentPreset { id: string; name: string; note: string; value: string }
// Round-4 expanded print palette — low/mid saturation pigments, never neon.
export const ACCENT_PRESETS: AccentPreset[] = [
  { id: 'brick', name: '氧化砖红', note: '主操作 · 印刷红', value: '#A6402D' },
  { id: 'ochre', name: '旧金赭石', note: '温暖 · 复古', value: '#85602A' },
  { id: 'prussian', name: '普鲁士蓝', note: '清冷 · 航空', value: '#2D4E60' },
  { id: 'steel', name: '钢青', note: '克制 · 结构', value: '#536B78' },
  { id: 'olive', name: '灰橄榄', note: '中性 · 换气', value: '#65735B' },
];

export const PRINT = {
  cream: '#F3EAD3', moon: '#F7F2E7', paper: '#E8DFCC', bluewhite: '#DCE7EA', warmwhite: '#FAF6EC',
  red: '#A6402D', cinnabar: '#B33B2C', wine: '#7A2B25', gold: '#C49A52', oldgold: '#D2B16B', darkgold: '#866733',
  steel: '#536B78', mist: '#8FA9B4', prussian: '#2D4E60', navy: '#1D3442', ink: '#211F1C', warmgray: '#6F6A60', olive: '#7C8A70', sand: '#CBB89A',
};

export function hexToRgb(hex: string): [number, number, number] {
  const h = hex.replace('#', '');
  return [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)];
}
function rgbToHex(r: number, g: number, b: number) { return '#' + [r, g, b].map((v) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, '0')).join('').toUpperCase(); }
export function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  r /= 255; g /= 255; b /= 255; const max = Math.max(r, g, b), min = Math.min(r, g, b); let h = 0, s = 0; const l = (max + min) / 2;
  if (max !== min) { const d = max - min; s = l > 0.5 ? d / (2 - max - min) : d / (max + min); switch (max) { case r: h = (g - b) / d + (g < b ? 6 : 0); break; case g: h = (b - r) / d + 2; break; default: h = (r - g) / d + 4; } h /= 6; }
  return [h, s, l];
}
function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  if (s === 0) { const v = Math.round(l * 255); return [v, v, v]; }
  const hue2rgb = (p: number, q: number, t: number) => { if (t < 0) t += 1; if (t > 1) t -= 1; if (t < 1 / 6) return p + (q - p) * 6 * t; if (t < 1 / 2) return q; if (t < 2 / 3) return p + (q - p) * (2 / 3 - t) * 6; return p; };
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s; const p = 2 * l - q;
  return [Math.round(hue2rgb(p, q, h + 1 / 3) * 255), Math.round(hue2rgb(p, q, h) * 255), Math.round(hue2rgb(p, q, h - 1 / 3) * 255)];
}
export function relLum(hex: string): number {
  const [r, g, b] = hexToRgb(hex).map((v) => { const s = v / 255; return s <= 0.04045 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4); }) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
export function contrast(a: string, b: string): number { const la = relLum(a), lb = relLum(b); return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05); }
export function mix(a: string, b: string, t: number): string { const A = hexToRgb(a), B = hexToRgb(b); return rgbToHex(A[0] + (B[0] - A[0]) * t, A[1] + (B[1] - A[1]) * t, A[2] + (B[2] - A[2]) * t); }
export function rgba(hex: string, alpha: number): string { const [r, g, b] = hexToRgb(hex); return `rgba(${r},${g},${b},${alpha})`; }

/** Ensure tinted foreground reaches AA against the canvas, preserving hue. */
export function readableAccent(base: string, canvas: string, target = 4.6): string {
  let [h, s, l] = rgbToHsl(...hexToRgb(base));
  let color = base.toUpperCase();
  for (let i = 0; i < 48 && contrast(color, canvas) < target; i++) {
    l += relLum(canvas) > 0.4 ? -0.015 : 0.015;
    color = rgbToHex(...hslToRgb(h, s, Math.max(0, Math.min(1, l))));
  }
  return color;
}
export function onAccent(base: string): string {
  const dark = '#171614', light = '#FAF6EC';
  return contrast(dark, base) >= contrast(light, base) ? dark : light;
}

export function applyTheme(ui: Pick<AppSettings['ui'], 'theme' | 'accent' | 'reduceMotion'>) {
  const prefersDark = window.matchMedia?.('(prefers-color-scheme: dark)').matches ?? false;
  const theme = ui.theme === 'system' ? (prefersDark ? 'dark' : 'light') : ui.theme;
  const root = document.documentElement;
  root.dataset.theme = theme;
  root.dataset.reduceMotion = ui.reduceMotion ? 'true' : 'false';
  const accent = /^#[0-9a-fA-F]{6}$/.test(ui.accent) ? ui.accent : '#A6402D';
  const canvas = theme === 'dark' ? '#171614' : '#F3EAD3';
  const surface = theme === 'dark' ? '#202322' : '#E6D7B8';
  const s = root.style;
  s.setProperty('--accent', accent);
  s.setProperty('--accent-ink', onAccent(accent));
  s.setProperty('--accent-text', readableAccent(accent, canvas));
  s.setProperty('--accent-text-surface', readableAccent(accent, surface));
  s.setProperty('--accent-soft', theme === 'dark' ? mix(accent, '#171614', 0.72) : mix(accent, '#F3EAD3', 0.82));
  s.setProperty('--accent-glow', rgba(accent, theme === 'dark' ? 0.34 : 0.2));
  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.setAttribute('content', theme === 'dark' ? '#171614' : '#F3EAD3');
  try {
    localStorage.setItem('aero.ui.theme.cache', JSON.stringify({ theme: ui.theme, accent: ui.accent, reduceMotion: ui.reduceMotion }));
  } catch { /* cache is optional */ }
  const desktop = (window as any).aeroDesktop;
  if (desktop?.setOverlayTheme) desktop.setOverlayTheme({ color: theme === 'dark' ? '#171614' : '#F3EAD3', symbolColor: theme === 'dark' ? '#F3EAD3' : '#211F1C' });
  return theme;
}

export function cachedTheme() {
  try { const raw = localStorage.getItem('aero.ui.theme.cache'); if (raw) return JSON.parse(raw) as Pick<AppSettings['ui'], 'theme' | 'accent' | 'reduceMotion'>; } catch {}
  return { theme: 'light' as const, accent: '#A6402D', reduceMotion: false };
}
