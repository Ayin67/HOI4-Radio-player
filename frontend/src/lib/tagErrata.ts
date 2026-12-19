// Pure diff builder for the Tag Errata Desk (Round 5 #12). Only fields the user actually
// changed are sent to the backend's tags.editPreview → tags.editApply → tags.editUndo flow.
export interface TagOriginal { title: string; artists: string[]; album?: string | null; albumArtist?: string | null; genres: string[]; year?: number | null; trackNo?: number | null; discNo?: number | null }
export interface TagDraft { title: string; artists: string; album: string; albumArtist: string; genres: string; year: string; trackNo: string; discNo: string }
export interface TagChanges { title?: string; artists?: string[]; album?: string | null; albumArtist?: string | null; genres?: string[]; year?: number | null; trackNo?: number | null; discNo?: number | null }
export const TAG_FIELD_LABELS: Record<string, string> = { title: '标题', artists: '艺术家', album: '专辑', albumArtist: '专辑艺术家', genres: '流派', year: '年份', trackNo: '曲目号', discNo: '碟号' };
export const TAG_FIELD_ORDER = ['title', 'artists', 'album', 'albumArtist', 'genres', 'year', 'trackNo', 'discNo'] as const;

export function snapshotFromTrack(t: any): TagOriginal {
  return { title: String(t?.title || ''), artists: (t?.artists || []).map((a: any) => typeof a === 'string' ? a : a?.name).filter(Boolean), album: t?.album?.name ?? (typeof t?.album === 'string' ? t.album : null), albumArtist: t?.albumArtist ?? null, genres: (t?.genres || []).map((g: any) => typeof g === 'string' ? g : g?.name).filter(Boolean), year: t?.year ?? null, trackNo: t?.trackNo ?? null, discNo: t?.discNo ?? null };
}
export function draftFromOriginal(o: TagOriginal): TagDraft {
  return { title: o.title || '', artists: (o.artists || []).join('、'), album: o.album || '', albumArtist: o.albumArtist || '', genres: (o.genres || []).join('、'), year: o.year != null ? String(o.year) : '', trackNo: o.trackNo != null ? String(o.trackNo) : '', discNo: o.discNo != null ? String(o.discNo) : '' };
}
export function splitTags(text: string): string[] {
  return [...new Set(String(text || '').split(/[,，、;；\n]+/).map((s) => s.trim()).filter(Boolean))];
}
function sameList(a: string[], b: string[]) { return a.length === b.length && a.every((v, i) => v === b[i]); }

/** Compare a draft against the real snapshot. Returns only changed fields plus human validation errors. */
export function buildTagChanges(original: TagOriginal, draft: TagDraft): { changes: TagChanges; errors: string[] } {
  const changes: TagChanges = {}; const errors: string[] = [];
  const title = draft.title.trim();
  if (!title) { if (original.title) errors.push('标题不能为空，请保留一个可识别的曲名。'); } else if (title !== original.title) changes.title = title;
  const artists = splitTags(draft.artists);
  if (!artists.length) errors.push('至少保留一位艺术家，用顿号或逗号分隔多位。'); else if (!sameList(artists, original.artists || [])) changes.artists = artists;
  const genres = splitTags(draft.genres);
  if (!sameList(genres, original.genres || [])) changes.genres = genres;
  const album = draft.album.trim(); if (album !== (original.album || '')) changes.album = album === '' ? null : album;
  const albumArtist = draft.albumArtist.trim(); if (albumArtist !== (original.albumArtist || '')) changes.albumArtist = albumArtist === '' ? null : albumArtist;
  const intField = (key: 'year' | 'trackNo' | 'discNo', label: string, raw: string, min: number) => {
    const text = raw.trim(); const before = original[key] ?? null; if (text === '') { if (before != null) (changes as any)[key] = null; return; }
    if (!/^-?\d+$/.test(text)) { errors.push(`${label}需要是整数。`); return; }
    const n = Number(text); if (!Number.isFinite(n) || n < min) { errors.push(`${label}不能小于 ${min}${key === 'year' ? '，留空可清除年份' : '，留空可清除该项'}。`); return; }
    if (before !== n) (changes as any)[key] = n;
  };
  intField('year', '年份', draft.year, 0); intField('trackNo', '曲目号', draft.trackNo, 1); intField('discNo', '碟号', draft.discNo, 1);
  return { changes, errors };
}
export function formatSnapshotValue(field: string, snapshot: Record<string, any>): string {
  const v = snapshot?.[field];
  if (v == null || v === '' || (Array.isArray(v) && !v.length)) return '未填写';
  if (Array.isArray(v)) return v.join('、');
  return String(v);
}
