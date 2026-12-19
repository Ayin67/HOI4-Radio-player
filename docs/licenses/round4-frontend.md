# Round 4 · Frontend dependency, font and asset register

> Scope: packages installed under `frontend/` (npm, not Cargo). Rust third-party inventory remains [`docs/licenses.md`](../licenses.md) from Round 3. Every package was installed locally from the public npm registry; no CDN/font/script is fetched at runtime. Built web assets live in gitignored `frontend/dist/` (≈6.5 MiB, includes all font slices for offline use). `frontend/package-lock.json` pins resolved versions and integrity hashes.

## Runtime dependencies bundled in the web build

| Package | Version | License | Purpose |
|---|---|---|---|
| react / react-dom | 19.3.1 | MIT | UI runtime |
| @fontsource-variable/noto-sans-sc | 5.3.2 | OFL-1.1 (font) / MIT (package) | Bundled Simplified Chinese variable sans (body, lyrics, headings fallback) |
| @fontsource/oswald | 5.3.0 | OFL-1.1 (font) / MIT (package) | Bundled condensed display weights 500/600/700 |
| @fontsource/ibm-plex-mono | 5.3.2 | OFL-1.1 (font) / MIT (package) | Bundled tabular numeric/diagnostic mono weights 400/500/600 |
| music-metadata | 13.6.1 | MIT | Device runtime only: parse real audio tags, covers and duration in browser via dynamic chunks |
| pinyin-pro | 3.29.5 | MIT | Device runtime only: offline pinyin & initials search on local imported tracks |
| ws | 8.23.3 | MIT | Declared but unused by current SSE gateway (retained harmlessly; remove in Round 5 pruning) |

## Development-only tools (not required at runtime, not embedded in UI)

| Package | Version | License | Purpose |
|---|---|---|---|
| vite | 8.4.4 | MIT | Production bundling / dev server |
| @vitejs/plugin-react | 6.3.1 | MIT | JSX transform |
| typescript | 5.9.3 | Apache-2.0 | Type checking |
| electron | 45.8.1 | MIT | Optional Windows desktop shell (Chromium + Node main process); binary downloaded to node_modules only, not committed |
| playwright-core | 1.66.0 | Apache-2.0 | Automated real-render screenshots, smoke and performance scripts (drives installed Edge) |
| @types/react, @types/react-dom, @types/ws | 19.3.4 / 19.3.0 / 8.18.2 | MIT | Type declarations |

## Original assets produced this round

- **Synthetic review library** (`scripts/round4/gen_demo_library.py` → gitignored `.tmp/round4/music/`): 17 instrumental miniatures, six 640×640 album artworks, fictional album/artist names, original bilingual lyrics and synthetic waveforms are **generated from code in this repository**. No commercial recording, real album art, existing lyric or trademark was copied. Output is review/test fixture material and is not shipped in the frontend bundle or package.
- **Brand mark / PWA icons**: original SVG mark authored in `src/components/Icon.tsx` & `public/favicon.svg`; PNG icons rendered from the same geometry (`public/icons/icon-192.png`, `icon-512.png`).
- **Line icon set**: original 24×24 SVG strokes in `src/components/Icon.tsx`, no third-party icon font/library.
- **Generated listening poster**: built at runtime from real backend statistics; exported SVG only on explicit user action.
- UI screenshots in `docs/evidence/round4/screenshots/` show the author's own synthetic test data only.
