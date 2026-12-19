// Seeds the isolated Round-4 review library with real user actions via the
// local gateway (favourites, playlists, short real playback sessions, EQ preset).
// Never run against a personal library: use only with the synthetic review data dir.
const BASE = process.env.AERO_GATEWAY_URL || 'http://127.0.0.1:47820/api/rpc';
async function rpc(method, params = {}) { const r = await fetch(BASE, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ method, params }) }); const text = await r.text(); let j; try { j = JSON.parse(text); } catch { throw new Error(`${method}: HTTP ${r.status}: ${text.slice(0, 200)}`); } if (!j.ok) throw new Error(`${method}: ${JSON.stringify(j.error)}`); return j.result; }
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const all = (await rpc('library.listTracks', { limit: 500 })).items;
const byTitle = (t) => all.find((x) => x.title === t);
console.log('tracks', all.length);
await rpc('ui.setTheme', { mode: 'light', accent: '#A6402D', reduceMotion: false });
for (const t of ['凌晨两点的电报', '同步轨道', '六点零七分的海', '霓虹售票厅', 'Low Orbit Lullaby']) { const tr = byTitle(t); if (tr) { try { await rpc('favorites.add', { trackId: tr.id }); } catch { /* already favorite */ } } }
let pls = (await rpc('playlist.list')).items;
async function ensurePlaylist(name, desc, titles) { let p = pls.find((x) => x.name === name); if (!p) { p = await rpc('playlist.create', { name, description: desc }); pls.push(p); const ids = titles.map(byTitle).filter(Boolean).map((x) => x.id); if (ids.length) await rpc('playlist.addTracks', { playlistId: p.id, trackIds: ids }); } return p; }
await ensurePlaylist('深夜通勤简报', '末班车、隧道灯和窗外的雨。留给夜里还在路上的人。', ['凌晨两点的电报', '同步轨道', '深空回声', 'Low Orbit Lullaby', '午夜有轨电车']);
await ensurePlaylist('周日厨房慢拍', '煮咖啡、煎蛋与阳光。让周末的第一个小时慢下来。', ['晨间轨道', '六点零七分的海', '把窗户打开', '盐湖公路']);
await ensurePlaylist('专注写作背景', '没有歌词打扰的钢琴与器乐，陪你进入深度工作。', ['第一练习曲·雨', '第二练习曲·雾', '第三练习曲·灯塔', '深空回声', 'Low Orbit Lullaby']);
const pl = (await rpc('playlist.get', { playlistId: pls.find((x) => x.name === '深夜通勤简报').id })).items.filter((x) => x.track).map((x) => x.track);
if (process.argv.includes('--playback')) {
  for (const t of ['同步轨道', '六点零七分的海', '霓虹售票厅', 'Low Orbit Lullaby']) { const tr = byTitle(t); try { await rpc('playback.play', { trackIds: [tr.id], startIndex: 0 }); await sleep(2300); await rpc('playback.next'); await sleep(300); await rpc('playback.stop'); } catch (e) { console.log('seed play warn', t, e.message.slice(0, 100)); } }
  await rpc('playback.play', { trackIds: pl.map((x) => x.id), startIndex: 0 });
  await sleep(900); await rpc('playback.pause').catch(() => {});
  try { await rpc('playback.seek', { positionMs: 36000 }); await rpc('playback.resume'); } catch (e) { console.log('seek warn', e.message); }
  await sleep(700);
}
await rpc('equalizer.setEnabled', { enabled: true }).catch(() => {}); await rpc('equalizer.applyPreset', { presetId: 'rock' }).catch(() => {});
await rpc('library.rebuildIndex');
const stats = await rpc('stats.getListening'); console.log('stats', { sessions: stats.totalSessions, listened: stats.totalListenedMs, played: stats.totalPlayCount, top: stats.topTracks.map((x) => x.title) });
const st = await rpc('app.getState'); console.log('playback', st.playback.status, st.playback.positionMs, st.playback.trackId && all.find((x) => x.id === st.playback.trackId)?.title, 'queue', st.queue.items.length, 'theme', st.settings.ui);
console.log('playlists', (await rpc('playlist.list')).items.map((x) => `${x.name}:${x.trackCount}`).join(' | '));
