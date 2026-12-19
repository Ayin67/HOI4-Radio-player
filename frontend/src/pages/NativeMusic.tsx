import { useEffect, useState } from 'react';
import '../styles/music-workspace.css';

type ApiReply<T = any> = { ok: boolean; result?: T; error?: { message?: string } };
async function api<T = any>(method: string, url: string, body?: unknown): Promise<ApiReply<T>> {
  const r = await fetch(url, { method, headers: body === undefined ? undefined : { 'Content-Type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  return r.json();
}
const fmt = (n: number | undefined) => Number(n || 0).toLocaleString('zh-CN');
const mb = (n: number) => (n / 1048576).toFixed(n >= 1073741824 ? 0 : 1);

export function Hoi4Radio() {
  const KEY = 'aero.hoi4.excludeVanilla';
  const [exclude, setExclude] = useState(false);
  const [busy, setBusy] = useState(false); const [scan, setScan] = useState<any>(null); const [error, setError] = useState(''); const [notice, setNotice] = useState(''); const [playing, setPlaying] = useState('');
  const load = (ex = exclude) => { setBusy(true); setError(''); setNotice(''); api('GET', `/api/hoi4/library?exclude=${ex ? '1' : '0'}&refresh=${Date.now()}`).then((j) => { setBusy(false); if (!j.ok) setError(j.error?.message || '扫描失败'); else { setScan(j.result); try { localStorage.setItem(KEY, ex ? '1' : '0'); } catch { /* ignore */ } } }).catch((e) => { setBusy(false); setError('扫描失败：' + e); }); };
  useEffect(() => { let ex = false; try { ex = localStorage.getItem(KEY) === '1'; } catch { /* ignore */ } setExclude(ex); if (ex) api('POST', '/api/hoi4/settings', { excludeVanilla: true }).catch(() => {}); load(ex); }, []);
  const toggle = (v: boolean) => { setExclude(v); setBusy(true); try { localStorage.setItem(KEY, v ? '1' : '0'); } catch { /* ignore */ } api('POST', '/api/hoi4/settings', { excludeVanilla: v }).then(() => load(v)); };
  const play = (m: any) => { const id = `hoi4mod:${m.id}`; setPlaying(id); setError(''); setNotice(''); api('POST', '/api/hoi4/play', { stationId: id }).then((j) => { setPlaying(''); if (!j.ok) setError(j.error?.message || '无法播放这个歌单'); else setNotice(`正在播放：${m.name} · 已载入 ${j.result.imported} 首本地音乐${j.result.missing ? `（${j.result.missing} 首文件缺失已跳过）` : ''} · 音频文件只读`); }).catch((e) => { setPlaying(''); setError('播放失败：' + e); }); };
  const cleanup = () => { if (!window.confirm('清理 Aero 曲库中误收录的游戏音效与原版音乐？\n\n会先自动创建数据库备份，只清理由整装游戏/Steam 目录误扫入的曲库记录；不会删除任何磁盘音乐或游戏文件。只重新收录识别到的模组音乐。')) return; setBusy(true); setError(''); setNotice('正在备份并清理曲库，请稍候…'); api('POST', '/api/hoi4/cleanup-library', {}).then((j) => { setBusy(false); if (!j.ok) { setError(j.error?.message || '清理失败'); return; } setNotice(j.result.message + ' 清理前备份已创建；正在重新载入界面…'); setScan(null); setTimeout(() => window.location.reload(), 2200); }).catch((e) => { setBusy(false); setError('清理失败：' + e); }); };
  return <div className="native-music" aria-label="HOI4 音乐电台">
    <div className="native-music-title"><div><div className="hoi4-kicker">HOI4 RADIO · WORKSHOP & VANILLA</div><h2>钢铁雄心 IV · 音乐电台</h2><p>自动识别游戏原版与创意工坊/本地模组的音乐模组台，不把枪炮声、UI 提示音和事件音效当歌曲。</p></div></div>
    <div className="hoi4-controls"><label className="hoi4-switch"><input type="checkbox" checked={exclude} onChange={(e) => toggle(e.target.checked)} /><span><b>去除原版音乐</b><small>只保留模组新增曲目；排除游戏原版、DLC、附赠原声</small></span></label><div className="hoi4-btns"><button type="button" className="hoi4-btn gold" disabled={busy} onClick={() => load()}>{busy ? '正在加载…' : '重新扫描 HOI4'}</button><button type="button" className="hoi4-btn quiet" disabled={busy} title="备份后清除曲库中由游戏/Steam 整目录误扫入的音效与原版音乐，只重新收录识别到的音乐模组" onClick={cleanup}>清理曲库误收录</button></div></div>
    {error ? <div className="hoi4-msg bad" role="alert">{error}</div> : null}{notice ? <div className="hoi4-msg ok" role="status">{notice}</div> : null}
    {busy && !scan ? <div className="hoi4-msg">正在只读扫描游戏与模组音乐目录，不会修改任何游戏文件…</div> : null}
    {scan ? <div className="native-results"><div className="hoi4-summary"><div><b>{fmt(scan.summary.mods)}</b><span>个音乐模组</span></div><div><b>{fmt(scan.summary.modTracks)}</b><span>首模组曲目</span></div><div><b>{exclude ? '已去除' : fmt(scan.vanillaSummary.tracks)}</b><span>{exclude ? '原版音乐已隐藏' : '首原版音乐'}</span></div></div><div className="hoi4-meta">只读扫描 {fmt(scan.tookMs)} ms · 自动忽略 sound / sfx 游戏音效目录 · 原版/DLC 歌单 {fmt(scan.vanillaSummary.stations)} 个 · 已归类到主曲库的角色标签</div>{scan.gamePath ? <div className="hoi4-path">游戏：{scan.gamePath}</div> : null}{!scan.mods.length ? <div className="hoi4-msg">没有识别到带 music 目录的音乐模组，请确认创意工坊/本地模组已下载。</div> : null}
      {scan.mods.map((m: any) => <div className="hoi4-card" key={m.id}><div className="hoi4-card-top"><div className="hoi4-card-title"><b>{m.name}</b><small>{fmt(m.tracks.length)} 首 · {m.musicDirs.length} 个音乐目录 · {m.assetCount || 0} 个曲目定义</small></div><button type="button" className="hoi4-btn gold small" disabled={!!playing} onClick={() => play(m)}>{playing === `hoi4mod:${m.id}` ? '正在载入…' : '播放这个歌单'}</button></div><details className="hoi4-tracks"><summary>查看曲目列表（{fmt(m.tracks.length)} 首）</summary><ol>{m.tracks.map((t: any, i: number) => <li key={i}><span className="hoi4-tt" title={t.relPath}>{t.title || '未命名曲目'}</span><em>{(t.ext || '').replace('.', '').toUpperCase()}{t.assetName ? ' · 曲目定义' : ''}</em></li>)}</ol></details></div>)}
      {scan.vanilla?.stations?.length ? <div className="hoi4-vanilla"><b>原版音乐（游戏自带）</b>{scan.vanilla.stations.map((s: any) => <details className="hoi4-tracks" key={s.id}><summary>{s.name} · {fmt(s.tracks.length)} 首</summary><ol>{s.tracks.map((t: any, i: number) => <li key={i}><span className="hoi4-tt">{t.title || '未命名曲目'}</span></li>)}</ol></details>)}</div> : null}
      {scan.vanillaHidden ? <div className="hoi4-msg ok">“去除原版音乐”已生效：本次隐藏了 {fmt(scan.vanillaSummary.stations)} 个原版/DLC 歌单，共 {fmt(scan.vanillaSummary.tracks)} 首；下方只剩模组曲目。</div> : null}
    </div> : null}
    <div className="native-note">只读访问游戏与创意工坊目录；清理只在确认后作用于 Aero 自己的 SQLite 曲库，并先自动备份。原始 Rust 后端现在也给曲目写入 `mediaKind`，可在曲库按类型筛选。</div>
  </div>;
}

export function GlobalMusicRadio() {
  const [busy, setBusy] = useState(false); const [scan, setScan] = useState<any>(null); const [error, setError] = useState(''); const [notice, setNotice] = useState(''); const [playing, setPlaying] = useState('');
  const load = () => { setBusy(true); setError(''); setNotice(''); api('GET', `/api/music/global?fresh=${Date.now()}`).then((j) => { setBusy(false); if (!j.ok) setError(j.error?.message || '扫描失败'); else { setScan(j.result); setNotice(`扫描完成：发现 ${j.result.stats.groups} 个音乐文件夹，共 ${j.result.stats.tracks} 首音乐。`); } }).catch((e) => { setBusy(false); setError('扫描失败：' + e); }); };
  useEffect(() => { load(); }, []);
  const play = (g: any) => { setPlaying(g.id); setError(''); setNotice(''); api('POST', '/api/music/play', { groupId: g.id }).then((j) => { setPlaying(''); if (!j.ok) setError(j.error?.message || '无法播放这个文件夹'); else setNotice(`正在播放：${g.name} · 已载入 ${j.result.imported} 首音乐${j.result.missing ? `（${j.result.missing} 首不可用已跳过）` : ''} · 磁盘文件只读`); }).catch((e) => { setPlaying(''); setError('播放失败：' + e); }); };
  const excluded = scan ? scan.stats.skippedSmallOrShort + scan.stats.skippedSfxNamed : 0;
  return <div className="native-music" aria-label="全局音乐扫描">
    <div className="native-music-title"><div><div className="hoi4-kicker">GLOBAL MUSIC RADAR · LOCAL ONLY</div><h2>全盘音乐扫描</h2><p>搜索本机固定磁盘的真实音乐目录；只读、本机处理，不联网、不上传曲名或路径。</p></div></div>
    <div className="hoi4-controls"><label className="hoi4-switch"><span><b>在本机所有固定磁盘中找音乐</b><small>自动跳过 Windows/程序/缓存/Steam 游戏库/sound·sfx 音效目录，过滤太短或明显是提示音的假音乐。</small></span></label><div className="hoi4-btns"><button type="button" className="hoi4-btn gold" disabled={busy} onClick={load}>{busy ? '正在扫描全盘…' : '重新扫描全局音乐'}</button></div></div>
    {error ? <div className="hoi4-msg bad" role="alert">{error}</div> : null}{notice ? <div className="hoi4-msg ok" role="status">{notice}</div> : null}{busy && !scan ? <div className="hoi4-msg">正在遍历固定磁盘并筛选真实音乐（约数秒，大容量磁盘可能稍久）…</div> : null}
    {scan ? <div className="native-results"><div className="hoi4-summary"><div><b>{fmt(scan.stats.groups)}</b><span>个音乐文件夹</span></div><div><b>{fmt(scan.stats.tracks)}</b><span>首音乐</span></div><div><b>{mb(scan.stats.totalBytes)}</b><span>MiB 音频总量</span></div></div><div className="hoi4-meta">扫描耗时 {(scan.tookMs / 1000).toFixed(1)} 秒 · 检查 {fmt(scan.stats.dirsVisited)} 个目录 · 已跳过小文件/疑似提示音 {fmt(excluded)} 个 · 磁盘 {(scan.drives || []).join(' ')}{scan.partial ? ' · 已达时间/数量预算，本次为部分结果' : ''}</div>{excluded ? <div className="hoi4-msg">已过滤：小于音乐体积下限的短音效 {fmt(scan.stats.skippedSmallOrShort)} 个；文件名明显为提示音/枪声/UI 声 {fmt(scan.stats.skippedSfxNamed)} 个。</div> : null}
      {!scan.groups.length ? <div className="hoi4-msg">没有在固定磁盘找到符合条件的音乐文件。可把个人音乐放到系统“音乐/Music”文件夹后重新扫描。</div> : null}
      {scan.groups.map((g: any) => <div className="hoi4-card" key={g.id}><div className="hoi4-card-top"><div className="hoi4-card-title"><b>{g.name || '音乐'}</b><small>{fmt(g.trackCount)} 首 · {mb(g.totalBytes)} MiB · {g.dir}</small></div><button type="button" className="hoi4-btn gold small" disabled={!!playing} onClick={() => play(g)}>{playing === g.id ? '正在载入…' : '播放这个歌单'}</button></div><div className="hoi4-path">来源：{{ 'music-named-folder': '音乐目录', 'loose-audio-folder': '散落的音乐文件', 'inside-category-folder': '音乐收藏目录', 'user-music-folder': '系统“我的音乐”', 'user-folder': '用户指定目录' }[g.reason] || g.reason}</div><details className="hoi4-tracks"><summary>查看曲目列表（{fmt(g.trackCount)} 首）</summary><ol>{g.tracks.map((t: any, i: number) => <li key={i}><span className="hoi4-tt" title={t.path}>{t.title || '未命名曲目'}</span><em>{(t.ext || '').replace('.', '').toUpperCase()} · {mb(t.size)} MiB</em></li>)}</ol></details></div>)}
    </div> : null}
    <div className="native-note">全局扫描完全在本机进行：不联网、不上传曲名或路径、不修改磁盘。播放由 Aero 本机引擎完成；异常元数据文件会被安全跳过。</div>
  </div>;
}
