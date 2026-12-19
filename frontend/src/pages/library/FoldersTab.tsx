import { useState } from 'react';
import { store, useAero } from '../../lib/store';
import { cx, fmtDate } from '../../lib/format';
import { chooseDirectory } from '../../lib/native';
import { Icon } from '../../components/Icon';
import { EmptyState } from '../../components/Overlays';
import { DeviceImportButton } from '../../components/DeviceImport';

export function FoldersTab() {
  const s = useAero(); const isDevice = s.transportKind === 'device'; const [busy, setBusy] = useState(false);
  const add = async () => { setBusy(true); try { const p = await chooseDirectory('选择音乐文件夹'); if (p) await store.addRoot(p); } finally { setBusy(false); } };
  const p = s.scan; const progressPct = p.total ? Math.min(100, ((p.scanned || 0) / p.total) * 100) : (p.running ? 6 : 0);
  return (
    <div className="folders-tab">
      {p.running ? <div className="scan-panel"><div className="scan-panel-head"><div><span className="kicker">SCANNING / 正在扫描</span><h3>{p.phase === 'discovering' ? '正在发现音频文件…' : p.phase === 'finalizing' ? '正在整理封面与索引…' : '正在读取标签与歌词…'}</h3></div><button className="btn btn-sm btn-quiet" onClick={() => void store.cancelScan()}>取消扫描</button></div><div className="scan-bar"><span style={{ width: `${progressPct}%` }} /></div><div className="scan-metrics mono"><span>已检查 <b>{p.scanned ?? 0}</b>{p.total ? ` / ${p.total}` : ''}</span><span>新增 <b>{p.added ?? 0}</b></span><span>更新 <b>{p.updated ?? 0}</b></span><span>失败 <b>{p.failed ?? 0}</b></span></div>{p.currentPath ? <div className="scan-current mono" title={p.currentPath}>{p.currentPath}</div> : null}</div> : null}
      {p.summary && !p.running ? <div className={cx('scan-result', p.summary.state !== 'completed' && 'is-warn')}><Icon name={p.summary.state === 'completed' ? 'check' : 'alert'} size={17} /><span>上次扫描：共 {p.summary.totalFiles ?? 0} 个文件，新增 {p.summary.added ?? 0}，更新 {p.summary.updated ?? 0}，未变化 {p.summary.unchanged ?? 0}{p.summary.failed ? `，失败 ${p.summary.failed}` : ''}。</span></div> : null}
      <div className="folders-head"><div><span className="kicker">AUTHORISED ROOTS / 已授权目录</span><p>Aero 只读取你明确授权的文件夹，永不移动、重命名或改写原始音频。</p></div><div className="folders-head-actions">{s.roots.length ? <button className="btn btn-sm" disabled={p.running || isDevice} onClick={() => void store.startScan({ full: false })}><Icon name="refresh" size={15} />增量重扫</button> : null}{!isDevice ? <button className="btn btn-primary btn-sm" onClick={() => void add()} disabled={busy}><Icon name="plus" size={15} />{busy ? '等待选择…' : '添加音乐目录'}</button> : null}</div></div>
      {!s.roots.length ? <EmptyState icon="folder" title="尚未授权任何音乐目录" body={isDevice ? '在手机或本机离线模式中，通过系统文件选择器把音乐导入应用私有存储。' : '点“添加音乐目录”，选一个装有音频的文件夹。桌面版会记住授权，下次启动直接扫描。'} action={!isDevice ? <button className="btn btn-primary" onClick={() => void add()}><Icon name="folder" size={16} />选择音乐文件夹</button> : <DeviceImportButton className="btn btn-primary" />} /> : (
        <div className="folder-list">
          {s.roots.map((f, i) => <div key={f.id} className="folder-row"><span className="folder-index display">{String(i + 1).padStart(2, '0')}</span><span className="folder-icon"><Icon name="folder" size={24} /></span><div className="folder-info"><b className="folder-path">{f.path}</b><div className="folder-meta mono"><span className={cx('folder-status', f.status === 'online' ? 'ok' : 'bad')}><i />{f.status === 'online' ? '在线' : '离线'}</span><span>{f.trackCount} 首</span><span>上次扫描 {fmtDate(f.lastScanAtMs, { withTime: true })}</span><span className="tag ink">{f.authorized ? '已授权 · 只读' : '未授权'}</span></div></div><div className="folder-actions">{!isDevice ? <button className="ic-btn tip" aria-label={`重新扫描 ${f.path}`} data-tip="重新扫描此目录" disabled={p.running} onClick={() => void store.startScan({ roots: [f.id] })}><Icon name="refresh" size={17} /></button> : null}{!isDevice ? <button className="ic-btn tip" aria-label={`移除目录 ${f.path}`} data-tip="移除目录（不删文件）" onClick={() => void store.removeRoot(f.id)}><Icon name="trash" size={17} /></button> : null}</div></div>)}
        </div>
      )}
      <div className="supported-strip"><span className="kicker">SUPPORTED / 支持格式</span>{['MP3', 'FLAC', 'M4A', 'AAC', 'OGG', 'OPUS', 'WAV'].map((f) => <span key={f} className="mono">{f}</span>)}</div>
    </div>
  );
}
