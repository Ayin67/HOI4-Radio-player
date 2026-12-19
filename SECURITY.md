# Security Policy

## No credentials in this repository

This repository contains application source and user documentation only. It must never contain:

- Windows user names, personal drive paths, library contents, listening history, screenshots of personal data;
- API tokens, cookies, OAuth secrets, passwords, signing keys or Android keystores;
- database files, runtime tokens, crash dumps or QA data captured from a real user's library.

Build logs and release checksums are generated without user paths. If you believe a credential was exposed, revoke/rotate it first and open a private security report rather than a public issue.

## Local-only design

- Gateway binds `127.0.0.1` only and validates Host, Origin/Referer, Content-Type and Fetch Metadata.
- HOI4 and global music scanners are read-only. They never mutate Steam, game, mod or audio files.
- The only deletion path is the explicitly confirmed “清理曲库误收录” action, which backs up Aero's SQLite database first and touches only Aero's own records.
- Scanner results stay in the local Electron renderer. No analytics, no telemetry, no upload of titles or paths.

## Release verification

Verify downloaded binaries against the SHA-256 values in README/release notes before running. Builds are currently unsigned; SmartScreen may warn. Do not disable antivirus protection to run them.
