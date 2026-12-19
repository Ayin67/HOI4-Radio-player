import { useEffect, useRef, useState } from 'react';
import { store, useAero } from '../lib/store';
import { cx, fmtTime, fmtTimeLong, artistNames } from '../lib/format';
import { Cover } from './Cover';
import { Icon } from './Icon';

const ROW_H = 70;
export function QueueDrawer() {
  const s = useAero(); const open = s.ui.queueOpen; const q = s.app?.queue; const pb = s.app?.playback;
  const items = q?.items || []; const [scrollTop, setScrollTop] = useState(0); const listRef = useRef<HTMLDivElement>(null);
  const [dragFrom, setDragFrom] = useState<number | null>(null); const [dragOver, setDragOver] = useState<number | null>(null);
  useEffect(() => { if (!open) return; const h = (e: KeyboardEvent) => { if (e.key === 'Escape') store.toggleQueue(false); }; window.addEventListener('keydown', h); setScrollTop(0); return () => window.removeEventListener('keydown', h); }, [open]);
  useEffect(() => { if (!open && listRef.current) listRef.current.scrollTop = 0; }, [open]);
  if (!open) return null;
  const curIdx = items.findIndex((x) => x.uid === q?.currentUid); const currentIndex = curIdx >= 0 ? curIdx : q?.currentIndex ?? -1;
  const totalMs = items.reduce((a, i) => a + (i.track?.durationMs || 0), 0);
  const overscan = 4; const start = Math.max(0, Math.floor(scrollTop / ROW_H) - overscan); const visible = Math.ceil(760 / ROW_H) + overscan * 2; const end = Math.min(items.length, start + visible);
  const playingHere = pb?.status === 'playing';
  const drop = (to: number) => { const from = dragFrom; setDragFrom(null); setDragOver(null); if (from != null && from !== to) void store.moveQueueItem(from, to); };
  return (
    <>
      <div className="queue-scrim" onClick={() => store.toggleQueue(false)} aria-hidden="true" />
      <aside className={cx('queue-drawer', s.route.name === 'now' && 'over-now')} role="dialog" aria-modal="false" aria-label="播放队列">
        <header className="queue-head">
          <div><div className="kicker">UP NEXT / 演奏序列</div><h2><span className="display">Queue</span> <span className="queue-count-cn">播放队列</span> <span className="mono queue-n">{String(items.length).padStart(2, '0')}</span></h2></div>
          <button className="ic-btn bordered" aria-label="关闭播放队列" onClick={() => store.toggleQueue(false)}><Icon name="x" size={18} /></button>
        </header>
        {pb?.remote ? <div className="queue-remote-note"><span className="tag solid-gold">在线播放中</span><span>{pb.remote.title} 不受本地队列调度；选择下方曲目会切回本地播放。</span></div> : null}
        <div className="queue-toolbar">
          <span className="mono queue-sum">{items.length ? `${items.length} 首 · ${fmtTimeLong(totalMs)}` : 'EMPTY SEQUENCE'}</span>
          <div className="queue-toolbar-actions">
            <button className="btn btn-sm btn-quiet" disabled={!q?.canUndo} onClick={() => void store.undoQueue()} title="撤销上一步队列操作"><Icon name="history" size={14} />撤销{q?.undoDepth ? ` (${q.undoDepth})` : ''}</button>
            <button className="btn btn-sm btn-quiet queue-clear" disabled={!items.length} onClick={() => void store.clearQueue()}><Icon name="trash" size={14} />清空</button>
          </div>
        </div>
        {!items.length ? (
          <div className="queue-empty"><div className="queue-empty-art" aria-hidden="true"><span /><Icon name="queue" size={36} strokeWidth={1.3} /></div><h3>队列还是空白</h3><p>在曲库里点一首歌，或用曲目右侧的菜单“稍后播放”。</p><button className="btn btn-dark btn-sm" onClick={() => { store.toggleQueue(false); store.navigate('/library'); }}>去曲库选歌</button></div>
        ) : (
          <div className="queue-list" ref={listRef} onScroll={(e) => setScrollTop((e.target as HTMLDivElement).scrollTop)} role="list" aria-label="播放队列，可拖拽或使用上下按钮重排">
            <div className="queue-spacer" style={{ height: items.length * ROW_H }}>
              {items.slice(start, end).map((it, k) => {
                const i = start + k; const t = it.track; const isCur = it.uid === q?.currentUid || i === currentIndex;
                return (
                  <div key={it.uid} role="listitem" className={cx('queue-item', isCur && 'is-current', dragFrom === i && 'is-dragging', dragOver === i && dragFrom !== i && 'is-drop-target')} style={{ top: i * ROW_H, height: ROW_H }}
                    draggable onDragStart={(e) => { setDragFrom(i); e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', String(i)); }} onDragOver={(e) => { e.preventDefault(); e.dataTransfer.dropEffect = 'move'; if (dragOver !== i) setDragOver(i); }} onDragLeave={() => { if (dragOver === i) setDragOver(null); }} onDrop={(e) => { e.preventDefault(); drop(i); }} onDragEnd={() => { setDragFrom(null); setDragOver(null); }}>
                    <span className="queue-grip" aria-hidden="true"><Icon name="grip" size={15} /></span>
                    <span className="queue-idx mono">{isCur && playingHere ? <span className="playing-bars" aria-label="正在播放"><i /><i /><i /></span> : String(i + 1).padStart(2, '0')}</span>
                    <button className="queue-item-main" onClick={() => void store.jumpQueue(i)} aria-label={`${isCur ? '重新播放' : '跳转到'} ${t?.title || '不可用曲目'}`} title={isCur ? '当前曲目' : '跳转到这首'} disabled={!t}>
                      <span className="queue-thumb">{t ? <Cover cover={t.cover} title={t.title} seed={t.id} /> : <span className="cover-missing"><Icon name="alert" size={16} /></span>}</span>
                      <span className="queue-text"><span className="queue-title">{t?.title || '曲目不可用'}</span><span className="queue-artist">{isCur ? <b>当前 · </b> : null}{t ? artistNames(t) : '原文件已不在曲库'}</span></span>
                    </button>
                    <span className="queue-dur mono">{fmtTime(t?.durationMs)}</span>
                    <div className="queue-actions">
                      <button className="ic-btn sm" aria-label="上移一位" title="上移" disabled={i === 0} onClick={() => void store.moveQueueItem(i, i - 1)}><Icon name="chevronUp" size={15} /></button>
                      <button className="ic-btn sm" aria-label="下移一位" title="下移" disabled={i === items.length - 1} onClick={() => void store.moveQueueItem(i, i + 1)}><Icon name="chevronDown" size={15} /></button>
                      <button className="ic-btn sm queue-remove" aria-label={`从队列移除 ${t?.title || ''}`} title="移除" onClick={() => void store.removeQueueItem(i)}><Icon name="x" size={15} /></button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        )}
        <footer className="queue-foot"><Icon name="info" size={14} /><span>拖动左侧握柄或使用 ↑ ↓ 调整顺序；当前曲目会跟随移动。</span></footer>
      </aside>
    </>
  );
}
