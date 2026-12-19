// SCENES / 时段场景 (Round 5 #10) — a UI orchestration layer over authoritative backend
// state. A scene only ever asks the real engine to start its theme radio, change the
// persisted theme/accent, set output volume and (for night) arm the real sleep timer.
// Exiting restores the exact theme, accent and volume captured on entry. No library data
// is modified and no fake playback is simulated.
import { useSyncExternalStore } from 'react';
import { store } from './store';

export type SceneId = 'morning' | 'focus' | 'night';
export interface SceneDef {
  id: SceneId; no: string; name: string; en: string; period: string; hours: [number, number];
  tagline: string; description: string; themeId: string; themeName: string; mode: 'light' | 'dark'; accent: string; volume: number;
  sleep?: { durationMs: number; fadeOutMs: number }; icon: 'broadcast' | 'focus' | 'moon'; motif: 'dongfanghong' | 'sputnik' | 'cassini'; promises: string[];
}
export const SCENES: SceneDef[] = [
  { id: 'morning', no: '01', name: '晨间广播', en: 'MORNING BROADCAST', period: '05:00 — 10:59', hours: [5, 11], tagline: '像东方红一号的第一声电波，把清晨调亮。', description: '日间纸本与旧金赭石，接通「晨间轨道」的真实主题电台。音量 72%，刚好听见窗外正在醒来。', themeId: 'morningOrbit', themeName: '晨间轨道', mode: 'light', accent: '#85602A', volume: 0.72, icon: 'broadcast', motif: 'dongfanghong', promises: ['日间纸本 · 旧金赭石', '音量 72%', '真实主题电台开播'] },
  { id: 'focus', no: '02', name: '深空专注', en: 'DEEP-SPACE FOCUS', period: '11:00 — 17:59', hours: [11, 18], tagline: '把世界调成静音，只留下一条稳定的信号。', description: '深空夜航与钢青结构色，接通「专注流」主题电台。音量收至 42%，适合阅读、写作与长时间专注。', themeId: 'focusFlow', themeName: '专注流', mode: 'dark', accent: '#536B78', volume: 0.42, icon: 'focus', motif: 'sputnik', promises: ['深空夜航 · 钢青', '音量 42%', '真实主题电台开播'] },
  { id: 'night', no: '03', name: '夜间谢幕', en: 'NIGHT WIND-DOWN', period: '18:00 — 04:59', hours: [18, 5], tagline: '像卡西尼号驶入最后轨道，让今晚慢慢退场。', description: '深空夜航与氧化砖红，接通「夜航」主题电台。音量 36%，并布防 30 分钟后的卡西尼式谢幕（最后 60 秒由引擎真实渐弱）。', themeId: 'nightVoyage', themeName: '夜航', mode: 'dark', accent: '#A6402D', volume: 0.36, sleep: { durationMs: 30 * 60000, fadeOutMs: 60000 }, icon: 'moon', motif: 'cassini', promises: ['深空夜航 · 氧化砖红', '音量 36%', '30 分钟后真实渐弱谢幕'] },
];
export function sceneById(id: string | null | undefined): SceneDef | undefined { return SCENES.find((s) => s.id === id); }
/** Suggested by local wall-clock only; nothing is applied without the listener choosing it. */
export function recommendedScene(date: Date = new Date()): SceneId {
  const h = date.getHours();
  if (h >= 5 && h < 11) return 'morning';
  if (h >= 11 && h < 18) return 'focus';
  return 'night';
}
export function sceneInPeriod(def: SceneDef, date: Date = new Date()): boolean {
  const h = date.getHours(); const [a, b] = def.hours;
  return a < b ? h >= a && h < b : h >= a || h < b;
}

export interface SceneRestore { theme: 'light' | 'dark' | 'system'; accent: string; volume: number }
export interface ActiveScene { id: SceneId; enteredAtMs: number; restore: SceneRestore; sleepArmed: boolean }
const LS_KEY = 'aero.scene.v1';
function load(): ActiveScene | null {
  try { const raw = localStorage.getItem(LS_KEY); if (!raw) return null; const v = JSON.parse(raw); if (sceneById(v?.id) && v?.restore && typeof v.restore.volume === 'number') return v as ActiveScene; } catch { /* ignore malformed cache */ }
  return null;
}
let current: ActiveScene | null = typeof localStorage !== 'undefined' ? load() : null;
const listeners = new Set<() => void>();
function commit(next: ActiveScene | null) {
  current = next;
  try { if (next) localStorage.setItem(LS_KEY, JSON.stringify(next)); else localStorage.removeItem(LS_KEY); } catch { /* cache optional */ }
  for (const l of listeners) l();
}
function subscribe(l: () => void) { listeners.add(l); return () => { listeners.delete(l); }; }
function snapshot() { return current; }
export function getActiveScene(): ActiveScene | null { return current; }
export function useActiveScene(): ActiveScene | null { return useSyncExternalStore(subscribe, snapshot, snapshot); }

export interface SceneResult { ok: boolean; reason?: 'no-engine' | 'no-theme-tracks' | 'busy' | 'already'; message?: string }
let busy = false;
export function sceneBusy() { return busy; }

export async function enterScene(id: SceneId): Promise<SceneResult> {
  const def = sceneById(id); const app = store.state.app;
  if (!def || !app) return { ok: false, reason: 'no-engine' };
  if (busy) return { ok: false, reason: 'busy' };
  if (current?.id === id) return { ok: false, reason: 'already', message: `「${def.name}」已经在进行中。` };
  if (!store.state.caps?.personalization) { store.toast({ kind: 'warn', title: '当前引擎没有启用个性化电台', body: '场景模式依赖真实的主题电台，离线随身引擎不提供。' }); return { ok: false, reason: 'no-engine' }; }
  busy = true;
  try {
    const previous = current;
    const restore: SceneRestore = previous ? previous.restore : { theme: app.settings.ui.theme, accent: app.settings.ui.accent, volume: app.playback.volume };
    // Starting a different scene: withdraw a sleep timer that the previous scene armed.
    if (previous?.sleepArmed) { try { await store.rpc('sleep.cancel'); } catch { /* ignore */ } if (current) commit({ ...previous, sleepArmed: false }); }
    let r: any;
    try { r = await store.rpc('personalize.themeTracks', { themeId: def.themeId, play: true, limit: 30 }); }
    catch (e) { store.reportError(e, `进入${def.name}`); return { ok: false, reason: 'no-theme-tracks', message: '主题电台没有启动，场景未生效。' }; }
    const count = Array.isArray(r?.items) ? r.items.length : 0;
    if (!count) { store.toast({ kind: 'warn', title: `「${def.name}」暂时没有可播放的曲目`, body: `主题「${def.themeName}」还没有匹配到可用音乐；你的主题、音量和当前播放都保持不变。`, duration: 4200 }); return { ok: false, reason: 'no-theme-tracks' }; }
    await store.setTheme({ mode: def.mode, accent: def.accent });
    await store.setVolume(def.volume);
    let sleepArmed = false;
    if (def.sleep) {
      try { const sl = await store.sleepCall('set', { action: 'duration', durationMs: def.sleep.durationMs, fadeOutMs: def.sleep.fadeOutMs }); sleepArmed = !!sl?.armed; } catch { sleepArmed = false; }
    }
    commit({ id, enteredAtMs: Date.now(), restore, sleepArmed });
    store.toast({ kind: 'success', title: `场景已开启 · ${def.name}`, body: `${count} 首真实主题曲目已开播；主题切到「${def.mode === 'dark' ? '深空夜航' : '日间纸本'}」，音量 ${Math.round(def.volume * 100)}%${sleepArmed ? '，谢幕定时已布防' : ''}。随时可一键退出并恢复。`, duration: 3800 });
    return { ok: true };
  } finally { busy = false; }
}

export async function exitScene(): Promise<boolean> {
  const cur = current; if (!cur || busy) return false; const def = sceneById(cur.id); if (!def) { commit(null); return false; }
  busy = true;
  try {
    if (cur.sleepArmed) { try { await store.rpc('sleep.cancel'); } catch { /* ignore */ } }
    await store.setTheme({ mode: cur.restore.theme, accent: cur.restore.accent });
    await store.setVolume(cur.restore.volume);
    commit(null);
    store.toast({ kind: 'success', title: '已退出场景，恢复原频率', body: `「${def.name}」结束：主题、强调色与音量已还原为进入前的设置${cur.sleepArmed ? '；本场景布防的谢幕定时已取消' : ''}。音乐可以继续听。`, duration: 3400 });
    return true;
  } finally { busy = false; }
}
