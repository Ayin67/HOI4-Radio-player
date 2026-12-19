import { useCallback, useEffect, useMemo, useState } from 'react';
import { store, useAero } from '../../lib/store';
import { cx, fmtBytes, fmtDate, fmtTimeLong, uid } from '../../lib/format';
import { downloadText } from '../../lib/native';
import { Icon } from '../../components/Icon';
import { ActionMenu } from '../../components/Menu';
import { EmptyState, Modal, Spinner } from '../../components/Overlays';
import { PlaylistPicker } from '../../components/PlaylistPicker';
import { DetailRow } from './AlbumsTab';
import type { Playlist, PlaylistDetail, Track } from '../../lib/types';

export function PlaylistsTab({ playlistId, onOpen, onBack }: { playlistId?: string | null; onOpen: (id: string) => void; onBack: () => void }) {
  const s = useAero(); const [importOpen, setImportOpen] = useState(false); const [busy, setBusy] = useState(false);
  const create = async () => { const name = await store.prompt({ title: '新建歌单', label: '给这本册子起个名字', placeholder: '例如：深夜通勤', confirmLabel: '创建歌单' }); if (name) await store.createPlaylist(name); };
  if (playlistId) return <PlaylistDetailView playlistId={playlistId} onBack={onBack} />;
  const tones = ['red', 'navy', 'gold', 'olive', 'steel', 'ink'];
  return (
    <div className="playlists-tab">
      <div className="playlists-head"><div><span className="kicker">PRIVATE PRESSINGS / 私人歌单</span><p>把曲目按心情、路线或时刻重新装订。歌单只记录曲目引用，不改动、不复制音频文件。</p></div><div className="playlists-actions"><button className="btn btn-sm" onClick={() => setImportOpen(true)}><Icon name="upload" size={15} />导入歌单</button><button className="btn btn-primary btn-sm" onClick={() => void create()}><Icon name="plus" size={15} />新建歌单</button></div></div>
      {!s.playlists.length ? <EmptyState icon="playlist" title="还没有私人歌单" body="把喜欢的歌收进一个小册子：通勤路上、深夜写作、周末厨房，随你命名。" action={<><button className="btn btn-primary" onClick={() => void create()}><Icon name="plus" size={16} />新建第一个歌单</button><button className="btn" onClick={() => setImportOpen(true)}>导入 M3U8 / JSON</button></>} /> : (
        <div className="playlist-grid">
          {s.playlists.map((p, i) => <article key={p.id} className={cx('playlist-card', `pl-tone-${tones[i % tones.length]}`)}>
            <button className="playlist-main" onClick={() => onOpen(p.id)} aria-label={`打开歌单 ${p.name}`}>
              <div className="pl-art" aria-hidden="true"><span className="pl-art-no display">{String(i + 1).padStart(2, '0')}</span><span className="pl-art-type display">MIXTAPE</span><span className="pl-art-lines"><i /><i /><i /><i /></span><span className="pl-art-circle" /></div>
              <div className="pl-info"><h3>{p.name}</h3><p>{p.description || '私人歌单 · 由你编排'}</p><div className="pl-meta mono"><span>{p.trackCount} 首</span><i>·</i><span>{fmtTimeLong(p.durationMs)}</span><i>·</i><span>更新于 {fmtDate(p.updatedAtMs)}</span></div></div>
            </button>
            <div className="pl-card-actions"><button className="pl-play" aria-label={`播放歌单 ${p.name}`} onClick={async () => { try { const d = await store.rpc('playlist.get', { playlistId: p.id }); const ids = (d.items || []).map((x: any) => x.track).filter((t: Track | undefined) => t && t.availability === 'available').map((t: Track) => t.id); if (ids.length) await store.playIds(ids, 0); else store.toast({ title: '这个歌单里还没有可播放的曲目' }); } catch (e) { store.reportError(e); } }}><Icon name="play" size={19} /></button><ActionMenu label={`${p.name} 的歌单操作`} items={[{ label: '打开歌单', icon: 'playlist', onSelect: () => onOpen(p.id) }, { label: '重命名', icon: 'edit', onSelect: async () => { const n = await store.prompt({ title: '重命名歌单', label: '新的名字', initial: p.name, confirmLabel: '保存名称' }); if (n && n !== p.name) await store.renamePlaylist(p.id, n); } }, { divider: true }, { label: '删除歌单', icon: 'trash', danger: true, onSelect: () => void store.deletePlaylist(p.id, p.name) }]} /></div>
          </article>)}
          <button className="playlist-new-tile" onClick={() => void create()}><span className="pl-new-plus"><Icon name="plus" size={24} /></span><b>新建歌单</b><small className="mono">NEW MIXTAPE</small></button>
        </div>
      )}
      {importOpen ? <ImportPlaylistModal onClose={() => setImportOpen(false)} onImported={(id) => { setImportOpen(false); onOpen(id); }} /> : null}
    </div>
  );
}

function PlaylistDetailView({ playlistId, onBack }: { playlistId: string; onBack: () => void }) {
  const s = useAero(); const [detail, setDetail] = useState<PlaylistDetail | null>(null); const [error, setError] = useState<any>(null); const [pick, setPick] = useState<Track[] | null>(null); const [busy, setBusy] = useState(false);
  const load = useCallback(async () => { try { const r = await store.rpc('playlist.get', { playlistId }); setDetail(r); setError(null); } catch (e) { setError(e); } }, [playlistId]);
  useEffect(() => { setDetail(null); void load(); }, [load]);
  if (error) return <EmptyState icon="alert" title="没有找到这个歌单" body="它可能已被删除。" action={<button className="btn btn-sm" onClick={onBack}>返回歌单列表</button>} />;
  if (!detail) return <div className="detail-loading"><Spinner label="正在翻开歌单…" /></div>;
  const p = detail.playlist; const tracks = detail.items.map((i) => i.track).filter(Boolean) as Track[]; const available = tracks.filter((t) => t.availability === 'available'); const ids = available.map((t) => t.id);
  const changed = async (fn: () => Promise<any>) => { setBusy(true); try { const r = await fn(); if (r) { await load(); await store.refreshLibrary(); if (['playlist.removeItem', 'playlist.moveItem'].includes(fn.name)) { /* store rebuilds on rename only; search index keeps stale ids handled at next rebuild */ } } } catch (e) { store.reportError(e, '修改歌单'); } finally { setBusy(false); } };
  const removeAt = (pos: number) => changed(async () => { const r = await store.rpc('playlist.removeItem', { playlistId, position: pos }); await store.refreshLibrary(); return r; });
  const movePos = async (from: number, to: number) => { if (to < 0 || to >= detail.items.length) return; await changed(async () => store.rpc('playlist.moveItem', { playlistId, from, to })); };
  const rename = async () => { const n = await store.prompt({ title: '重命名歌单', label: '新的名字', initial: p.name, confirmLabel: '保存名称' }); if (n && n !== p.name) { await store.renamePlaylist(p.id, n); await load(); } };
  const remove = async () => { const ok = await store.deletePlaylist(p.id, p.name); if (ok) onBack(); };
  const exportAs = async (format: 'm3u8' | 'json') => { try { const r = await store.rpc('playlist.export', { playlistId, format }); downloadText(r.filename, r.content, r.mime || (format === 'json' ? 'application/json' : 'audio/x-mpegurl')); store.toast({ kind: 'success', title: `已导出 ${r.filename}`, body: `${r.trackCount} 首 · ${fmtBytes(r.content.length)} · 标准 ${format === 'm3u8' ? 'M3U8 路径清单' : 'AERO JSON'}`, duration: 3200 }); } catch (e) { store.reportError(e, '导出歌单'); } };
  const playingId = s.app?.playback.status === 'playing' && !s.app?.playback.remote ? s.app?.playback.trackId : null;
  return (
    <div className="playlist-detail">
      <button className="detail-back" onClick={onBack}><Icon name="chevronLeft" size={17} />私人歌单 <span className="mono">/ MIXTAPE</span></button>
      <section className="playlist-hero">
        <div className="pl-hero-art" aria-hidden="true"><span className="display">MIX</span><span className="display">TAPE</span><i className="pl-hero-circle" /><span className="mono">AERO PRIVATE PRESS · {p.id.slice(-4).toUpperCase()}</span></div>
        <div className="pl-hero-copy"><div className="kicker">PLAYLIST / 私人歌单</div><h1>{p.name}</h1><p>{p.description || '由你亲手编排的聆听路线。'}</p><div className="pl-hero-meta mono"><span>{p.trackCount} 首曲目</span><span>·</span><span>{fmtTimeLong(p.durationMs)}</span><span>·</span><span>创建于 {fmtDate(p.createdAtMs)}</span></div><div className="detail-actions"><button className="btn btn-primary btn-lg" disabled={!ids.length || busy} onClick={() => void store.playIds(ids, 0)}><Icon name="play" size={18} />播放歌单</button><button className="btn btn-lg" disabled={!ids.length || busy} onClick={() => void store.addToQueue(ids)}><Icon name="queue" size={17} />稍后播放</button><ActionMenu buttonClass="btn btn-lg btn-icon" label="更多歌单操作" items={[{ label: '重命名歌单', icon: 'edit', onSelect: () => void rename() }, { label: '导出为 M3U8 清单', icon: 'download', onSelect: () => void exportAs('m3u8') }, { label: '导出为 Aero JSON', icon: 'download', onSelect: () => void exportAs('json') }, { divider: true }, { label: '删除歌单', icon: 'trash', danger: true, onSelect: () => void remove() }]} /></div><div className="pl-export-inline"><button className="btn btn-sm btn-quiet" onClick={() => void exportAs('m3u8')}><Icon name="download" size={14} />导出 M3U8</button><button className="btn btn-sm btn-quiet" onClick={() => void exportAs('json')}><Icon name="download" size={14} />导出 JSON</button></div></div>
      </section>
      {!tracks.length ? <EmptyState icon="playlist" title="这本册子还没有曲目" body="去曲库挑几首喜欢的歌：点曲目右侧的“…”→“添加到歌单”。" action={<button className="btn btn-dark" onClick={() => store.navigate('/library?tab=tracks')}>去曲库选歌</button>} /> : (
        <section className="detail-tracklist"><div className="detail-list-head"><span className="kicker">TRACK LIST / 歌单曲目</span><span className="mono">{String(tracks.length).padStart(2, '0')} CUTS · 可上下移动顺序</span></div>
          {detail.items.map((it, pos) => { const t = it.track; if (!t) return null; return <DetailRow key={`${it.trackId}-${pos}`} t={t} index={pos} playing={playingId === t.id} onPlay={() => { if (t.availability !== 'available') { store.toast({ title: '这个音频文件暂时不可用', body: '可前往“整理与修复”重新定位。' }); return; } const ix = ids.indexOf(t.id); if (ix >= 0) void store.playIds(ids, ix); }} onFav={async () => { const fav = await store.toggleFavorite(t.id); if (fav != null) setDetail((d) => d ? { ...d, items: d.items.map((x) => x.trackId === t.id ? { ...x, track: x.track ? { ...x.track, favorite: fav } : x.track } : x) } : d); }} onPick={() => setPick([t])} disabledQueue={!!s.app?.playback.remote} onRemove={busy ? undefined : () => void removeAt(pos)} extraMenu={[{ label: '上移一位', icon: 'chevronUp', disabled: pos === 0 || busy, onSelect: () => void movePos(pos, pos - 1) }, { label: '下移一位', icon: 'chevronDown', disabled: pos === detail.items.length - 1 || busy, onSelect: () => void movePos(pos, pos + 1) }]} />; })}
        </section>
      )}
      <PlaylistPicker tracks={pick} onClose={() => setPick(null)} />
    </div>
  );
}

export function ImportPlaylistModal({ onClose, onImported }: { onClose: () => void; onImported: (id?: string) => void }) {
  const [name, setName] = useState(''); const [format, setFormat] = useState('auto'); const [content, setContent] = useState(''); const [busy, setBusy] = useState(false); const [error, setError] = useState<string | null>(null); const [result, setResult] = useState<any>(null);
  const submit = async () => { setError(null); if (!name.trim() || !content.trim()) { setError('请填写歌单名称并粘贴 M3U8 / JSON 内容。'); return; } setBusy(true); try { const r = await store.rpc('playlist.import', { name: name.trim(), format, content }); setResult(r); await store.refreshLibrary(); await store.rebuildIndex(true); store.toast({ kind: 'success', title: '歌单已导入', body: `匹配 ${r.imported} 首${r.skipped?.length ? `，跳过 ${r.skipped.length} 条` : ''}。仅匹配当前曲库已有文件。` }); } catch (e: any) { setError(e?.message || '导入失败'); } finally { setBusy(false); } };
  return (
    <Modal open title="导入歌单" kicker="IMPORT / 从 M3U8 或 Aero JSON 还原" onClose={onClose} width={620} footer={result ? <><button className="btn btn-primary" onClick={() => onImported(result.playlist?.id)}>打开导入的歌单</button></> : <><button className="btn btn-quiet" onClick={onClose}>取消</button><button className="btn btn-primary" disabled={busy || !name.trim() || !content.trim()} onClick={() => void submit()}>{busy ? '正在匹配曲库…' : '导入'}</button></>}>
      {result ? <div className="import-result"><div className="import-result-num display">{String(result.imported).padStart(2, '0')}</div><div><h3>已匹配 {result.imported} 首曲目</h3><p>歌单「{result.playlist?.name}」{result.createdPlaylist ? '已创建' : '已写入'}。{result.skipped?.length ? `有 ${result.skipped.length} 条无法匹配当前曲库，已跳过而未伪造曲目：` : '所有条目都在当前曲库中找到了真实文件。'}</p>{result.skipped?.length ? <ul className="import-skipped">{result.skipped.slice(0, 8).map((x: any, i: number) => <li key={i}><span className="mono">{x.reason}</span> · {x.entry}</li>)}</ul> : null}</div></div> : <>
        <div className="form-grid"><div className="field"><label htmlFor="imp-name">歌单名称</label><input id="imp-name" className="input" value={name} placeholder="例如：从旧播放器迁移" onChange={(e) => setName(e.target.value)} /></div><div className="field"><label htmlFor="imp-format">内容格式</label><select id="imp-format" className="select" value={format} onChange={(e) => setFormat(e.target.value)}><option value="auto">自动识别（推荐）</option><option value="m3u8">M3U8 / M3U 路径清单</option><option value="json">Aero Playlist JSON</option></select></div></div>
        <div className="field"><label htmlFor="imp-content">歌单内容（纯文本）</label><textarea id="imp-content" className="textarea mono import-textarea" placeholder={'#EXTM3U\n#EXTINF:123,艺术家 - 标题\nD:\\Music\\某首歌.mp3\n…\n或粘贴由 Aero 导出的 JSON。'} value={content} onChange={(e) => { setContent(e.target.value); if (!name && format === 'auto' && e.target.value.includes('#PLAYLIST:')) { const m = e.target.value.match(/#PLAYLIST:(.+)/); if (m) setName(m[1].trim()); } }} /></div>
        <p className="field-hint"><Icon name="shield" size={14} /> 只按规范化路径和曲库 ID 匹配已有本地文件；不会下载在线歌曲，也不会修改磁盘上的任何文件。</p>
      </>}
      {error ? <div className="inline-error" role="alert"><Icon name="alert" size={16} /><span>{error}</span></div> : null}
    </Modal>
  );
}
