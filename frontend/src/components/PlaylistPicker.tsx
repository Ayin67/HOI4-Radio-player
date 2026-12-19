import { useState } from 'react';
import { store, useAero } from '../lib/store';
import { Modal } from './Overlays';
import { Icon } from './Icon';
import type { Track } from '../lib/types';

export function PlaylistPicker({ tracks, onClose }: { tracks: Track[] | null; onClose: () => void }) {
  const s = useAero(); const [name, setName] = useState(''); const [creating, setCreating] = useState(false);
  if (!tracks) return null;
  const open = tracks.length > 0;
  const add = async (playlistId: string) => { const ok = await store.addToPlaylist(playlistId, tracks.map((t) => t.id)); if (ok) onClose(); };
  const create = async () => { const n = name.trim(); if (!n) return; setCreating(true); try { const p = await store.createPlaylist(n); if (p) { await add(p.id); setName(''); } } finally { setCreating(false); } };
  return (
    <Modal open={open} title={tracks.length > 1 ? `把 ${tracks.length} 首加入歌单` : '加入歌单'} kicker="ADD TO PLAYLIST / 收藏到歌单" onClose={onClose} width={460}>
      <div className="picker-list">
        {s.playlists.length === 0 ? <div className="picker-empty">还没有歌单。在下面起一个名字，就把它们放进第一本册子。</div> : s.playlists.map((p) => <button key={p.id} className="picker-row" onClick={() => void add(p.id)}><span className="picker-glyph"><Icon name="playlist" size={19} /></span><span className="picker-name"><b>{p.name}</b><small>{p.trackCount} 首 · {Math.round(p.durationMs / 60000)} 分钟</small></span><Icon name="plus" size={16} /></button>)}
      </div>
      <div className="picker-new"><label htmlFor="picker-new-name" className="field-label">或新建歌单</label><div className="picker-new-row"><input id="picker-new-name" className="input" placeholder="例如：深夜通勤" value={name} maxLength={120} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') void create(); }} /><button className="btn btn-primary" disabled={!name.trim() || creating} onClick={() => void create()}><Icon name="plus" size={15} />新建并加入</button></div></div>
      <p className="picker-note"><Icon name="info" size={13} /> 只创建你的私人歌单，不会修改或移动任何音乐文件。</p>
    </Modal>
  );
}
