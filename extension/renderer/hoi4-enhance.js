/* Aero Music · HOI4 community music panel (injected at runtime, no framework internals touched). */
(function () {
  'use strict';
  if (window.__aeroHoi4Loaded) return; window.__aeroHoi4Loaded = true;
  var LS_KEY = 'aero.hoi4.excludeVanilla';
  var exclude = false; try { exclude = localStorage.getItem(LS_KEY) === '1'; } catch (e) {}
  var state = { open: false, busy: false, scan: null, error: '', notice: '', playing: '' };
  function el(tag, attrs, kids) { var n = document.createElement(tag); if (attrs) for (var k in attrs) { var v = attrs[k]; if (v === null || v === undefined || v === false) continue; if (k === 'class') n.className = v; else if (k === 'text') n.textContent = v; else if (k.indexOf('on') === 0) n.addEventListener(k.slice(2), v); else if (v === true) n.setAttribute(k, ''); else n.setAttribute(k, v); } (kids || []).forEach(function (c) { if (c) n.appendChild(typeof c === 'string' ? document.createTextNode(c) : c); }); return n; }
  var css = el('link', { rel: 'stylesheet', href: '/hoi4-enhance.css' }); document.head.appendChild(css);
  var dock = el('div', { id: 'aero-hoi4-dock' }); document.body.appendChild(dock);
  var panel = el('div', { id: 'aero-hoi4-panel', role: 'dialog', 'aria-label': 'HOI4 音乐模组台', hidden: '' });
  var fab = el('button', { id: 'aero-hoi4-fab', type: 'button', title: 'HOI4 模组电台 · 去除音效与原版音乐', text: 'HOI4 音乐' });
  dock.appendChild(panel); dock.appendChild(fab);
  function api(method, url, body) { var opt = { method: method, headers: {} }; if (body !== undefined) { opt.headers['Content-Type'] = 'application/json'; opt.body = JSON.stringify(body); } return fetch(url, opt).then(function (r) { return r.json(); }); }
  function fmt(n) { return Number(n || 0).toLocaleString('zh-CN'); }
  function render() {
    panel.hidden = !state.open; fab.hidden = state.open;
    if (!state.open) return;
    panel.innerHTML = '';
    var close = el('button', { class: 'hoi4-x', type: 'button', 'aria-label': '关闭 HOI4 音乐面板', text: '×', onclick: function () { state.open = false; render(); } });
    var head = el('div', { class: 'hoi4-head' }, [el('div', null, [el('div', { class: 'hoi4-kicker', text: 'ORBITAL RADIO · HOI4 MUSIC MODS' }), el('h2', { text: '钢铁雄心 IV · 音乐模组台' })]), close]);
    panel.appendChild(head);
    var body = el('div', { class: 'hoi4-scroll' });
    panel.appendChild(body);
    var toggle = el('input', { type: 'checkbox', id: 'hoi4-exclude', checked: exclude ? 'checked' : null });
    toggle.checked = exclude;
    toggle.addEventListener('change', function () { exclude = toggle.checked; try { localStorage.setItem(LS_KEY, exclude ? '1' : '0'); } catch (e) {} api('POST', '/api/hoi4/settings', { excludeVanilla: exclude }).then(function () { return load(); }); });
    var controls = el('div', { class: 'hoi4-controls' }, [
      el('label', { class: 'hoi4-switch', for: 'hoi4-exclude' }, [toggle, el('span', null, [el('b', { text: '去除原版音乐' }), el('small', { text: '只保留模组新增曲目；排除游戏原版、DLC、附赠原声' })])]),
      el('div', { class: 'hoi4-btns' }, [
        el('button', { type: 'button', class: 'hoi4-btn gold', text: state.busy ? '正在识别…' : '重新扫描', disabled: state.busy ? 'disabled' : null, onclick: function () { load(true); } }),
        el('button', { type: 'button', class: 'hoi4-btn quiet', text: '清理曲库误收录', title: '备份后清除曲库中由游戏/Steam 整目录误扫入的音效与原版音乐，只重新收录识别到的音乐模组', disabled: state.busy ? 'disabled' : null, onclick: cleanup })
      ])
    ]);
    body.appendChild(controls);
    if (state.error) body.appendChild(el('div', { class: 'hoi4-msg bad', role: 'alert', text: state.error }));
    if (state.notice) body.appendChild(el('div', { class: 'hoi4-msg ok', role: 'status', text: state.notice }));
    if (state.busy && !state.scan) body.appendChild(el('div', { class: 'hoi4-msg', text: '正在读取游戏与模组的音乐目录（不会修改游戏文件）…' }));
    var r = state.scan;
    if (r) {
      var summ = el('div', { class: 'hoi4-summary' }, [
        el('div', null, [el('b', { text: fmt(r.summary.mods) }), el('span', { text: '个音乐模组' })]),
        el('div', null, [el('b', { text: fmt(r.summary.modTracks) }), el('span', { text: '首模组曲目' })]),
        el('div', null, [el('b', { text: exclude ? '已去除' : fmt(r.vanillaSummary.tracks) }), el('span', { text: exclude ? '原版音乐已隐藏' : '首原版音乐' })])
      ]);
      body.appendChild(summ);
      body.appendChild(el('div', { class: 'hoi4-meta', text: '只读扫描 ' + fmt(r.tookMs) + ' ms · 自动忽略 sound / sfx 等游戏音效目录 · 原版歌单 ' + fmt(r.vanillaSummary.stations) + ' 个' }));
      if (r.gamePath) body.appendChild(el('div', { class: 'hoi4-path', text: '游戏：' + r.gamePath }));
      if (!r.mods.length) body.appendChild(el('div', { class: 'hoi4-msg', text: '没有识别到带 music 目录的音乐模组。请确认创意工坊/本地模组已经下载，或在下面查看原版音乐。' }));
      r.mods.forEach(function (m) {
        var card = el('div', { class: 'hoi4-card' });
        var top = el('div', { class: 'hoi4-card-top' }, [el('div', { class: 'hoi4-card-title' }, [el('b', { text: m.name }), el('small', { text: fmt(m.tracks.length) + ' 首 · ' + m.musicDirs.length + ' 个音乐目录 · ' + (m.assetCount || 0) + ' 个曲目定义' })])]);
        top.appendChild(el('button', { type: 'button', class: 'hoi4-btn gold small', text: state.playing === 'hoi4mod:' + m.id ? '正在载入…' : '播放这个歌单', disabled: state.playing ? 'disabled' : null, onclick: function () { play('hoi4mod:' + m.id, m.name); } }));
        card.appendChild(top);
        var det = el('details', { class: 'hoi4-tracks' }); det.appendChild(el('summary', { text: '查看曲目列表（' + fmt(m.tracks.length) + ' 首）' }));
        var ol = el('ol');
        m.tracks.forEach(function (t) { ol.appendChild(el('li', null, [el('span', { class: 'hoi4-tt', text: t.title || '未命名曲目', title: t.relPath }), el('em', { text: (t.ext || '').replace('.', '').toUpperCase() + (t.assetName ? ' · 曲目定义' : '') })])); });
        det.appendChild(ol); card.appendChild(det); body.appendChild(card);
      });
      if (r.vanilla && r.vanilla.stations && r.vanilla.stations.length) {
        var van = el('div', { class: 'hoi4-vanilla' });
        van.appendChild(el('b', { text: '原版音乐（游戏自带）' }));
        r.vanilla.stations.forEach(function (s) {
          var d = el('details', { class: 'hoi4-tracks' }); d.appendChild(el('summary', { text: s.name + ' · ' + fmt(s.tracks.length) + ' 首' }));
          var ol2 = el('ol'); s.tracks.forEach(function (t) { ol2.appendChild(el('li', null, [el('span', { class: 'hoi4-tt', text: t.title || '未命名曲目' })])); }); d.appendChild(ol2); van.appendChild(d);
        });
        body.appendChild(van);
      }
      if (r.vanillaHidden) body.appendChild(el('div', { class: 'hoi4-msg ok', text: '“去除原版音乐”已生效：本次隐藏了 ' + fmt(r.vanillaSummary.stations) + ' 个原版/DLC 歌单，共 ' + fmt(r.vanillaSummary.tracks) + ' 首；下方只剩模组曲目。' }));
    }
    var foot = el('div', { class: 'hoi4-foot', text: '只读取游戏与创意工坊目录，不修改/不删除任何游戏文件。清理只作用于 Aero 自己的曲库数据库，并先自动创建备份。' });
    panel.appendChild(foot);
  }
  function load(force) {
    state.open = true; state.busy = true; state.error = ''; state.notice = ''; render();
    api('GET', '/api/hoi4/library?exclude=' + (exclude ? '1' : '0') + '&refresh=' + Date.now()).then(function (j) {
      state.busy = false; if (!j.ok) { state.error = (j.error && j.error.message) || '扫描失败'; } else { state.scan = j.result; try { localStorage.setItem(LS_KEY, exclude ? '1' : '0'); } catch (e) {} } render();
    }).catch(function (e) { state.busy = false; state.error = '扫描失败：' + e; render(); });
  }
  function play(stationId, name) {
    state.playing = stationId; state.error = ''; state.notice = ''; render();
    api('POST', '/api/hoi4/play', { stationId: stationId }).then(function (j) {
      state.playing = ''; if (!j.ok) { state.error = (j.error && j.error.message) || '无法播放这个歌单'; } else { state.notice = '正在播放：' + name + ' · 已载入 ' + j.result.imported + ' 首本地音乐' + (j.result.missing ? '（' + j.result.missing + ' 首文件缺失已跳过）' : '') + ' · 音频文件只读'; } render();
    }).catch(function (e) { state.playing = ''; state.error = '播放失败：' + e; render(); });
  }
  function cleanup() {
    if (!window.confirm('清理 Aero 曲库中误收录的游戏音效与原版音乐？\n\n会先自动创建数据库备份，只清理由整装游戏/Steam 目录误扫入的曲库记录；不会删除任何磁盘音乐或游戏文件。只重新收录识别到的模组音乐。')) return;
    state.busy = true; state.error = ''; state.notice = '正在备份并清理曲库，请稍候…'; render();
    api('POST', '/api/hoi4/cleanup-library', {}).then(function (j) {
      state.busy = false; if (!j.ok) { state.error = (j.error && j.error.message) || '清理失败'; render(); return; } state.notice = j.result.message + ' 清理前备份已创建；正在重新载入界面…'; state.scan = null; render(); setTimeout(function () { window.location.reload(); }, 2200);
    }).catch(function (e) { state.busy = false; state.error = '清理失败：' + e; render(); });
  }
  fab.addEventListener('click', function () { state.open = true; load(); });
  // Keep settings endpoint in sync for the built-in HOI4 scan too.
  if (exclude) api('POST', '/api/hoi4/settings', { excludeVanilla: true }).catch(function () {});
  window.__aeroHoi4 = { load: load, state: state, setExclude: function (v) { exclude = !!v; try { localStorage.setItem(LS_KEY, exclude ? '1' : '0'); } catch (e) {} return api('POST', '/api/hoi4/settings', { excludeVanilla: exclude }).then(function () { return load(); }); }, cleanup: cleanup };
})();
