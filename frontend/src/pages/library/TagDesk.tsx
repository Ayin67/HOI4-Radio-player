// ERRATA DESK / 唱片勘误台 — real preview → apply → undo tag corrections (Round 5 #12).
// Uses the backend's tags.editPreview / tags.editApply / tags.editUndo / tags.editHistory.
// Corrections only touch the Aero application database; audio files are never rewritten.
import { useCallback, useEffect, useMemo, useState } from 'react';
import { store, useAero } from '../../lib/store';
import { cx, artistNames } from '../../lib/format';
import { Icon } from '../../components/Icon';
import { EmptyState } from '../../components/Overlays';
import { TAG_FIELD_LABELS, TAG_FIELD_ORDER, buildTagChanges, draftFromOriginal, formatSnapshotValue, snapshotFromTrack, type TagChanges, type TagDraft, type TagOriginal } from '../../lib/tagErrata';
import type { Track } from '../../lib/types';

interface PreviewItem { trackId: string; before: Record<string, any>; after: Record<string, any>; changedFields: string[] }
interface PreviewResult { editId: string; count: number; items: PreviewItem[]; unmodified: number; expiresAtMs: number }
interface HistoryItem { undoId: string; appliedAtMs: number; undoneAtMs?: number | null; updated: number; summary: string }
const EMPTY_DRAFT: TagDraft = { title: '', artists: '', album: '', albumArtist: '', genres: '', year: '', trackNo: '', discNo: '' };
const FIELD_INPUTS: { key: keyof TagDraft; label: string; placeholder: string; wide?: boolean; inputMode?: 'text' | 'numeric' }[] = [
  { key: 'title', label: '标题 · TITLE', placeholder: '曲名', wide: true }, { key: 'artists', label: '艺术家 · ARTISTS', placeholder: '多位用顿号或逗号分隔', wide: true },
  { key: 'album', label: '专辑 · ALBUM', placeholder: '所属专辑' }, { key: 'albumArtist', label: '专辑艺术家 · ALBUM ARTIST', placeholder: '通常与专辑封面署名一致' },
  { key: 'genres', label: '流派 · GENRES', placeholder: '例如 氛围电子、合成器' }, { key: 'year', label: '年份 · YEAR', placeholder: '留空表示清除', inputMode: 'numeric' },
  { key: 'trackNo', label: '曲目号 · TRACK NO.', placeholder: '留空表示清除', inputMode: 'numeric' }, { key: 'discNo', label: '碟号 · DISC NO.', placeholder: '留空表示清除', inputMode: 'numeric' },
];
function timeLabel(ms: number) { const d = new Date(ms); return `${String(d.getMonth() + 1).padStart(2, '0')}.${String(d.getDate()).padStart(2, '0')} ${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`; }
function historySummary(s: string | undefined): string {
  const text = String(s || '').trim(); if (!text) return '';
  const parts = text.split(/[,，、;\s]+/).filter(Boolean); const mapped = parts.map((p) => TAG_FIELD_LABELS[p] || p);
  return mapped.join('、');
}

export function TagDesk() {
  const s = useAero();
  const initialTracks = useMemo(() => [...s.samples].sort((a, b) => a.title.localeCompare(b.title, 'zh-CN')).slice(0, 120), [s.samples]);
  const [candidates, setCandidates] = useState<Track[]>(initialTracks); const [query, setQuery] = useState(''); const [searching, setSearching] = useState(false);
  const [track, setTrack] = useState<Track | null>(null); const [original, setOriginal] = useState<TagOriginal | null>(null); const [draft, setDraft] = useState<TagDraft>(EMPTY_DRAFT);
  const [preview, setPreview] = useState<PreviewResult | null>(null); const [busy, setBusy] = useState<'preview' | 'apply' | 'undo' | null>(null); const [localErrors, setLocalErrors] = useState<string[]>([]); const [notice, setNotice] = useState<{ kind: 'ok' | 'warn' | 'err'; text: string } | null>(null);
  const [history, setHistory] = useState<HistoryItem[]>([]); const [lastUndoId, setLastUndoId] = useState<string | null>(null);
  useEffect(() => { if (!track && initialTracks.length) setCandidates(initialTracks); }, [initialTracks, track]);

  const loadHistory = useCallback(async () => { try { const r = await store.rpc<{ items: HistoryItem[] }>('tags.editHistory'); setHistory(r?.items || []); } catch { /* history is supplementary */ } }, []);
  useEffect(() => { void loadHistory(); }, [loadHistory]);

  const dirty = useMemo(() => original ? JSON.stringify(draft) !== JSON.stringify(draftFromOriginal(original)) : false, [draft, original]);
  const selectTrack = async (id: string) => {
    try {
      const t = await store.rpc<Track>('library.getTrack', { trackId: id }); if (!t) return;
      const o = snapshotFromTrack(t); setTrack(t); setOriginal(o); setDraft(draftFromOriginal(o)); setPreview(null); setLocalErrors([]); setNotice(null);
    } catch (e) { store.reportError(e, '读取曲目标签'); }
  };
  const search = async () => {
    const q = query.trim(); if (!q) { setCandidates(initialTracks); return; }
    setSearching(true); try { const r = await store.rpc<{ items: Track[] }>('library.search', { query: q, limit: 40 }); const items = r?.items || []; setCandidates(items); if (!items.length) setNotice({ kind: 'warn', text: `本地曲库没有找到「${q}」。换一个关键词，或清空搜索浏览最近入库的曲目。` }); } catch (e) { store.reportError(e, '查找曲目'); } finally { setSearching(false); }
  };
  const editField = (key: keyof TagDraft, value: string) => { setDraft((d) => ({ ...d, [key]: value })); setPreview(null); setNotice(null); setLocalErrors([]); };
  const resetDraft = () => { if (original) { setDraft(draftFromOriginal(original)); setPreview(null); setLocalErrors([]); setNotice(null); } };
  const runPreview = async () => {
    if (!track || !original || busy) return;
    const { changes, errors } = buildTagChanges(original, draft); setLocalErrors(errors);
    if (errors.length) { setPreview(null); setNotice({ kind: 'err', text: '先修正表单里的问题，再预演改动。' }); return; }
    if (!Object.keys(changes).length) { setPreview(null); setNotice({ kind: 'warn', text: '没有检测到任何字段差异。先修改至少一项，再预演。' }); return; }
    setBusy('preview'); setNotice(null);
    try {
      const r = await store.rpc<PreviewResult>('tags.editPreview', { trackIds: [track.id], changes: changes as TagChanges });
      if (!r?.count || !r.items?.length) { setPreview(null); setNotice({ kind: 'warn', text: '后端比对后没有需要修改的字段，曲库保持不变。' }); return; }
      setPreview(r); setNotice({ kind: 'ok', text: `预演完成：${r.count} 首将更新。预演只生成草稿，尚未写入应用曲库。` });
    } catch (e: any) { setPreview(null); setNotice({ kind: 'err', text: `预演失败：${e?.message || e}。曲库没有被修改。` }); }
    finally { setBusy(null); }
  };
  const refreshTrack = async (id: string) => { try { const t = await store.rpc<Track>('library.getTrack', { trackId: id }); if (t) { const o = snapshotFromTrack(t); setTrack(t); setOriginal(o); setDraft(draftFromOriginal(o)); } } catch { /* refresh best effort */ } };
  const runApply = async () => {
    if (!preview || !track || busy) return; setBusy('apply'); setNotice(null);
    try {
      const r = await store.rpc<{ undoId: string; updated: number }>('tags.editApply', { editId: preview.editId });
      setLastUndoId(r.undoId); setPreview(null); setNotice({ kind: 'ok', text: `已更新 ${r.updated} 首曲目的应用曲库标签，并重建搜索索引；音频文件本身保持只读。可随时撤销本次勘误。` });
      store.toast({ kind: 'success', title: `已应用勘误 · ${r.updated} 首`, body: '只写入 Aero 应用数据库；收藏、歌单、播放统计与音频文件均保持不变。', duration: 3200 });
      await refreshTrack(track.id); await loadHistory(); await store.refreshLibrary();
    } catch (e: any) { setNotice({ kind: 'err', text: `应用失败：${e?.message || e}。草稿仍在，可以重新预演后再试。` }); setPreview(null); }
    finally { setBusy(null); }
  };
  const runUndo = async (undoId: string, targetTrackId?: string) => {
    if (busy) return; setBusy('undo'); setNotice(null);
    try {
      const r = await store.rpc<{ restored: number }>('tags.editUndo', { undoId });
      if (lastUndoId === undoId) setLastUndoId(null);
      setNotice({ kind: 'ok', text: `已撤销：${r.restored} 首曲目恢复为勘误前的标签。` });
      store.toast({ kind: 'success', title: `已撤销勘误 · 恢复 ${r.restored} 首`, duration: 2600 });
      await loadHistory(); if (track) await refreshTrack(track.id); await store.refreshLibrary();
    } catch (e: any) { setNotice({ kind: 'err', text: `撤销失败：${e?.message || e}。可以刷新历史后重试。` }); }
    finally { setBusy(null); }
  };

  if (s.transportKind === 'device') return <div className="tag-desk-wrap"><EmptyState icon="edit" title="随身离线版只读曲目标签" body="浏览器内无法安全修改应用曲库关系；标签勘误在桌面完整引擎中可用，设备离线版仍可完整搜索、播放与整理歌单。" /></div>;
  const previewItem = preview?.items[0];
  const changedFields = previewItem ? TAG_FIELD_ORDER.filter((f) => previewItem.changedFields.includes(f)) : [];
  return (
    <div className="tag-desk-wrap">
      <div className="shelf-intro"><span className="kicker">ERRATA DESK / 唱片勘误台</span><p>像校对报纸清样一样修正标签：先预演差异，再应用到应用曲库，任何一次改动都能撤销。这里只更新 Aero 的数据库与索引，<b>不会改写磁盘上的音频标签或文件名</b>。</p><span className="mono">PREVIEW · APPLY · UNDO</span></div>
      <div className="tag-desk">
        <section className="tag-editor" aria-label="选择曲目并填写勘误">
          <div className="tag-step-head"><span className="display">01</span><div><h3>选择要校对的曲目</h3><small>从真实曲库读取原始标签；支持按标题、歌手搜索。</small></div></div>
          <div className="tag-search-row"><input className="input" value={query} onChange={(e) => setQuery(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') void search(); }} placeholder="搜索曲名、歌手或专辑…" aria-label="搜索要校对的曲目" /><button type="button" className="btn btn-dark btn-sm" onClick={() => void search()} disabled={searching}><Icon name="search" size={14} />{searching ? '查找中…' : '查找'}</button>{query ? <button type="button" className="btn btn-quiet btn-sm" onClick={() => { setQuery(''); setCandidates(initialTracks); }}>清空</button> : null}</div>
          <div className="tag-track-list" role="listbox" aria-label="曲目候选">
            {candidates.map((t) => <button key={t.id} type="button" role="option" aria-selected={track?.id === t.id} className={cx('tag-track-row', track?.id === t.id && 'is-selected')} onClick={() => void selectTrack(t.id)}><span className="tag-track-cover"><Icon name={track?.id === t.id ? 'check' : 'record'} size={15} /></span><span><b>{t.title}</b><small>{artistNames(t)} · {t.album?.name || '未归属专辑'} · {t.format.toUpperCase()}</small></span><em className="mono">{t.year || '—'}</em></button>)}
            {!candidates.length ? <div className="tag-empty-list">没有匹配的曲目。换个关键词再试。</div> : null}
          </div>

          <div className="tag-step-head tag-step-second"><span className="display">02</span><div><h3>填写正确标签</h3><small>{track ? `正在校对：${track.title} · ${artistNames(track)}` : '先从上方选择一首曲目。'}</small></div></div>
          <div className={cx('tag-form', !track && 'is-disabled')} aria-disabled={!track}>
            {FIELD_INPUTS.map((f) => <label key={f.key} className={cx('tag-field', f.wide && 'is-wide')}><span>{f.label}</span><input className="input" value={draft[f.key]} onChange={(e) => editField(f.key, e.target.value)} placeholder={f.placeholder} disabled={!track} inputMode={f.inputMode === 'numeric' ? 'numeric' : 'text'} autoComplete="off" spellCheck={false} /></label>)}
          </div>
          <div className="tag-form-actions"><button type="button" className="btn btn-primary" onClick={() => void runPreview()} disabled={!track || !dirty || busy === 'preview'}><Icon name={busy === 'preview' ? 'clock' : 'eye'} size={16} />{busy === 'preview' ? '正在比对差异…' : '预演改动'}</button><button type="button" className="btn btn-quiet" onClick={resetDraft} disabled={!track || !dirty || !!busy}><Icon name="refresh" size={14} />还原表单</button>{dirty ? <span className="tag-dirty mono">● 有未预演的改动</span> : null}</div>
        </section>

        <aside className="tag-proof" aria-label="清样预演与撤销" aria-live="polite">
          <div className="tag-proof-head"><span className="kicker">PROOF SHEET / 清样预演</span><span className="mono">DRY RUN · 不写入</span></div>
          {notice ? <div className={cx('tag-notice', `is-${notice.kind}`)} role={notice.kind === 'err' ? 'alert' : 'status'}><Icon name={notice.kind === 'ok' ? 'check' : notice.kind === 'warn' ? 'info' : 'alert'} size={15} /><span>{notice.text}</span></div> : null}
          {localErrors.length ? <ul className="tag-errors" role="alert">{localErrors.map((er) => <li key={er}><Icon name="alert" size={13} />{er}</li>)}</ul> : null}
          {previewItem ? (
            <>
              <div className="tag-proof-target"><span className="mono">PROOF / {previewItem.trackId.slice(-6).toUpperCase()}</span><b>{previewItem.before.title}</b><small>共 {preview?.count} 首 · {changedFields.length} 个字段将被更新</small></div>
              <div className="tag-diff">{changedFields.map((f) => <div key={f} className="tag-diff-row"><span className="tag-diff-label">{TAG_FIELD_LABELS[f] || f}<em className="mono">{f}</em></span><div className="tag-diff-values"><span className="tag-diff-before"><i>改前</i>{formatSnapshotValue(f, previewItem.before)}</span><Icon name="arrowRight" size={15} /><span className="tag-diff-after"><i>改后</i>{formatSnapshotValue(f, previewItem.after)}</span></div></div>)}</div>
              <div className="tag-proof-actions"><button type="button" className="btn btn-gold" onClick={() => void runApply()} disabled={!!busy}><Icon name={busy === 'apply' ? 'clock' : 'check'} size={16} />{busy === 'apply' ? '正在写入应用曲库…' : '应用到应用曲库'}</button><button type="button" className="btn btn-quiet" onClick={() => { setPreview(null); setNotice(null); }} disabled={!!busy}>丢弃预演</button></div>
              <p className="tag-proof-note"><Icon name="shield" size={13} />预演草稿约 10 分钟后自动失效；应用只更新数据库与搜索索引，保留统计、收藏、歌单、历史、封面与歌词。</p>
            </>
          ) : lastUndoId ? (
            <div className="tag-undo-card"><div className="tag-undo-mark"><Icon name="check" size={26} /></div><h3>勘误已写入应用曲库</h3><p>原音频文件没有被改写。如果发现改错了，可以立刻撤销本次勘误，曲库会恢复到修改前的标签。</p><button type="button" className="btn btn-danger" onClick={() => void runUndo(lastUndoId, track?.id)} disabled={!!busy}><Icon name="history" size={15} />{busy === 'undo' ? '正在撤销…' : '撤销本次勘误'}</button></div>
          ) : (
            <div className="tag-proof-idle"><div className="tag-proof-glyph" aria-hidden="true"><span className="display">Aa</span><i /><i /><i /></div><h3>{track ? '先改一处，再预演。' : '从选择一首曲目开始。'}</h3><p>{track ? '在左侧修改任意标签字段，点击“预演改动”。右侧会逐项展示改前与改后的真实差异；只有点击“应用到应用曲库”才会写入。' : '选中的曲目会在这里变成一张清样。每次勘误都有记录，可逐条撤销。'}</p></div>
          )}
          <div className="tag-history"><div className="tag-history-head"><span className="kicker">ERRATA LOG / 勘误记录</span><span className="mono">{history.length} RECORDS</span></div>{history.length ? <ul>{history.slice(0, 8).map((h) => <li key={h.undoId} className={cx(!!h.undoneAtMs && 'is-undone')}><span className="mono tag-hist-time">{timeLabel(h.appliedAtMs)}</span><span className="tag-hist-text"><b>{historySummary(h.summary) ? `修正${historySummary(h.summary)}` : `更新 ${h.updated} 首曲目标签`}</b><small>{h.updated} 首 · {h.undoneAtMs ? `已于 ${timeLabel(h.undoneAtMs)} 撤销` : '已应用'}</small></span>{h.undoneAtMs ? <span className="tag-hist-tag">已撤销</span> : <button type="button" className="btn btn-sm btn-quiet" onClick={() => void runUndo(h.undoId, track?.id)} disabled={!!busy}><Icon name="history" size={13} />撤销</button>}</li>)}</ul> : <p className="tag-history-empty">还没有勘误记录。每次应用都会保存在应用数据库中（最近 30 条）。</p>}</div>
        </aside>
      </div>
    </div>
  );
}
