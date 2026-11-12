# MintDeck – Phase 4 Implementation & Verification Report

**Phase:** Phase 4 – QR Device Connection and Device Pairing System
**Transport:** Private LAN HTTP + WebSocket (no TLS/HTTPS/WSS or certificates)
**Status:** Implemented & Verified (Physical Android, iPad, and iPhone 4S / iOS 9 Safari tests deferred as `NOT RUN`)

---

## 1. Summary of Changes

Phase 4 adds local QR code connection, manual URL display/copy, RAM-only pending pairing requests, manual local desktop approval with explicit `Viewer` or `Controller` role selection, one-time `claim_secret` token delivery, HMAC-SHA256 credential verification, WebSocket `auth` enforcement, immediate device revocation, and SQLite schema v2 persistence.

### Created Files
- `src-tauri/src/security/qr.rs` — 100% local SVG QR generator (`qrcode` crate) encoding **only** `http://<IP>:<PORT>/dashboard` (rejects query params, tokens, or secrets).
- `src-tauri/src/security/auth.rs` — `RemoteRole` (`Viewer` | `Controller`, never `Admin`), `HostPepper` (`0600` file outside SQLite), RAM-only ephemeral `PairingHmacKey` (`Zeroizing`), 256-bit CSPRNG `<credential_id>.<secret>` token generator, HMAC-SHA256 + `subtle::ConstantTimeEq` verification.
- `src-tauri/src/database/repositories/devices_repository.rs` — Parameterized SQLite repository for `devices`, `device_credentials`, `pairing_requests`, and `audit_logs`.
- `src-tauri/tests/phase4_pairing.rs` — End-to-end Phase 4 QR, pairing, auth, replay, expiry, revocation, and shutdown invalidation tests.
- `docs/PHASE_4_REPORT.md` — This report.

### Modified Files
- `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock` — Added `qrcode` (`svg`), `hmac`, `sha2`, `subtle`, `getrandom`, `zeroize`.
- `src-tauri/src/database/migrations.rs` — Appended SQLite schema v2 migration (`devices`, `device_credentials`, `pairing_requests`, `audit_logs`, `CHECK (permission_role IN ('viewer', 'controller'))`) preserving v1 `app_settings`.
- `src-tauri/src/devices/mod.rs` — Implemented `DevicePairingService` (RAM-only pending registry, 120s TTL, rate limiting, one-time claim, active WS session registry for immediate revocation, shutdown invalidation + audit logging).
- `src-tauri/src/server/{http.rs,ws.rs,mod.rs}` — Added `POST /api/v1/pairing/request`, `POST /api/v1/pairing/status`, `POST /api/v1/pairing/claim`, `GET /api/v1/auth/me`, and WebSocket `auth` + immediate revocation termination.
- `src-tauri/src/app/{mod.rs,commands.rs}`, `src-tauri/src/lib.rs` — Added local desktop IPC commands (`get_connection_qr`, `list_pending_pairings`, `approve_pairing`, `reject_pairing`, `list_paired_devices`, `revoke_device`), `pairing://updated` live event, and shutdown invalidation before SQLite WAL checkpoint.
- `frontend/desktop/{index.html,css/main.css,js/app.js}` — Added QR code + manual URL + Copy button card, Pending Pairing Requests card (mandatory role selection before Approve), and Paired Devices card (live WS status + Revoke).
- `frontend/dashboard/index.html` — Upgraded ES5-compatible remote dashboard with persistent `device_id`, automatic pairing request/poll/claim flow, `localStorage` credential restore, and WS `auth` + heartbeat.

---

## 2. Security Boundaries

- **QR Code Safety:** Encodes strictly `http://<IP>:<PORT>/dashboard`; never contains tokens, `claim_secret`, device IDs, or roles.
- **No Plaintext Tokens in SQLite:** Only `HMAC-SHA256(host_pepper, secret)` is stored in `device_credentials`; `host_pepper.key` is stored outside SQLite with `0600` permissions.
- **Role Enforcement:** `Admin` is strictly local Tauri IPC only; remote `admin` assignment is rejected by both Rust enum parsing and SQLite `CHECK` constraints.
- **HTTP/WS Unencrypted Boundary:** HTTP/WS traffic is unencrypted on the wire; HMAC verifies credentials on the server but does not encrypt network traffic. MintDeck is intended strictly for trusted private home LANs.

---

## 3. Verification Results

| Check / Test | Result | Notes |
|---|---|---|
| `cargo fmt --check` | **PASS** | Clean formatting |
| `cargo clippy --all-targets --locked --offline -- -D warnings` | **PASS** | Zero warnings |
| `cargo test --locked --offline` | **PASS** | All unit + Phase 3 + Phase 4 integration tests passed |
| `cargo build --locked --offline` | **PASS** | Clean debug build |
| Physical Android / iPad LAN device test | **NOT RUN** | No physical mobile devices attached |
| Physical iPhone 4S / iOS 9 Safari test | **NOT RUN** | No physical iPhone 4S attached |
