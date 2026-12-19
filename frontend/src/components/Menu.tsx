import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { Icon, type IconName } from './Icon';

export interface MenuItem { label?: string; icon?: IconName; onSelect?: () => void; danger?: boolean; disabled?: boolean; divider?: boolean; hint?: string }

export function FloatingMenu({ x, y, items, onClose, minWidth = 204, labelledBy }: { x: number; y: number; items: MenuItem[]; onClose: () => void; minWidth?: number; labelledBy?: string }) {
  const ref = useRef<HTMLDivElement>(null); const [pos, setPos] = useState({ left: x, top: y });
  useLayoutEffect(() => {
    const el = ref.current; if (!el) return; const r = el.getBoundingClientRect();
    let left = x, top = y; if (left + r.width > window.innerWidth - 8) left = Math.max(8, window.innerWidth - r.width - 8);
    if (top + r.height > window.innerHeight - 8) top = Math.max(8, window.innerHeight - r.height - 8);
    setPos({ left, top });
  }, [x, y]);
  useEffect(() => {
    const away = (e: PointerEvent) => { if (ref.current && !ref.current.contains(e.target as Node)) onClose(); };
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); onClose(); } if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { const btns = Array.from(ref.current?.querySelectorAll<HTMLButtonElement>('button:not([disabled])') || []); if (!btns.length) return; e.preventDefault(); const cur = btns.indexOf(document.activeElement as HTMLButtonElement); const n = e.key === 'ArrowDown' ? (cur + 1) % btns.length : (cur - 1 + btns.length) % btns.length; btns[n].focus(); } };
    document.addEventListener('pointerdown', away, true); document.addEventListener('keydown', key, true); window.addEventListener('blur', onClose); window.addEventListener('resize', onClose);
    const t = window.setTimeout(() => ref.current?.querySelector<HTMLButtonElement>('button:not([disabled])')?.focus(), 10);
    return () => { window.clearTimeout(t); document.removeEventListener('pointerdown', away, true); document.removeEventListener('keydown', key, true); window.removeEventListener('blur', onClose); window.removeEventListener('resize', onClose); };
  }, [onClose]);
  const rows: ReactNode[] = [];
  items.forEach((it, i) => {
    if (it.divider) { rows.push(<div key={`d${i}`} className="menu-divider" role="separator" />); return; }
    rows.push(<button key={i} type="button" role="menuitem" className={`menu-item ${it.danger ? 'danger' : ''}`} disabled={it.disabled} onClick={() => { onClose(); it.onSelect?.(); }}><span className="menu-ico">{it.icon ? <Icon name={it.icon} size={16} /> : null}</span><span className="menu-label">{it.label}</span>{it.hint ? <span className="menu-hint">{it.hint}</span> : null}</button>);
  });
  return createPortal(<div ref={ref} className="float-menu" role="menu" aria-labelledby={labelledBy} style={{ left: pos.left, top: pos.top, minWidth }}>{rows}</div>, document.body);
}

export function ActionMenu({ items, label = '更多操作', icon = 'more', buttonClass = 'ic-btn', size = 18, title, id }: { items: MenuItem[]; label?: string; icon?: IconName; buttonClass?: string; size?: number; title?: string; id?: string }) {
  const [open, setOpen] = useState<{ x: number; y: number } | null>(null); const btnRef = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={btnRef} id={id} type="button" className={buttonClass} aria-label={label} aria-haspopup="menu" aria-expanded={!!open} title={title || label} data-tip={buttonClass.includes('ic-btn') ? (title || label) : undefined} onClick={(e) => { e.stopPropagation(); if (open) { setOpen(null); return; } const r = btnRef.current!.getBoundingClientRect(); setOpen({ x: r.right - 210, y: r.bottom + 6 }); }}>
        <Icon name={icon} size={size} />
      </button>
      {open ? <FloatingMenu x={open.x} y={open.y} items={items} onClose={() => setOpen(null)} labelledBy={id} /> : null}
    </>
  );
}
