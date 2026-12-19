// LISTENING ALMANAC / 聆听周刊 — weekly real-history poster studio (Round 5 #11).
// Data: Aero's real local play_history through history.list + real track metadata.
// Exports: self-contained SVG and a 2400×3000 PNG rasterised in the renderer.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { store, useAero } from '../lib/store';
import { cx, fmtTimeLong } from '../lib/format';
import { downloadBlob, downloadText } from '../lib/native';
import { addLocalWeeks, buildAlmanacEdition, fmtListenLong, fmtMinutesSeconds, localDateTimeLabel, metaFromTrack, startOfWeekLocal, type AlmanacEdition, type AlmanacEntry, type AlmanacTrackMeta } from '../lib/almanac';
import { ALMANAC_PALETTES, POSTER_H, POSTER_W, almanacFilename, almanacPalette, buildAlmanacSvg } from '../lib/almanacPoster';
import { Icon } from '../components/Icon';
import { EmptyState, Spinner } from '../components/Overlays';
import oswald600 from '@fontsource/oswald/files/oswald-latin-600-normal.woff2?inline';
import oswald700 from '@fontsource/oswald/files/oswald-latin-700-normal.woff2?inline';
import mono400 from '@fontsource/ibm-plex-mono/files/ibm-plex-mono-latin-400-normal.woff2?inline';
import mono500 from '@fontsource/ibm-plex-mono/files/ibm-plex-mono-latin-500-normal.woff2?inline';

const LS_PALETTE = 'aero.almanac.palette.v1';
/** Embed the Latin display fonts so the exported vector file and the rasterised PNG keep their condensed editorial voice offline. CJK glyphs fall back to the system's Chinese font. */
function embedPosterFonts(svg: string): string {
  const style = `<style>@font-face{font-family:'Oswald';font-style:normal;font-weight:600;src:url(${oswald600}) format('woff2');}@font-face{font-family:'Oswald';font-style:normal;font-weight:700;src:url(${oswald700}) format('woff2');}@font-face{font-family:'IBM Plex Mono';font-style:normal;font-weight:400;src:url(${mono400}) format('woff2');}@font-face{font-family:'IBM Plex Mono';font-style:normal;font-weight:500;src:url(${mono500}) format('woff2');}</style>`;
  return svg.replace(/(<svg[^>]*>)/, `$1${style}`);
}
async function posterToPngBlob(svg: string, width: number, height: number, scale: number): Promise<Blob> {
  try { await (document as any).fonts?.ready; } catch { /* optional */ }
  const url = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml;charset=utf-8' }));
  try {
    const img = new Image(); img.decoding = 'async';
    await new Promise<void>((resolve, reject) => { img.onload = () => resolve(); img.onerror = () => reject(new Error('矢量海报栅格化失败')); img.src = url; });
    const canvas = document.createElement('canvas'); canvas.width = width * scale; canvas.height = height * scale;
    const ctx = canvas.getContext('2d'); if (!ctx) throw new Error('当前环境不支持 Canvas 2D');
    ctx.fillStyle = '#ffffff'; ctx.fillRect(0, 0, canvas.width, canvas.height); ctx.imageSmoothingEnabled = true; ctx.imageSmoothingQuality = 'high'; ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
    const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'));
    if (!blob) throw new Error('PNG 编码失败'); return blob;
  } finally { URL.revokeObjectURL(url); }
}

export function ArchivePage() {
  const s = useAero(); const isDevice = s.transportKind === 'device';
  const [entries, setEntries] = useState<AlmanacEntry[] | null>(null); const [meta, setMeta] = useState<Record<string, AlmanacTrackMeta>>({});
  const [loading, setLoading] = useState(false); const [error, setError] = useState<string | null>(null); const [historyTotal, setHistoryTotal] = useState(0);
  const [offset, setOffset] = useState(0); const [genAt, setGenAt] = useState(() => Date.now()); const [exporting, setExporting] = useState<'svg' | 'png' | null>(null);
  const [paletteId, setPaletteId] = useState<string>(() => { try { const v = localStorage.getItem(LS_PALETTE); return v && ALMANAC_PALETTES.some((p) => p.id === v) ? v : 'night'; } catch { return 'night'; } });
  const samplesRef = useRef(s.samples); samplesRef.current = s.samples; const favoritesRef = useRef(s.favorites); favoritesRef.current = s.favorites;
  const mounted = useRef(true); useEffect(() => () => { mounted.current = false; }, []);
  const nowRef = useRef(Date.now());
  const weekStartMs = useMemo(() => addLocalWeeks(startOfWeekLocal(nowRef.current), offset), [offset]);
  const palette = almanacPalette(paletteId);

  const load = useCallback(async () => {
    setLoading(true); setError(null);
    try {
      let all: any[] = []; let off = 0; let total = 0;
      for (let page = 0; page < 10; page++) {
        const r = await store.rpc<any>('history.list', { offset: off, limit: 1000 }); const items = r?.items || []; total = r?.total || all.length + items.length;
        all = all.concat(items); if (!items.length || all.length >= total) break; off += items.length;
      }
      const map: Record<string, AlmanacTrackMeta> = {};
      for (const t of [...samplesRef.current, ...favoritesRef.current]) if (t?.id) map[t.id] = metaFromTrack(t);
      for (const e of all) if (e.track && !map[e.trackId]) map[e.trackId] = metaFromTrack(e.track);
      const missing = [...new Set(all.filter((e) => !map[e.trackId]).map((e) => e.trackId))].slice(0, 160);
      await Promise.all(missing.map(async (id) => { try { const t = await store.rpc<any>('library.getTrack', { trackId: id }); if (t) map[id] = metaFromTrack(t); } catch { /* history may reference a removed track: keep honest fallback title */ } }));
      if (!mounted.current) return;
      setMeta(map); setHistoryTotal(total); setGenAt(Date.now());
      setEntries(all.map((e) => ({ id: e.id, trackId: e.trackId, startedAtMs: e.startedAtMs, listenedMs: e.listenedMs, completed: !!e.completed, track: e.track ? map[e.trackId] : undefined })));
    } catch (e: any) { if (mounted.current) { setError(String(e?.message || e || '读取播放历史失败')); setEntries([]); } }
    finally { if (mounted.current) setLoading(false); }
  }, []);
  useEffect(() => { document.title = '聆听周刊 · AERO / 航迹频率'; void load(); }, [load]);
  useEffect(() => { try { localStorage.setItem(LS_PALETTE, paletteId); } catch { /* optional */ } }, [paletteId]);

  const edition: AlmanacEdition | null = useMemo(() => entries ? buildAlmanacEdition(entries, meta, weekStartMs, genAt) : null, [entries, meta, weekStartMs, genAt]);
  const rawSvg = useMemo(() => edition ? buildAlmanacSvg(edition, palette, genAt) : '', [edition, palette, genAt]);
  const svg = useMemo(() => rawSvg ? embedPosterFonts(rawSvg) : '', [rawSvg]);
  const baseName = edition ? almanacFilename(edition, palette.id, 'svg').replace(/\.svg$/, '') : 'aero-listening-almanac';

  const exportSvg = () => { if (!edition || !svg) return; downloadText(`${baseName}.svg`, svg, 'image/svg+xml;charset=utf-8'); store.toast({ kind: 'success', title: 'SVG 海报已导出', body: `${edition.isoYear} 年第 ${edition.weekNo} 周 · ${palette.name} · 内嵌 Oswald 与 IBM Plex Mono 字体。`, duration: 3000 }); };
  const exportPng = async () => {
    if (!edition || !svg || exporting) return; setExporting('png');
    try { const blob = await posterToPngBlob(svg, POSTER_W, POSTER_H, 2); downloadBlob(`${baseName}.png`, blob); store.toast({ kind: 'success', title: '高清 PNG 海报已导出', body: `2400 × 3000 px · ${palette.name} · ${(blob.size / 1024 / 1024).toFixed(2)} MB，可直接分享或打印。`, duration: 3600 }); }
    catch (e: any) { store.toast({ kind: 'error', title: 'PNG 导出失败', body: `${String(e?.message || e)}。可以先导出 SVG 矢量版，它同样保留全部真实数据。`, duration: 5200 }); }
    finally { setExporting(null); }
  };

  if (isDevice) return <div className="page archive-page"><EmptyState icon="history" title="聆听周刊由桌面完整引擎排印" body="随身离线版只在本机保存有限的播放统计，不提供周刊海报。桌面版会从真实播放历史里，按本地时区每周为你排一期特刊。" /></div>;
  const loadingFirst = !edition && loading;
  return (
    <div className="page archive-page">
      <header className="archive-hero">
        <div className="archive-hero-copy"><div className="kicker">AERO LISTENING ALMANAC / 聆听周刊 <span className="mono">· DATA AS A WEEKLY EDITION</span></div><h1>把一周的聆听，<br className="archive-title-br" /><span>排成一期特刊。</span></h1><p>每一期只使用 Aero 在本机真实记录的播放历史：听了多久、哪一天最晚睡、哪首歌反复回放。没有模拟数据，也不会把安静的一周写成热闹的版面。</p></div>
        <div className="archive-hero-deco" aria-hidden="true"><span className="display">{String(edition?.weekNo ?? 0).padStart(2, '0')}</span><span className="mono">WEEK<br />IN PRINT</span><i /><i /><i /></div>
      </header>

      <div className="almanac-toolbar">
        <div className="almanac-week-nav" role="group" aria-label="选择周刊周次">
          <button type="button" className="almanac-week-step" onClick={() => setOffset((v) => v - 1)} disabled={offset <= -104} aria-label="上一周"><Icon name="chevronLeft" size={17} /></button>
          <div className="almanac-week-label"><span className="kicker">EDITION / 本期</span><b>{edition ? `${edition.isoYear} 年 · ${edition.weekLabel}` : '读取中…'}</b><small className="mono">{edition?.rangeLabel || '—'} · 周一至周日（本地时间）</small></div>
          <button type="button" className="almanac-week-step" onClick={() => setOffset((v) => Math.min(0, v + 1))} disabled={offset >= 0} aria-label="下一周"><Icon name="chevronRight" size={17} /></button>
          {offset !== 0 ? <button type="button" className="btn btn-sm btn-quiet" onClick={() => setOffset(0)}>回到本周</button> : null}
        </div>
        <div className="almanac-palettes" role="radiogroup" aria-label="海报配色">
          <span className="kicker">INK / 印刷配色</span>
          {ALMANAC_PALETTES.map((p) => <button key={p.id} type="button" role="radio" aria-checked={p.id === palette.id} className={cx('almanac-palette', p.id === palette.id && 'is-active')} onClick={() => setPaletteId(p.id)}><span className="almanac-swatch" aria-hidden="true"><i style={{ background: p.bg }} /><i style={{ background: p.accent }} /><i style={{ background: p.gold }} /><i style={{ background: p.ink }} /></span><span><b>{p.name}</b><small className="mono">{p.en}</small></span></button>)}
        </div>
        <div className="almanac-exports">
          <button type="button" className="btn btn-sm" onClick={() => void load()} disabled={loading} title="重新读取本机真实播放历史"><Icon name={loading ? 'clock' : 'refresh'} size={14} />{loading ? '读取中…' : '刷新数据'}</button>
          <button type="button" className="btn btn-sm btn-dark" onClick={exportSvg} disabled={!edition || loadingFirst}><Icon name="download" size={14} />导出 SVG</button>
          <button type="button" className="btn btn-primary" onClick={() => void exportPng()} disabled={!edition || loadingFirst || exporting === 'png'}><Icon name={exporting === 'png' ? 'clock' : 'download'} size={15} />{exporting === 'png' ? '正在栅格化…' : '导出高清 PNG'}</button>
        </div>
      </div>

      {error ? <div className="almanac-error" role="alert"><Icon name="alert" size={18} /><div><b>播放历史没有读到</b><p>{error}</p></div><button type="button" className="btn btn-sm btn-dark" onClick={() => void load()}>重试</button></div> : null}

      <div className="almanac-layout">
        <section className="almanac-poster-wrap" aria-label="聆听周刊海报预览">
          <div className="almanac-poster-frame">
            {loadingFirst ? <div className="almanac-loading"><Spinner label="正在读取真实播放历史并排印周刊…" /></div> : svg ? <div className="almanac-poster" data-palette={palette.id} data-week={edition?.weekNo} dangerouslySetInnerHTML={{ __html: svg }} /> : null}
          </div>
          <p className="almanac-print-note mono"><span>VECTOR 1200 × 1500</span><span>PNG 2400 × 3000 · 2×</span><span>{edition ? `W-${String(edition.isoYear).slice(-2)}-${String(edition.weekNo).padStart(2, '0')}` : '—'}</span></p>
        </section>

        <aside className="almanac-facts">
          <div className="almanac-facts-head"><span className="kicker">ISSUE FACT CHECK / 本期数据核对</span><h2>{edition ? `${edition.weekLabel} · ${edition.rangeLabel}` : '读取中…'}</h2></div>
          {edition ? (
            <>
              <div className="almanac-fact-hero"><span className="mono">TIME ON ORBIT</span><b className="display">{fmtMinutesSeconds(edition.listenedMs)}</b><small>分 : 秒 · 等于 {fmtListenLong(edition.listenedMs)}</small></div>
              <dl className="almanac-facts-grid">
                <div><dt>播放会话</dt><dd className="display">{edition.sessions}<small>次</small></dd></div><div><dt>完整听完</dt><dd className="display">{edition.completedSessions}<small>次</small></dd></div>
                <div><dt>在轨曲目</dt><dd className="display">{edition.uniqueTracks}<small>首</small></dd></div><div><dt>有聆听的日子</dt><dd className="display">{edition.daysActive}<small>/ 7 天</small></dd></div>
              </dl>
              <div className="almanac-fact-list">
                <div><span>最投入的一天</span><b>{edition.busiestDay != null ? `星期${edition.days[edition.busiestDay].weekday} · ${edition.days[edition.busiestDay].dateLabel}` : '本周尚无记录'}</b></div>
                <div><span>最常聆听的时段</span><b>{edition.peakHour != null ? `${String(edition.peakHour).padStart(2, '0')}:00 — ${String((edition.peakHour + 1) % 24).padStart(2, '0')}:00` : '本周尚无记录'}</b></div>
                <div><span>最常听的艺术家</span><b>{edition.topArtists[0]?.name || '本周尚无记录'}</b></div>
                <div><span>主调流派</span><b>{edition.topGenres[0]?.name || '本周尚无流派记录'}</b></div>
              </div>
              {edition.sessions === 0 ? <div className="almanac-quiet"><Icon name="moon" size={16} /><p><b>安静的一周也是真实的一周。</b>这个周次没有播放会话，所以海报如实保留零值与空白，不借用其他周的数据。可以切回本周，或现在播放一首歌再刷新。</p></div> : null}
              <div className="almanac-source"><Icon name="shield" size={15} /><p>数据源：<code>history.list</code> 本机应用数据库，共读取 <b>{historyTotal}</b> 条历史会话；本期按本地时区周一 00:00 至下周一 00:00 过滤。海报生成于 {localDateTimeLabel(genAt)}，静音与暂停时间不计入聆听时长。</p></div>
              <div className="almanac-palette-note"><span className="almanac-note-swatch" style={{ background: palette.bg, color: palette.ink }}>Aa</span><p><b>{palette.name}</b> · {palette.en}。三种配色只改变印刷油墨，不改变任何数据；切换后可直接重新导出 SVG 或 2× PNG。</p></div>
            </>
          ) : <div className="almanac-facts-loading"><Spinner label="核对真实历史…" /></div>}
          <button type="button" className="almanac-radio-link" onClick={() => store.navigate('/radio')}><span><b>想看累计聆听公报？</b><small>轨道电台页底部保留第 4 轮的累计海报与导出。</small></span><Icon name="arrowRight" size={16} /></button>
        </aside>
      </div>
    </div>
  );
}
