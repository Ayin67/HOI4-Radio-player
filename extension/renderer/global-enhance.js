/* Aero Music · global fixed-drive music radar (local-only companion panel). */
(function () {
  'use strict';
  if (window.__aeroGlobalMusicLoaded) return; window.__aeroGlobalMusicLoaded = true;
  var state = { open: false, busy: false, scan: null, error: '', notice: '', playing: '' };
  function el(tag, attrs, kids) { var n = document.createElement(tag); if (attrs) for (var k in attrs) { var v = attrs[k]; if (v === null || v === undefined || v === false) continue; if (k === 'class') n.className = v; else if (k === 'text') n.textContent = v; else if (k.indexOf('on') === 0) n.addEventListener(k.slice(2), v); else if (v === true) n.setAttribute(k, ''); else n.setAttribute(k, v); } (kids || []).forEach(function (c) { if (c) n.appendChild(typeof c === 'string' ? document.createTextNode(c) : c); }); return n; }
  document.head.appendChild(el('link', { rel: 'stylesheet', href: '/global-enhance.css' }));
  var dock = el('div', { id: 'aero-global-dock' }); document.body.appendChild(dock);
  var panel = el('div', { id: 'aero-global-panel', role: 'dialog', 'aria-label': '全局音乐扫描', hidden: '' });
  var fab = el('button', { id: 'aero-global-fab', type: 'button', title: '扫描全局音乐 · 自动跳过游戏音效和系统目录', text: '扫描全局音乐' });
  dock.appendChild(panel); dock.appendChild(fab);
  function api(method, url, body) { var opt = { method: method, headers: {} }; if (body !== undefined) { opt.headers['Content-Type'] = 'application/json'; opt.body = JSON.stringify(body); } return fetch(url, opt).then(function (r) { return r.json(); }); }
  function fmt(n) { return Number(n || 0).toLocaleString('zh-CN'); }
  function mb(n) { return (Number(n || 0) / 1048576).toFixed(n >= 1073741824 ? 0 : 1); }
  function render() {
    panel.hidden = !state.open; fab.hidden = state.open; if (!state.open) return; panel.innerHTML = '';
    panel.appendChild(el('div', { class: 'hoi4-head' }, [el('div', null, [el('div', { class: 'hoi4-kicker', text: 'GLOBAL MUSIC RADAR · LOCAL ONLY' }), el('h2', { text: '全盘音乐扫描' })]), el('button', { class: 'hoi4-x', type: 'button', 'aria-label': '关闭全局音乐面板', text: '×', onclick: function () { state.open = false; render(); } })]));
    var body = el('div', { class: 'hoi4-scroll' }); panel.appendChild(body);
    body.appendChild(el('div', { class: 'hoi4-controls' }, [el('div', { class: 'hoi4-switch' }, [el('div', null, [el('b', { text: '在本机所有固定磁盘中找音乐' }), el('small', { text: '自动跳过 Windows/程序/缓存/Steam 游戏库/sound·sfx 音效目录；只读、本机处理、绝不上传路径或结果。' })])]), el('div', { class: 'hoi4-btns' }, [el('button', { type: 'button', class: 'hoi4-btn gold', text: state.busy ? '正在扫描全盘…' : '重新扫描全局音乐', disabled: state.busy ? 'disabled' : null, onclick: function () { load(); } })])]));
    if (state.error) body.appendChild(el('div', { class: 'hoi4-msg bad', role: 'alert', text: state.error }));
    if (state.notice) body.appendChild(el('div', { class: 'hoi4-msg ok', role: 'status', text: state.notice }));
    if (state.busy && !state.scan) body.appendChild(el('div', { class: 'hoi4-msg', text: '正在遍历固定磁盘并筛选真实音乐（约数秒，大容量磁盘可能稍久）…' }));
    var r = state.scan;
    if (r) {
      body.appendChild(el('div', { class: 'hoi4-summary' }, [el('div', null, [el('b', { text: fmt(r.stats.groups) }), el('span', { text: '个音乐文件夹' })]), el('div', null, [el('b', { text: fmt(r.stats.tracks) }), el('span', { text: '首音乐' })]), el('div', null, [el('b', { text: mb(r.stats.totalBytes) }), el('span', { text: 'MiB 音频总量' })])]));
      body.appendChild(el('div', { class: 'hoi4-meta', text: '扫描耗时 ' + (r.tookMs / 1000).toFixed(1) + ' 秒 · 检查 ' + fmt(r.stats.dirsVisited) + ' 个目录 · 已跳过小文件/疑似提示音 ' + fmt(r.stats.skippedSmallOrShort + r.stats.skippedSfxNamed) + ' 个 · 磁盘 ' + (r.drives || []).join(' ') + (r.partial ? ' · 已达时间/数量预算，本次为部分结果，可再次扫描' : '') }));
      var excluded = r.stats.skippedSmallOrShort + r.stats.skippedSfxNamed; if (excluded) body.appendChild(el('div', { class: 'hoi4-msg', text: '已过滤：小于音乐体积下限的短音效 ' + fmt(r.stats.skippedSmallOrShort) + ' 个；文件名明显为提示音/枪声/UI 声 ' + fmt(r.stats.skippedSfxNamed) + ' 个。' }));
      if (!r.groups.length) body.appendChild(el('div', { class: 'hoi4-msg', text: '没有在固定磁盘找到符合条件的音乐文件。可把个人音乐放到 音乐/Music 文件夹后重新扫描。' }));
      r.groups.forEach(function (g) {
        var top = el('div', { class: 'hoi4-card-top' }, [el('div', { class: 'hoi4-card-title' }, [el('b', { text: g.name || '音乐' }), el('small', { text: fmt(g.trackCount) + ' 首 · ' + mb(g.totalBytes) + ' MiB · ' + g.dir })])]);
        top.appendChild(el('button', { type: 'button', class: 'hoi4-btn gold small', text: state.playing === g.id ? '正在载入…' : '播放这个歌单', disabled: state.playing ? 'disabled' : null, onclick: function () { play(g.id, g.name); } }));
        var card = el('div', { class: 'hoi4-card' }, [top, el('div', { class: 'hoi4-path', text: '来源：' + ({ 'music-named-folder': '音乐目录', 'loose-audio-folder': '散落的音乐文件', 'inside-category-folder': '音乐收藏目录', 'user-music-folder': '系统“我的音乐”', 'user-folder': '用户指定目录' }[g.reason] || g.reason) })]);
        var det = el('details', { class: 'hoi4-tracks' }); det.appendChild(el('summary', { text: '查看曲目列表（' + fmt(g.trackCount) + ' 首）' }));
        var ol = el('ol'); g.tracks.forEach(function (t) { ol.appendChild(el('li', null, [el('span', { class: 'hoi4-tt', text: t.title || '未命名曲目', title: t.path }), el('em', { text: (t.ext || '').replace('.', '').toUpperCase() + ' · ' + mb(t.size) + ' MiB' })])); }); det.appendChild(ol); card.appendChild(det); body.appendChild(card);
      });
    }
    panel.appendChild(el('div', { class: 'hoi4-foot', text: '全局扫描完全在本机进行：不联网、不上传曲名或路径、不修改磁盘。播放由 Aero 本机引擎完成；如某首歌元数据异常会被安全跳过。' }));
  }
  function load() {
    state.open = true; state.busy = true; state.error = ''; state.notice = ''; render();
    api('GET', '/api/music/global?fresh=' + Date.now()).then(function (j) { state.busy = false; if (!j.ok) state.error = (j.error && j.error.message) || '扫描失败'; else { state.scan = j.result; state.notice = '扫描完成：发现 ' + j.result.stats.groups + ' 个音乐文件夹，共 ' + j.result.stats.tracks + ' 首音乐。'; } render(); }).catch(function (e) { state.busy = false; state.error = '扫描失败：' + e; render(); });
  }
  function play(id, name) {
    state.playing = id; state.error = ''; state.notice = ''; render();
    api('POST', '/api/music/play', { groupId: id }).then(function (j) { state.playing = ''; if (!j.ok) state.error = (j.error && j.error.message) || '无法播放这个文件夹'; else state.notice = '正在播放：' + name + ' · 已载入 ' + j.result.imported + ' 首音乐' + (j.result.missing ? '（' + j.result.missing + ' 首不可用已跳过）' : '') + ' · 磁盘文件只读'; render(); }).catch(function (e) { state.playing = ''; state.error = '播放失败：' + e; render(); });
  }
  fab.addEventListener('click', function () { state.open = true; load(); });
  window.__aeroGlobalMusic = { load: load, state: state };
})();
