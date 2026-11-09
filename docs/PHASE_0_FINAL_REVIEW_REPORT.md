# MintDeck – Phase 0 Final Documentation Review Report

**Document:** `docs/PHASE_0_FINAL_REVIEW_REPORT.md`  
**Project:** MintDeck  
**Phase:** Phase 0 – Final Documentation Review  
**Date:** 2026-11-25  
**Scope:** Documentation-only resolution of four technical specification gaps (`claim_secret` HMAC key, TLS fingerprint verification, LAN IP/port/certificate lifecycle, and `action.cancel` race conditions).

---

## 1. Changes Made

Seven active project documents were updated to resolve all four specification gaps consistently:

| File | Summary of Updates |
|---|---|
| `docs/SECURITY.md` | **Gap 1 (§3.2):** Defined dedicated ephemeral per-process in-memory 256-bit `pairing_hmac_key` (Decision A — Option A Approved: OS CSPRNG at startup, RAM-only, never persisted or backed up, zeroized on shutdown, separate from `host_pepper`, prior pairing requests invalidated on restart), canonical HMAC input (`HMAC-SHA256(pairing_hmac_key, request_id \|\| ":" \|\| claim_secret)`), constant-time verification, and fail-closed handling.<br>**Gap 2 (§5.3–5.4):** Removed assumption that every OS installer shows SHA-256; explicitly separated desktop display, platform-specific OS installer display, external trusted tool verification (`openssl`/`sha256sum`), known iOS 9 Safari capabilities, and unverified real-hardware iOS 9 items.<br>**Gap 3 (§5.5 & §5.5.1):** Preserved approved **IP-only architecture** (Decision B — Option 1 Approved); defined expected behavior for DHCP IP changes, multiple active network interfaces, manual interface changes, manual port changes, atomic leaf cert replacement & old leaf key removal, existing connected clients, router DHCP reservation / static IP recommendation, and re-pairing on IP or port change (keeping mDNS/`.local` and re-link flows out of current scope).<br>**Gap 4 (§7.4):** Defined the synchronized in-memory atomic pending-action state machine (`PendingConfirmation` → `ApprovedForExecution`, `RejectedLocal`, `CancelledRemote`, `CancelledTimeout`, `CancelledShutdown`), strict `origin_device_id` ownership check, `first-commit-wins` concurrency rule with shutdown overriding approval, at-most-once execution guarantee, and single consistent terminal audit/log emission. |
| `docs/API_SPECIFICATION.md` | **Gap 1 (§4.3):** Aligned `POST /api/v1/pairing/request`, `status`, and `claim` with ephemeral RAM-only `pairing_hmac_key`, canonical `request_id \|\| ":" \|\| claim_secret` HMAC input, restart invalidation, and fail-closed `503`/`500` handling.<br>**Gap 2 (§4.3):** Updated fingerprint verification wording to avoid assuming all OS installers show SHA-256.<br>**Gap 3 (§2.1):** Documented approved IP-only scope, `server.warning` + clean WebSocket close on IP/port changes, re-pairing requirement on new IP/port origin, DHCP reservation recommendation, and mDNS/re-link out-of-scope boundary.<br>**Gap 4 (§5.5):** Documented `action.cancel` ownership checks (`FORBIDDEN` on mismatch), atomic single-winner transitions, `first-commit-wins` tie-break (`CONFLICT` if already approved/resolved), shutdown priority, and single terminal `action.result` + log emission. |
| `docs/DATABASE.md` | **Gap 1 (§6.4 & §11):** Updated `pairing_requests.claim_secret_hash` definition to `HMAC-SHA256(pairing_hmac_key, request_id \|\| ":" \|\| claim_secret)` with approved ephemeral RAM-only `pairing_hmac_key`, prohibited reuse of `host_pepper`, and documented restart invalidation & fail-closed handling.<br>**Gap 4 (§6.10):** Specified that the single winning atomic transition writes exactly one terminal `action_logs` row and one consistent `audit_logs` record, while unauthorized cross-device `action.cancel` attempts write to `audit_logs` only. |
| `docs/ARCHITECTURE.md` | **Gaps 1–4 (§3.4, §3.5, §3.8, §5.4):** Aligned Action Engine, Security Manager, Network Server, and Remote Action Flow diagram with approved ephemeral RAM-only `pairing_hmac_key`, accurate OS/tool fingerprint verification, approved IP-only LAN IP/interface/port/leaf-cert lifecycle (mDNS/re-link out of scope), and the atomic single-winner pending-confirmation registry. |
| `docs/TEST_PLAN.md` | Updated `SEC-017`, `SEC-020`, `SEC-025`, and added **`SEC-032`** (ephemeral RAM-only `pairing_hmac_key` lifecycle, restart invalidation & fail-closed test), **`SEC-033`** (concurrent `action.cancel`/approval/rejection/timeout/shutdown atomicity & at-most-once execution test), and **`SEC-034`** (IP-only DHCP IP change, multi-interface filtering, manual port change, leaf cert renewal, old key cleanup & new-origin re-pairing test). |
| `docs/DEVELOPMENT_ROADMAP.md` | Updated **Phase 3** (IP-only LAN IP/interface/port/leaf-cert lifecycle, DHCP reservation/re-pairing docs, external tool fingerprint verification, real-hardware iOS 9 installer UI check, mDNS/re-link out of scope), **Phase 7** (ephemeral RAM-only `pairing_hmac_key`), **Phase 10** (atomic pending-action state machine), and **Phase 11** (`SEC-001`..`SEC-034`). |
| `AGENTS.md` | Updated §8.2, §8.3, and §8.6 to enforce ephemeral RAM-only `pairing_hmac_key` (Decision A — Option A), atomic single-winner pending-action transitions (`first-commit-wins` + shutdown priority), honest OS installer fingerprint limits, and approved IP-only architecture with mDNS/re-link out of scope (Decision B — Option 1). |

One new report file was created:

- `docs/PHASE_0_FINAL_REVIEW_REPORT.md` (this document)

Files intentionally preserved untouched:

- `docs/PHASE_0_AUDIT_REPORT.md` (SHA-256 unchanged: `4ff6db5e09ccd0e4b2fc3c17f656358ed6c94f6bd32709f0fe71851153537629`)
- `docs/PHASE_0_DOCUMENTATION_CHANGE_REPORT.md` (SHA-256 unchanged: `a5d3e010510e0c79f5f34b6f1fb61c3b9f00a4538cbca06bd954ba5e3f6c5cf9`)
- `docs/REQUIREMENTS.md` (no changes needed; already consistent with all four clarifications)

---

## 2. Final Approved Decisions (User Approved)

Both Phase 0 final-review decisions have been explicitly approved by the user and propagated across all active documents (`SECURITY.md`, `API_SPECIFICATION.md`, `DATABASE.md`, `ARCHITECTURE.md`, `TEST_PLAN.md`, `DEVELOPMENT_ROADMAP.md`, and `AGENTS.md`):

### Decision A – `pairing_hmac_key` Lifecycle: **Approved — Option A (Ephemeral Per-Process In-Memory Key)**

- Generate a fresh **256-bit `pairing_hmac_key`** using the OS CSPRNG on every application startup.
- Keep the key **strictly in RAM** — never store it on disk, never log or export it, and never include it in backups.
- Keep it cryptographically separate from `host_pepper` (never reuse raw `host_pepper`).
- Securely zeroize `pairing_hmac_key` from memory during application shutdown.
- Automatically invalidate all prior uncompleted pairing requests on application restart (devices must create a new pairing request).
- Fail closed (`SERVICE_UNAVAILABLE`/`SERVER_ERROR` + `audit_logs` security error) if key initialization or availability fails.

### Decision B – LAN IP Change & Addressing Architecture: **Approved — Option 1 (IP-Only Architecture)**

- Preserve the **IP-only architecture** (`SAN: IP:<LAN_IP>`).
- Do **not** add mDNS or `.local` hostname support in the current project scope.
- Recommend configuring a **router DHCP reservation or static LAN IP** in user documentation.
- Explicitly document that changing the host IP or port starts a fresh browser origin (`https://<IP>:<PORT>`) and **requires re-pairing** (while TLS remains automatically trusted via the Local CA).
- Keep future mDNS/`.local` and device re-link proposals **out of current scope** (requiring separate future approval if ever revisited).

**Remaining open documentation decisions:** None. All Phase 0 documentation decisions (Q1–Q9, Decision A, and Decision B) are now finalized and reflected consistently across the documentation set.

---

## 3. Unresolved Technical Questions (Require Real-Hardware / Runtime Validation in Phase 3)

The following items cannot be verified from documentation alone and are explicitly tracked as unverified until Phase 3 real-hardware testing:

1. **iOS 9 (iPhone 4S) certificate profile installer UI:** Exact certificate metadata fields displayed under iOS 9's *Profile > Install > More Details* view (specifically whether SHA-256 is displayed alongside or instead of SHA-1/Serial Number on iOS 9.3.6).
2. **iOS 9 manual `.crt` vs `.mobileconfig` transfer friction:** Which public CA export format (`.crt`/`.cer` vs `.mobileconfig`) provides the cleanest reliable offline/manual installation workflow without an HTTP download helper on iPhone 4S / iOS 9.
3. **iOS 9 Safari live `wss://` handshake with `rustls` + IP-SAN leaf cert:** End-to-end TLS 1.2 ECDHE-GCM handshake and persistent `wss://` stability against MintDeck's embedded `rustls` + Axum server on real iPhone 4S hardware.
4. **Android OEM/Chrome User CA trust nuances:** Exact behavior across target Android versions/OEMs when installing a manual User CA certificate and connecting over HTTPS + WSS to a leaf certificate with `SAN: IP:<LAN_IP>`.
5. **Development host build environment:** Current Linux Mint 22.3 host still has `/usr/bin/rustc 1.75.0` (no `rustup`) and lacks Tauri v2 dev libraries (`libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `libxdo-dev`, `libgtk-3-dev`, `librsvg2-dev`), which remain uninstalled per the documentation-only scope.

---

## 4. Cross-Document Consistency Results

Verified across all eight active documents (`AGENTS.md`, `REQUIREMENTS.md`, `SECURITY.md`, `API_SPECIFICATION.md`, `DATABASE.md`, `ARCHITECTURE.md`, `TEST_PLAN.md`, `DEVELOPMENT_ROADMAP.md`):

| Verification Check | Result |
|---|---|
| `claim_secret` HMAC key separation (approved ephemeral per-process RAM-only 256-bit `pairing_hmac_key`, OS CSPRNG at startup, zeroized on shutdown, restart invalidation, canonical `request_id \|\| ":" \|\| claim_secret`, fail-closed handling, no reuse of `host_pepper`) | **PASS** — Consistent across `SECURITY.md`, `API_SPECIFICATION.md`, `DATABASE.md`, `ARCHITECTURE.md`, `TEST_PLAN.md` (`SEC-032`), `DEVELOPMENT_ROADMAP.md`, and `AGENTS.md`. |
| TLS fingerprint verification (no assumption that every OS installer shows SHA-256; desktop vs. OS installer vs. external trusted tool vs. known/unverified iOS 9 clearly separated; no browser-JS pinning claim; no HTTP helper) | **PASS** — Consistent across `SECURITY.md`, `API_SPECIFICATION.md`, `ARCHITECTURE.md`, `TEST_PLAN.md` (`SEC-017`, `SEC-029`), `DEVELOPMENT_ROADMAP.md`, and `AGENTS.md`. |
| LAN IP / multi-interface / port / leaf certificate lifecycle (approved IP-only architecture, all 7 scenarios covered, DHCP reservation/static IP recommended, IP/port change re-pairing documented, mDNS/`.local` and re-link explicitly out of scope) | **PASS** — Consistent across `SECURITY.md`, `API_SPECIFICATION.md`, `ARCHITECTURE.md`, `TEST_PLAN.md` (`SEC-034`), `DEVELOPMENT_ROADMAP.md`, and `AGENTS.md`. |
| `action.cancel` atomic state transition model (`ApprovedForExecution` / `RejectedLocal` / `CancelledRemote` / `CancelledTimeout` / `CancelledShutdown`, at-most-once execution, ownership check, `first-commit-wins` + shutdown override, single consistent terminal audit/log emission) | **PASS** — Consistent across `SECURITY.md`, `API_SPECIFICATION.md`, `DATABASE.md`, `ARCHITECTURE.md`, `TEST_PLAN.md` (`SEC-025`, `SEC-033`), `DEVELOPMENT_ROADMAP.md`, and `AGENTS.md`. |
| Obsolete `action.confirmation`, remote Admin REST endpoints, plain `http://` URLs | **PASS (0 hits)** — All prior Phase 0 guarantees preserved. |
| Immutability of `docs/PHASE_0_AUDIT_REPORT.md` & `docs/PHASE_0_DOCUMENTATION_CHANGE_REPORT.md` | **PASS** — Both SHA-256 hashes verified unchanged. |

---

## 5. Confirmation That No Application Code Was Written

Confirmed:

- Zero Rust, HTML, CSS, JavaScript, Cargo, Tauri, or application configuration files were created or modified.
- Tauri was not initialized and no system or Cargo packages were installed.
- Only Markdown documentation files were edited, plus the creation of this report (`docs/PHASE_0_FINAL_REVIEW_REPORT.md`).
- Phase 1 has **not** been started.

Execution is paused with **zero open documentation decisions**. Phase 1 has not started and awaits your explicit approval to proceed to Phase 0 build-environment setup (`rustup` stable + Tauri v2 Linux dev libraries) or Phase 1.
