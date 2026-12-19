import { useState } from 'react';
import { store, useAero } from '../../lib/store';
import { cx, fmtBytes, fmtTime, artistNames } from '../../lib/format';
import { chooseDirectory, chooseFile } from '../../lib/native';
import { Icon } from '../../components/Icon';
import { EmptyState } from '../../components/Overlays';
import type { DuplicateGroup, Track } from '../../lib/types';

interface Candidate { trackId: string; oldPath: string; newPath: string; confidence: number; reasons: string[]; fileSize: number; availability: string }

export function ToolsTab() {
  const s = useAero(); const isDevice = s.transportKind === 'device';
  const [dupes, setDupes] = useState<{ groups: DuplicateGroup[]; scannedTracks: number; tookMs: number } | null>(null); const [dupBusy, setDupBusy] = useState(false); const [dupErr, setDupErr] = useState<string | null>(null);
  const [roots, setRoots] = useState<string[]>([]); const [moved, setMoved] = useState<{ candidates: Candidate[]; unmatched: string[]; scannedFiles: number } | null>(null); const [moveBusy, setMoveBusy] = useState(false); const [moveErr, setMoveErr] = useState<string | null>(null); const [applying, setApplying] = useState(false);
  if (isDevice) return <div className="tools-tab"><EmptyState icon="shield" title="设备离线模式仅索引应用私有存储" body="浏览器/PWA 无法扫描本机任意目录，因此不提供重复文件与失联重定位工具；曲目若无法解码会在播放时如实报错。" /></div>;
  const badTracks = s.samples.filter((t) => t.availability !== 'available');
  const scanDupes = async () => { setDupBusy(true); setDupErr(null); try { const r = await store.rpc('library.findDuplicates', { refresh: true }); setDupes(r); } catch (e: any) { setDupErr(e?.message || '查找失败'); } finally { setDupBusy(false); } };
  const addSearchRoot = async () => { const p = await chooseDirectory('选择可能移动到的文件夹'); if (p && !roots.includes(p)) setRoots((r) => [...r, p]); };
  const scanMoved = async () => { setMoveBusy(true); setMoveErr(null); try { const r = await store.rpc('library.findMovedFiles', roots.length ? { searchRoots: roots } : {}); setMoved(r); } catch (e: any) { setMoveErr(e?.message || '检查失败'); } finally { setMoveBusy(false); } };
  const applyCandidates = async (items: { trackId: string; toPath: string }[]) => { if (!items.length) return; setApplying(true); try { const r = await store.rpc('library.applyRelocations', { items }); await store.refreshLibrary(); await store.loadRoots(); store.toast({ kind: 'success', title: `已重新定位 ${r.relocated} 首曲目`, body: r.skipped?.length ? `${r.skipped.length} 首被跳过：${r.skipped[0].reason}` : '曲目 ID、收藏、歌单与历史均保持不变，原文件未被移动。', duration: 4200 }); if (moved) setMoved((m) => m ? { ...m, candidates: m.candidates.filter((c) => !items.some((i) => i.trackId === c.trackId)) } : m); } catch (e) { store.reportError(e, '应用重定位'); } finally { setApplying(false); } };
  const manualRelocate = async (t: Track) => { const p = await chooseFile(`为「${t.title}」指定新的文件位置`, [{ name: '音频文件', extensions: ['mp3', 'flac', 'm4a', 'aac', 'ogg', 'opus', 'wav'] }]); if (p) await applyCandidates([{ trackId: t.id, toPath: p }]); };
  return (
    <div className="tools-tab">
      <div className="shelf-intro"><span className="kicker">CURATOR'S DESK / 整理与修复</span><p>整理工具只修改 Aero 应用数据库中的指针与关联，不会替用户删除或搬动磁盘上的任何文件。</p><span className="mono">SAFE · REVERSIBLE · READ-ONLY SOURCE</span></div>
      <div className="tools-grid">
        <section className="tool-card">
          <header className="tool-head"><span className="tool-glyph"><Icon name="layers" size={24} /></span><div><span className="kicker">DUPLICATE FINDER / 重复曲目向导</span><h3>找出同一首歌的多份拷贝</h3></div></header>
          <p className="tool-desc">按内容指纹识别完全相同的副本，也按规范化标题、歌手与时长识别同一录音的不同版本。只给出保留建议，<b>绝不自动删除文件</b>。</p>
          <div className="tool-actions"><button className="btn btn-dark" onClick={() => void scanDupes()} disabled={dupBusy}>{dupBusy ? <span className="mini-spin spin" /> : <Icon name="search" size={16} />}{dupBusy ? '正在计算指纹…' : '开始查找重复曲目'}</button>{dupes ? <span className="mono tool-result-note">SCANNED {dupes.scannedTracks} TRACKS · {Math.round(dupes.tookMs)} ms</span> : null}</div>
          {dupErr ? <div className="inline-error" role="alert"><Icon name="alert" size={16} /><span>{dupErr}</span></div> : null}
          {dupes ? dupes.groups.length === 0 ? <div className="tool-clean"><Icon name="check" size={20} /><div><b>没有发现重复录音</b><span>已检查 {dupes.scannedTracks} 首可用曲目，每一份都独一无二。</span></div></div> : <div className="dupe-groups">{dupes.groups.map((g) => <div key={g.id} className="dupe-group"><div className="dupe-head"><span className="tag red">{g.reason === 'exact_content' ? '完全相同的内容' : '同一录音 · 相似度 ' + Math.round(g.similarity * 100) + '%'}</span><span className="mono">{g.items.length} 个版本</span></div>{g.items.map((it) => { const rec = it.track.id === g.recommendedTrackId; return <div key={it.track.id} className={cx('dupe-row', rec && 'is-recommended')}><span className="dupe-mark"><Icon name={rec ? 'flag' : 'circle'} size={16} /></span><div className="dupe-info"><b>{it.track.title}{rec ? <em className="tag solid-navy">建议保留</em> : null}</b><span>{artistNames(it.track)} · {it.track.format.toUpperCase()} {it.track.bitrateKbps ? `${it.track.bitrateKbps}kbps` : ''} · {Math.round(it.track.durationMs / 1000)}s · {fmtBytes(it.track.fileSize)}</span><small className="mono">{it.track.filePath}</small></div><div className="dupe-score"><span className="mono">SCORE {Math.round(it.score)}</span><small>{it.reasons?.slice(0, 2).join(' · ')}</small></div></div>; })}</div>)}</div> : null}
        </section>
        <section className="tool-card">
          <header className="tool-head"><span className="tool-glyph gold"><Icon name="link" size={24} /></span><div><span className="kicker">RELOCATION / 失效文件修复</span><h3>把走失的曲目接回原位</h3></div></header>
          <p className="tool-desc">文件被移动或音乐目录重新挂载后，曲目会标记为失效或离线。Aero 按文件名、大小、时长与标签寻找候选，并用<b>同一个曲目 ID</b> 重新连接，保留收藏、歌单与统计。</p>
          <div className="reloc-stats"><div><b className="display">{String(s.stats?.offlineTracks || 0).padStart(2, '0')}</b><span>目录离线</span></div><div><b className="display">{String(s.stats?.missingTracks || 0).padStart(2, '0')}</b><span>文件失效</span></div><div><b className="display">{String(badTracks.length).padStart(2, '0')}</b><span>最近入库中异常</span></div></div>
          <div className="reloc-roots"><span className="field-label">可选：在哪些新文件夹里寻找？</span><div className="reloc-root-chips">{roots.map((r) => <button key={r} className="reloc-chip mono" title="点击移除" onClick={() => setRoots((x) => x.filter((y) => y !== r))}>{r} <Icon name="x" size={11} /></button>)}<button className="btn btn-sm btn-quiet" onClick={() => void addSearchRoot()}><Icon name="plus" size={14} />添加搜索目录</button></div><p className="field-hint">不添加时只检查原目录与原路径；Aero 绝不擅自全盘扫描。</p></div>
          <div className="tool-actions"><button className="btn btn-dark" onClick={() => void scanMoved()} disabled={moveBusy}>{moveBusy ? <span className="mini-spin spin" /> : <Icon name="search" size={16} />}{moveBusy ? '正在核对文件…' : '寻找失联文件'}</button>{moved ? <span className="mono tool-result-note">SCANNED {moved.scannedFiles} FILES · {moved.candidates.length} CANDIDATES</span> : null}</div>
          {moveErr ? <div className="inline-error" role="alert"><Icon name="alert" size={16} /><span>{moveErr}</span></div> : null}
          {moved ? moved.candidates.length === 0 ? <div className="tool-clean"><Icon name="check" size={20} /><div><b>{moved.unmatched.length ? '没有找到可自动重定位的候选' : '所有曲目都在原位'}</b><span>{moved.unmatched.length ? `有 ${moved.unmatched.length} 首仍未找到，可在下面手动指定新位置。` : '检查完成，没有发现走失的文件。'}</span></div></div> : <div className="moved-list">{moved.candidates.map((c) => { const t = s.samples.find((x) => x.id === c.trackId); return <div key={c.trackId + c.newPath} className="moved-row"><span className="moved-arrow"><Icon name="arrowRight" size={17} /></span><div className="moved-info"><b>{t?.title || c.trackId}<em className="tag olive">置信度 {Math.round(c.confidence * 100)}%</em></b><small className="mono old">{c.oldPath}</small><small className="mono new">{c.newPath}</small><span>{c.reasons?.join(' · ')} · {fmtBytes(c.fileSize)}</span></div><button className="btn btn-sm btn-primary" disabled={applying} onClick={() => void applyCandidates([{ trackId: c.trackId, toPath: c.newPath }])}>接回这首</button></div>; })}<button className="btn btn-sm" disabled={applying || !moved.candidates.length} onClick={() => void applyCandidates(moved.candidates.map((c) => ({ trackId: c.trackId, toPath: c.newPath })))}><Icon name="check" size={14} />应用全部 {moved.candidates.length} 项候选</button></div> : null}
          {badTracks.length ? <div className="bad-tracks"><div className="section-rule">需要手动接回的曲目 · {badTracks.length}</div>{badTracks.map((t) => <div key={t.id} className="bad-track-row"><span className="bad-track-mark"><Icon name="alert" size={15} /></span><div><b>{t.title}</b><small className="mono">{t.filePath}</small></div><button className="btn btn-sm" onClick={() => void manualRelocate(t)}>指定新位置…</button></div>)}</div> : null}
        </section>
      </div>
      <div className="tools-note"><Icon name="shield" size={17} /><p><b>原文件保护承诺：</b>Aero 的整理、去重、重定位和标签修正都只写应用数据库。即使你删除某份重复文件，也请先自行确认并在资源管理器中操作；Aero 不会替你执行删除。</p></div>
    </div>
  );
}
