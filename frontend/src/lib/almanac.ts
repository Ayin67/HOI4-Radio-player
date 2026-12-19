// Weekly Listening Almanac — real local play_history aggregation (Round 5 #11).
// Pure functions: given real history rows and real track metadata, build one honest weekly
// edition. No sampling, no padding, no synthetic numbers: an empty week stays empty.
export const WEEKDAYS_CN = ['一', '二', '三', '四', '五', '六', '日'];
export const WEEKDAYS_EN = ['MON', 'TUE', 'WED', 'THU', 'FRI', 'SAT', 'SUN'];

export interface AlmanacTrackMeta { title: string; artists: string[]; album?: string; genres: string[] }
export interface AlmanacEntry { id?: number; trackId: string; startedAtMs: number; listenedMs: number; completed?: boolean; track?: Partial<AlmanacTrackMeta> }
export interface AlmanacDay { key: string; weekday: string; weekdayEn: string; dateLabel: string; listenedMs: number; sessions: number }
export interface AlmanacArtistRow { name: string; listenedMs: number; sessions: number }
export interface AlmanacTrackRow { trackId: string; title: string; artist: string; album?: string; listenedMs: number; sessions: number }
export interface AlmanacGenreRow { name: string; listenedMs: number; sessions: number }
export interface AlmanacEdition {
  weekStartMs: number; weekEndMs: number; weekNo: number; isoYear: number; weekLabel: string; rangeLabel: string; daysActive: number;
  sessions: number; completedSessions: number; listenedMs: number; uniqueTracks: number;
  days: AlmanacDay[]; hourlyMs: number[]; hourlySessions: number[];
  topArtists: AlmanacArtistRow[]; topTracks: AlmanacTrackRow[]; topGenres: AlmanacGenreRow[];
  peakHour: number | null; busiestDay: number | null;
}
const DAY_MS = 86400000;

/** Local Monday 00:00:00 of the week containing `ms`. */
export function startOfWeekLocal(ms: number): number {
  const d = new Date(ms); const mondayOffset = (d.getDay() + 6) % 7;
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() - mondayOffset, 0, 0, 0, 0).getTime();
}
/** Move a local timestamp by whole calendar days (DST-safe). */
export function addLocalDays(ms: number, days: number): number { const d = new Date(ms); d.setDate(d.getDate() + days); return d.getTime(); }
export function addLocalWeeks(ms: number, weeks: number): number { return addLocalDays(ms, weeks * 7); }
export function isoWeekInfo(date: Date): { year: number; week: number } {
  const d = new Date(Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()));
  const day = d.getUTCDay() || 7; d.setUTCDate(d.getUTCDate() + 4 - day);
  const yearStart = Date.UTC(d.getUTCFullYear(), 0, 1);
  return { year: d.getUTCFullYear(), week: Math.ceil(((d.getTime() - yearStart) / DAY_MS + 1) / 7) };
}
export function pad2(n: number): string { return String(n).padStart(2, '0'); }
export function localDateKey(ms: number): string { const d = new Date(ms); return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`; }
export function localDateTimeLabel(ms: number): string { const d = new Date(ms); return `${d.getFullYear()}.${pad2(d.getMonth() + 1)}.${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`; }

/** Minutes:seconds with total minutes (valid for > 59 minutes as well). */
export function fmtMinutesSeconds(ms: number): string { const total = Math.max(0, Math.floor((Number(ms) || 0) / 1000)); return `${Math.floor(total / 60)}:${pad2(total % 60)}`; }
/** Compact human duration for chart labels. */
export function fmtListenShort(ms: number): string {
  const v = Math.max(0, Number(ms) || 0); if (!v) return '0″'; const s = Math.round(v / 1000);
  if (s < 60) return `${s}″`; const m = Math.floor(s / 60), r = s % 60; if (m < 60) return r ? `${m}′${pad2(r)}″` : `${m}′`;
  const h = Math.floor(m / 60), mm = m % 60; return mm ? `${h}时${mm}分` : `${h}时`;
}
export function fmtListenLong(ms: number): string {
  const v = Math.max(0, Number(ms) || 0); if (!v) return '0 秒'; const s = Math.floor(v / 1000); const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
  if (h) return m ? `${h} 小时 ${m} 分钟` : `${h} 小时`; if (m) return r ? `${m} 分 ${r} 秒` : `${m} 分钟`; return `${r} 秒`;
}

export function metaFromTrack(t: any): AlmanacTrackMeta {
  const artists = Array.isArray(t?.artists) ? t.artists.map((a: any) => typeof a === 'string' ? a : a?.name).filter(Boolean) : typeof t?.artist === 'string' ? [t.artist] : [];
  const genres = Array.isArray(t?.genres) ? t.genres.map((g: any) => typeof g === 'string' ? g : g?.name).filter(Boolean) : [];
  return { title: String(t?.title || '未知曲目'), artists, album: t?.album?.name || (typeof t?.album === 'string' ? t.album : undefined), genres };
}

/** Build a weekly edition for the local week [weekStartMs, weekStartMs + 7 days). */
export function buildAlmanacEdition(entries: AlmanacEntry[], meta: Record<string, AlmanacTrackMeta>, weekStartMs: number, nowMs: number = Date.now()): AlmanacEdition {
  const weekEndMs = addLocalDays(weekStartMs, 7);
  const thursday = new Date(weekStartMs); thursday.setDate(thursday.getDate() + 3); thursday.setHours(12); // Thursday belongs to the ISO year of the week.
  const info = isoWeekInfo(thursday);
  const startD = new Date(weekStartMs), endD = new Date(weekEndMs - 1);
  const days: AlmanacDay[] = Array.from({ length: 7 }, (_, i) => { const dayMs = addLocalDays(weekStartMs, i); const d = new Date(dayMs); return { key: localDateKey(dayMs), weekday: WEEKDAYS_CN[i], weekdayEn: WEEKDAYS_EN[i], dateLabel: `${pad2(d.getMonth() + 1)}.${pad2(d.getDate())}`, listenedMs: 0, sessions: 0 }; });
  const hourlyMs = new Array(24).fill(0); const hourlySessions = new Array(24).fill(0);
  const artistMap = new Map<string, AlmanacArtistRow>(); const trackMap = new Map<string, AlmanacTrackRow>(); const genreMap = new Map<string, AlmanacGenreRow>();
  let sessions = 0, completedSessions = 0, listenedMs = 0; const unique = new Set<string>();
  for (const e of entries) {
    if (!e || !Number.isFinite(e.startedAtMs) || e.startedAtMs < weekStartMs || e.startedAtMs >= weekEndMs) continue;
    const ms = Math.max(0, Number(e.listenedMs) || 0);
    sessions++; listenedMs += ms; if (e.completed) completedSessions++; unique.add(e.trackId);
    const d = new Date(e.startedAtMs); const di = (d.getDay() + 6) % 7; const h = d.getHours();
    days[di].listenedMs += ms; days[di].sessions++; hourlyMs[h] += ms; hourlySessions[h]++;
    const tm = meta[e.trackId]; const fallback = e.track || {};
    const title = tm?.title || fallback.title || `曲目 ${String(e.trackId || '').slice(-4)}`;
    const artists = tm?.artists?.length ? tm.artists : (fallback.artists?.length ? fallback.artists : ['未知艺术家']);
    const genres = tm?.genres?.length ? tm.genres : (fallback.genres || []);
    const album = tm?.album || fallback.album;
    for (const name of artists) { const r = artistMap.get(name) || { name, listenedMs: 0, sessions: 0 }; r.listenedMs += ms; r.sessions++; artistMap.set(name, r); }
    const tr = trackMap.get(e.trackId) || { trackId: e.trackId, title, artist: artists.join(' / '), album, listenedMs: 0, sessions: 0 };
    tr.listenedMs += ms; tr.sessions++; trackMap.set(e.trackId, tr);
    for (const name of genres) { const r = genreMap.get(name) || { name, listenedMs: 0, sessions: 0 }; r.listenedMs += ms; r.sessions++; genreMap.set(name, r); }
  }
  const byMsThen = <T extends { listenedMs: number; sessions: number }>(a: T, b: T) => b.listenedMs - a.listenedMs || b.sessions - a.sessions;
  const topArtists = [...artistMap.values()].sort((a, b) => byMsThen(a, b) || a.name.localeCompare(b.name, 'zh-CN')).slice(0, 4);
  const topTracks = [...trackMap.values()].sort((a, b) => byMsThen(a, b) || a.title.localeCompare(b.title, 'zh-CN')).slice(0, 4);
  const topGenres = [...genreMap.values()].sort((a, b) => byMsThen(a, b) || a.name.localeCompare(b.name, 'zh-CN')).slice(0, 3);
  let peakHour: number | null = null; for (let h = 0; h < 24; h++) if (hourlySessions[h] > 0 && (peakHour == null || hourlyMs[h] > hourlyMs[peakHour] || (hourlyMs[h] === hourlyMs[peakHour] && hourlySessions[h] > hourlySessions[peakHour]))) peakHour = h;
  let busiestDay: number | null = null; days.forEach((d, i) => { if (d.sessions > 0 && (busiestDay == null || d.listenedMs > days[busiestDay].listenedMs)) busiestDay = i; });
  return {
    weekStartMs, weekEndMs, weekNo: info.week, isoYear: info.year, weekLabel: `第 ${pad2(info.week)} 周`, rangeLabel: `${pad2(startD.getMonth() + 1)}.${pad2(startD.getDate())} — ${pad2(endD.getMonth() + 1)}.${pad2(endD.getDate())}`, daysActive: days.filter((d) => d.sessions > 0).length,
    sessions, completedSessions, listenedMs, uniqueTracks: unique.size, days, hourlyMs, hourlySessions, topArtists, topTracks, topGenres, peakHour, busiestDay,
  };
}
