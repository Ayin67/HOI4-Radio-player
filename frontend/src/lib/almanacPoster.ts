// Original constructivist weekly poster generator (Round 5 #11). Pure string SVG:
// 1200×1500 editorial sheet, three print palettes, no gradients, no blur, no external
// assets. Every number and name printed here comes from a real AlmanacEdition.
import { fmtListenLong, fmtListenShort, fmtMinutesSeconds, localDateTimeLabel, pad2, type AlmanacEdition } from './almanac.ts';

export interface AlmanacPalette {
  id: 'night' | 'press' | 'telemetry'; name: string; en: string; bg: string; ink: string; sub: string; accent: string; accentInk: string;
  gold: string; panel: string; panelInk: string; line: string; soft: string; chart: string; chartPeak: string;
}
export const ALMANAC_PALETTES: AlmanacPalette[] = [
  { id: 'night', name: '夜航蓝本', en: 'NIGHT EDITION', bg: '#0F202A', ink: '#F3EAD3', sub: '#B8C9C9', accent: '#A6402D', accentInk: '#F7F2E7', gold: '#D2B16B', panel: '#1D3442', panelInk: '#F3EAD3', line: '#3B5661', soft: '#17303C', chart: '#D2B16B', chartPeak: '#D16F56' },
  { id: 'press', name: '纸本墨印', en: 'LETTERPRESS', bg: '#F3EAD3', ink: '#211F1C', sub: '#484238', accent: '#A6402D', accentInk: '#F7F2E7', gold: '#7E5F2D', panel: '#1D3442', panelInk: '#F3EAD3', line: '#C9BBA0', soft: '#E8DFCC', chart: '#1D3442', chartPeak: '#A6402D' },
  { id: 'telemetry', name: '遥测蓝白', en: 'TELEMETRY', bg: '#DCE7EA', ink: '#1D3442', sub: '#2A4B5D', accent: '#A6402D', accentInk: '#F7F2E7', gold: '#76561D', panel: '#1D3442', panelInk: '#F3EAD3', line: '#9FB3BA', soft: '#F7F2E7', chart: '#2D4E60', chartPeak: '#A6402D' },
];
export const POSTER_W = 1200; export const POSTER_H = 1500;
const FD = "'Oswald','Arial Narrow','Noto Sans SC',sans-serif";
const FB = "'Noto Sans SC','Microsoft YaHei','PingFang SC',sans-serif";
const FM = "'IBM Plex Mono','Consolas','Courier New',monospace";

export function esc(s: unknown): string { return String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/'/g, '&apos;'); }
function clip(s: string, max: number): string { const chars = [...String(s || '')]; return chars.length > max ? chars.slice(0, max - 1).join('') + '…' : chars.join(''); }
interface Txt { x: number; y: number; s: string; size: number; fill: string; font?: string; weight?: number | string; anchor?: 'start' | 'middle' | 'end'; spacing?: number | string; opacity?: number }
function txt({ x, y, s, size, fill, font = FB, weight = 400, anchor = 'start', spacing, opacity }: Txt): string {
  return `<text x="${x}" y="${y}" fill="${fill}" font-family="${esc(font)}" font-size="${size}" font-weight="${weight}" text-anchor="${anchor}"${spacing != null ? ` letter-spacing="${spacing}"` : ''}${opacity != null ? ` opacity="${opacity}"` : ''}>${esc(s)}</text>`;
}
function rect(x: number, y: number, w: number, h: number, fill: string, extra = ''): string { return `<rect x="${x}" y="${y}" width="${w}" height="${h}" fill="${fill}"${extra}/>`; }
function line(x1: number, y1: number, x2: number, y2: number, stroke: string, width = 1, extra = ''): string { return `<line x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}" stroke="${stroke}" stroke-width="${width}"${extra}/>`; }

export function almanacFilename(ed: Pick<AlmanacEdition, 'isoYear' | 'weekNo'>, paletteId: string, ext: 'svg' | 'png'): string { return `aero-listening-almanac-${ed.isoYear}-W${pad2(ed.weekNo)}-${paletteId}.${ext}`; }
export function almanacPalette(id: string): AlmanacPalette { return ALMANAC_PALETTES.find((p) => p.id === id) || ALMANAC_PALETTES[0]; }

export function buildAlmanacSvg(ed: AlmanacEdition, palette: AlmanacPalette, generatedAtMs: number = Date.now()): string {
  const p = palette; const out: string[] = [];
  const W = POSTER_W, H = POSTER_H;
  out.push(`<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}" role="img" aria-label="${esc(`AERO 聆听周刊 第 ${ed.weekNo} 周 · ${ed.rangeLabel} · 真实聆听时长 ${fmtMinutesSeconds(ed.listenedMs)}`)}">`);
  out.push(`<title>${esc(`聆听周刊 · ${ed.weekLabel} · ${p.name}`)}</title>`);
  out.push(rect(0, 0, W, H, p.bg));

  // ---------- masthead ----------
  out.push(`<g opacity=".5">`); for (let x = 64; x <= 1136; x += 48) out.push(line(x, 104, x, 412, p.line, 1)); for (let y = 104; y <= 412; y += 44) out.push(line(64, y, 1136, y, p.line, 1)); out.push(`</g>`);
  out.push(rect(64, 55, 18, 18, p.accent));
  out.push(txt({ x: 96, y: 71, s: 'AERO MUSIC PRESS · 航迹频率', size: 16, fill: p.ink, font: FM, weight: 500, spacing: 3 }));
  out.push(txt({ x: 1136, y: 71, s: `LISTENING ALMANAC / ISSUE W-${pad2(ed.weekNo)}`, size: 15, fill: p.sub, font: FM, spacing: 2, anchor: 'end' }));
  out.push(line(64, 96, 1136, 96, p.ink, 1.5, ' opacity=".5"'));

  // ---------- title block ----------
  out.push(txt({ x: 64, y: 156, s: 'WEEKLY LISTENING EDITION · 真实聆听档案', size: 17, fill: p.gold, font: FM, weight: 500, spacing: 3 }));
  out.push(rect(64, 184, 10, 214, p.accent));
  out.push(txt({ x: 96, y: 326, s: '聆听周刊', size: 128, fill: p.ink, weight: 900, spacing: 2 }));
  out.push(txt({ x: 100, y: 374, s: 'LISTENING ALMANAC · 把一周的聆听印成一张海报', size: 24, fill: p.sub, weight: 500, spacing: 1 }));
  out.push(txt({ x: 100, y: 408, s: `${ed.isoYear} · ${ed.rangeLabel} · 本地时间 LOCAL TIME`, size: 21, fill: p.ink, font: FM, weight: 500, spacing: 2 }));
  // issue block with hard offset overprint
  out.push(rect(852, 152, 292, 268, p.gold));
  out.push(rect(842, 142, 292, 268, p.accent));
  out.push(txt({ x: 866, y: 177, s: 'WEEK NO. / 周次', size: 13.5, fill: p.accentInk, font: FM, weight: 500, spacing: 2.2 }));
  out.push(txt({ x: 858, y: 335, s: pad2(ed.weekNo), size: 186, fill: p.accentInk, font: FD, weight: 700, spacing: -2 }));
  out.push(rect(1082, 164, 24, 24, p.gold)); out.push(rect(1092, 174, 14, 14, p.accentInk));
  out.push(rect(866, 358, 34, 6, p.gold)); out.push(txt({ x: 912, y: 366, s: `YEAR ${ed.isoYear} · ${p.en}`, size: 12.5, fill: p.accentInk, font: FM, spacing: .9 }));

  // ---------- hero time on orbit + four flat KPIs ----------
  out.push(rect(74, 458, 632, 258, p.gold)); out.push(rect(64, 448, 632, 258, p.panel));
  out.push(txt({ x: 96, y: 494, s: 'TIME ON ORBIT / 本周在轨聆听', size: 17, fill: p.gold, font: FM, weight: 500, spacing: 2.8 }));
  out.push(txt({ x: 92, y: 646, s: fmtMinutesSeconds(ed.listenedMs), size: 164, fill: p.panelInk, font: FD, weight: 600, spacing: -1 }));
  out.push(rect(620, 478, 42, 42, p.accent)); out.push(rect(620, 660, 42, 5, p.gold));
  out.push(txt({ x: 96, y: 686, s: '分 : 秒 · 真实播放会话累计，不含静音与暂停', size: 17, fill: p.panelInk, weight: 500, spacing: 1, opacity: .86 }));
  const kpis: { v: string; zh: string; en: string; c: string }[] = [
    { v: String(ed.sessions), zh: '播放会话', en: 'SESSIONS', c: p.accent }, { v: String(ed.completedSessions), zh: '完整听完', en: 'COMPLETED', c: p.gold },
    { v: String(ed.uniqueTracks), zh: '在轨曲目', en: 'UNIQUE TRACKS', c: p.ink }, { v: `${ed.daysActive}/7`, zh: '有聆听的日子', en: 'ACTIVE DAYS', c: p.chart },
  ];
  const kx = 744, ky = 448, kw = 196, kh = 129;
  out.push(line(kx, ky, kx + kw * 2, ky, p.ink, 1.5, ' opacity=".55"')); out.push(line(kx, ky + kh, kx + kw * 2, ky + kh, p.line, 1)); out.push(line(kx, ky + kh * 2, kx + kw * 2, ky + kh * 2, p.ink, 1.5, ' opacity=".55"'));
  out.push(line(kx + kw, ky, kx + kw, ky + kh * 2, p.line, 1));
  kpis.forEach((k, i) => { const x = kx + (i % 2) * kw + 12, y = ky + Math.floor(i / 2) * kh; out.push(rect(x, y + 12, 26, 4, k.c)); out.push(txt({ x, y: y + 69, s: k.v, size: 60, fill: p.ink, font: FD, weight: 600, spacing: 0 })); out.push(txt({ x: x + 1, y: y + 104, s: k.zh, size: 20, fill: p.ink, weight: 600 })); out.push(txt({ x: x + 1, y: y + 123, s: k.en, size: 12, fill: p.sub, font: FM, spacing: 1.6 })); });

  // ---------- week rhythm: real seven-day bars ----------
  out.push(rect(64, 746, 14, 14, p.accent)); out.push(txt({ x: 90, y: 761, s: 'WEEK RHYTHM / 一周节律', size: 18, fill: p.ink, font: FM, weight: 500, spacing: 3 }));
  out.push(txt({ x: 696, y: 761, s: 'MON → SUN · 本地日期', size: 15, fill: p.sub, font: FM, spacing: 1.4, anchor: 'end' }));
  out.push(txt({ x: 1136, y: 761, s: 'HOUR DIAL / 24H LOCAL', size: 15, fill: p.sub, font: FM, spacing: 1.6, anchor: 'end' }));
  const baseY = 988, maxBar = 162; const maxDay = Math.max(...ed.days.map((d) => d.listenedMs), 1);
  for (const frac of [0, .5, 1]) { const gy = baseY - Math.round(maxBar * frac); out.push(line(76, gy, 690, gy, p.line, 1, ` stroke-dasharray="${frac === 0 ? '0' : '3 7'}" opacity="${frac === 0 ? .75 : .9}"`)); }
  ed.days.forEach((d, i) => {
    const cx = 112 + i * 88; const h = d.listenedMs > 0 ? Math.max(6, Math.round((d.listenedMs / maxDay) * maxBar)) : 0; const peak = ed.busiestDay === i && h > 0;
    if (h > 0) { out.push(rect(cx - 24, baseY - h, 48, h, peak ? p.chartPeak : p.chart)); out.push(rect(cx - 24, baseY - h, 48, peak ? 5 : 3, peak ? p.gold : p.bg, peak ? '' : ' opacity=".55"')); }
    out.push(txt({ x: cx, y: baseY - h - 11, s: fmtListenShort(d.listenedMs), size: 16, fill: d.listenedMs > 0 ? p.ink : p.sub, font: FM, weight: d.listenedMs > 0 ? 500 : 400, anchor: 'middle' }));
    out.push(txt({ x: cx, y: baseY + 30, s: d.weekday, size: 23, fill: peak ? p.accent : p.ink, weight: 700, anchor: 'middle' }));
    out.push(txt({ x: cx, y: baseY + 52, s: `${d.weekdayEn} ${d.dateLabel}`, size: 12.5, fill: p.sub, font: FM, spacing: .8, anchor: 'middle' }));
  });
  out.push(line(612, 1090, 612, 1392, p.line, 1));

  // ---------- hour dial: 24 local-hour radial bars from real sessions ----------
  const cx = 926, cy = 904, R = 114, r0 = 52; const maxHour = Math.max(...ed.hourlyMs, 1);
  out.push(`<circle cx="${cx}" cy="${cy}" r="${R}" fill="none" stroke="${p.line}" stroke-width="1.6"/>`);
  out.push(`<circle cx="${cx}" cy="${cy}" r="${r0}" fill="${p.soft}" stroke="${p.line}" stroke-width="1.4"/>`);
  out.push(`<circle cx="${cx}" cy="${cy}" r="${Math.round((R + r0) / 2)}" fill="none" stroke="${p.line}" stroke-width="1" stroke-dasharray="2 6" opacity=".8"/>`);
  for (let h = 0; h < 24; h++) out.push(line(cx, cy - r0, cx, cy - r0 - (h % 6 === 0 ? 8 : 4), p.sub, 1.4, ` transform="rotate(${h * 15} ${cx} ${cy})" opacity=".8"`));
  for (let h = 0; h < 24; h++) { const v = ed.hourlyMs[h]; if (!(v > 0)) continue; const len = Math.max(5, (v / maxHour) * (R - r0 - 10)); const peak = h === ed.peakHour; out.push(line(cx, cy - r0 - 2, cx, cy - r0 - 2 - len, peak ? p.chartPeak : p.chart, peak ? 9 : 7, ` transform="rotate(${h * 15} ${cx} ${cy})"`)); }
  out.push(txt({ x: cx, y: cy - R - 13, s: '00', size: 13, fill: p.sub, font: FM, anchor: 'middle' }));
  out.push(txt({ x: cx + R + 15, y: cy + 4, s: '06', size: 13, fill: p.sub, font: FM, anchor: 'middle' }));
  out.push(txt({ x: cx, y: cy + R + 24, s: '12', size: 13, fill: p.sub, font: FM, anchor: 'middle' }));
  out.push(txt({ x: cx - R - 15, y: cy + 4, s: '18', size: 13, fill: p.sub, font: FM, anchor: 'middle' }));
  out.push(txt({ x: cx, y: cy + 8, s: ed.peakHour != null ? `${pad2(ed.peakHour)}:00` : '—', size: 40, fill: p.ink, font: FD, weight: 600, anchor: 'middle' }));
  out.push(txt({ x: cx, y: cy + 27, s: ed.peakHour != null ? 'PEAK HOUR' : 'NO SIGNAL', size: 10.5, fill: p.sub, font: FM, spacing: 1.6, anchor: 'middle' }));
  out.push(txt({ x: cx, y: 1046, s: ed.peakHour != null ? '最常聆听的时段 · 本地时间' : '本周尚无聆听会话', size: 16, fill: p.sub, weight: 500, anchor: 'middle' }));

  // ---------- top artists / top tracks ----------
  out.push(rect(64, 1094, 14, 14, p.gold)); out.push(txt({ x: 90, y: 1109, s: 'FREQUENT FREQUENCIES / 常听的频率', size: 18, fill: p.ink, font: FM, weight: 500, spacing: 3 }));
  if (ed.topGenres[0]) { out.push(rect(1008, 1092, 14, 14, p.accent)); out.push(txt({ x: 1136, y: 1108, s: `主调流派 · ${clip(ed.topGenres[0].name, 14)}`, size: 19, fill: p.ink, weight: 700, anchor: 'end' })); }
  out.push(txt({ x: 64, y: 1136, s: 'TOP ARTISTS · 按真实聆听时长', size: 14, fill: p.sub, font: FM, spacing: 1.6 }));
  out.push(txt({ x: 644, y: 1136, s: 'TOP TRACKS · 按真实聆听时长', size: 14, fill: p.sub, font: FM, spacing: 1.6 }));
  if (ed.topArtists.length) {
    const maxA = Math.max(...ed.topArtists.map((a) => a.listenedMs), 1);
    ed.topArtists.slice(0, 3).forEach((a, i) => { const y = 1156 + i * 76; const ratio = Math.max(.02, a.listenedMs / maxA);
      out.push(rect(64, y, 42, 42, p.accent)); out.push(txt({ x: 85, y: y + 29, s: String(i + 1).padStart(2, '0'), size: 22, fill: p.accentInk, font: FD, weight: 600, anchor: 'middle' }));
      out.push(txt({ x: 124, y: y + 22, s: clip(a.name, 19), size: 27, fill: p.ink, weight: 700 }));
      out.push(txt({ x: 124, y: y + 44, s: `${fmtListenLong(a.listenedMs)} · ${a.sessions} 次会话`, size: 16, fill: p.sub, weight: 500 }));
      out.push(rect(124, y + 54, 420, 5, p.line)); out.push(rect(124, y + 54, Math.round(420 * ratio), 5, i === 0 ? p.accent : p.chart));
    });
  } else {
    out.push(txt({ x: 64, y: 1214, s: '本周还没有真实的聆听记录。', size: 26, fill: p.ink, weight: 700 }));
    out.push(txt({ x: 64, y: 1248, s: '按下播放，让下一期周刊出现你的频率。', size: 17, fill: p.sub }));
  }
  if (ed.topTracks.length) {
    ed.topTracks.slice(0, 3).forEach((t, i) => { const y = 1156 + i * 76;
      out.push(txt({ x: 644, y: y + 24, s: String(i + 1).padStart(2, '0'), size: 18, fill: i === 0 ? p.chartPeak : p.sub, font: FM, weight: 600 }));
      out.push(txt({ x: 690, y: y + 24, s: clip(t.title, 17), size: 27, fill: p.ink, weight: 700 }));
      out.push(txt({ x: 690, y: y + 47, s: clip(`${t.artist}${t.album ? ' · ' + t.album : ''}`, 28), size: 16, fill: p.sub, weight: 500 }));
      out.push(txt({ x: 1136, y: y + 24, s: fmtMinutesSeconds(t.listenedMs), size: 20, fill: p.ink, font: FM, weight: 500, anchor: 'end' }));
      out.push(txt({ x: 1136, y: y + 46, s: `× ${t.sessions} 会话`, size: 13.5, fill: p.sub, font: FM, anchor: 'end' }));
      out.push(line(644, y + 65, 1136, y + 65, p.line, 1));
    });
  } else {
    out.push(txt({ x: 644, y: 1214, s: '这张唱针还没有落下。', size: 26, fill: p.ink, weight: 700 }));
    out.push(txt({ x: 644, y: 1248, s: '真实播放过的曲目会按聆听时长排在这里。', size: 17, fill: p.sub }));
  }

  // ---------- footer: provenance ----------
  out.push(line(64, 1418, 1136, 1418, p.ink, 1.5, ' opacity=".5"'));
  out.push(txt({ x: 64, y: 1454, s: 'DATA SOURCE · AERO 本地播放历史 · 真实会话聚合，不含模拟数据', size: 15, fill: p.sub, font: FM, spacing: .4 }));
  out.push(txt({ x: 1136, y: 1454, s: `GENERATED ${localDateTimeLabel(generatedAtMs)}`, size: 14.5, fill: p.sub, font: FM, spacing: .6, anchor: 'end' }));
  out.push(rect(64, 1474, 64, 8, p.accent)); out.push(rect(134, 1474, 24, 8, p.gold)); out.push(rect(164, 1474, 10, 8, p.ink));
  out.push(txt({ x: 1136, y: 1483, s: `AERO MUSIC PRESS · 航迹频率 · ${p.name} · W-${pad2(ed.weekNo)}`, size: 14, fill: p.ink, font: FM, weight: 500, spacing: 1.4, anchor: 'end' }));
  out.push('</svg>');
  return out.join('');
}
