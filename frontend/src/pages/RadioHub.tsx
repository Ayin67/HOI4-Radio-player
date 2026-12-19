import { useState } from 'react';
import { cx } from '../lib/format';
import { RadioPage as OrbitalRadioPage } from './Radio';
import { Hoi4Radio, GlobalMusicRadio } from './NativeMusic';

type RadioMode = 'hoi4' | 'global' | 'orbit';

/** Native 电台 workspace: HOI4 and global music discovery are ordinary React views,
 *  not injected floating panels. The original orbital tuning desk stays available. */
export function RadioPage() {
  const [mode, setMode] = useState<RadioMode>('hoi4');
  return (
    <div className="native-radio-page">
      <nav className="radio-mode-tabs" role="tablist" aria-label="电台类型">
        <button type="button" role="tab" aria-selected={mode === 'hoi4'} className={cx(mode === 'hoi4' && 'is-active')} onClick={() => setMode('hoi4')}>HOI4 音乐电台</button>
        <button type="button" role="tab" aria-selected={mode === 'global'} className={cx(mode === 'global' && 'is-active')} onClick={() => setMode('global')}>全局音乐扫描</button>
        <button type="button" role="tab" aria-selected={mode === 'orbit'} className={cx(mode === 'orbit' && 'is-active')} onClick={() => setMode('orbit')}>轨道电台 · 原版功能</button>
      </nav>
      {mode === 'hoi4' ? <Hoi4Radio /> : mode === 'global' ? <GlobalMusicRadio /> : <OrbitalRadioPage />}
    </div>
  );
}
