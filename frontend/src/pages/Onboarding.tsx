import { useEffect, useState } from 'react';
import { store, useAero } from '../lib/store';
import { chooseDirectory } from '../lib/native';
import { Icon, AeroMark } from '../components/Icon';
import { Spinner } from '../components/Overlays';

function ScanStatus({ addedPath, onReset, onSkip }: { addedPath: string; onReset: () => void; onSkip: () => void }) {
  const s = useAero(); const scanning = s.scan.running; const scannedCount = s.stats?.tracks || 0;
  const failed = !scanning && scannedCount === 0 && (s.scan.summary?.state === 'failed' || s.scan.summary?.state === 'completed');
  let pct = 8; if (scannedCount > 0) pct = 100; else if (s.scan.total) pct = Math.min(100, ((s.scan.scanned || 0) / s.scan.total) * 100);
  return (
    <div className="ob-scanning">
      <div className="ob-scanning-head">
        <span className={scanning ? 'mini-spin spin' : ''}>{!scanning && scannedCount > 0 ? <Icon name="check" size={20} /> : null}</span>
        <div><b>{scanning ? '正在扫描并排印你的曲库…' : scannedCount > 0 ? `已发现 ${scannedCount} 首曲目，正在整理首页…` : '扫描已结束'}</b><small className="mono">{addedPath}</small></div>
      </div>
      {scanning || scannedCount > 0 ? (
        <div className="ob-scan-progress">
          <div className="scan-bar"><span style={{ width: `${pct}%` }} /></div>
          <div className="scan-metrics mono"><span>已检查 {s.scan.scanned ?? 0}{s.scan.total ? ` / ${s.scan.total}` : ''}</span><span>新增 {s.scan.added ?? scannedCount}</span><span>更新 {s.scan.updated ?? 0}</span><span>失败 {s.scan.failed ?? 0}</span></div>
        </div>
      ) : null}
      {scanning ? <button className="btn btn-quiet btn-sm" onClick={() => void store.cancelScan()}>取消扫描</button> : null}
      {failed ? (
        <div className="inline-error"><Icon name="alert" size={17} /><span>没有在这个目录中发现可识别的音频文件。请确认文件夹中包含支持的格式，或换一个目录。</span></div>
      ) : null}
      {!scanning && s.scan.summary?.state === 'failed' && s.scan.summary?.error ? <p className="ob-error-detail">{s.scan.summary.error}</p> : null}
      {failed ? (
        <div className="ob-small-actions"><button className="btn btn-primary" onClick={onReset}>换一个文件夹</button><button className="btn btn-quiet" onClick={onSkip}>先进入应用</button></div>
      ) : null}
    </div>
  );
}

export function Onboarding() {
  const s = useAero(); const [step, setStep] = useState<'welcome' | 'folder'>('welcome'); const [path, setPath] = useState(''); const [busy, setBusy] = useState(false); const [localError, setLocalError] = useState<string | null>(null); const [addedPath, setAddedPath] = useState<string | null>(null);
  const scannedCount = s.stats?.tracks || 0;
  useEffect(() => { if (step === 'folder' && scannedCount > 0) { const t = window.setTimeout(() => store.setOnboarding(true), 800); return () => window.clearTimeout(t); } }, [step, scannedCount]);
  if (!s.app || s.transportKind !== 'daemon' || (s.stats && s.stats.tracks > 0)) return null;
  const skip = (to?: string) => { store.setOnboarding(true); if (to) store.navigate(to); };
  const pick = async () => { setLocalError(null); setBusy(true); try { const p = await chooseDirectory('选择你的音乐文件夹'); if (p) { setPath(p); setAddedPath(null); } } catch (e: any) { setLocalError(String(e?.message || e)); } finally { setBusy(false); } };
  const start = async () => { const p = path.trim(); if (!p) { setLocalError('请先选择一个包含音乐的文件夹。'); return; } setBusy(true); setLocalError(null); try { const folder = await store.addRoot(p, { scan: false, silent: true }); if (folder) { setAddedPath(folder.path); const r = await store.startScan({ full: false }); if (!r) setLocalError('扫描没有开始。请检查该目录是否可读，或稍后在曲库中重试。'); } } catch (e: any) { setLocalError(e?.message || '无法添加这个目录，请确认路径存在且为文件夹。'); } finally { setBusy(false); } };
  return (
    <div className="onboarding-overlay" role="dialog" aria-modal="true" aria-label="欢迎使用 Aero Music">
      <div className="ob-shell">
        <section className="ob-poster">
          <div className="ob-poster-deco" aria-hidden="true"><span className="ob-planet" /><span className="ob-ring r1" /><span className="ob-ring r2" /><span className="ob-star s1">+</span><span className="ob-star s2">+</span><span className="ob-star s3">+</span><span className="ob-slash" /><span className="ob-side-word display">SOUND IN ORBIT</span></div>
          <div className="ob-brand"><AeroMark size={38} /><div><span className="display">AERO</span><small>航迹频率 · MUSIC PRESS</small></div></div>
          <div className="ob-copy">
            <div className="kicker">WELCOME ABOARD / 欢迎登舰 · ISSUE 004</div>
            <h1>{step === 'welcome' ? <><span>让曲库</span><span>开始发声。</span></> : <><span>先给唱片</span><span>一个书架。</span></>}</h1>
            <p>{step === 'welcome' ? '一张会发声的轨道刊物。Aero 不搬移、不上传、不改写你的音乐，只在原处为每一张唱片排好版，让它们触手可及。' : '选择一个装有音频的文件夹。Aero 只读取它来识别标签、封面与歌词，原始文件始终只读，可随时撤销授权。'}</p>
            <div className="ob-options"><span><i>01</i>选音乐目录 <b>必做</b></span><span><i>02</i>接入音乐来源 <b>可选</b></span><span><i>03</i>识别 HOI4 电台 <b>可选</b></span></div>
          </div>
          <div className="ob-foot"><span className="mono">LOCAL FILES ONLY · READ-ONLY SOURCE · SHARED AUDIO</span><span className="ob-page mono">{step === 'welcome' ? '00 / 02' : '01 / 02'}</span></div>
        </section>
        <section className="ob-panel">
          <button className="ob-skip" onClick={() => skip()}><span>跳过引导</span><Icon name="x" size={15} /></button>
          {step === 'welcome' ? (
            <div className="ob-welcome">
              <div className="ob-step-mark"><span className="display">A</span><div><span className="kicker">STEP 01 / 出发之前</span><h2>三步，或者直接开始</h2></div></div>
              <div className="ob-menu">
                <button className="ob-primary-action" onClick={() => setStep('folder')}><span className="ob-action-no display">01</span><span className="ob-action-text"><b>选择音乐文件夹</b><small>建立你的本地曲库 · 推荐从这里开始</small></span><span className="ob-action-arrow"><Icon name="arrowRight" size={19} /></span></button>
                <button className="ob-secondary-action" onClick={() => skip('/sources')}><span className="ob-action-no display">02</span><span className="ob-action-text"><b>接入音乐来源与账号</b><small>可选 · 接入 Navidrome、Audius、Internet Archive 等外部曲库与官方试听</small></span><span className="ob-action-arrow"><Icon name="chevronRight" size={18} /></span></button>
                <button className="ob-secondary-action" onClick={() => skip('/radio')}><span className="ob-action-no display">03</span><span className="ob-action-text"><b>识别 HOI4 游戏电台</b><small>可选 · 玩家专区，只读扫描游戏目录；日常听歌可跳过此项</small></span><span className="ob-action-arrow"><Icon name="chevronRight" size={18} /></span></button>
              </div>
              <div className="ob-trust"><Icon name="shield" size={18} /><p>音乐文件只读、曲库只在本机、离线模式一键关闭全部外发。没有账号也能完整使用本地播放。</p></div>
            </div>
          ) : (
            <div className="ob-folder">
              <div className="ob-step-mark"><span className="display">B</span><div><span className="kicker">STEP 02 / 授权音乐目录</span><h2>把音乐放在哪里？</h2></div></div>
              {addedPath ? <ScanStatus addedPath={addedPath} onReset={() => { setAddedPath(null); setPath(''); }} onSkip={() => skip()} /> : (
                <div className="ob-folder-pick-wrap">
                  <div className="ob-folder-pick">
                    <div className="ob-folder-visual" aria-hidden="true"><span className="ob-folder-back" /><span className="ob-folder-front"><Icon name="folder" size={34} /></span><i className="mono">MP3 · FLAC · M4A · AAC · OGG · OPUS · WAV</i></div>
                    <button className="btn btn-gold btn-lg ob-browse" onClick={() => void pick()} disabled={busy}><Icon name="folder" size={18} />{busy ? '正在打开文件夹选择器…' : '浏览并选择文件夹'}</button>
                    <div className="ob-or"><span>或直接填写本机目录</span></div>
                    <div className="ob-path-row"><input className="input mono" aria-label="音乐文件夹路径" placeholder="例如 D:\\Music" value={path} onChange={(e) => setPath(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') void start(); }} /><button className="btn btn-primary" onClick={() => void start()} disabled={busy || !path.trim()}>{busy ? '处理中…' : '添加并扫描'}</button></div>
                    <div className="ob-small-actions"><button className="btn btn-quiet" onClick={() => setStep('welcome')}><Icon name="chevronLeft" size={15} />返回</button><button className="link-btn" onClick={() => skip('/library')}>稍后再添加，先看看空曲库</button></div>
                  </div>
                </div>
              )}
              {localError ? <div className="inline-error" role="alert"><Icon name="alert" size={17} /><span>{localError}</span></div> : null}
              {busy && !addedPath ? <Spinner label="正在处理…" /> : null}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}
