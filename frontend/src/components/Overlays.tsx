import { useEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { store, useAero, type Toast } from '../lib/store';
import { Icon, type IconName } from './Icon';

export function ToastHost() {
  const { ui } = useAero();
  return (
    <div className="toast-host" role="region" aria-label="通知" aria-live="polite">
      {ui.toasts.map((t: Toast) => (
        <div key={t.id} className={`toast toast-${t.kind}`} role={t.kind === 'error' ? 'alert' : 'status'}>
          <span className="toast-bar" aria-hidden="true" />
          <span className="toast-icon"><Icon name={t.kind === 'error' || t.kind === 'warn' ? 'alert' : t.kind === 'success' ? 'check' : 'info'} size={17} /></span>
          <div className="toast-body"><div className="toast-title">{t.title}</div>{t.body ? <div className="toast-text">{t.body}</div> : null}</div>
          {t.actionLabel && t.actionRun ? <button className="toast-action" onClick={() => { t.actionRun?.(); store.dismissToast(t.id); }}>{t.actionLabel}</button> : null}
          <button className="toast-close" aria-label="关闭通知" onClick={() => store.dismissToast(t.id)}><Icon name="x" size={15} /></button>
        </div>
      ))}
    </div>
  );
}

export function Modal({ open, title, kicker, onClose, children, footer, width = 540, className = '', labelledBy }: { open: boolean; title: string; kicker?: string; onClose: () => void; children: ReactNode; footer?: ReactNode; width?: number; className?: string; labelledBy?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const prev = document.activeElement as HTMLElement | null;
    const node = ref.current; if (!node) return;
    const first = node.querySelector<HTMLElement>('[data-autofocus], input:not([type=hidden]):not([disabled]), select, textarea, button:not([disabled])');
    window.setTimeout(() => { (node.querySelector<HTMLElement>('[data-autofocus]') || first || node).focus(); }, 30);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') { e.stopPropagation(); onClose(); }
      if (e.key === 'Tab') {
        const els = Array.from(node.querySelectorAll<HTMLElement>('button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], [tabindex="0"]')).filter((el) => el.offsetParent !== null);
        if (!els.length) return; const firstEl = els[0], lastEl = els[els.length - 1];
        if (e.shiftKey && (document.activeElement === firstEl || document.activeElement === node)) { e.preventDefault(); lastEl.focus(); }
        else if (!e.shiftKey && document.activeElement === lastEl) { e.preventDefault(); firstEl.focus(); }
      }
    };
    node.addEventListener('keydown', onKey);
    return () => { node.removeEventListener('keydown', onKey); prev?.focus?.(); };
  }, [open, onClose]);
  if (!open) return null;
  return createPortal(
    <div className="modal-scrim" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
      <div ref={ref} className={`modal ${className}`} style={{ maxWidth: width }} role="dialog" aria-modal="true" aria-labelledby={labelledBy || 'aero-modal-title'} tabIndex={-1}>
        <div className="modal-bar" aria-hidden="true" />
        <header className="modal-head">
          <div><div className="kicker modal-kicker">{kicker || 'AERO CONTROL'}</div><h2 id={labelledBy || 'aero-modal-title'}>{title}</h2></div>
          <button className="ic-btn" aria-label="关闭对话框" onClick={onClose}><Icon name="x" size={19} /></button>
        </header>
        <div className="modal-content">{children}</div>
        {footer ? <footer className="modal-foot">{footer}</footer> : null}
      </div>
    </div>, document.body);
}

export function ConfirmHost() {
  const { ui } = useAero(); const c = ui.confirm;
  const [busy, setBusy] = useState(false);
  useEffect(() => { setBusy(false); }, [c]);
  if (!c) return null;
  const close = () => { if (!busy) c.resolve(false); };
  return (
    <Modal open title={c.title} kicker="CONFIRM / 操作确认" onClose={close} width={470}
      footer={<><button className="btn btn-quiet" onClick={close} disabled={busy}>{c.cancelLabel || '先不操作'}</button><button className={`btn ${c.danger ? 'btn-primary' : 'btn-dark'}`} data-autofocus onClick={() => c.resolve(true)}>{c.confirmLabel || '确认'}</button></>}>
      {c.body ? <p className="confirm-body">{c.body}</p> : null}
    </Modal>
  );
}

export function PromptHost() {
  const { ui } = useAero(); const p = ui.prompt; const [value, setValue] = useState('');
  useEffect(() => { setValue(p?.initial || ''); }, [p]);
  if (!p) return null;
  const submit = () => { const v = value.trim(); if (!v) return; p.resolve(v); };
  return (
    <Modal open title={p.title} kicker="INPUT / 填写" onClose={() => p.resolve(null)} width={460}
      footer={<><button className="btn btn-quiet" onClick={() => p.resolve(null)}>取消</button><button className="btn btn-primary" disabled={!value.trim()} onClick={submit}>{p.confirmLabel || '确定'}</button></>}>
      <div className="field"><label htmlFor="aero-prompt-input">{p.label}</label><input id="aero-prompt-input" className="input" data-autofocus value={value} placeholder={p.placeholder} maxLength={120} onChange={(e) => setValue(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') submit(); }} />{p.hint ? <span className="hint">{p.hint}</span> : null}</div>
    </Modal>
  );
}

export function EmptyState({ icon = 'record', title, body, action, compact = false }: { icon?: IconName; title: string; body?: string; action?: ReactNode; compact?: boolean }) {
  return (
    <div className={`empty-state ${compact ? 'compact' : ''}`}>
      <div className="empty-glyph" aria-hidden="true"><span className="empty-glyph-line" /><Icon name={icon} size={compact ? 26 : 34} strokeWidth={1.4} /><span className="empty-glyph-dot" /></div>
      <h3>{title}</h3>{body ? <p>{body}</p> : null}{action ? <div className="empty-action">{action}</div> : null}
    </div>
  );
}

export function Spinner({ label = '正在加载' }: { label?: string }) {
  return <div className="spinner-wrap" role="status"><span className="spinner-ring spin" aria-hidden="true" /><span>{label}</span></div>;
}

export function InlineError({ error, onRetry }: { error: any; onRetry?: () => void }) {
  const title = typeof error === 'string' ? error : error?.message || '发生错误';
  return <div className="inline-error" role="alert"><Icon name="alert" size={18} /><span>{title}</span>{onRetry ? <button className="btn btn-sm" onClick={onRetry}><Icon name="refresh" size={14} />重试</button> : null}</div>;
}
