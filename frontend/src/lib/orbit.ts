// Layout mathematics for the Library Orbit Map (Round 5 #9). Pure and deterministic.
export const ORBIT_MAX_ARTISTS = 8;
export const ORBIT_VIEW = { w: 1000, h: 560 } as const;
export interface OrbitSlot { index: number; cx: number; cy: number; rx: number; ry: number; angleDeg: number; x: number; y: number; tone: number }

const TONES = 6;
// Angles chosen so neighbouring orbits never stack their planets on the same radial line.
const ANGLES = [205, -25, 140, 50, -130, 95, -60, 15];

/** Slots for up to eight artists, ordered from innermost orbit outward. */
export function orbitSlots(count: number): OrbitSlot[] {
  const n = Math.max(0, Math.min(ORBIT_MAX_ARTISTS, count));
  const out: OrbitSlot[] = [];
  for (let i = 0; i < n; i++) {
    // Outer rx was 480: the angle-15° planet landed at x=963.7/1000, so on a
    // 390/360 px phone its 36 px button (plus hover ring) was clipped by the
    // map's overflow:hidden edge. rx=426 keeps every planet (and its hover
    // halo) fully inside the chart at 360 px while preserving the orbit rhythm.
    const rx = n <= 1 ? 300 : 152 + (i * (426 - 152)) / Math.max(1, Math.min(n, ORBIT_MAX_ARTISTS) - 1);
    const ry = n <= 1 ? 168 : 78 + (i * (224 - 78)) / Math.max(1, Math.min(n, ORBIT_MAX_ARTISTS) - 1);
    const cx = ORBIT_VIEW.w / 2; const cy = ORBIT_VIEW.h / 2;
    const angleDeg = ANGLES[i % ANGLES.length];
    const rad = (angleDeg * Math.PI) / 180;
    out.push({ index: i, cx, cy, rx, ry, angleDeg, x: cx + rx * Math.cos(rad), y: cy + ry * Math.sin(rad), tone: i % TONES });
  }
  return out;
}

/** Rank real artists for the map: most-represented first, then album count, then a stable locale name. */
export function rankArtists<T extends { id: string; name: string; trackCount: number; albumCount: number }>(artists: T[], limit = ORBIT_MAX_ARTISTS): { shown: T[]; rest: number; total: number } {
  const sorted = [...artists].sort((a, b) => (b.trackCount || 0) - (a.trackCount || 0) || (b.albumCount || 0) - (a.albumCount || 0) || a.name.localeCompare(b.name, 'zh-CN'));
  return { shown: sorted.slice(0, limit), rest: Math.max(0, sorted.length - limit), total: artists.length };
}

/** Convert a viewBox point into CSS percentages for the HTML button overlay. */
export function orbitPercent(slot: Pick<OrbitSlot, 'x' | 'y'>): { left: string; top: string } {
  return { left: `${(slot.x / ORBIT_VIEW.w) * 100}%`, top: `${(slot.y / ORBIT_VIEW.h) * 100}%` };
}
