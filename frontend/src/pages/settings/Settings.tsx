import { useEffect } from 'react';
import { store, useAero } from '../../lib/store';
import { cx } from '../../lib/format';
import { Icon, type IconName } from '../../components/Icon';
import { AppearanceSettings } from './AppearanceSettings';
import { AudioSettings } from './AudioSettings';
import { DataSettings } from './DataSettings';
import { DiagnosticsSettings } from './DiagnosticsSettings';

type SetTab = 'appearance' | 'audio' | 'data' | 'diagnostics';
export function SettingsPage() {
  const s = useAero(); const isDevice = s.transportKind === 'device'; const q = new URLSearchParams(window.location.search); const requested = (s.route.tab || q.get('tab') || 'appearance') as SetTab;
  const tabs: { key: SetTab; label: string; en: string; icon: IconName }[] = [
    { key: 'appearance', label: '外观与设计', en: 'Appearance', icon: 'palette' },
    ...((!isDevice && (s.caps?.dsp || s.caps?.playback?.equalizer)) ? [{ key: 'audio' as SetTab, label: '听觉与播放', en: 'Audio & DSP', icon: 'sliders' as IconName }] : []),
    ...((!isDevice && s.caps?.data) ? [{ key: 'data' as SetTab, label: '数据与备份', en: 'Data Vault', icon: 'database' as IconName }] : []),
    { key: 'diagnostics', label: isDevice ? '设备与离线' : '诊断与关于', en: 'Diagnostics', icon: 'info' },
  ];
  const tab: SetTab = tabs.some((t) => t.key === requested) ? requested : 'appearance';
  useEffect(() => { document.title = `${tabs.find((t) => t.key === tab)?.label || '设置'} · AERO`; }, [tab]);
  return (
    <div className="page settings-page">
      <header className="settings-hero">
        <div className="settings-hero-copy"><div className="kicker">FLIGHT CONFIG / 飞行控制台 <span className="mono">· {isDevice ? 'ON-DEVICE EDITION' : 'DESKTOP MASTER'}</span></div><h1>把 Aero 调成<span>你的频率。</span></h1><p>{isDevice ? '设备离线版的偏好保存在本机私有存储里，下一次打开仍然记得。' : '主题、颜料、均衡曲线、响度、播放过渡与数据安全，全部保存在后端并由真实引擎执行。'}</p></div>
        <div className="settings-hero-art" aria-hidden="true"><span className="sha-circle" /><span className="sha-grid" /><span className="sha-num display">04</span><span className="mono">CONFIG<br />SHEET</span></div>
      </header>
      <nav className="settings-tabs" aria-label="设置分区" role="tablist">
        {tabs.map((t) => <button key={t.key} role="tab" aria-selected={tab === t.key} className={cx('settings-tab', tab === t.key && 'is-active')} onClick={() => store.navigate('/settings?tab=' + t.key)}><span className="settings-tab-ico"><Icon name={t.icon} size={19} /></span><span><b>{t.label}</b><small className="mono">{t.en}</small></span></button>)}
        {!isDevice && s.caps?.online ? <button className="settings-tab settings-tab-link" onClick={() => store.navigate('/sources')}><span className="settings-tab-ico"><Icon name="globe" size={19} /></span><span><b>来源与账号</b><small className="mono">Sources & Accounts</small></span><Icon name="arrowRight" size={15} /></button> : null}
      </nav>
      <div className="settings-body" role="tabpanel">
        {tab === 'appearance' ? <AppearanceSettings /> : tab === 'audio' ? <AudioSettings /> : tab === 'data' ? <DataSettings /> : tab === 'diagnostics' ? <DiagnosticsSettings /> : null}
      </div>
    </div>
  );
}
