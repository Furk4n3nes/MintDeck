# MintDeck – Phase 3 Implementation & Verification Report

**Phase:** Phase 3 – Embedded HTTPS/WSS Server, Local CA TLS, and Network Foundation  
**Target Platform:** Linux Mint 22.x / Ubuntu 24.04 LTS+ (Verified on Linux Mint 22.3 Cinnamon/X11, `x86_64`)  
**Status:** Implemented & Verified (Physical iPhone 4S / iOS 9 Safari & external mobile device tests deferred as `NOT RUN`)

---

## 1. Summary of Changes

Phase 3 adds the embedded LAN HTTPS + WSS server, Local Certificate Authority (Local CA) + leaf server TLS infrastructure, IPv4-only LAN interface discovery/selection, non-blocking asynchronous shutdown coordinated with Linux `SIGTERM`/`SIGINT` and SQLite WAL checkpointing, native desktop `ca.crt` export via `tauri-plugin-dialog`, and desktop UI visibility.

### Created Files
- `src-tauri/src/security/pki.rs` — Local Root CA and leaf server certificate lifecycle (ECDSA P-256 + SHA-256), symlink-safe atomic writes (`O_NOFOLLOW`, `create_new`, `sync_all`, `rename`, parent dir `sync_all`), strict Unix permissions (`0700`/`0600`/`0644`), SHA-256 fingerprint extraction, and public-only `ca.crt` export.
- `src-tauri/src/server/network.rs` — IPv4-only LAN interface discovery via `if-addrs` + Linux `/sys/class/net/<name>/{operstate,device,wireless}` and deterministic selection (`Selected`, `SelectionRequired`, `Unavailable`).
- `src-tauri/src/server/tls.rs` — Rustls `0.23` (`ring`) `TlsAcceptor` builder serving **only** the leaf certificate (Root CA never appended), TLS 1.2 + 1.3, and `http/1.1` ALPN.
- `src-tauri/src/server/http.rs` — Axum `0.8` router with strict `Host` header validation (`<BOUND_IP>:<PORT>`), 64 KiB HTTP body limit, 15s request timeout, zero CORS middleware, `GET /api/v1/health`, `GET /dashboard`, `GET /api/v1/ws`, and JSON `404` fallback.
- `src-tauri/src/server/ws.rs` — WebSocket endpoint enforcing strict `Origin: https://<BOUND_IP>:<PORT>` validation before upgrade, 64 KiB max message/frame size, JSON `{"type":"ping"}` / `{"type":"pong"}` heartbeat, 45s server idle timeout, and clean Close frame on shutdown.
- `frontend/dashboard/index.html` — Bundled ES5-compatible LAN test page (`XMLHttpRequest` to `/api/v1/health` + `wss://.../api/v1/ws` JSON ping/pong with 10s pong timeout, zero external CDN dependencies).
- `src-tauri/tests/phase3_server.rs` — End-to-end Phase 3 integration test suite.
- `docs/PHASE_3_REPORT.md` — This report.

### Modified Files
- `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` — Added Phase 3 dependencies (`axum 0.8`, `tokio`, `tokio-util`, `hyper`, `hyper-util`, `tower`, `tower-http`, `rustls 0.23`, `tokio-rustls 0.26`, `ring`, `rustls-pki-types`, `rcgen 0.13`, `x509-parser`, `pem`, `time`, `sha2`, `if-addrs`, `zeroize`, `futures-util`, `tauri-plugin-dialog`, and test dev-deps `tokio-tungstenite`, `http-body-util`).
- `src-tauri/capabilities/default.json` — Added least-privilege `"dialog:allow-save"` only (no general `fs` plugin permissions).
- `src-tauri/src/app/lifecycle.rs` — Added non-blocking `try_begin_shutdown()`, `complete_shutdown()`, and `is_terminated()` while preserving Phase 2 `execute_shutdown()` and `window_close_decision()`.
- `src-tauri/src/error.rs` — Added `AppError::Security` and `AppError::Network`.
- `src-tauri/src/security/mod.rs` — Exported `pub mod pki`.
- `src-tauri/src/server/mod.rs` — Implemented `ServerStatus`, `ServerStatusSnapshot`, `ServerLimits`, `ServerManager`, custom IPv4 `TcpListener` accept loop with `Semaphore(64)` before TLS handshake, 5s TLS handshake timeout, and graceful shutdown drain.
- `src-tauri/src/settings/mod.rs` — Added `persist_network_interface`.
- `src-tauri/src/app/mod.rs`, `src-tauri/src/app/commands.rs`, `src-tauri/src/tray/mod.rs`, `src-tauri/src/lib.rs` — Wired `ServerManager`, `tauri-plugin-dialog`, `SIGTERM`/`SIGINT` watcher, periodic IPv4 interface watcher, non-blocking async shutdown (server stop before SQLite WAL checkpoint), and local desktop IPC commands (`get_server_status`, `list_network_interfaces`, `select_network_interface`, `get_ca_certificate_info`, `export_ca_certificate`).
- `frontend/desktop/index.html`, `frontend/desktop/css/main.css`, `frontend/desktop/js/app.js` — Added Embedded LAN Server status panel, IPv4 interface selector, Local Root CA SHA-256 fingerprint/validity display, Export `ca.crt` action, and live `server://status-changed` listener.

---

## 2. Architecture & Security Highlights

1. **Single Shared Tokio Runtime:** All server, WebSocket, signal, and interface watcher tasks run on Tauri's existing `tauri::async_runtime`; no second Tokio runtime is created.
2. **IPv4-Only Explicit Binding:** `TcpListener::bind` binds strictly to `<BOUND_IP>:<PORT>`. `0.0.0.0` is unconditionally rejected. `ServerStatus::Running` is reported only after `TcpListener::bind` succeeds. Port conflicts (`EADDRINUSE`) transition to `ServerStatus::BindFailed` without silently switching ports.
3. **Local CA & Leaf PKI (ECDSA P-256 + SHA-256):**
   - Storage: `$XDG_DATA_HOME/mintdeck/certs/` (`0700`), `ca.key`/`server.key` (`0600`), `ca.crt`/`server.crt` (`0644`).
   - Root CA (`CA:TRUE, PathLen=0`, 10 years) is reused across launches; partial or corrupted CA files fail closed.
   - Leaf cert (`CA:FALSE`, `EKU: serverAuth`, `SAN: IP:<BOUND_IP>`, 365 days) is reissued automatically on IP change or <= 30 days remaining validity.
   - Server sends **only** the leaf certificate during TLS handshakes.
   - Only SHA-256 fingerprints are displayed (no SHA-1).
   - Export writes **only** public `ca.crt` via native save dialog (`dialog:allow-save`); no HTTP CA download endpoint and no `.mobileconfig` in Phase 3.
4. **HTTP & WebSocket Hardening:**
   - Strict HTTP `Host` header check (`<BOUND_IP>:<PORT>`).
   - Strict WebSocket `Origin` header check (`https://<BOUND_IP>:<PORT>`); missing/wrong Origin rejected with HTTP `403`.
   - Zero CORS middleware.
   - `Semaphore(64)` acquired **before** TLS handshake; 5s TLS handshake timeout; 15s HTTP request timeout; 64 KiB HTTP body and WebSocket message limits; 45s WebSocket idle timeout.
5. **Non-Blocking Controlled Shutdown:**
   - Tray Quit and Linux `SIGTERM`/`SIGINT` invoke the same idempotent `request_async_shutdown` path without blocking the Tauri UI thread.
   - Shutdown stops the HTTPS/WSS server, sends WebSocket Close frames, and drops `TcpListener` **before** executing `PRAGMA wal_checkpoint(TRUNCATE)` on a blocking worker thread, then exits cleanly with code `0`.

---

## 3. Verification Results

| Check / Test | Result | Notes |
|---|---|---|
| `cargo fmt --check` | **PASS** | Clean formatting across workspace |
| `cargo clippy --all-targets --locked --offline -- -D warnings` | **PASS** | Zero warnings |
| `cargo test --locked --offline` (Unit tests) | **PASS** | 31/31 passed (lifecycle, DB, settings, tray, network, PKI) |
| `cargo test --locked --offline` (Integration: `tests/phase3_server.rs`) | **PASS** | 5/5 passed (trusted/untrusted TLS, leaf-only chain, Host/Origin checks, WSS JSON ping/pong, idle timeout, 64 KiB limit, TLS handshake timeout, Semaphore limit, `EADDRINUSE`, `0.0.0.0` refusal, multi-interface selection, ordered shutdown + WAL checkpoint) |
| `cargo build --locked --offline` | **PASS** | Clean debug build |
| Live Linux Mint 22.3 Cinnamon/X11 desktop launch (`DISPLAY=:0`, temp `XDG_DATA_HOME`) | **PASS** | Auto-bound `wlp0s20f3` (`192.168.1.35:8765`), verified `0700`/`0600`/`0644` cert permissions, verified `curl --cacert ca.crt` -> `200 OK` and untrusted `curl` rejected, verified all 7 desktop IPC commands via WebView, verified `SIGTERM` stopped server before SQLite WAL checkpoint (`busy=0`) and exited with code `0` |
| Physical iPhone 4S / iOS 9 Safari LAN HTTPS + WSS test | **NOT RUN** | Deferred (no physical iPhone 4S device attached in this environment) |
| External LAN Android / iPad browser test | **NOT RUN** | Deferred to user's manual LAN device verification |

---

## 4. Known Limitations & Out-of-Scope Work

- **iOS 9 Safari Compatibility:** `frontend/dashboard/index.html` is authored in strict ES5 (`XMLHttpRequest`, no `Promise`/`fetch`, no CSS Grid, no CSS custom properties) and TLS supports TLS 1.2 + ECDSA P-256, but real iPhone 4S / iOS 9 Safari verification remains `NOT RUN` until tested on physical hardware.
- **Zeroize Scope:** `zeroize` scrubs Rust-owned temporary PEM/DER secret buffers in memory; it cannot guarantee scrubbing of internal third-party allocator copies or OS swap.
- **Explicitly Out of Phase 3 Scope:** Device pairing, `claim_secret`, `HMAC-SHA256` token auth, WSS `auth` frames, telemetry collection/streaming, remote actions/macros, dashboard designer, `.mobileconfig`, and mDNS/`.local` discovery remain in their respective roadmap phases (Phase 4+ / Phase 7).
