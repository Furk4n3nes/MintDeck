# MintDeck – Phase 0 Documentation Change Report

**Document:** `docs/PHASE_0_DOCUMENTATION_CHANGE_REPORT.md`  
**Project:** MintDeck  
**Phase:** Phase 0 – Documentation Correction  
**Date:** 2026-11-25  
**Scope:** Documentation-only alignment applying approved decisions **Q1–Q9** from `docs/PHASE_0_AUDIT_REPORT.md`.

---

## 1. Files Modified

All eight active project documents were updated in the prescribed order:

1. `docs/REQUIREMENTS.md` (updated to v1.1 after renaming from `docs/Requirements.md`)
2. `docs/SECURITY.md`
3. `docs/API_SPECIFICATION.md` (updated to v1.1)
4. `docs/DATABASE.md` (updated to v1.1)
5. `docs/ARCHITECTURE.md` (updated to v1.1)
6. `docs/TEST_PLAN.md`
7. `docs/DEVELOPMENT_ROADMAP.md`
8. `AGENTS.md`

One new report file was created:

- `docs/PHASE_0_DOCUMENTATION_CHANGE_REPORT.md` (this document)

---

## 2. Files Renamed

| Previous Path | New Path | Reason |
|---|---|---|
| `docs/Requirements.md` | `docs/REQUIREMENTS.md` | Resolved Linux case-sensitivity mismatch (Q8) so `docs/REQUIREMENTS.md` matches `AGENTS.md`, `ARCHITECTURE.md`, and the `UPPER_SNAKE_CASE.md` naming convention of all other documents under `docs/`. |

---

## 3. Duplicate Documents Merged or Removed

- **No duplicate Markdown files existed** in the repository.
- **Duplicate/conflicting roadmap section consolidated:** The conflicting 12-step development roadmap list previously embedded inside `docs/REQUIREMENTS.md` §17 was replaced with a direct reference to `docs/DEVELOPMENT_ROADMAP.md` (Phases 0–15) as the single authoritative development roadmap (Q8). All functional items from the former §17 list were already covered in `docs/DEVELOPMENT_ROADMAP.md`.

---

## 4. Approved Decisions Applied (Q1–Q9)

| Decision | Summary of Changes Applied | Updated Documents |
|---|---|---|
| **Q1 – Local-only Admin** | Restricted remote roles strictly to `Viewer` and `Controller`; removed all remote Admin REST endpoints (`GET/PATCH /api/v1/devices*`, `/disconnect`, `/revoke`) and remote `Admin` role references; documented local Tauri IPC commands as the exclusive Admin boundary; added SQLite `CHECK (permission_role IN ('viewer', 'controller'))` on `devices`. | `REQUIREMENTS.md`, `SECURITY.md`, `API_SPECIFICATION.md`, `DATABASE.md`, `ARCHITECTURE.md`, `TEST_PLAN.md`, `DEVELOPMENT_ROADMAP.md`, `AGENTS.md` |
| **Q2 – Dangerous Operation Confirmation** | Removed obsolete Client-to-Server `action.confirmation` message; added Client-to-Server `action.cancel` scoped strictly to the requesting device's own pending dangerous action (never approves); clarified `action.confirmation_required` is informational only; mandated persistent audit logging for approvals, rejections, remote cancellations, timeouts, and shutdown invalidations. | `REQUIREMENTS.md`, `SECURITY.md`, `API_SPECIFICATION.md`, `DATABASE.md`, `ARCHITECTURE.md`, `TEST_PLAN.md`, `DEVELOPMENT_ROADMAP.md`, `AGENTS.md` |
| **Q3 – TLS Architecture** | Specified a locally managed per-installation Certificate Authority (CA private key stays strictly on desktop with `0600` permissions, excluded from backups) issuing CA-signed per-host leaf certificates (`SAN: IP:<LAN_IP>`, SHA-256, RSA >= 2048-bit or ECDSA P-256, <= 365 days); documented OS/browser certificate trust, out-of-band SHA-256 fingerprint comparison, browser-JS inspection/pinning impossibility, and iOS 9 Safari / modern browser limitations; moved TLS validation into Phase 3. | `REQUIREMENTS.md`, `SECURITY.md`, `API_SPECIFICATION.md`, `ARCHITECTURE.md`, `TEST_PLAN.md`, `DEVELOPMENT_ROADMAP.md`, `AGENTS.md` |
| **Q4 – CA Certificate Transfer** | Specified manual **public** CA certificate export (`.crt`/`.cer`/`.mobileconfig`) and secure manual transfer workflow; explicitly prohibited an HTTP certificate download helper and prohibited exporting the CA private key; documented OS-specific installation differences across iOS 9, iOS 10.3+/iPadOS, Android Chrome, Windows/Linux Chrome/Edge, and Linux Firefox. | `REQUIREMENTS.md`, `SECURITY.md`, `API_SPECIFICATION.md`, `ARCHITECTURE.md`, `TEST_PLAN.md`, `DEVELOPMENT_ROADMAP.md`, `AGENTS.md` |
| **Q5 – Device Authentication** | Specified short-lived single-use pairing code + client-generated one-time `claim_secret` (`HMAC-SHA256` hashed in `pairing_requests`), local desktop approval with explicit `Viewer`/`Controller` selection, one-time `POST /api/v1/pairing/claim` delivery of a 256-bit CSPRNG token (`<credential_id>.<secret>`), constant-time `HMAC-SHA256(host_pepper, secret)` verification (pepper stored outside SQLite with `0600` permissions, never plaintext tokens in SQLite), and initial WSS `auth` message handshake; explicitly documented issuance, delivery, storage, verification, failure, replay prevention, rotation/revocation, and immediate session invalidation. | `REQUIREMENTS.md`, `SECURITY.md`, `API_SPECIFICATION.md`, `DATABASE.md`, `ARCHITECTURE.md`, `TEST_PLAN.md`, `DEVELOPMENT_ROADMAP.md`, `AGENTS.md` |
| **Q6 – Pending Dangerous Operations** | Mandated in-memory-only storage for pending dangerous operation requests (never persisted in SQLite as executable requests), automatic cancellation of all pending requests on application shutdown, persistent `audit_logs` (and `action_logs`) recording of shutdown invalidations, and guarantee that application restart cannot execute prior pending operations. | `REQUIREMENTS.md`, `SECURITY.md`, `API_SPECIFICATION.md`, `DATABASE.md`, `ARCHITECTURE.md`, `TEST_PLAN.md`, `DEVELOPMENT_ROADMAP.md`, `AGENTS.md` |
| **Q7 – Platform & Framework** | Locked approved targets to **Tauri v2** (WebKitGTK 4.1 on Linux), **Linux Mint 22.x** (Cinnamon primary testing environment), and **Ubuntu 24.04 LTS and newer supported releases**; explicitly prohibited claiming compatibility with untested older versions. | `REQUIREMENTS.md`, `ARCHITECTURE.md`, `TEST_PLAN.md`, `DEVELOPMENT_ROADMAP.md`, `AGENTS.md` |
| **Q8 – Documentation Organization** | Standardized `docs/REQUIREMENTS.md` as the single authoritative requirements document and `docs/DEVELOPMENT_ROADMAP.md` as the single authoritative roadmap; kept `AGENTS.md` at project root and all docs under `docs/`; preserved `docs/PHASE_0_AUDIT_REPORT.md` unchanged. | `REQUIREMENTS.md`, `DEVELOPMENT_ROADMAP.md`, `AGENTS.md` |
| **Q9 – Platform Limitations & Update Policy** | Documented Wayland macro keyboard injection as **unsupported** (no silent fallback to root/`uinput` or unreliable methods); specified application updates as **manual and optional** (no unsolicited outbound background polling by default; notify user; never silently download or install); specified normal uninstall preserves user data while complete local data deletion requires explicit user confirmation via local desktop option / user cleanup (not `.deb` scripts touching `$HOME`). | `REQUIREMENTS.md`, `SECURITY.md`, `DATABASE.md`, `ARCHITECTURE.md`, `TEST_PLAN.md`, `DEVELOPMENT_ROADMAP.md`, `AGENTS.md` |

---

## 5. Contradictions Resolved

1. **Remote Admin API vs. Local-Only Admin (C-1):** Removed all five remote Admin endpoints from `API_SPECIFICATION.md` §4.2, removed Admin operations from `ARCHITECTURE.md` §5.1, removed `Admin` from `GET /api/v1/actions/{execution_id}` and `API_SPECIFICATION.md` §3.3, and removed `admin` from `DATABASE.md` §6.2 `devices.permission_role`.
2. **Remote `action.confirmation` vs. Local-Only Confirmation (C-2):** Removed Client-to-Server `action.confirmation` from `API_SPECIFICATION.md` §5.5 and replaced remote interaction with own-request-only `action.cancel`.
3. **Plaintext `http://` & Phase 11 Deferred TLS vs. Mandatory HTTPS/WSS (C-3):** Updated `API_SPECIFICATION.md` §2.1 & §5.1 to `https://` and `wss://`, updated remaining `"HTTP server"` wording in `REQUIREMENTS.md` and `ARCHITECTURE.md`, and moved Local CA TLS implementation and browser validation into **Phase 3** of `DEVELOPMENT_ROADMAP.md`.
4. **Impossible Browser-JS TLS Pinning vs. Browser Security Model (C-4):** Replaced client-JS certificate inspection steps in `SECURITY.md` §5.3/§5.5 and `TEST_PLAN.md` SEC-017/SEC-018 with Local Root CA + manual public CA export + OS certificate trust + out-of-band SHA-256 fingerprint verification.
5. **Undefined Pairing Claim & WebSocket Auth (C-5):** Defined `POST /api/v1/pairing/request`, `POST /api/v1/pairing/status`, and one-time `POST /api/v1/pairing/claim` with `claim_secret`, plus the initial WSS `auth` message and `HMAC-SHA256` verifier lifecycle across `SECURITY.md`, `API_SPECIFICATION.md`, and `DATABASE.md`.
6. **Missing Persistent `audit_logs` & Idempotency Schema (H-1):** Added `audit_logs` (30-day retention), `action_logs` idempotency columns (`execution_id`, `request_id`, `result_json`, unique partial index), `dashboards.is_default`, `dashboard_profiles` partial unique indexes, `pairing_requests` claim columns, and staging SQLite backup stripping (`device_credentials`, `pairing_requests`) to `DATABASE.md`.
7. **Conflicting Roadmaps & Filenames (H-5, M-1):** Renamed `Requirements.md` → `REQUIREMENTS.md` and consolidated roadmap authority into `DEVELOPMENT_ROADMAP.md`.
8. **API Naming, Status Enums, Envelopes, & Test Coverage (M-2, M-3, M-5):** Normalized `/api/v1/dashboards/*` routes, explicitly set `Permission: Viewer` on `/api/v1/dashboards/active`, unified action statuses (`pending_confirmation`, `running`, `success`, `failed`, `rejected`, `cancelled`) and WebSocket event names, aligned JSON examples to the standard envelope, added `SEC-023`..`SEC-031` / `ACT-016`..`ACT-018` / `DEV-015`..`DEV-016` / `DB-012`..`DB-013` / `LIFE-010` / `PKG-011` in `TEST_PLAN.md`, and reconciled manual/optional updates with `SECURITY.md` §10.1.

---

## 6. Technical Limitations Still Unresolved (Require Hardware/Runtime Validation in Phase 0/3/5/8)

The following documented technical constraints are **design-aligned**, not yet runtime-tested because no code has been written or dependencies installed:

1. **Real-hardware iOS 9 Safari TLS/WSS validation:** Must be verified on an actual iPhone 4S running iOS 9 Safari in Phase 3 (confirming Local CA `.crt`/`.mobileconfig` manual install, `rustls` TLS 1.2 ECDHE-GCM handshake, `https://`, and `wss://` stability) and in Phase 8 (ES5, coordinate grid, `localStorage` Private Mode, background suspension reconnect).
2. **Android Chrome & Linux Firefox manual CA trust validation:** Must be verified on target Android Chrome and Linux Firefox/Chromium versions in Phase 3 to confirm exact OS/browser CA import behavior with `IP` SAN leaf certificates.
3. **Browser-level TLS pinning boundary:** Ordinary browser JavaScript cannot inspect or pin TLS certificates; trust relies on OS/browser CA validation. (Unchangeable browser architecture constraint; clearly documented.)
4. **Wayland macro keyboard injection:** Explicitly unsupported on Wayland sessions without elevated privileges (such as `uinput`/root); MintDeck will report unsupported status clearly rather than falling back unsafely.
5. **Intel GPU utilization without root privileges:** Unprivileged reading of Intel GPU utilization via Linux `i915`/`xe` perf PMU is often restricted (`CAP_PERFMON` / `perf_event_paranoid`); must be verified in Phase 5 and gracefully reported as `null`/unavailable when blocked.
6. **Development host build environment:** Current host has `/usr/bin/rustc 1.75.0` (no `rustup`) and lacks Tauri v2 Linux development packages (`libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `libxdo-dev`, `libgtk-3-dev`, `librsvg2-dev`), so the Tauri v2 + Rust stack build has not yet been executed.

---

## 7. Cross-Document Consistency Results

Automated grep and manual verification across all eight active documents (`AGENTS.md` + seven `docs/*.md` files, excluding immutable `PHASE_0_AUDIT_REPORT.md`):

| Check | Result | Verification Details |
|---|---|---|
| Obsolete `action.confirmation` references | **PASS (0 hits)** | Zero bare `action.confirmation` hits; only Server-to-Client informational `action.confirmation_required` remains. |
| Remote Admin endpoints or `Permission: Admin` | **PASS (0 remote Admin endpoints)** | Zero `/api/v1/devices` routes and zero `Permission: Admin` lines; `GET /api/v1/actions/{execution_id}` is strictly `Controller` (own executions only). |
| Plain `http://` / `ws://` or `"HTTP server"` assumptions | **PASS** | Zero `http://` URLs; single `ws://` mention is an explicit prohibition (`Plain ws:// is prohibited.`); zero remaining `"HTTP server"` references. |
| HTTP CA download helper / JS pinning claims | **PASS** | All mentions explicitly prohibit an HTTP CA download helper and explicitly state browser JS cannot inspect/pin TLS certs and QR display alone is not pinning. |
| `Requirements.md` mixed-case references | **PASS (0 hits)** | All references use `REQUIREMENTS.md`. |
| Old singular `/api/v1/dashboard/` routes | **PASS (0 hits)** | Normalized to `/api/v1/dashboards/*`. |
| Single authoritative requirements doc | **PASS** | Only `docs/REQUIREMENTS.md` exists. |
| Single authoritative roadmap doc | **PASS** | Only `docs/DEVELOPMENT_ROADMAP.md` defines the roadmap (`REQUIREMENTS.md` §17 points to it). |
| `SECURITY.md` ↔ `API_SPECIFICATION.md` ↔ `DATABASE.md` alignment | **PASS** | Remote roles (`viewer`/`controller`), `claim_secret` + `POST /api/v1/pairing/claim`, 256-bit token + `HMAC-SHA256`, WSS `auth`, `action.cancel`, in-memory pending confirmations, `audit_logs`, and `action_logs` statuses agree across all three documents. |
| `DEVELOPMENT_ROADMAP.md` Phase 3 TLS placement | **PASS** | Local CA TLS, manual public CA export, and real-browser TLS validation are explicitly placed in Phase 3. |
| `docs/PHASE_0_AUDIT_REPORT.md` immutability | **PASS** | SHA-256 verified unchanged: `4ff6db5e09ccd0e4b2fc3c17f656358ed6c94f6bd32709f0fe71851153537629`. |

---

## 8. Files Intentionally Left Unchanged

- `docs/PHASE_0_AUDIT_REPORT.md` — Preserved verbatim as the immutable historical Phase 0 audit report (SHA-256 `4ff6db5e09ccd0e4b2fc3c17f656358ed6c94f6bd32709f0fe71851153537629`, timestamp unchanged).

---

## 9. Confirmation That No Application Code Was Written

Confirmed:

- Zero Rust, HTML, CSS, JavaScript, Cargo, Tauri, or packaging files were created or modified.
- No packages were installed and Tauri was not initialized.
- Only Markdown documentation files (`AGENTS.md` and `docs/*.md`) exist in `/home/enes/Belgeler/MintDeck`.
- Phase 1 has **not** been started.

---

## 10. Remaining Tasks Before Phase 0 Can Be Considered Complete

Per `docs/DEVELOPMENT_ROADMAP.md` Phase 0 exit criteria (*"The selected technology stack can be built on the target environment"*):

1. **User review and approval** of the documentation updates and this change report (`docs/PHASE_0_DOCUMENTATION_CHANGE_REPORT.md`).
2. **Development environment setup (when approved):**
   - Install `rustup` and the current stable Rust toolchain (replacing `/usr/bin/rustc 1.75.0` as the active toolchain for Tauri v2 MSRV compliance).
   - Install required Tauri v2 Linux build libraries on Linux Mint 22.3 (`libwebkit2gtk-4.1-dev`, `build-essential`, `libxdo-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libgtk-3-dev`, and `sqlite3` CLI if desired for inspection).
3. **Phase 0 dependency inventory & stack build check** (or explicit approval to execute environment setup as the final step of Phase 0 / entry gate of Phase 1).

No further changes or Phase 1 work will begin until you explicitly approve.
