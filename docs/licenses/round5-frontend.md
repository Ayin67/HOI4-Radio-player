# Round 5 · Frontend, desktop package, font and asset register

> Scope: npm packages under `frontend/` and the Windows x64 portable release built from them. The Rust third-party inventory is unchanged from Round 3 and remains [`docs/licenses.md`](../licenses.md) (168 third-party crates, 0 missing license, 0 strong copyleft). **Round 7 final-build correction:** the daemon is no longer the Round-3 binary — Round 6 added the already-resolved `windows` crate features for SMTC and the final build was remapped/relinked. Final round-7 package SHA-256: `aero-daemon.exe` `8a5321c4d7843c04a2328c1835ea6b0cee5219fc1347d12acdb8395bfc606d13`, `aero.exe` `98c0bdbae69e1f49e1bcf0fa644e8e316ab57a5584cbd6a7bb5657a6e28034d6`; the old `3d2cb493…` fingerprint applied only to the pre-Round-6 backend zip. `frontend/package-lock.json` pins every resolved npm version and integrity hash. No CDN, font, script or icon is fetched at runtime; the three OFL font packages below are bundled offline.

## 1. Libraries actually shipped inside the web build / `resources/app.asar`

`frontend/package.json` declares **zero production dependencies**; all of the following are bundled at build time into static assets inside the asar and are listed here for licence accounting.

| Package | Version | License | Role in shipped bundle |
|---|---|---|---|
| react / react-dom | 19.3.1 | MIT | UI runtime |
| @fontsource-variable/noto-sans-sc | 5.3.2 | OFL-1.1 (font) / MIT (package) | Offline Simplified Chinese variable sans (body, lyrics, fallbacks) |
| @fontsource/oswald | 5.3.0 | OFL-1.1 (font) / MIT (package) | Offline condensed display weights 500/600/700; Latin subsets 600/700 are also embedded as base64 in exported Almanac SVG/PNG |
| @fontsource/ibm-plex-mono | 5.3.2 | OFL-1.1 (font) / MIT (package) | Offline tabular mono weights 400/500/600; Latin 400/500 embedded in exported Almanac SVG/PNG |
| music-metadata | 13.6.1 | MIT | Device PWA runtime only: parse real audio tags, embedded covers and duration in browser |
| pinyin-pro | 3.29.5 | MIT | Device PWA runtime only: offline pinyin and initials search on imported tracks |
| Electron runtime | 45.8.1 | MIT | `AeroMusic.exe` + Chromium/Node runtime. Its `LICENSE` and `LICENSES.chromium.html` are kept verbatim in the package root. No Electron npm source or node_modules is shipped. |

Removed since Round 4: `ws` and `@types/ws` were declared but unused; both are deleted. `dependencies` is now `{}`; every build/test tool moved to `devDependencies` so the packaged asar contains only `dist/`, `electron/main.cjs`, `electron/preload.cjs`, `server/gateway.mjs`, `package.json` and `LICENSE` (221 asar entries including directories, 7.19 MB).

## 2. Development / packaging-only tools (not shipped in asar)

| Package | Version | License | Purpose |
|---|---|---|---|
| vite | 8.4.4 | MIT | Production bundling and dev server |
| @vitejs/plugin-react | 6.3.1 | MIT | JSX transform |
| typescript | 5.9.3 | Apache-2.0 | Strict type checking |
| electron | 45.8.1 | MIT | Source of the official Windows x64 runtime binary used by Packager |
| @electron/packager | 20.3.1 | BSD-2-Clause | Creates the portable Windows application, renames the executable, builds `app.asar`, injects icon/version metadata and copies the extra resources |
| playwright-core | 1.66.0 | Apache-2.0 | Drives installed Edge / packaged Electron over CDP for smoke, screenshots, performance, startup, energy and soak evidence. Not used at runtime. |
| @types/react, @types/react-dom | 19.3.4 / 19.3.0 | MIT | Type declarations |

`@electron/packager` pulls 39 transitive npm packages into `node_modules` for the build only; none are copied into `resources/app.asar` (verified by listing the asar: top-level entries are only `dist`, `electron`, `server`, `package.json`, `LICENSE`).

## 3. Original visual assets authored this round (no third-party artwork)

- **Aero app icon** — source [`docs/design/aero-app-icon.svg`](../design/aero-app-icon.svg): navy field, oxidised-red planet, cream press slash, old-gold orbit, registration ticks and dot. Generated from that geometry: `assets/aero.ico` (16/24/32/48/64/128/256 px, rounded transparent corners, embedded into `AeroMusic.exe` and copied to `resources/aero.ico`), `frontend/public/icons/icon-192.png`, `icon-512.png`, `apple-touch-icon.png` (full-bleed maskable-safe square) and updated `favicon.svg`. The earlier orange/cyan ICO was replaced because it did not match the in-app mark.
- **Four original aerospace line drawings** — [`frontend/src/components/LineArt.tsx`](../../frontend/src/components/LineArt.tsx), one 320×200 grid and pen weight: Sputnik (PS-1 sphere, seams, four swept-back whips) → Now Playing / loading splash; Voyager (high-gain dish, decagonal bus, golden record, lattice booms, RTG) → Radio Golden Record card; Dongfanghong-1 (faceted polyhedral silhouette, four whips, broadcast notes) → Orbital Radio tuner and morning scene; Cassini (dish, Huygens saucer, bus, magnetometer truss, RPW whips, ringed Saturn) → sleep modal and night scene. All vector paths were authored from scratch in this repository; no official emblem, third-party icon set, copyrighted poster or traced image is used.
- **Weekly Listening Almanac poster** — generated at runtime by `src/lib/almanacPoster.ts` from real local history. Three original low-saturation print palettes (night navy / letterpress paper / telemetry blue-white) pass AA checks in `tests/round5.unit.test.mjs`; no gradients, filters, blur or external URLs. Sample exports of the author's synthetic review history: `docs/evidence/round5/exports/aero-listening-almanac-sample.svg` and `.png` (2400×3000).
- **Round-4 synthetic review library** (`scripts/round4/gen_demo_library.py`, gitignored `.tmp/round4/music`) remains test-only: 17 instrumental miniatures, six geometric covers, fictional names, self-written bilingual lyrics. Not present in any release zip/asar (zip hygiene check `forbiddenEntries: []`).
- **Icons in `Icon.tsx`** — original 24×24 strokes, unchanged licence status (project MIT).
- **Screenshots** `docs/evidence/round5/screenshots/` — 65 real captures (62 from Edge against production dist + 3 from the packaged `AeroMusic.exe` over CDP). They show only the synthetic review library, the PWA's locally imported copies of the same synthetic files, or empty first-run states. No personal music, path or credential is included.

## 4. Distribution notes

- Project code and original assets: MIT, see repository [`LICENSE`](../../LICENSE) and `LICENSE` inside the portable folder.
- The portable folder keeps Electron's upstream `LICENSE` and `LICENSES.chromium.html`; redistribution must retain them.
- The package is **unsigned**. SmartScreen may warn on first run; no certificate or publisher identity is claimed.
- Notices for Rust crates: no third-party crate was added or upgraded in Round 5–7; Round 6 enabled `windows` features already present in the lock graph. The final rebuilt binaries and their fingerprints are recorded in `docs/licenses.md` and `dist/desktop/VERSION.json`.
