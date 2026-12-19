import { useEffect, useState } from 'react';
import { store, useAero } from '../../lib/store';
import { cx } from '../../lib/format';
import { ACCENT_PRESETS, PRINT, contrast } from '../../lib/theme';
import { Icon } from '../../components/Icon';
import { Modal } from '../../components/Overlays';

const SWATCHES: { name: string; role: string; hex: string }[] = [
  { name: '乳白', role: '纸本底色', hex: PRINT.cream }, { name: '月白', role: '夜间文字', hex: PRINT.moon }, { name: '暖纸白', role: '层叠纸色', hex: PRINT.paper }, { name: '蓝白', role: '清冷留白', hex: PRINT.bluewhite },
  { name: '氧化砖红', role: '主操作 / 正在播放', hex: PRINT.red }, { name: '朱砂红', role: '小面积强调', hex: PRINT.cinnabar }, { name: '深绛红', role: '深色叠印', hex: PRINT.wine },
  { name: '赭金', role: '暖色构成块', hex: PRINT.gold }, { name: '旧金', role: '深底高光', hex: PRINT.oldgold }, { name: '暗金棕', role: '旧印刷层次', hex: PRINT.darkgold },
  { name: '钢青', role: '航空结构色', hex: PRINT.steel }, { name: '雾蓝', role: '冷色辅助', hex: PRINT.mist }, { name: '普鲁士蓝', role: '深水结构', hex: PRINT.prussian }, { name: '深海军蓝', role: '太空庄重', hex: PRINT.navy },
  { name: '墨炭', role: '正文与黑稿', hex: PRINT.ink }, { name: '暖灰', role: '正文次级', hex: PRINT.warmgray }, { name: '灰橄榄', role: '换气 / 状态', hex: PRINT.olive }, { name: '暖沙', role: '旧纸过渡', hex: PRINT.sand },
];

export function AppearanceSettings() {
  const s = useAero(); const ui = s.app?.settings.ui; const [paletteOpen, setPaletteOpen] = useState(false);
  if (!ui) return null;
  const mode = ui.theme; const accent = ui.accent.toUpperCase();
  return (
    <div className="settings-pane appearance-pane">
      <section className="set-section">
        <header className="set-head"><div><span className="kicker">THEME / 双主题印刷体系</span><h3>日间纸本，或深空夜航</h3><p>两套配色像同一家印刷社的日班与夜班：乳白纸本配氧化砖红与旧金；夜间用暖炭与午夜深蓝托住月白文字。</p></div></header>
        <div className="theme-cards" role="radiogroup" aria-label="主题模式">
          {([['light', '日间纸本', 'DAYBREAK ISSUE', 'sun'], ['dark', '深空夜航', 'DEEP SPACE EDITION', 'moon'], ['system', '跟随系统', 'AUTO BY OS', 'monitor']] as const).map(([val, name, en, ic]) => (
            <button key={val} role="radio" aria-checked={mode === val} className={cx('theme-card', `theme-card-${val}`, mode === val && 'is-active')} onClick={() => void store.setTheme({ mode: val })}>
              <div className={`theme-preview tp-${val}`}>
                {val === 'system' ? <><div className="tp-half light"><span className="tp-sun" /><i /><i /></div><div className="tp-half dark"><span className="tp-moon" /><i /><i /></div></> : <><div className="tp-poster"><span className="tp-big display">AERO</span><span className="tp-red" /><span className="tp-gold" /><span className="tp-orbit" /><span className="tp-lines"><i /><i /><i /></span></div><div className="tp-mini-dock"><span /><i /><i /><i /></div></>}
              </div>
              <div className="theme-card-info"><span className="theme-radio"><i /></span><span><b>{name}</b><small className="mono">{en}</small></span><Icon name={ic} size={19} /></div>
            </button>
          ))}
        </div>
      </section>

      <section className="set-section">
        <header className="set-head"><div><span className="kicker">ACCENT / 强调色</span><h3>选一枚印刷颜料</h3><p>低至中饱和的颜料色；按钮、焦点、进度与选中态会跟着它走。大块底色始终留给乳白、墨色、深蓝与砖红。</p></div></header>
        <div className="accent-row">{ACCENT_PRESETS.map((a) => <button key={a.id} className={cx('accent-card', accent === a.value.toUpperCase() && 'is-active')} onClick={() => void store.setTheme({ accent: a.value })} aria-pressed={accent === a.value.toUpperCase()}><span className="accent-chip" style={{ background: a.value, color: '#F7F2E7' }}><span className="display">Aa</span>{accent === a.value.toUpperCase() ? <Icon name="check" size={16} /> : null}</span><span className="accent-meta"><b>{a.name}</b><small>{a.note}</small><code className="mono">{a.value}</code></span></button>)}</div>
        <div className="accent-current"><span className="accent-current-dot" /><span>当前强调色 <code className="mono">{accent}</code></span><span className="mono">·</span><span>色卡对比度示例：对日间乳白底 <b>{contrast(accent, '#F3EAD3').toFixed(2)} : 1</b></span><span className="mono">·</span><span>对深色墨炭底 <b>{contrast(accent, '#171614').toFixed(2)} : 1</b>（界面文字已自动提亮以保证清晰）</span></div>
      </section>

      <section className="set-section">
        <header className="set-head"><div><span className="kicker">MOTION & ACCESSIBILITY / 动效与无障碍</span><h3>动效服务于反馈，不拖慢操作</h3></div></header>
        <div className="set-rows">
          <div className="set-row"><div className="set-row-icon"><Icon name="focus" size={20} /></div><div className="set-row-text"><b>减少动态效果</b><p>关闭界面过渡动画与「斯普特尼克过境」播放微动效。系统级“减少动态效果”偏好也会被尊重；静止、暂停或窗口被遮挡时，不运行任何装饰动画。</p></div><label className="switch"><input type="checkbox" checked={ui.reduceMotion} onChange={(e) => void store.setTheme({ reduceMotion: e.target.checked })} /><span className="switch-track" /><span className="switch-label">{ui.reduceMotion ? '已减少' : '标准'}</span></label></div>
          <div className="set-row"><div className="set-row-icon"><Icon name="satellite" size={20} /></div><div className="set-row-text"><b>斯普特尼克过境 · 播放微动效</b><p>在首页封面轨道上，仅当真实音频正在输出且页面可见时，一颗旧金卫星缓慢掠过。暂停、切后台或开启“减少动态效果”即停驻，不占用空闲 GPU。</p></div><span className={cx('tag', ui.reduceMotion ? 'ink' : 'olive')}>{ui.reduceMotion ? '随减少动态关闭' : '已启用 · 不打扰'}</span></div>
          <div className="set-row"><div className="set-row-icon"><Icon name="headphones" size={20} /></div><div className="set-row-text"><b>共享音频输出</b><p>Aero 始终使用系统共享模式，不抢占或独占你的音频设备；其它软件仍可正常发声。</p></div><span className="tag blue">WASAPI SHARED</span></div>
        </div>
      </section>

      <section className="set-section">
        <header className="set-head"><div><span className="kicker">PRINT ARCHIVE / 扩展色板</span><h3>48 色不是装饰，是语法</h3><p>乳白留白约占六成，结构色块约三成，真正鲜艳的强调只用在最需要被看见的位置。所有语义文字都经过 WCAG AA 对比度校验。</p></div><button className="btn btn-sm" onClick={() => setPaletteOpen(true)}><Icon name="palette" size={15} />展开完整色卡</button></header>
        <div className="pigment-strip">{SWATCHES.slice(0, 14).map((c) => <button key={c.name} className="pigment" onClick={() => setPaletteOpen(true)} title={`${c.name} ${c.hex} · ${c.role}`}><span className="pigment-block" style={{ background: c.hex }} /><b>{c.name}</b><code className="mono">{c.hex}</code><small>{c.role}</small></button>)}</div>
      </section>

      <section className="set-section">
        <header className="set-head"><div><span className="kicker">TYPE / 字体层级</span><h3>粗重窄体做节奏，清晰黑体读内容</h3><p>所有字体均在本机离线打包，来自 SIL OFL 开源字体池，不加载任何外链字体。</p></div></header>
        <div className="type-specimens"><div className="type-card type-display"><span className="kicker">DISPLAY · OSWALD 600/700 · OFL</span><div className="display">ORBITAL PRINT<br />ISSUE 005</div><p>标题、刊号、巨型数字与西文节奏</p></div><div className="type-card"><span className="kicker">BODY · NOTO SANS SC VARIABLE · OFL</span><div className="type-body-sample">把整张专辑交给此刻。<br /><b>粗体用于标题与当前状态</b>，常规字重用于歌词与说明。</div><p>中文正文、歌词、表单与全部界面文案；缺字回退到系统中文黑体。</p></div><div className="type-card"><span className="kicker">MONO · IBM PLEX MONO · OFL</span><div className="type-mono-sample">00:00:00 / 196.4 MHz<br />trk_6252…f67d · 192 kbps</div><p>时长、序号、频率与数据一律等宽表格数字，不跳动。</p></div></div>
      </section>
      <Modal open={paletteOpen} title="印刷色卡 · 扩展色板" kicker="PRINT PIGMENTS / ROUND 4 TOKENS" onClose={() => setPaletteOpen(false)} width={780}>
        <div className="palette-grid">{SWATCHES.map((c) => <div key={c.name} className="palette-cell"><span style={{ background: c.hex }} /><div><b>{c.name}</b><code className="mono">{c.hex}</code><small>{c.role}</small><em className="mono">on ink {contrast(c.hex, '#211F1C').toFixed(1)} · on cream {contrast(c.hex, '#F3EAD3').toFixed(1)}</em></div></div>)}</div>
        <p className="palette-note"><Icon name="info" size={14} />对比度以 WCAG 2.x 相对亮度计算，用于说明颜料与纸面的关系；实际界面文字使用经过 AA 校验的语义令牌，不直接在浅色底上使用浅金小字。</p>
      </Modal>
    </div>
  );
}
