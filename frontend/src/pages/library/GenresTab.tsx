import { useMemo } from 'react';
import { store, useAero } from '../../lib/store';
import { cx, fmtTimeLong } from '../../lib/format';
import { Icon } from '../../components/Icon';
import { EmptyState } from '../../components/Overlays';

export function GenresTab({ onOpen }: { onOpen: (id: string, name: string) => void }) {
  const s = useAero();
  const genres = useMemo(() => {
    const m = new Map<string, { id: string; name: string; count: number; durationMs: number; tracks: number }>();
    for (const t of s.samples) for (const g of t.genres || []) { const r = m.get(g.id) || { id: g.id, name: g.name, count: 0, durationMs: 0, tracks: 0 }; r.count++; r.durationMs += t.durationMs; if (t.cover) r.tracks++; m.set(g.id, r); }
    return [...m.values()].sort((a, b) => b.count - a.count || a.name.localeCompare(b.name, 'zh-CN'));
  }, [s.samples]);
  if (!genres.length) return <EmptyState icon="layers" title="还没有流派标签" body="音频的流派标签会在这里变成一张张分类索引。没有流派标签的曲目仍可在“歌曲”里浏览。" />;
  return (
    <div className="genres-tab">
      <div className="shelf-intro"><span className="kicker">GENRE INDEX / 风格索引</span><p>根据已载入曲目的真实流派标签聚合，点击任一风格查看其中的全部曲目。</p><span className="mono">{String(genres.length).padStart(2, '0')} GENRES</span></div>
      <div className="genre-grid">
        {genres.map((g, i) => (
          <button key={g.id} className={cx('genre-tile', `genre-tone-${i % 5}`)} onClick={() => onOpen(g.id, g.name)}>
            <span className="genre-index mono">{String(i + 1).padStart(2, '0')}</span>
            <span className="genre-shape" aria-hidden="true"><i /><i /></span>
            <span className="genre-name">{g.name}</span>
            <span className="genre-meta mono">{String(g.count).padStart(2, '0')} TRACKS · {fmtTimeLong(g.durationMs)}</span>
            <span className="genre-go"><Icon name="arrowRight" size={18} /></span>
          </button>
        ))}
      </div>
      {s.stats && s.stats.tracks > s.samples.length ? <p className="tab-footnote">当前展示基于最近入库的 {s.samples.length} 首曲目聚合；搜索与曲目列表覆盖完整曲库共 {s.stats.tracks} 首。</p> : null}
    </div>
  );
}
