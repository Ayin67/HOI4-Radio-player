import type { CSSProperties, ReactNode } from 'react';

export type IconName =
  | 'home' | 'search' | 'record' | 'radio' | 'sliders' | 'heart' | 'heartFill' | 'play' | 'pause' | 'skipBack' | 'skipForward'
  | 'shuffle' | 'repeat' | 'repeatOne' | 'queue' | 'volume' | 'volumeLow' | 'mute' | 'mic' | 'sun' | 'moon' | 'monitor'
  | 'chevronLeft' | 'chevronRight' | 'chevronDown' | 'chevronUp' | 'more' | 'plus' | 'minus' | 'x' | 'check' | 'folder'
  | 'globe' | 'disc' | 'trash' | 'edit' | 'download' | 'upload' | 'shield' | 'database' | 'timer' | 'info' | 'alert'
  | 'refresh' | 'grip' | 'external' | 'sort' | 'grid' | 'list' | 'sparkles' | 'clock' | 'wave' | 'user' | 'palette'
  | 'lock' | 'wifiOff' | 'zap' | 'arrowRight' | 'history' | 'settings' | 'library' | 'logout' | 'eye' | 'focus' | 'link'
  | 'volumeOff' | 'broadcast' | 'quote' | 'headphones' | 'layers' | 'flag' | 'circle' | 'dot' | 'playlist' | 'expand' | 'satellite';

const P: Record<IconName, ReactNode> = {
  home: <><path d="M3 11.2 12 3l9 8.2" /><path d="M5.5 9.8V21h13V9.8" /><path d="M10 21v-6h4v6" /></>,
  search: <><circle cx="10.8" cy="10.8" r="6.8" /><path d="m16 16 5 5" /></>,
  record: <><circle cx="12" cy="12" r="9" /><circle cx="12" cy="12" r="2.6" /><path d="M12 3a9 9 0 0 1 9 9" /></>,
  radio: <><circle cx="12" cy="13" r="2.2" fill="currentColor" stroke="none" /><path d="M7.4 8.4a6.6 6.6 0 0 0 0 9.2M16.6 8.4a6.6 6.6 0 0 1 0 9.2M4.3 5.3a11 11 0 0 0 0 15.4M19.7 5.3a11 11 0 0 1 0 15.4" /></>,
  sliders: <><path d="M4 7h8M16 7h4M4 17h4M12 17h8" /><circle cx="14" cy="7" r="2.2" /><circle cx="10" cy="17" r="2.2" /></>,
  heart: <path d="M12 20.3S3.6 15.4 3.6 9.2A4.7 4.7 0 0 1 12 6.3a4.7 4.7 0 0 1 8.4 2.9c0 6.2-8.4 11.1-8.4 11.1Z" />,
  heartFill: <path d="M12 20.3S3.6 15.4 3.6 9.2A4.7 4.7 0 0 1 12 6.3a4.7 4.7 0 0 1 8.4 2.9c0 6.2-8.4 11.1-8.4 11.1Z" fill="currentColor" stroke="none" />,
  play: <path d="M7 4.5v15l12-7.5Z" fill="currentColor" stroke="none" />,
  pause: <><rect x="6.2" y="4.5" width="4" height="15" fill="currentColor" stroke="none" /><rect x="13.8" y="4.5" width="4" height="15" fill="currentColor" stroke="none" /></>,
  skipBack: <><path d="M5.5 5v14" strokeWidth="2.2" /><path d="M19 5.2v13.6L8.6 12Z" fill="currentColor" stroke="none" /></>,
  skipForward: <><path d="M18.5 5v14" strokeWidth="2.2" /><path d="M5 5.2v13.6L15.4 12Z" fill="currentColor" stroke="none" /></>,
  shuffle: <><path d="M3 7h3.4c4.8 0 6.4 10 11.2 10H21M3 17h3.4c1.5 0 2.7-1 3.7-2.3M13.9 8.7C14.9 7.8 16 7 17.6 7H21" /><path d="m18.5 4 3 3-3 3M18.5 14l3 3-3 3" /></>,
  repeat: <><path d="m17 2.8 3.2 3.1L17 9" /><path d="M3.8 11.4V8.5A2.6 2.6 0 0 1 6.4 6h13.4M7 21.2 3.8 18 7 15" /><path d="M20.2 12.6v2.9a2.6 2.6 0 0 1-2.6 2.6H4.2" /></>,
  repeatOne: <><path d="m17 2.8 3.2 3.1L17 9" /><path d="M3.8 11.4V8.5A2.6 2.6 0 0 1 6.4 6h13.4M7 21.2 3.8 18 7 15" /><path d="M20.2 12.6v2.9a2.6 2.6 0 0 1-2.6 2.6H4.2" /><path d="M11.3 10.4 12.8 9.4v5.2" strokeWidth="1.6" /></>,
  queue: <><path d="M4 6.5h16M4 12h10M4 17.5h7" /><path d="M15.5 15.5v5l4.2-2.5Z" fill="currentColor" stroke="none" /></>,
  volume: <><path d="M4 9.5h3.4L12 5.4v13.2L7.4 14.5H4Z" /><path d="M15.5 8.6a5 5 0 0 1 0 6.8M18.2 6a8.6 8.6 0 0 1 0 12" /></>,
  volumeLow: <><path d="M4 9.5h3.4L12 5.4v13.2L7.4 14.5H4Z" /><path d="M15.5 8.6a5 5 0 0 1 0 6.8" /></>,
  mute: <><path d="M4 9.5h3.4L12 5.4v13.2L7.4 14.5H4Z" /><path d="m16 9.2 5 5.6M21 9.2l-5 5.6" /></>,
  volumeOff: <><path d="M4 9.5h3.4L12 5.4v13.2L7.4 14.5H4Z" /><path d="m16 9.2 5 5.6M21 9.2l-5 5.6" /></>,
  mic: <><rect x="9" y="2.8" width="6" height="11.2" rx="3" /><path d="M5.5 11.5a6.5 6.5 0 0 0 13 0M12 18v3.2M8.5 21.2h7" /></>,
  sun: <><circle cx="12" cy="12" r="3.8" /><path d="M12 2.5v2.3M12 19.2v2.3M2.5 12h2.3M19.2 12h2.3M5.3 5.3l1.6 1.6M17.1 17.1l1.6 1.6M5.3 18.7l1.6-1.6M17.1 6.9l1.6-1.6" /></>,
  moon: <path d="M20.3 14.7A8.5 8.5 0 0 1 9.3 3.7a8.6 8.6 0 1 0 11 11Z" />,
  monitor: <><rect x="2.8" y="4" width="18.4" height="12.5" rx="1" /><path d="M8.5 20.5h7M12 16.5v4" /></>,
  chevronLeft: <path d="m15 5-7 7 7 7" />,
  chevronRight: <path d="m9 5 7 7-7 7" />,
  chevronDown: <path d="m5 9 7 7 7-7" />,
  chevronUp: <path d="m5 15 7-7 7 7" />,
  more: <><circle cx="5" cy="12" r="1.4" fill="currentColor" stroke="none" /><circle cx="12" cy="12" r="1.4" fill="currentColor" stroke="none" /><circle cx="19" cy="12" r="1.4" fill="currentColor" stroke="none" /></>,
  plus: <path d="M12 4.5v15M4.5 12h15" />,
  minus: <path d="M4.5 12h15" />,
  x: <path d="m5.2 5.2 13.6 13.6M18.8 5.2 5.2 18.8" />,
  check: <path d="m4.5 12.5 4.8 4.8L19.7 6.7" />,
  folder: <><path d="M2.8 6.2A1.4 1.4 0 0 1 4.2 4.8h5l2.2 2.5h8.4a1.4 1.4 0 0 1 1.4 1.4v9.6a1.4 1.4 0 0 1-1.4 1.4H4.2a1.4 1.4 0 0 1-1.4-1.4Z" /><path d="M2.8 10h18.4" /></>,
  globe: <><circle cx="12" cy="12" r="9" /><path d="M3 12h18M12 3c2.7 2.6 4 6 4 9s-1.3 6.4-4 9c-2.7-2.6-4-6-4-9s1.3-6.4 4-9Z" /></>,
  disc: <><circle cx="12" cy="12" r="9" /><circle cx="12" cy="12" r="1.4" fill="currentColor" stroke="none" /><path d="M12 6.5a5.5 5.5 0 0 1 5.5 5.5" /></>,
  trash: <><path d="M4 6.5h16M9 6.5V3.8h6v2.7M6.2 6.5l.9 14h9.8l.9-14M10 10.5v6.2M14 10.5v6.2" /></>,
  edit: <><path d="m4 20 1-4.2L16.4 4.4a1.6 1.6 0 0 1 2.3 0l.9.9a1.6 1.6 0 0 1 0 2.3L8.2 19Z" /><path d="m14.5 6.3 3.2 3.2M4.9 15.8l3.3 3.3" /></>,
  download: <><path d="M12 3v12M7.2 10.5 12 15.3l4.8-4.8M4 20.5h16" /></>,
  upload: <><path d="M12 16V4M7.2 8.7 12 3.9l4.8 4.8M4 20.5h16" /></>,
  shield: <><path d="M12 2.8 20 6v6.2c0 4.6-3.3 7.6-8 9-4.7-1.4-8-4.4-8-9V6Z" /><path d="m8.5 12 2.4 2.4 4.6-4.8" /></>,
  database: <><ellipse cx="12" cy="5.5" rx="8" ry="3" /><path d="M4 5.5v6.3c0 1.7 3.6 3 8 3s8-1.3 8-3V5.5M4 11.8V18c0 1.7 3.6 3 8 3s8-1.3 8-3v-6.2" /></>,
  timer: <><circle cx="12" cy="13.5" r="7.6" /><path d="M12 9.3v4.2l2.5 1.8M9.2 2.8h5.6M12 2.8v3.1M18.4 6.2l1.6-1.4" /></>,
  info: <><circle cx="12" cy="12" r="9" /><path d="M12 10.8v5.4M12 7.2v.2" strokeWidth="2.2" /></>,
  alert: <><path d="M12 3 22 20.5H2Z" /><path d="M12 9.2v5M12 17v.2" strokeWidth="2.1" /></>,
  refresh: <><path d="M20 5.2v5h-5" /><path d="M19.1 10.2A7.8 7.8 0 1 0 20 14" /></>,
  grip: <><circle cx="9" cy="6" r="1.3" fill="currentColor" stroke="none" /><circle cx="15" cy="6" r="1.3" fill="currentColor" stroke="none" /><circle cx="9" cy="12" r="1.3" fill="currentColor" stroke="none" /><circle cx="15" cy="12" r="1.3" fill="currentColor" stroke="none" /><circle cx="9" cy="18" r="1.3" fill="currentColor" stroke="none" /><circle cx="15" cy="18" r="1.3" fill="currentColor" stroke="none" /></>,
  external: <><path d="M13.5 4H20v6.5M20 4 11 13M9 5H4.5v14.5H19V15" /></>,
  sort: <><path d="M7 4.5v15M3.5 8 7 4.5 10.5 8M17 19.5v-15M13.5 16 17 19.5 20.5 16" /></>,
  grid: <><rect x="3.5" y="3.5" width="7" height="7" /><rect x="13.5" y="3.5" width="7" height="7" /><rect x="3.5" y="13.5" width="7" height="7" /><rect x="13.5" y="13.5" width="7" height="7" /></>,
  list: <><path d="M8.5 6h12M8.5 12h12M8.5 18h12" /><circle cx="4.2" cy="6" r="1.1" fill="currentColor" stroke="none" /><circle cx="4.2" cy="12" r="1.1" fill="currentColor" stroke="none" /><circle cx="4.2" cy="18" r="1.1" fill="currentColor" stroke="none" /></>,
  sparkles: <><path d="m11 3 1.8 5.2L18 10l-5.2 1.8L11 17l-1.8-5.2L4 10l5.2-1.8ZM19 14l.9 2.3L22 17l-2.1.9L19 20l-.9-2.1L16 17l2.1-.7Z" /></>,
  clock: <><circle cx="12" cy="12" r="9" /><path d="M12 6.8V12l3.4 2.2" /></>,
  wave: <><path d="M2.5 12h2.2l1.6-5 2.6 11 3-15 2.8 14.5 2.2-8 1.8 2.5h3.8" /></>,
  user: <><circle cx="12" cy="8" r="4" /><path d="M4 21c.5-4.2 3.7-6.8 8-6.8s7.5 2.6 8 6.8" /></>,
  palette: <><path d="M12 3a9 9 0 0 0 0 18c1.5 0 2-1 1.6-2-.5-1.4.3-2.4 1.8-2.4h2.1A3.5 3.5 0 0 0 21 13 9.3 9.3 0 0 0 12 3Z" /><circle cx="7.7" cy="11" r="1" fill="currentColor" stroke="none" /><circle cx="10" cy="7.3" r="1" fill="currentColor" stroke="none" /><circle cx="14.7" cy="7.7" r="1" fill="currentColor" stroke="none" /><circle cx="17.1" cy="11.5" r="1" fill="currentColor" stroke="none" /></>,
  lock: <><rect x="4.5" y="10.5" width="15" height="10.5" rx="1.2" /><path d="M8 10.5V7.5a4 4 0 0 1 8 0v3M12 14.8v2.4" /></>,
  wifiOff: <><path d="M3 3l18 18M8.5 13.8a5 5 0 0 1 6.2-.6M5.4 10.2A10.6 10.6 0 0 1 9 8.3M12.5 5.3A11.5 11.5 0 0 1 21.2 9M1.8 6.3A15.7 15.7 0 0 1 6 4.2M12 19v.3" /></>,
  zap: <path d="M13.2 2.5 4 13.4h6.7L9.8 21.5 20 9.8h-7Z" />,
  arrowRight: <><path d="M3.5 12h16M13.5 6l6 6-6 6" /></>,
  history: <><path d="M3.6 5.2V11h5.8" /><path d="M4.4 11a8.2 8.2 0 1 1 1.3 7.7" /><path d="M12 7.5V12l3 1.9" /></>,
  settings: <><circle cx="12" cy="12" r="3.2" /><path d="M12 2.8v2.5M12 18.7v2.5M2.8 12h2.5M18.7 12h2.5M5.5 5.5l1.8 1.8M16.7 16.7l1.8 1.8M5.5 18.5l1.8-1.8M16.7 7.3l1.8-1.8" /></>,
  library: <><path d="M4 4v16M9 4v16" /><path d="m14 5 5.2 14.8" strokeWidth="2.2" /></>,
  logout: <><path d="M9.5 4H4.8v16h4.7M10 12h10.5M16.5 7.5 21 12l-4.5 4.5" /></>,
  eye: <><path d="M2 12s3.7-6.8 10-6.8S22 12 22 12s-3.7 6.8-10 6.8S2 12 2 12Z" /><circle cx="12" cy="12" r="2.8" /></>,
  focus: <><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" /><circle cx="12" cy="12" r="2.3" /></>,
  link: <><path d="M10 13.8a4.4 4.4 0 0 0 6.2 0l3-3a4.4 4.4 0 0 0-6.2-6.2l-1.4 1.4M14 10.2a4.4 4.4 0 0 0-6.2 0l-3 3a4.4 4.4 0 0 0 6.2 6.2l1.4-1.4" /></>,
  broadcast: <><circle cx="12" cy="12" r="2" /><path d="M8 8a5.7 5.7 0 0 0 0 8M16 8a5.7 5.7 0 0 1 0 8M5 5a10 10 0 0 0 0 14M19 5a10 10 0 0 1 0 14" /></>,
  quote: <><path d="M4 11h6v7H4v-4a7 7 0 0 1 4-6M14 11h6v7h-6v-4a7 7 0 0 1 4-6" /></>,
  headphones: <><path d="M4 14v-2a8 8 0 0 1 16 0v2" /><rect x="3" y="13" width="4.5" height="7" rx="1.2" /><rect x="16.5" y="13" width="4.5" height="7" rx="1.2" /></>,
  layers: <><path d="m12 3 9 5-9 5-9-5Z" /><path d="m3 12 9 5 9-5M3 16l9 5 9-5" /></>,
  flag: <><path d="M5 21V3.5M5 4.2c4.5-2 6.5 2.3 11 .4v8.6c-4.5 1.9-6.5-2.4-11-.4" /></>,
  circle: <circle cx="12" cy="12" r="8" />,
  dot: <circle cx="12" cy="12" r="3" fill="currentColor" stroke="none" />,
  playlist: <><path d="M4 6h11M4 11h11M4 16h6" /><path d="M15 18.8v-5.3l5-1v5.1" /><circle cx="13.4" cy="18.8" r="1.6" /><circle cx="18.4" cy="17.6" r="1.6" /></>,
  expand: <><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" /></>,
  satellite: <><path d="m8.5 8.5 7-7 7 7-7 7Z" /><path d="m8.5 15.5-3.8 3.8M12 12l-4 4M2.5 9.5l4.2 4.2M15.5 2.5l6 6M8.5 15.5l-4-4M15.5 8.5l4 4" /><circle cx="5.5" cy="18.5" r="2.2" /></>,
};

export function Icon({ name, size = 20, strokeWidth = 1.8, className = '', style, title }: { name: IconName; size?: number; strokeWidth?: number; className?: string; style?: CSSProperties; title?: string }) {
  return (
    <svg xmlns="http://www.w3.org/2000/svg" width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={strokeWidth} strokeLinecap="round" strokeLinejoin="round" className={`icon ${className}`} style={style} aria-hidden={title ? undefined : true} role={title ? 'img' : undefined} focusable="false">
      {title ? <title>{title}</title> : null}{P[name]}
    </svg>
  );
}

export function AeroMark({ size = 36, className = '' }: { size?: number; className?: string }) {
  return (
    <svg width={size} height={size} viewBox="0 0 64 64" className={`aero-mark ${className}`} aria-hidden="true">
      <rect x="1" y="1" width="62" height="62" fill="var(--print-navy)" />
      <circle cx="36" cy="34" r="18" fill="var(--print-red)" />
      <path d="M3 48 61 16" stroke="var(--print-cream)" strokeWidth="5.2" />
      <ellipse cx="35" cy="33" rx="27" ry="10" fill="none" stroke="var(--print-oldgold)" strokeWidth="2.4" transform="rotate(-22 35 33)" />
      <path d="M15 54h9M41 11h9" stroke="var(--print-cream)" strokeWidth="2.6" />
      <circle cx="48" cy="17" r="2.2" fill="var(--print-cream)" />
    </svg>
  );
}
