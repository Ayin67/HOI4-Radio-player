import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import '@fontsource-variable/noto-sans-sc/index.css';
import '@fontsource/oswald/500.css';
import '@fontsource/oswald/600.css';
import '@fontsource/oswald/700.css';
import '@fontsource/ibm-plex-mono/400.css';
import '@fontsource/ibm-plex-mono/500.css';
import '@fontsource/ibm-plex-mono/600.css';
import './styles/tokens.css';
import './styles/base.css';
import './styles/layout.css';
import './styles/pages.css';
import './styles/library.css';
import './styles/overlays.css';
import './styles/now.css';
import './styles/radio.css';
import './styles/sources.css';
import './styles/settings.css';
import './styles/responsive.css';
import './styles/round5.css';
import { cachedTheme, applyTheme } from './lib/theme';
import App from './App';

// Avoid a flash of the wrong theme before the backend answers.
const cached = cachedTheme();
try { applyTheme(cached); } catch { /* first render before DOM is ready */ }

createRoot(document.getElementById('root')!).render(<StrictMode><App /></StrictMode>);

// Offline shell for the installable PWA / mobile edition. Never caches /api.
if ('serviceWorker' in navigator && (import.meta as any).env?.PROD) {
  window.addEventListener('load', () => { navigator.serviceWorker.register('/sw.js').catch(() => { /* PWA enhancement only */ }); });
}
