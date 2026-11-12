# MintDeck – Phase 3 Implementation & Verification Report

**Phase:** Phase 3 – Embedded HTTP/WS LAN Server and Network Foundation
**Target Platform:** Linux Mint 22.x / Ubuntu 24.04 LTS+ (Verified on Linux Mint 22.3 Cinnamon/X11, `x86_64`)
**Status:** Implemented & Verified (Physical iPhone 4S / iOS 9 Safari & external mobile device tests deferred as `NOT RUN`)

---

## 1. Architectural Decision

> **MintDeck yalnızca kullanıcının özel yerel ağı içerisinde kullanılmak üzere tasarlanmıştır. Ağ iletişimi HTTP + WebSocket üzerinden gerçekleştirilir. TLS, HTTPS, WSS ve sertifika yönetimi ürün kapsamında bulunmaz.**

All Local Root CA, leaf server certificate, PKI, TLS handshake, and certificate export code and dependencies have been completely removed. MintDeck starts and serves its embedded LAN HTTP + WebSocket server directly on the selected private IPv4 interface without generating, storing, or requiring any certificates.

---

## 2. Summary of Changes

### Removed Files
- `src-tauri/src/security/pki.rs` — Removed Local CA / leaf PKI implementation.
- `src-tauri/src/server/tls.rs` — Removed Rustls TLS acceptor builder.

### Removed Dependencies (`src-tauri/Cargo.toml` / `Cargo.lock`)
- `rustls`, `tokio-rustls`, `rustls-pki-types`, `ring` (via rustls/rcgen)
- `rcgen`, `x509-parser`, `pem`, `time`, `sha2`, `zeroize`
- `tauri-plugin-dialog` (and `"dialog:allow-save"` capability)
- `http-body-util` (unused dev-dependency)

### Active Phase 3 Modules
- `src-tauri/src/server/network.rs` — IPv4-only LAN interface discovery via `if-addrs` + Linux `/sys/class/net/<name>/{operstate,device,wireless}` and deterministic selection (`Selected`, `SelectionRequired`, `Unavailable`). Filters loopback, unspecified, link-local, multicast, and broadcast addresses; never binds `0.0.0.0`.
- `src-tauri/src/server/http.rs` — Axum `0.8` HTTP router with strict `Host` header validation (`<BOUND_IP>:<PORT>`), 64 KiB HTTP body limit, 15s request timeout, zero CORS middleware, `GET /api/v1/health`, `GET /dashboard`, `GET /api/v1/ws`, and JSON `404` fallback.
- `src-tauri/src/server/ws.rs` — WebSocket endpoint enforcing strict `Origin: http://<BOUND_IP>:<PORT>` validation before upgrade, 64 KiB max message/frame size, JSON `{"type":"ping"}` / `{"type":"pong"}` heartbeat, 45s server idle timeout, and clean Close frame on shutdown.
- `src-tauri/src/server/mod.rs` — `ServerStatus`, `ServerStatusSnapshot`, `ServerLimits`, `ServerManager`, plain TCP IPv4 accept loop on Tauri's single shared Tokio runtime, `Semaphore(64)` concurrent connection cap, `EADDRINUSE` -> `BindFailed` (no silent port switching), and graceful shutdown drain + socket release.
- `frontend/dashboard/index.html` — Bundled ES5-compatible LAN test page (`XMLHttpRequest` to `/api/v1/health`, `ws://<host>/api/v1/ws` JSON ping/pong with 10s pong timeout, clear unencrypted HTTP/WS local LAN status notice, zero external CDN).
- `frontend/desktop/{index.html,css/main.css,js/app.js}` — Desktop UI displaying server status, HTTP/WS transport info, bound IPv4/port, `http://<IP>:<PORT>/dashboard` URL, IPv4 interface selector, and live `server://status-changed` updates (all CA/certificate UI removed).
- `src-tauri/tests/phase3_server.rs` — End-to-end Phase 3 HTTP/WS integration test suite.

---

## 3. Security Boundaries (HTTP/WS)

- **Unencrypted LAN Transport:** Traffic over HTTP/WS is **not encrypted**. Authentication tokens, pairing secrets, and other sensitive data transmitted over HTTP/WS can be observed or modified by an attacker on the same LAN. HMAC protects integrity/verification of stored credentials but does **not** encrypt network traffic.
- **Preserved Controls:** Strict single-interface IPv4 binding (never `0.0.0.0`, no internet/port-forwarding), strict `Host` and WebSocket `Origin` validation, zero CORS middleware, 64 KiB payload/frame caps, 15s HTTP request timeout, 45s WS idle timeout, `Semaphore(64)` concurrent connection cap, local-only Admin Tauri IPC, and ordered non-blocking shutdown (`server.stop()` -> `SQLite PRAGMA wal_checkpoint(TRUNCATE)`).

---

## 4. Verification Results

| Check / Test | Result | Notes |
|---|---|---|
| `cargo fmt --check` | **PASS** | Clean formatting across workspace |
| `cargo clippy --all-targets --locked --offline -- -D warnings` | **PASS** | Zero warnings |
| `cargo test --locked --offline` (Unit tests) | **PASS** | 27/27 passed (lifecycle, DB, settings, tray, network) |
| `cargo test --locked --offline` (Integration: `tests/phase3_server.rs`) | **PASS** | 5/5 passed (HTTP health, HTTP dashboard, Host check, body limit, 404, WS Origin check, JSON ping/pong, WS idle timeout, 64 KiB WS limit, Semaphore limit, `EADDRINUSE`, `0.0.0.0` refusal, multi-interface selection, graceful shutdown + port release + server-before-SQLite-WAL order, zero certificates) |
| `cargo build --locked --offline` | **PASS** | Clean debug build |
| Live Linux Mint 22.3 Cinnamon/X11 desktop launch (`DISPLAY=:0`, temp `XDG_DATA_HOME`) | **PASS** | Verified below during final desktop run |
| Physical Android / iPad LAN browser test | **NOT RUN** | Deferred to user's physical LAN devices |
| Physical iPhone 4S / iOS 9 Safari LAN test | **NOT RUN** | Deferred (no physical iPhone 4S attached) |
