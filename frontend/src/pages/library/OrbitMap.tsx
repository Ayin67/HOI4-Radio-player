// ORBIT MAP / 曲库星图 — explore real artists as a printed orbital chart (Round 5 #9).
// Hover/focus previews an artist's real albums and counts; click (or Enter) plays them.
import { useEffect, useMemo, useRef, useState } from 'react';
import { store, useAero } from '../../lib/store';
import { cx, fmtTimeLong } from '../../lib/format';
import { ORBIT_MAX_ARTISTS, ORBIT_VIEW, orbitPercent, orbitSlots, rankArtists } from '../../lib/orbit';
import { Icon } from '../../components/Icon';
import { Cover } from '../../components/Cover';
import { EmptyState } from '../../components/Overlays';
import type { Artist, Track } from '../../lib/types';

const TONE_NAMES = ['red', 'gold', 'mist', 'olive', 'steel', 'cream'];

export function OrbitMap() {
  const s = useAero();
  const ranked = useMemo(() => rankArtists(s.artists as Artist[]), [s.artists]);
  const artists = ranked.shown;
  const slots = useMemo(() => orbitSlots(artists.length), [artists.length]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const nodeRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const selected = artists.find((a) => a.id === selectedId) || artists[0] || null;
  const selectedIndex = selected ? artists.findIndex((a) => a.id === selected.id) : -1;
  useEffect(() => { if (selectedId && !artists.some((a) => a.id === selectedId)) setSelectedId(null); }, [artists, selectedId]);

  const albumsOf = (artist: Artist) => s.albums.filter((al) => (al.artists || []).some((x) => x.id === artist.id) || al.albumArtist === artist.name);
  const selectedAlbums = selected ? albumsOf(selected) : [];

  const focusNode = (i: number) => { const n = artists.length; if (!n) return; const k = (i + n) % n; setSelectedId(artists[k].id); nodeRefs.current[k]?.focus(); };
  const onNodeKey = (e: React.KeyboardEvent, i: number) => {
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') { e.preventDefault(); focusNode(i + 1); }
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') { e.preventDefault(); focusNode(i - 1); }
    else if (e.key === 'Home') { e.preventDefault(); focusNode(0); }
    else if (e.key === 'End') { e.preventDefault(); focusNode(artists.length - 1); }
  };
  const playArtist = async (artist: Artist) => {
    if (busyId) return; setBusyId(artist.id);
    try {
      const detail = await store.rpc<{ tracks: Track[] }>('library.getArtist', { artistId: artist.id });
      const ids = (detail.tracks || []).filter((t) => t.availability === 'available').map((t) => t.id);
      if (!ids.length) { store.toast({ title: `「${artist.name}」的曲目暂时都不在架上`, body: '文件可能已离线或被移动，可先到“整理与修复”重新接回。', duration: 3600 }); return; }
      await store.playIds(ids, 0);
      store.toast({ kind: 'success', title: `正在播放 · ${artist.name}`, body: `按专辑顺序播放 ${ids.length} 首真实曲目。`, duration: 2400 });
    } catch (e) { store.reportError(e, '播放艺术家'); } finally { setBusyId(null); }
  };
  const artistRadio = async (artist: Artist) => {
    if (busyId) return; setBusyId(artist.id);
    try {
      await store.rpc('radio.start', { kind: 'artist', seedId: artist.id, limit: 40, play: true });
      store.toast({ kind: 'success', title: `同频电台已启程 · ${artist.name}`, body: '本地引擎从这位艺术家的可用曲目随机编排并切到随机播放。', duration: 2800 });
    } catch (e) { store.reportError(e, '开启同频电台'); } finally { setBusyId(null); }
  };

  if (!artists.length) return <div className="orbit-tab"><EmptyState icon="satellite" title="星图上还没有轨道" body="曲库里识别到艺术家之后，他们会在这里成为一颗颗可以点击的星球。先添加音乐目录并扫描，或到“整理与修复”接回离线文件。" /></div>;
  const maxTracks = Math.max(...artists.map((a) => a.trackCount || 1), 1);
  const starPositions = Array.from({ length: 34 }, (_, i) => ({ x: (i * 197 + 43) % 960 + 20, y: (i * 113 + 29) % 520 + 18, r: i % 7 === 0 ? 1.7 : i % 3 === 0 ? 1.2 : 0.8, gold: i % 5 === 0 }));

  return (
    <div className="orbit-tab">
      <div className="shelf-intro"><span className="kicker">ORBIT MAP / 曲库星图</span><p>每一颗星球都是一位真实存在于你曲库中的艺术家，越靠外的轨道代表作品越多。把指针悬停或把焦点移上去先看档案，点击星球就按顺序开播；方向键可在轨道间漫游。</p><span className="mono">REAL ARTISTS · LOCAL ONLY</span></div>
      <div className="orbit-layout">
        <section className="orbit-chart" aria-label="曲库轨道图">
          <div className="orbit-chart-head"><span className="mono">CHART 01 / ARTIST ORBITS</span><span className="mono">{artists.length} OF {ranked.total} ARTISTS PLOTTED</span></div>
          <div className="orbit-map" style={{ aspectRatio: `${ORBIT_VIEW.w} / ${ORBIT_VIEW.h}` }}>
            <svg className="orbit-svg" viewBox={`0 0 ${ORBIT_VIEW.w} ${ORBIT_VIEW.h}`} aria-hidden="true" focusable="false">
              <defs><pattern id="orbitGrid" width="40" height="40" patternUnits="userSpaceOnUse"><path d="M40 0H0V40" fill="none" stroke="rgba(243,234,211,.07)" strokeWidth="1" /></pattern></defs>
              <rect width={ORBIT_VIEW.w} height={ORBIT_VIEW.h} fill="url(#orbitGrid)" />
              <path d={`M0 ${ORBIT_VIEW.h / 2}H${ORBIT_VIEW.w}M${ORBIT_VIEW.w / 2} 0V${ORBIT_VIEW.h}`} stroke="rgba(243,234,211,.13)" strokeWidth="1" strokeDasharray="2 8" />
              {starPositions.map((p, i) => <circle key={i} cx={p.x} cy={p.y} r={p.r} fill={p.gold ? '#D2B16B' : '#F3EAD3'} opacity={p.gold ? .8 : .42} />)}
              {slots.map((sl, i) => { const on = selectedIndex === i; return (
                <g key={i}>
                  <ellipse cx={sl.cx} cy={sl.cy} rx={sl.rx} ry={sl.ry} fill="none" stroke={on ? '#D2B16B' : 'rgba(243,234,211,.3)'} strokeWidth={on ? 2 : 1.2} strokeDasharray={on ? 'none' : `${3 + i} ${6 + i}`} />
                  <circle cx={sl.x} cy={sl.y} r={26} fill="none" stroke={on ? '#D2B16B' : 'rgba(243,234,211,.16)'} strokeWidth="1" strokeDasharray="2 5" />
                </g>
              ); })}
              <g transform={`translate(${ORBIT_VIEW.w / 2} ${ORBIT_VIEW.h / 2})`}>
                <circle r="30" fill="#171614" stroke="#D2B16B" strokeWidth="2" />
                <circle r="18" fill="#A6402D" />
                <path d="M-30 9 30-12" stroke="#F3EAD3" strokeWidth="3" />
                <circle r="42" fill="none" stroke="rgba(210,177,107,.45)" strokeWidth="1" />
              </g>
              <text x={ORBIT_VIEW.w / 2} y={ORBIT_VIEW.h / 2 + 62} textAnchor="middle" fill="#D2B16B" fontFamily="'IBM Plex Mono', monospace" fontSize="10" letterSpacing="2.4">YOUR LIBRARY</text>
            </svg>
            {artists.map((a, i) => { const sl = slots[i]; const on = selectedIndex === i; const size = 38 + Math.round(16 * ((a.trackCount || 1) / maxTracks)); return (
              <button key={a.id} ref={(el) => { nodeRefs.current[i] = el; }} type="button" className={cx('orbit-node', `tone-${TONE_NAMES[sl.tone]}`, on && 'is-selected', busyId === a.id && 'is-busy')} style={{ ...orbitPercent(sl), width: size, height: size }} aria-label={`${a.name}：${a.trackCount} 首曲目，${a.albumCount} 张专辑。按回车播放。`} aria-pressed={on} tabIndex={on ? 0 : -1} onMouseEnter={() => setSelectedId(a.id)} onFocus={() => setSelectedId(a.id)} onClick={() => void playArtist(a)} onKeyDown={(e) => onNodeKey(e, i)}>
                <span className="orbit-node-no mono">{String(i + 1).padStart(2, '0')}</span>
                <span className="orbit-node-moons" aria-hidden="true">{Array.from({ length: Math.min(4, Math.max(1, a.albumCount)) }, (_, k) => <i key={k} />)}</span>
              </button>
            ); })}
          </div>
          <div className="orbit-chart-foot mono"><span>○ 点击星球即播</span><span>← → 漫游轨道</span><span>VOL. 05</span></div>
        </section>

        <aside className="orbit-dossier" aria-label="艺术家档案预览" aria-live="polite">
          {selected ? (
            <>
              <div className="dossier-top"><span className="mono">DOSSIER / {String(selectedIndex + 1).padStart(2, '0')}</span><span className="mono">TRACKS {String(selected.trackCount).padStart(2, '0')}</span></div>
              <div className="dossier-id"><div className="dossier-cover"><Cover cover={selected.cover || selectedAlbums[0]?.cover} title={selected.name} seed={selected.id} /></div><div><h3>{selected.name}</h3><span className="mono">{selected.albumCount} ALBUMS · {selected.trackCount} TRACKS</span><p>存在于你的本地曲库。这里显示的专辑与数量全部来自真实索引。</p></div></div>
              <div className="dossier-albums"><span className="kicker">ALBUMS ON THIS ORBIT / 专辑</span>{selectedAlbums.length ? selectedAlbums.map((al) => <button key={al.id} type="button" onClick={() => store.navigate('/library?tab=albums&album=' + encodeURIComponent(al.id))}><span className="dossier-album-cover"><Cover cover={al.cover} title={al.name} seed={al.id} /></span><span><b>{al.name}</b><small>{al.year || '年份未标注'} · {al.trackCount} 首 · {fmtTimeLong(al.durationMs)}</small></span><Icon name="chevronRight" size={14} /></button>) : <p className="dossier-none">索引里没有为这位艺术家归并到专辑，仍可直接播放全部曲目。</p>}</div>
              <div className="dossier-actions"><button className="btn btn-primary" type="button" disabled={busyId === selected.id} onClick={() => void playArtist(selected)}><Icon name={busyId === selected.id ? 'clock' : 'play'} size={16} />播放 {selected.name}</button><button className="btn btn-dark" type="button" disabled={busyId === selected.id || !s.caps?.personalization} onClick={() => void artistRadio(selected)} title={s.caps?.personalization ? '本地随机电台' : '个性化未启用'}><Icon name="shuffle" size={15} />同频电台</button></div>
              <div className="dossier-foot"><button type="button" className="dossier-link" onClick={() => store.navigate('/library?tab=artists&artist=' + encodeURIComponent(selected.id))}>查看完整艺人档案 <Icon name="arrowRight" size={13} /></button></div>
            </>
          ) : null}
        </aside>
      </div>
      {ranked.rest > 0 ? <p className="tab-footnote">轨道图按曲目数展示前 {ORBIT_MAX_ARTISTS} 位艺术家（共 {ranked.total} 位）。其余艺术家可在“艺人”标签页查看，或把某位设为收藏后通过搜索直达。</p> : null}
      <div className="orbit-hint"><Icon name="info" size={14} /><span>悬停或聚焦星球：右侧档案即时预览；点击星球或按 Enter：按专辑顺序播放这位艺术家的全部可用曲目。拖拽和滚轮不会改变轨道。</span></div>
    </div>
  );
}
