# MintDeck – Phase 0: Project Documentation Audit & Technical Validation Report

**Document:** `docs/PHASE_0_AUDIT_REPORT.md`  
**Project:** MintDeck  
**Phase:** Phase 0 – Project Documentation Audit and Technical Validation  
**Date:** 2026-11-25  
**Scope:** Read-only project inspection, cross-document consistency audit, and technical risk validation. No source code was created, no packages were installed, and no existing documents were modified.

---

## Executive Summary

MintDeck's documentation establishes a strong, cohesive modular-monolith foundation (Tauri + Rust + embedded Axum/Tokio + single SQLite WAL database + vanilla HTML/CSS/JS). However, this Phase 0 audit identified **5 CRITICAL**, **5 HIGH**, **7 MEDIUM**, and **2 LOW** findings that **must be resolved or explicitly decided before Phase 1 begins**:

| Severity | Count | Key Themes |
|---|---:|---|
| **CRITICAL** | 5 | Remote Admin endpoints violating Decision 3; client-to-server `action.confirmation` violating Decision 1; plaintext `http://` base URL violating mandatory HTTPS/WSS; browser-JS TLS certificate pinning impossibility; incomplete pairing claim & WebSocket auth protocol |
| **HIGH** | 5 | Missing `audit_logs` & idempotency schema in `DATABASE.md`; host toolchain (`rustc 1.75.0`, no `rustup`, missing Tauri v2 libs); unauthenticated onboarding/CA route boundary; iOS 9 Safari feature & layout constraints; conflicting roadmap phase order & deferred TLS |
| **MEDIUM** | 7 | `Requirements.md` filename case mismatch; REST/WS naming & status enum inconsistencies; missing security test cases in `TEST_PLAN.md`; X11 vs Wayland macro/screenshot constraints; update checks vs no unsolicited outbound network; Axum/Tokio WS shutdown coordination; Cinnamon tray & `.deb` uninstall data-removal rules |
| **LOW** | 2 | Minor module/doc discrepancies (`processes/`, `synchronous = FULL`, animations wording); Intel GPU unprivileged telemetry limits |
| **INFORMATIONAL** | 1 | Verified architectural strengths and aligned core decisions |

---

## 1. Project Structure Inspection

### 1.1 Verified Directory Structure (Observed on Disk)

```text
/home/enes/Belgeler/MintDeck/
├── AGENTS.md                     (15,203 bytes)
└── docs/
    ├── API_SPECIFICATION.md      (16,282 bytes)
    ├── ARCHITECTURE.md           (22,983 bytes)
    ├── DATABASE.md               (18,326 bytes)
    ├── DEVELOPMENT_ROADMAP.md    (23,773 bytes)
    ├── Requirements.md           (19,315 bytes)  <-- Case mismatch (expected REQUIREMENTS.md)
    ├── SECURITY.md               (25,219 bytes)
    └── TEST_PLAN.md              (20,555 bytes)
```

### 1.2 Verification Checklist

| Check | Status | Verified Fact |
|---|---|---|
| `AGENTS.md` exists in project root | **Pass** | Present at `/home/enes/Belgeler/MintDeck/AGENTS.md`. |
| All 7 required docs exist under `docs/` | **Partial** | All 7 logical documents exist, but `Requirements.md` uses mixed case instead of `REQUIREMENTS.md`. |
| Document names match expected names | **Fail** | `docs/REQUIREMENTS.md` does not exist on Linux's case-sensitive filesystem (`docs/Requirements.md` exists instead). See **M-1**. |
| Duplicated or missing documents | **Pass** | No duplicate documents found; all 7 core documents are present. |
| Existing source code or configs | **None** | No `src-tauri/`, `frontend/`, `Cargo.toml`, `package.json`, `tests/`, `scripts/`, `packaging/`, `README.md`, or `LICENSE` exist yet. |

### 1.3 Development Host Environment (Read-Only Observation)

| Component | Observed State (Verified Fact) | Implication |
|---|---|---|
| Operating System | Linux Mint 22.3 (`zena`), Ubuntu 24.04 (`noble`) base | Primary target matches; `libwebkit2gtk-4.0-dev` is absent in Noble (`libwebkit2gtk-4.1-dev` is the Tauri v2 path). |
| Desktop / Display | `XDG_CURRENT_DESKTOP=X-Cinnamon`, `XDG_SESSION_TYPE=x11` | Matches primary testing environment. |
| Rust Toolchain | `/usr/bin/rustc 1.75.0`, `/usr/bin/cargo 1.75.0`; `rustup` **not found** | Too old for current Tauri v2 and modern Axum/Tokio/rustls releases (see **H-2**). |
| Node / npm | `node v22.23.4`, `npm 10.9.9` (via nvm) | Sufficient if Tauri CLI is used via npm (or `cargo-tauri` via Cargo). |
| System Tools | `pkg-config 1.8.1`, `OpenSSL 3.0.13`, `nvidia-smi 595.99.02`; `sqlite3` CLI not installed | NVIDIA GPU driver/NVML available on dev machine for later Phase 5 testing. |
| Tauri Build Libraries | `libssl-dev 3.0.13` installed; `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `libxdo-dev`, `libgtk-3-dev`, `librsvg2-dev`, `libsqlite3-dev` **not installed** | Expected prior to setup; must be installed before Phase 1 build verification. |

---

## 2. Documentation Completeness

| Document | Version / Status Stated | Completeness Assessment |
|---|---|---|
| `AGENTS.md` | Active instructions | Complete and unambiguous. References `docs/REQUIREMENTS.md`. |
| `docs/Requirements.md` | v1.0 – Approved | Comprehensive functional & non-functional scope. Conflicts with `DEVELOPMENT_ROADMAP.md` on phase ordering (§17) and omits TLS/HTTPS transport details and iOS 9 fullscreen/Auto-Lock constraints. |
| `docs/ARCHITECTURE.md` | v1.0 – Proposed | Strong modular monolith design. Still lists Admin-only operations under `/api/` (§5.1), lacks TLS/certificate management architecture, and lists `Backup Metadata` (§9) without a corresponding table in `DATABASE.md`. |
| `docs/DATABASE.md` | v1.0 – Proposed | Well-structured core tables, WAL, FK, retention, online backup rules. **Incomplete** for `audit_logs`, action idempotency (`request_id`/`execution_id`), pending confirmations, active dashboard flag, pairing claim secret, and allows `admin` in `devices.permission_role`. |
| `docs/API_SPECIFICATION.md` | Unversioned | **Contains critical conflicts** with `SECURITY.md` (plaintext `http://`, remote Admin endpoints, remote `action.confirmation` WS message) and omits the pairing credential-claim flow, QR payload schema, and WebSocket auth handshake. |
| `docs/SECURITY.md` | Final Approved Decisions (§18) | Authoritative security policy. Internal tension between §5.3/§5.5 (client-side JS cert fingerprint checking) and §5.7 (browser JS cannot inspect TLS certs); lacks exact pairing credential-claim protocol and token hashing specification. |
| `docs/TEST_PLAN.md` | Unversioned | Solid multi-level plan (unit, integration, system, security, 24h stability, `.deb`). Missing explicit test IDs for several mandatory `SECURITY.md` §16 requirements (live role downgrade, SSRF, macro limits, 30-day audit retention/redaction, manual CA install, Tauri IPC isolation). |
| `docs/DEVELOPMENT_ROADMAP.md` | Phases 0–15 | Detailed incremental plan. Defers TLS review to Phase 11 instead of integrating TLS into Phase 3/Phase 7; conflicts with `Requirements.md` §17 phase sequence. |

---

## 3. Documentation Consistency Findings

### C-1 [CRITICAL] — Remote Admin REST Endpoints & `admin` Device Role Violate Approved Security Decision 3

- **What the problem is:** `SECURITY.md` §6.3, §6.4, §18 (Decision 3) and `AGENTS.md` §8.1 mandate that Admin privileges exist **exclusively** in the local MintDeck desktop application (via Tauri commands) and must never be assigned to remote devices or exposed through remote APIs. However:
  - `API_SPECIFICATION.md` §3.3 lists `Admin` in the remote API roles table, §4.2 defines five remote Admin endpoints (`GET /api/v1/devices`, `GET /api/v1/devices/{device_id}`, `PATCH /api/v1/devices/{device_id}`, `POST /api/v1/devices/{device_id}/disconnect`, `POST /api/v1/devices/{device_id}/revoke`), and §4.5 allows `Admin` on `GET /api/v1/actions/{execution_id}`.
  - `ARCHITECTURE.md` §5.1 lists remote REST groups for pairing approval/rejection, device listing/renaming/revocation, dashboard configuration updates, application settings, and backup operations.
  - `DATABASE.md` §6.2 (`devices` table, which stores registered remote devices) permits `admin` as a value for `permission_role`.
- **Why it matters:** Exposing administrative management over the LAN directly violates Final Approved Security Decision 3, widens the attack surface for privilege escalation, and creates conflicting implementation specifications across Phases 3, 4, 7, and 11.
- **Affected documents:** `API_SPECIFICATION.md` (§3.3, §4.2, §4.5), `ARCHITECTURE.md` (§5.1, §6.3), `DATABASE.md` (§6.2), `SECURITY.md` (§6.3, §6.4, §18 Decision 3), `AGENTS.md` (§8.1).
- **Recommendation:** Remove all Admin-only endpoints from `API_SPECIFICATION.md` and `ARCHITECTURE.md` §5.1, moving them exclusively to documented local Tauri IPC commands. Constrain `devices.permission_role` in `DATABASE.md` with `CHECK (permission_role IN ('viewer', 'controller'))`. Restrict remote API roles strictly to `viewer` and `controller`.
- **User approval required:** **Yes** (to update `API_SPECIFICATION.md`, `ARCHITECTURE.md`, and `DATABASE.md` to match Decision 3).

---

### C-2 [CRITICAL] — Client-to-Server `action.confirmation` WebSocket Message Violates Approved Security Decision 1

- **What the problem is:** `SECURITY.md` §7.4 and §18 (Decision 1) mandate that every dangerous remote operation must be approved **only** through the local MintDeck desktop application, and that *"a confirmation response received from a remote device must never substitute for local desktop approval."* Nevertheless, `API_SPECIFICATION.md` §5.5 defines `action.confirmation` ("Respond to a confirmation request") as a supported **Client-to-Server** WebSocket message.
- **Why it matters:** Implementing a client-to-server confirmation handler risks bypassing local desktop approval or creating an attack vector where a compromised Controller attempts to self-approve destructive actions.
- **Affected documents:** `API_SPECIFICATION.md` (§5.4, §5.5), `SECURITY.md` (§7.4, §18 Decision 1), `AGENTS.md` (§8.3).
- **Recommendation:** Remove `action.confirmation` from Client-to-Server WebSocket messages in `API_SPECIFICATION.md`. Clarify that Server-to-Client `action.confirmation_required` is purely an informational status notification ("Waiting for approval on desktop"). If remote users should be able to withdraw a pending request, define a separate `action.cancel` message restricted solely to cancelling their own `pending_confirmation` request.
- **User approval required:** **Yes**.

---

### C-3 [CRITICAL] — Plaintext `http://` Base URL & Deferred TLS Conflict with Mandatory HTTPS/WSS

- **What the problem is:** `API_SPECIFICATION.md` §2.1 defines the base URL as `http://<HOST_IP>:<PORT>/api/v1` and never specifies HTTPS or WSS. `ARCHITECTURE.md` §3.8 and §7.1 describe an "HTTP server" with no TLS layer or certificate manager. Meanwhile, `SECURITY.md` §5.1 and §15 mandate HTTPS for REST and WSS for WebSocket with zero silent fallback to HTTP/WS. In addition, `DEVELOPMENT_ROADMAP.md` builds the server in Phase 3, pairing in Phase 7, and remote client in Phase 8 without mentioning TLS until Phase 11 ("Review TLS certificate deployment"), violating Roadmap Principle #6 (*"Security requirements must be implemented as part of the relevant feature, not postponed until the end"*).
- **Why it matters:** Retrofitting TLS and browser certificate trust (especially for iOS 9 Safari `wss://`) in Phase 11 after building REST, WebSocket, pairing, and the remote client risks major late-stage redesigns and breaks security-by-design.
- **Affected documents:** `API_SPECIFICATION.md` (§2.1, §5.1), `ARCHITECTURE.md` (§3.8, §7.1), `DEVELOPMENT_ROADMAP.md` (Phases 3, 7, 11), `SECURITY.md` (§5.1).
- **Recommendation:** Update `API_SPECIFICATION.md` to `https://<HOST_IP>:<PORT>/api/v1` and `wss://<HOST_IP>:<PORT>/api/v1/ws`. Add a dedicated TLS/Certificate subsystem to `ARCHITECTURE.md` and incorporate TLS termination and local CA/leaf certificate generation into **Phase 3** (and device trust verification into **Phase 7**).
- **User approval required:** **Yes**.

---

### H-5 [HIGH] — Conflicting Development Roadmap Sequences (`Requirements.md` §17 vs `DEVELOPMENT_ROADMAP.md`)

- **What the problem is:** `Requirements.md` §17 defines a 12-step sequence (e.g., Monitoring before Server; Graphs/History in step 9 after Action Engine in step 8), whereas `DEVELOPMENT_ROADMAP.md` §3 defines a 16-phase sequence (Phases 0–15: Server in Phase 3, Database in Phase 4, Monitoring in Phase 5, Graphs/History in Phase 6, Action Engine in Phase 10).
- **Why it matters:** Creates ambiguity over authoritative phase ordering and prerequisite dependencies (`AGENTS.md` §5 mandates following `DEVELOPMENT_ROADMAP.md`).
- **Affected documents:** `Requirements.md` (§17), `DEVELOPMENT_ROADMAP.md` (§3).
- **Recommendation:** Replace the static list in `Requirements.md` §17 with a direct reference to `DEVELOPMENT_ROADMAP.md` as the single authoritative roadmap.
- **User approval required:** **Yes**.

---

### M-1 [MEDIUM] — Filename Case Mismatch (`docs/Requirements.md` vs `docs/REQUIREMENTS.md`)

- **What the problem is:** The file on disk is `docs/Requirements.md`, while `AGENTS.md` §2, `ARCHITECTURE.md` line 7, and `Requirements.md` line 3 all reference `REQUIREMENTS.md`. Every other document in `docs/` uses `UPPER_SNAKE_CASE.md`.
- **Why it matters:** Linux filesystems are case-sensitive; exact path references to `docs/REQUIREMENTS.md` fail with `ENOENT`.
- **Affected documents:** `docs/Requirements.md` (file path), `AGENTS.md`, `ARCHITECTURE.md`.
- **Recommendation:** Rename `docs/Requirements.md` to `docs/REQUIREMENTS.md` once approved.
- **User approval required:** **Yes** (file rename explicitly requires user permission).

---

### M-2 [MEDIUM] — API Path, WebSocket Event Name, Status Enum, and Envelope Inconsistencies

- **What the problem is:**
  1. **Plural vs. singular paths:** `GET /api/v1/dashboards` and `GET /api/v1/dashboards/{dashboard_id}` vs. `GET /api/v1/dashboard/active` and `POST /api/v1/dashboard/{dashboard_id}/actions/{button_id}`.
  2. **Missing permission declaration:** `GET /api/v1/dashboard/active` (`API_SPECIFICATION.md` §4.4) omits its explicit `Permission:` line; `GET /api/v1/server/status` uses `"Authenticated device"` while `/server/info` uses `"Viewer"`.
  3. **Duplicate action execution paths:** Both `POST /api/v1/dashboard/{dashboard_id}/actions/{button_id}`, `POST /api/v1/actions/execute`, and WS `action.execute` execute actions without defining a canonical contract or clarifying whether clients address `button_id` or `action_id`.
  4. **WebSocket event name mismatches:** `ARCHITECTURE.md` §5.2 lists `action.request`, `dashboard.update`, `server.status`, `connection.error`; `API_SPECIFICATION.md` §5.4–5.5 uses `action.execute`, `dashboard.updated`, `server.warning`, `server.error`.
  5. **Action status enum mismatch:** `API_SPECIFICATION.md` §4.5 uses `pending_confirmation`, `running`, `completed`, `failed`, `cancelled`; `DATABASE.md` §6.10 uses `success`, `failed`, `rejected`, `cancelled`.
  6. **Incomplete response examples:** Examples in `API_SPECIFICATION.md` §4.1, §4.3, §4.5, §4.6 omit `"error": null` and `"timestamp"` required by §2.2.
- **Why it matters:** Leads to inconsistent DTO schemas, client parsing bugs, and ambiguous authorization rules.
- **Affected documents:** `API_SPECIFICATION.md`, `ARCHITECTURE.md` (§5.2), `DATABASE.md` (§6.10).
- **Recommendation:** Normalize paths (`/api/v1/dashboards/...`), state `Permission: Viewer` explicitly on `/api/v1/dashboards/active`, unify WebSocket message types and action status enums across all docs, standardize action invocation (e.g., by `button_id` with optional allowed parameters), and align all JSON examples to the §2.2 envelope.
- **User approval required:** **Yes**.

---

### M-5 [MEDIUM] — Update Notification vs. "No Unsolicited Outbound Network Communication"

- **What the problem is:** `SECURITY.md` §10.1 states *"No unsolicited outbound network communication"*, whereas `Requirements.md` §10.6 / §14.6 and `DEVELOPMENT_ROADMAP.md` Phase 13 require notifying the user when a new version is available and letting them download the `.deb` package.
- **Why it matters:** Automatic background update polling on launch would contradict `SECURITY.md` §10.1.
- **Affected documents:** `Requirements.md` (§10.6, §14.6), `SECURITY.md` (§10.1), `DEVELOPMENT_ROADMAP.md` (Phase 13).
- **Recommendation:** Define update checking as **manual ("Check for Updates") or explicit opt-in (disabled by default)** over HTTPS, with SHA-256 checksum/signature verification of downloaded `.deb` artifacts, and document this exception in `SECURITY.md` §10.1.
- **User approval required:** **Yes**.

---

### L-1 [LOW] — Minor Structural, Animation, and SQLite Convention Discrepancies

- **What the problem is:**
  - `ARCHITECTURE.md` §3.3 includes `monitoring/processes/`, while `Requirements.md` §16 omits it from the directory tree.
  - `ARCHITECTURE.md` §13 dependency diagram omits `Backup`, `Settings`, and `Tray` (present in §14).
  - `Requirements.md` §8.3 requires *"Animation feedback and Color-change feedback"* on remote buttons, while `AGENTS.md` §7.1/§9 and `Requirements.md` §13.4 forbid unnecessary/excessive animations.
  - `DATABASE.md` §4.1 mandates UUID primary keys for entities, while §6.9 (`monitoring_history`) and §6.10 (`action_logs`) use `INTEGER PRIMARY KEY AUTOINCREMENT` without stating the time-series/log exception explicitly.
  - `DATABASE.md` §2 mandates `PRAGMA synchronous = FULL` in WAL mode. While maximally durable, every commit triggers an `fsync`, making batched writes (e.g., 5–10 s transactions) mandatory to avoid SSD write amplification from 1-second monitoring intervals.
- **Why it matters:** Minor documentation hygiene issues that are easy to clarify before Phase 1.
- **Affected documents:** `Requirements.md` (§8.3, §16), `ARCHITECTURE.md` (§13), `DATABASE.md` (§2, §4.1).
- **Recommendation:** Clarify that button animation feedback is limited to lightweight CSS active-state transitions (safe on iOS 9), explicitly note integer rowids for append-only log/history tables, and sync directory trees across docs.
- **User approval required:** **No** (minor editorial clarifications; recommend applying alongside approved updates).

---

## 4. Critical Technical Risks (Risk Register)

| ID | Risk Area | Severity | Verified Fact vs. Assumption | Summary |
|---|---|---|---|---|
| **C-4** | Browser TLS cert inspection / pinning | **CRITICAL** | **Verified fact** (W3C/browser specs, HPKP removal, iOS 9 WSS behavior) | Browser JS cannot inspect/pin TLS certificates; iOS 9 Safari silently drops `wss://` on raw self-signed certs. Requires Local Root CA trust architecture. |
| **C-5** | Pairing claim & WebSocket auth protocol | **CRITICAL** | **Verified fact** (HTML5 `WebSocket` API forbids custom headers) | Neither `API_SPECIFICATION.md` nor `SECURITY.md` specifies how an approved device securely claims its token or authenticates a browser `wss://` connection without headers or URL query tokens. |
| **H-1** | Missing persistent `audit_logs` & idempotency tables | **HIGH** | **Verified fact** (direct inspection of `DATABASE.md`) | `DATABASE.md` lacks tables/columns required by `SECURITY.md` §12, §7.4 and `API_SPECIFICATION.md` §6. |
| **H-2** | Host Rust toolchain & Linux distro glibc baseline | **HIGH** | **Verified fact** (`rustc 1.75.0` on Mint 22.3 / Noble) | Tauri v2 cannot compile on `rustc 1.75.0`; Ubuntu 24.04 lacks `libwebkit2gtk-4.0-dev` (forcing Tauri v2) and has glibc 2.39 (incompatible with Ubuntu 22.04/Mint 21 unless built on 22.04). |
| **H-3** | Unauthenticated onboarding vs HTTPS-only policy | **HIGH** | **Verified fact** (direct inspection of `API_SPECIFICATION.md` & `SECURITY.md`) | Public vs. authenticated route boundaries and Local CA download bootstrapping are undefined. |
| **H-4** | iOS 9 Safari JS/CSS/layout/lifecycle gaps | **HIGH** | **Verified fact** (Can I Use / WebKit iOS 9 specs) | No `fetch`, `Promise`, CSS Grid, Fullscreen API, or Wake Lock; CSS vars missing in iOS 9.0–9.2; Flexbox needs `-webkit-` and cannot do `1x2` tile spans flat; backgrounding freezes WS silently. |
| **M-4** | X11 vs Wayland macro injection & screenshots | **MEDIUM** | **Verified fact** (Linux Wayland security model) | Mint Cinnamon uses X11 (observed), but Ubuntu GNOME defaults to Wayland where `XTest`/`xdotool` injection is blocked without elevated `uinput` or portal support. |
| **M-6** | Embedded Axum/Tokio & WS graceful shutdown | **MEDIUM** | **Verified fact** (Tauri v2 & Axum lifecycle semantics) | `axum::serve().with_graceful_shutdown()` does not force-close upgraded WebSockets; nested Tokio runtimes cause panics; abrupt exit risks uncheckpointed SQLite WAL. |
| **M-7** | Cinnamon tray & Debian `.deb` `$HOME` policy | **MEDIUM** | **Verified fact** (AppIndicator / Debian Policy) | Linux AppIndicator lacks tray left-click events (menu-only); Debian maintainer scripts must not delete files in `$HOME` (`PKG-009` needs in-app/user-run wipe). |
| **L-2** | Intel GPU utilization without root privileges | **LOW** | **Verified fact** (Linux `i915`/`xe` PMU permissions) | Intel GPU utilization via perf PMU typically requires `CAP_PERFMON` or `perf_event_paranoid <= 0`, unavailable to unprivileged desktop users by default. |

---

## 5. iOS 9 Safari Compatibility Findings (**H-4**)

Target device: **iPhone 4S running iOS 9 Safari** (hardware baseline: Apple A5 dual-core CPU, 512 MB RAM, iOS 9.3.6 maximum).

### 5.1 Verified Browser Capability Matrix

| Capability | iOS 9 Safari Status | Verified Technical Detail & Design Consequence |
|---|---|---|
| **JavaScript syntax** | **ES5 only (safe baseline)** | Full ES5 support (`strict mode`, `JSON`, `Array.prototype.map/forEach`, `Object.keys`). ES6 syntax (`arrow functions`, `class`, template literals, destructuring, `let`/`const` edge cases) must **not** be shipped to the remote dashboard. Write pure ES5 directly (no bundler/framework needed). |
| **REST communication** | **`XMLHttpRequest` only** | **`window.fetch` is NOT supported** (added in iOS 10.3) and **`Promise` is NOT supported reliably** (native `Promise` added in Safari 8/10 depending on feature — `fetch` definitely absent; avoid `Promise` or use pure ES5 callbacks with `XMLHttpRequest`). |
| **WebSocket (`wss://`)** | **Supported (with CA trust)** | Native `WebSocket` (RFC 6455) works without prefixes. **Critical caveat:** `wss://` to a raw self-signed certificate fails silently even if the user bypassed Safari's HTTPS warning page. Requires a **Local Root CA** installed on the device. |
| **CSS Layout** | **Prefixed Flexbox; NO CSS Grid** | CSS Grid is completely unsupported. Flexbox requires `-webkit-` vendor prefixes (`-webkit-box`, `-webkit-flex`, `-webkit-flex-wrap`) and suffers height/wrap quirks. **Crucial layout finding:** A hybrid grid with `1x1`, `2x1`, `1x2`, and `2x2` tiles **cannot** be laid out cleanly with flat `flex-wrap` (because `1x2` vertical spans break row wrapping). Use deterministic JS-computed cell coordinates (`position: absolute; left/top/width/height` in pixels or `%`) inside a scrollable container — fast, exact, and 100% compatible with iOS 9 Safari. |
| **CSS Custom Properties** | **Partial / Unsafe on 9.0–9.2** | CSS variables (`var(--bg)`) arrived in Safari 9.1 (iOS 9.3), **not** iOS 9.0–9.2. Use class-scoped theme rules (`body.theme-light`, `body.theme-dark`) instead of CSS variables for guaranteed iOS 9.x support. |
| **Fullscreen API** | **Not Supported** | `Element.prototype.requestFullscreen()` does **not** exist on iPhone Safari. Only "Add to Home Screen" with `<meta name="apple-mobile-web-app-capable" content="yes">` hides Safari chrome. Feature-detect `requestFullscreen` and hide/adapt the manual fullscreen button on iOS with an "Add to Home Screen" tip. |
| **Screen Wake Lock** | **Not Supported** | `navigator.wakeLock` does not exist. Keeping the screen awake requires the user to set *iOS Settings > General > Auto-Lock > Never* (already noted in `TEST_PLAN.md` §7.2; should also be noted in `Requirements.md`). |
| **Backgrounding & Auto-Reconnect** | **Aggressive suspension** | Switching apps or locking the screen freezes JS timers within seconds and silently breaks TCP sockets without reliably firing `ws.onclose`. Standalone Home Screen apps also get cold-killed under 512 MB RAM pressure. Client must implement: (1) periodic app-level `ping`/`pong` watchdog timeout, (2) reconnect triggers on `focus`, `pageshow`, `online`, and `visibilitychange`, (3) exponential backoff with jitter, and (4) `localStorage` persistence wrapped in `try/catch` (iOS 9 Private Browsing throws `QuotaExceededError` on `localStorage.setItem`). |
| **Charts & Rendering** | **`<canvas>` 2D / simple `<svg>`** | Keep monitoring charts lightweight (plain 2D Canvas or minimal SVG without heavy DOM churn) and throttle redraws to <= 1 Hz to stay within iPhone 4S CPU/RAM limits. |
| **TLS 1.2 Compatibility** | **TLS 1.2 + Forward Secrecy** | iOS 9 ATS/Safari requires TLS 1.2, SHA-256 signatures, >= 2048-bit RSA or >= 256-bit ECDSA (P-256/P-384), and ECDHE cipher suites (`TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256`, `TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256`, etc.). `rustls` default TLS 1.2 cipher suites match these natively without weakening security. |

**Affected documents:** `Requirements.md` (§8.3, §8.4, §13.1), `ARCHITECTURE.md` (§4.3), `API_SPECIFICATION.md` (§9), `TEST_PLAN.md` (§7.2).  
**User approval required:** **Yes** (to document iOS 9 fullscreen/Auto-Lock limitations in `Requirements.md` and adopt coordinate-based grid rendering for remote dashboards).

---

## 6. TLS and Certificate Trust Findings (**C-4**, **H-3**)

### 6.1 Why Browser-JS TLS Certificate Fingerprint Verification Is Impossible (**C-4**)

- **Verified technical fact:** Standard web browsers completely isolate TLS handshakes from JavaScript execution. Neither `XMLHttpRequest`, `fetch()`, nor `WebSocket` exposes the server's X.509 certificate, public key, or SHA-256 fingerprint to page scripts.
- **HPKP is obsolete:** HTTP Public Key Pinning (RFC 7469) was deprecated and removed by Chrome, Firefox, and Safari due to lockout/bricking risks, and never enabled QR-driven client-side pinning on LAN IPs.
- **Self-signed server certs fail on iOS 9 `wss://`:** Even if a user accepts a raw self-signed certificate warning in Safari for `https://`, iOS 9 Mobile Safari refuses `wss://` handshakes to untrusted self-signed certificates with no user prompt.
- **Why "asking the server for its fingerprint via API" is invalid:** If an untrusted browser fetches the dashboard JS and asks the server for its fingerprint over an unverified TLS connection, a Man-in-the-Middle attacker can substitute both the JS and the returned fingerprint. That would violate `AGENTS.md` §8.6 and `SECURITY.md` §5.7.

### 6.2 Platform-by-Platform TLS & Certificate Trust Behavior

| Platform / Browser | Raw Self-Signed Leaf Cert | Local Private Root CA (Installed by User) | Mandatory Cert Constraints |
|---|---|---|---|
| **iOS 9 Safari (iPhone 4S)** | HTTPS click-through possible; **`wss://` FAILS silently** | **Works for HTTPS & WSS** after installing `.crt`/`.cer`/`.mobileconfig` profile (on iOS 9, installing a root profile enables trust; on **iOS 10.3+**, user must also toggle *Settings > General > About > Certificate Trust Settings*). | Root CA needs `BasicConstraints: CA:TRUE`; leaf cert needs `SAN: IP:<LAN_IP>`, SHA-256, RSA >= 2048-bit or ECDSA P-256, TLS 1.2 ECDHE-GCM. |
| **Modern iOS / iPadOS Safari** | Click-through; `wss://` unreliable | **Works for HTTPS & WSS** after profile install + *Certificate Trust Settings* full-trust toggle. | Leaf cert validity **<= 398 days** (Apple policy); `SAN: IP:<LAN_IP>` & `EKU: serverAuth`. |
| **Android Chrome** | Warning interstitial; `wss://` often blocked or broken across reloads | **Works for HTTPS & WSS** when installed via *Settings > Security > Encryption & credentials > Install a certificate > CA certificate*. (Note: Android 7+ blocks user CAs for third-party native apps without `network_security_config`, whereas Chrome on Android trusts user-installed CAs; test on target Android version because OEM/Chrome policy updates can vary.) | Mandatory `SAN: IP:<LAN_IP>` (CN is ignored). Keep leaf validity <= 398 days for cross-platform consistency. |
| **Desktop Chrome / Edge (Windows & Linux)** | Warning interstitial; `wss://` flaky | **Works cleanly** when Local Root CA is imported into OS trust store (Windows Certificate Manager / Linux `ca-certificates` or Chrome `chrome://settings/certificates`). | Mandatory `SAN: IP:<LAN_IP>`, `EKU: serverAuth`, validity <= 398 days. |
| **Linux Firefox** | Exception possible | Uses its own NSS trust store by default (unless `security.enterprise_roots.enabled` is enabled); user imports the Local Root CA in *Firefox Settings > Privacy & Security > View Certificates > Authorities*. | Mandatory `SAN: IP:<LAN_IP>`, `EKU: serverAuth`. |

### 6.3 Technically Valid Alternatives & Recommended Architecture

1. **Recommended Architecture — Local MintDeck Root CA + Per-Host Leaf Cert + Visual/QR Fingerprint Verification (Aligns with Decision 4 without Fake Pinning):**
   - On first run, MintDeck generates a unique per-installation **Local Root CA** (stored with `0600` file permissions in `~/.local/share/mintdeck/certs/`, excluded from normal backups) and issues a **Server Leaf Certificate** signed by that CA containing the active LAN IP(s) in `Subject Alternative Name (IP:...)` and validity <= 365 days.
   - **Manual CA Trust + Fingerprint Verification:**
     - The desktop app displays the Local Root CA's **SHA-256 fingerprint** prominently and offers both (a) file export (`mintdeck-ca.crt` / `.mobileconfig`) and (b) a QR code / onboarding URL to download the Root CA certificate on the mobile device.
     - During OS profile/certificate installation, the device OS displays the Root CA certificate's SHA-256 fingerprint/thumbprint, allowing the user to **verify it against the MintDeck desktop UI before tapping Trust/Install**.
     - Once the Local Root CA is trusted by the OS/browser, **the browser's native TLS stack enforces cryptographic certificate validation for both `https://` and `wss://`**.
   - **Certificate Renewal & Replacement:**
     - If the host's LAN IP changes or the 365-day leaf certificate approaches expiration, MintDeck automatically re-issues a leaf certificate signed by the **existing Local Root CA** — existing devices keep working seamlessly without re-installing the CA!
     - If the user rotates/replaces the **Local Root CA**, every client browser automatically rejects the TLS connection with a hard certificate error (fulfilling `SECURITY.md` §5.5 natively at the browser TLS layer, not in spoofable JS).
   - **QR Pairing Security (Layered on Top of Trusted TLS):**
     - Once TLS is established, scanning the pairing QR code opens the dashboard with a short-lived, single-use `pairing_code` (and optionally a short verification code / SAS displayed on both desktop and phone during manual approval) so the user visually confirms they are approving the exact physical device in front of them.
2. **Alternative (Not Recommended / Out of Scope):** Building native iOS/Android apps to perform programmatic TLS certificate pinning — explicitly outside MintDeck's approved browser-based remote dashboard architecture (`AGENTS.md` §3).
3. **Explicitly Documented Limitation:** Browser JavaScript cannot inspect or pin TLS certificates; cryptographic transport trust is enforced by the OS/browser TLS stack against the user-verified MintDeck Local Root CA.

### 6.4 Onboarding Route Boundary (**H-3**)

- **Problem:** `API_SPECIFICATION.md` and `SECURITY.md` do not distinguish public onboarding routes from authenticated API routes, nor how a device retrieves the Local Root CA certificate initially.
- **Recommendation:** Explicitly define the public (unauthenticated) vs. authenticated route boundary:
  - **Unauthenticated (static & pairing onboarding only, strictly rate-limited, zero system telemetry):**
    - `GET /dashboard` and static assets (`/dashboard/css/*`, `/dashboard/js/*`, `/dashboard/assets/*`)
    - `GET /onboarding/ca.crt` (and optional `/onboarding/ca.mobileconfig` for iOS) — public certificate ONLY, never private keys. (Note: if a device cannot download over untrusted HTTPS, document manual file transfer via USB/AirDrop/local file share, OR evaluate with user approval whether an explicitly user-toggled, time-limited local CA-download step is needed during first-time setup — never carrying authenticated API traffic over HTTP.)
    - `POST /api/v1/pairing/request`, `GET /api/v1/pairing/status/{request_id}`, `POST /api/v1/pairing/claim`
  - **Authenticated (`viewer` or `controller` device credential required):** All `/api/v1/server/*`, `/api/v1/dashboards/*`, `/api/v1/monitoring/*`, `/api/v1/actions/*`, and `/api/v1/ws`.
- **User approval required:** **Yes** (to update `SECURITY.md` §5.3/§5.5/§18 Decision 4 wording to the Local Root CA + OS-verified fingerprint model, and to define the public onboarding routes).

---

## 7. Tauri, Embedded Axum/Tokio, and Linux Compatibility Findings (**H-2**, **M-4**, **M-6**, **M-7**, **L-2**)

### 7.1 Tauri Version, Rust Toolchain, and Linux Mint / Ubuntu Compatibility (**H-2**)

- **Tauri v2 is mandatory on Linux Mint 22.x / Ubuntu 24.04:** Verified via `apt-cache` and Tauri documentation — Ubuntu 24.04 (`noble`) dropped `libwebkit2gtk-4.0-dev` (Tauri v1) and provides `libwebkit2gtk-4.1-dev` (Tauri v2, based on `libsoup3`).
- **Rust MSRV blocker on current host:** Current host has `/usr/bin/rustc 1.75.0` without `rustup`. Tauri v2's rolling MSRV (`stable - 3`, ~1.80–1.90+) and modern `axum`/`tokio`/`rustls` crates require a current `rustup` stable toolchain.
- **Required build dependencies (Ubuntu/Mint):** `libwebkit2gtk-4.1-dev`, `build-essential`, `curl`, `wget`, `file`, `libxdo-dev`, `libssl-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libgtk-3-dev` (plus `libsqlite3-dev` unless using `rusqlite`'s `bundled` feature, which simplifies cross-distro SQLite version consistency and guarantees modern SQLite WAL + online backup API support!).
- **Runtime `.deb` dependencies:** `libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libayatana-appindicator3-1`, `librsvg2-2`, `libssl3` (do not bundle GTK/WebKitGTK; declare as `.deb` `Depends`).
- **glibc compatibility risk:** A `.deb` compiled on Linux Mint 22.3 (Ubuntu 24.04, glibc 2.39) will **not** run on Linux Mint 21.x (Ubuntu 22.04, glibc 2.35). The supported distribution release matrix must be explicitly decided (either target Mint 22+ / Ubuntu 24.04+, or build release `.deb` packages in an Ubuntu 22.04 container/VM to cover both 22.04 and 24.04).

### 7.2 Linux Mint Cinnamon System Tray & Packaging Lifecycle (**M-7**)

- **Cinnamon Tray Behavior:** Tauri v2's `tray-icon` uses `libayatana-appindicator3` (DBus StatusNotifierItem). Linux Mint Cinnamon supports this natively via the default **XApp Status Applet** / **AppIndicators** support (legacy XEmbed-only panels do not display AppIndicator icons).
- **Important Linux UX Constraint:** Under AppIndicator on Linux, left-clicking the tray icon opens the context menu rather than triggering a custom click callback. Placing **Open Dashboard** as the top menu item (already required by `Requirements.md` §3.3) ensures reliable behavior on Cinnamon and Ubuntu GNOME.
- **Close-to-Tray vs. Complete Quit:**
  - On `WindowEvent::CloseRequested`: call `api.prevent_close()` and `window.hide()`.
  - On `RunEvent::ExitRequested`: if shutdown was *not* explicitly triggered via Tray → Quit (or OS `SIGTERM`/`SIGINT`), call `api.prevent_exit()` so hiding the last window does not terminate the background server.
  - On explicit Quit: set atomic `is_shutting_down` flag, execute ordered shutdown, then call `app_handle.exit(0)`.
- **Debian `.deb` Uninstall & Complete Data Removal (`PKG-008`, `PKG-009`, `PKG-010`):**
  - Standard Debian `prerm` should send `SIGTERM` to any running `mintdeck` process (with a short wait) so `PKG-010` terminates cleanly.
  - Per Debian Policy, package maintainer scripts run as `root` and must **not** delete files in users' `$HOME` directories (`~/.local/share/mintdeck/`). Thus `apt remove` naturally preserves user data (`PKG-008`), while `PKG-009` ("separate complete-data-removal option") should be implemented as an explicit **in-app "Delete All MintDeck Data" action** (and/or a documented user-executed cleanup script) rather than `apt purge` touching `$HOME`.

### 7.3 Embedded Axum and Tokio Integration Inside Tauri (**M-6**)

| Concern | Recommended Technical Design |
|---|---|
| **Runtime integration** | Use **one shared Tokio runtime** via `tauri::async_runtime` (or initialize a single Tokio `Runtime` and pass its handle via `tauri::async_runtime::set`). Never nest `#[tokio::main]` inside Tauri callbacks. |
| **TLS + Axum server** | Bind `tokio::net::TcpListener` on the configured LAN interface IP + port (default `8765`, fail with clear desktop notification on `EADDRINUSE` or interface loss), wrap accepted streams with `tokio-rustls` (or `axum-server` with `rustls` + graceful shutdown handle), and spawn via `tauri::async_runtime::spawn`. |
| **Ordered graceful shutdown** | Maintain a shared `CancellationToken` + `TaskTracker` in `AppCore`: (1) set `shutting_down` flag & reject new actions, (2) cancel monitoring & persistence tasks and flush bounded write queue, (3) broadcast shutdown to active WebSocket session tasks so each sends a WS Close frame and exits, (4) trigger Axum graceful shutdown with a bounded drain timeout (e.g., 3 seconds) and drop the `TcpListener` to release the port, (5) run SQLite `PRAGMA wal_checkpoint(TRUNCATE)` and close the DB pool/connection cleanly, (6) exit Tauri. |
| **WebSocket cleanup** | Track active sessions in a `DashMap` or `RwLock<HashMap<DeviceId, Vec<SessionHandle>>>` where each session holds its own per-session `CancellationToken` and bounded `mpsc::Sender` (e.g., capacity 32–64). On revocation, disconnect, or shutdown, cancel the session token immediately. Slow clients whose bounded channel fills are dropped/disconnected instead of blocking the shared monitoring broadcaster (`tokio::sync::broadcast` or `watch` channel). |
| **Blocking work** | SQLite queries (`rusqlite`), hardware sysfs/NVML reads, ZIP backup creation, and password/token hashing (`argon2`/`hmac`) must run on dedicated blocking threads (`tokio::task::spawn_blocking` or a single dedicated DB worker thread) so the Tokio async reactor is never blocked. |

### 7.4 X11 vs. Wayland & GPU Telemetry Constraints (**M-4**, **L-2**)

- **Display Server (M-4):** Linux Mint Cinnamon runs X11 by default (verified on host), where key injection and screenshots work under the user's session. Ubuntu 22.04/24.04 GNOME defaults to Wayland, where X11 input injection is blocked by compositor isolation (and `/dev/uinput` requires elevated privileges forbidden by `SECURITY.md` §14). Phase 10 should detect `XDG_SESSION_TYPE`, support X11 macros/screenshots natively, use D-Bus/freedesktop portals where available on Wayland, and explicitly report unsupported macro injection on Wayland rather than failing silently or requesting root.
- **GPU Telemetry (L-2):** NVIDIA should use NVML (`libnvidia-ml.so.1` dynamically loaded) rather than spawning `nvidia-smi` every second; AMD should read `/sys/class/drm/card*/device/` & `hwmon`; Intel can read sysfs frequency/temp, but GPU utilization via perf PMU typically requires `CAP_PERFMON`/`perf_event_paranoid <= 0` and must degrade gracefully to `null`/unavailable without root privileges.

---

## 8. Database and API Findings (**H-1**, **C-5**, **M-2**)

### 8.1 Database Consistency Audit (`DATABASE.md`) (**H-1**)

| Requirement | Supported in `DATABASE.md`? | Gap / Issue Identified |
|---|---|---|
| Multiple dashboards | **Partial** | `dashboards` table exists, but **no `is_default` / `is_active` column or active-dashboard assignment** exists to resolve `GET /api/v1/dashboard/active` when multiple dashboards exist. |
| Shared & device-specific profiles | **Yes** | `dashboard_profiles` (`profile_type IN ('shared', 'device')`, nullable `device_id`) supports resolution priority. Needs explicit SQLite partial unique indexes: `UNIQUE(dashboard_id) WHERE profile_type = 'shared'` and `UNIQUE(dashboard_id, device_id) WHERE profile_type = 'device'`. |
| Device roles | **Conflict (C-1)** | `devices.permission_role` allows `admin`, violating Decision 3. Must be `CHECK (permission_role IN ('viewer', 'controller'))`. Also missing `client_version` (`SECURITY.md` §3.1) and optional `last_known_ip`. |
| Pairing requests | **Partial** | `pairing_requests` lacks `client_version`, `claim_secret_hash` (needed for secure one-time token claiming), `assigned_role`, and `device_id` (foreign key to resulting device upon approval). |
| Credential verifiers | **Partial** | `device_credentials` stores `credential_hash`, `expires_at`, `revoked_at`, `last_used_at`. Missing explicit `token_prefix` / `credential_id` lookup strategy (to look up the verifier in O(1) without scanning/hashing every row if using a slow KDF, or specify HMAC-SHA256 with a local host pepper / SHA-256 of 256-bit CSPRNG token — see §9). Also `SECURITY.md` §3.3 lists `pending` state, which is unnecessary if credentials are only inserted upon approval. |
| Action execution logs | **Partial** | `action_logs` lacks `execution_id TEXT UNIQUE` (needed by `GET /api/v1/actions/{execution_id}`), `request_id TEXT` with `UNIQUE(device_id, request_id)` (needed by `API_SPECIFICATION.md` §6 idempotency), and `result_json TEXT` (to return cached results on duplicate requests). Status enum mismatches `API_SPECIFICATION.md`. |
| **Security audit events** | **MISSING (HIGH)** | **No `audit_logs` table exists!** `SECURITY.md` §12 requires 30-day persistent audit records for 13 event types with `event_uuid`, `timestamp`, `origin_device_id`, `origin_ip`, `event_category`, `event_type`, `target_resource`, `result`, `failure_reason`, `metadata_json`. |
| Pending dangerous confirmations | **MISSING** | `SECURITY.md` §7.4 requires binding approval to exact action, exact parameters, device, `request_id`, and expiration. Must decide whether stored in a `pending_confirmations` table or strictly in-memory (cleared on restart) with audit log entries. |
| Monitoring history & 7-day retention | **Yes** | `monitoring_history` has appropriate columns and `(metric_key, recorded_at)` + `(recorded_at)` indexes. |
| 30-day audit retention | **Partial** | Covered for `action_logs`, but missing for the absent `audit_logs` table. |
| Backup & restore | **Partial** | Online backup API & ZIP format specified correctly. However, `ARCHITECTURE.md` §9 lists `Backup Metadata` as a DB group not present in `DATABASE.md`. Also, if backing up the SQLite DB via online backup API, **`device_credentials` (verifiers) and `pairing_requests` must be explicitly stripped/excluded from the backup DB copy** before zipping (per `DATABASE.md` §12 & `SECURITY.md` §13)! |
| Command allowlist & custom icons | **Missing** | `Requirements.md` §5.4 (custom image icons) and §6.3 / `SECURITY.md` §7.2 (explicit command allowlist) have no defined storage schema/asset directory convention in `DATABASE.md`. |

### 8.2 Device Pairing & API Completeness Audit (**C-5**)

| Pairing Lifecycle Step | Current Representation in `API_SPECIFICATION.md` | Status & Gap |
|---|---|---|
| 1. Pairing initiation | `POST /api/v1/pairing/request` | **Partial** — Does not include a client-generated `claim_secret` to bind the polling/claiming client to the request. |
| 2. QR-based pairing | Mentioned conceptually | **Missing** — Exact QR payload format (URL, host, port, single-use `pairing_code`, CA fingerprint reference) is undefined in both `API_SPECIFICATION.md` and `SECURITY.md`. |
| 3. Pending request | `GET /api/v1/pairing/status/{request_id}` | **Insecure as written** — Relies solely on `request_id` without proving the caller is the same client that created the request. |
| 4. Local approval | Incorrectly implied under `/api/pairing` in `ARCHITECTURE.md` §5.1 | **Missing** — Must be specified as a local-only Tauri command (`approve_pairing_request`, `reject_pairing_request`), never a remote REST endpoint. |
| 5. Local role selection | Described in `SECURITY.md` §4.3 | **Missing** — Must be an explicit required parameter (`viewer` \| `controller`) of the local Tauri approval command (never defaulted). |
| 6. Credential issuance | `API_SPECIFICATION.md` defers to `SECURITY.md`; `SECURITY.md` defers back | **CRITICAL GAP** — No endpoint or one-time claim protocol exists! Recommend `POST /api/v1/pairing/claim` taking `(request_id, claim_secret)` over HTTPS, returning the plaintext device token **exactly once**, then marking the request `claimed` and zeroing `claim_secret_hash`. |
| 7. Device authentication | REST: `Authorization: Bearer <TOKEN>`; WS: **UNDEFINED** | **CRITICAL GAP** — Browser `new WebSocket()` cannot set `Authorization` headers, and §3.2 forbids URL query tokens. Recommend **first-message `auth` frame over `wss://`** (with a 5-second timeout before closing) and add `auth` to `API_SPECIFICATION.md` §5.5. |
| 8. Reconnection | Described in §5.7 | **Partial** — Depends on the missing WS `auth` handshake and needs a documented client token persistence rule (`localStorage` with `try/catch` warning for iOS 9 Private Browsing). |
| 9. Revocation | `POST /api/v1/devices/{device_id}/revoke` (Admin REST) | **Conflict (C-1)** — Must be removed from LAN REST and exposed exclusively as a local Tauri command that revokes DB credentials and cancels active WS sessions atomically. |

---

## 9. Security Findings Summary (**C-1**, **C-2**, **C-3**, **C-4**, **C-5**, **M-3**)

| Security Invariant | Audit Result | Details |
|---|---|---|
| Remote devices restricted to `Viewer` or `Controller` | **FAIL (Doc Conflict)** | Enforced in `SECURITY.md`, contradicted by `DATABASE.md` §6.2 (`admin` allowed) and `API_SPECIFICATION.md` §3.3 / §4.2 (**C-1**). |
| Admin privileges strictly local desktop only | **FAIL (Doc Conflict)** | Contradicted by Admin REST endpoints in `API_SPECIFICATION.md` §4.2 and `ARCHITECTURE.md` §5.1 (**C-1**). |
| Dangerous actions always require local approval | **FAIL (Doc Conflict)** | Contradicted by Client-to-Server `action.confirmation` WS message in `API_SPECIFICATION.md` §5.5 (**C-2**). |
| Remote devices cannot approve dangerous operations | **FAIL (Doc Conflict)** | Same as above (**C-2**). |
| Immediate session invalidation on revocation | **Pass (Design)** | Properly specified across docs; requires per-session `CancellationToken` tracking in Phase 3/7 (**M-6**). |
| No remote unrestricted shell access | **Pass (Design)** | Consistently forbidden across all documents; command allowlist table/storage should be added to `DATABASE.md` (**H-1**). |
| API authorization enforced on every protected endpoint | **Partial** | Missing explicit `Permission:` on `GET /api/v1/dashboard/active` (**M-2**), missing WS `auth` handshake (**C-5**), missing unauthenticated onboarding route list (**H-3**). |
| Encrypted transport (HTTPS/WSS, no fallback) | **FAIL (Doc Conflict)** | `API_SPECIFICATION.md` uses `http://` and Roadmap defers TLS to Phase 11 (**C-3**); browser JS cert pinning is impossible (**C-4**). |
| Credential verifier cryptographic design | **Underspecified** | `DATABASE.md` §6.3 defers the exact hashing algorithm to `SECURITY.md`, and `SECURITY.md` §3.2 only says *"suitable keyed verifier or secure token-hashing construction."* Recommend specifying: 256-bit CSPRNG token split into `<cred_id>.<secret>`, stored as `HMAC-SHA256(local_host_pepper, secret)` (or `Argon2id` if verified per-session with in-memory session cache; for high-entropy 256-bit random tokens, keyed `HMAC-SHA256` with a host-local 256-bit secret key outside the DB + constant-time comparison is fast, immune to offline DB-dump brute force, and avoids CPU DoS on low-power hosts). |
| Security test coverage (`TEST_PLAN.md`) | **Partial (M-3)** | Missing explicit test IDs for: live role downgrade on active WS sessions (`SECURITY.md` §16.3), Web/HTTP SSRF & URL scheme blocking (§8), macro limits/dangerous-step confirmation (§7.5), audit log completeness/redaction/30-day retention (§12), manual CA install (§16.4), Tauri IPC isolation (§14), and port/interface bind errors (§10.2). |

---

## 10. Recommended Corrections (Prioritized Action List)

Before beginning Phase 1 implementation, apply the following corrections (after receiving explicit user approval):

1. **Resolve Critical Security & Protocol Conflicts (C-1, C-2, C-3, C-4, C-5):**
   - Remove Admin-only REST endpoints from `API_SPECIFICATION.md` and `ARCHITECTURE.md`; define a local Tauri Command section for Admin operations; restrict `devices.permission_role` in `DATABASE.md` to `('viewer', 'controller')`.
   - Remove `action.confirmation` from Client-to-Server WS messages in `API_SPECIFICATION.md` (optionally replace with `action.cancel`).
   - Switch `API_SPECIFICATION.md` base URLs to `https://` and `wss://`, add TLS/CA architecture to `ARCHITECTURE.md`, and pull TLS setup into **Phase 3** of `DEVELOPMENT_ROADMAP.md`.
   - Update `SECURITY.md` §5.3/§5.5/§18 Decision 4 and `TEST_PLAN.md` SEC-017/SEC-018 to the technically valid **Local MintDeck Root CA + OS-verified fingerprint + native browser TLS validation** model (with explicit documentation of browser JS pinning limitations).
   - Define the QR payload schema, `claim_secret`-bound `POST /api/v1/pairing/claim` flow, exact credential verifier algorithm (`HMAC-SHA256` with host-local pepper or `Argon2id`), and first-message `wss://` `auth` handshake in `API_SPECIFICATION.md` and `SECURITY.md`.
2. **Complete Database Schema & Route Boundaries (H-1, H-3, M-2):**
   - Add `audit_logs`, action idempotency (`execution_id`, `request_id`, `result_json`, `UNIQUE(device_id, request_id)`), active-dashboard selection, pairing claim fields, partial unique indexes for `dashboard_profiles`, and explicit backup-sanitization rules (stripping `device_credentials` & `pairing_requests` from backup SQLite copies) to `DATABASE.md`.
   - Explicitly document public onboarding vs. authenticated routes in `API_SPECIFICATION.md`, normalize route names/envelopes/status enums, and add explicit `Permission:` declarations everywhere.
3. **Align Roadmap, Filename, Testing, and Compatibility Specs (H-2, H-4, H-5, M-1, M-3, M-4, M-5, M-6, M-7):**
   - Rename `docs/Requirements.md` → `docs/REQUIREMENTS.md`.
   - Point `Requirements.md` §17 to `DEVELOPMENT_ROADMAP.md` as the single authoritative phase sequence.
   - Document Tauri v2, target Linux Mint/Ubuntu release matrix, iOS 9 Safari constraints (ES5 + `XMLHttpRequest`, coordinate-based tile grid, class-based themes, Add-to-Home-Screen fullscreen, manual Auto-Lock), X11 vs. Wayland boundaries, manual/opt-in update checks, and complete data-removal mechanism (`PKG-009`).
   - Add missing security test IDs (`SEC-023`..`SEC-030`) to `TEST_PLAN.md`.
4. **Prepare Development Environment (Phase 0 Remaining Verification):**
   - Install `rustup` (current stable Rust) and Tauri v2 Linux system libraries (`libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `libxdo-dev`, `libgtk-3-dev`, `librsvg2-dev`), and confirm stack build readiness.

---

## 11. Open Questions Requiring User Approval

Please review and approve or choose an option for each decision below before any documentation edits or Phase 1 work begin:

1. **Q1 (C-1 – Remote Admin API Removal):** Approve removing all Admin endpoints (`GET/PATCH /api/v1/devices*`, `/disconnect`, `/revoke`) from `API_SPECIFICATION.md` and `ARCHITECTURE.md` §5.1 so Admin management exists strictly via local Tauri IPC commands, and restricting `devices.permission_role` in `DATABASE.md` to `viewer` and `controller`?
2. **Q2 (C-2 – Remote `action.confirmation` Removal):** Approve removing `action.confirmation` from Client-to-Server WebSocket messages? Should we add a cancel-only `action.cancel` message so a remote Controller can cancel their own pending dangerous action while awaiting desktop approval?
3. **Q3 (C-4 – TLS Trust Mechanism Adjustment to Decision 4):** Since browser JavaScript cannot inspect or pin TLS certificates (and iOS 9 Safari drops `wss://` on raw self-signed certs), do you approve implementing **Local MintDeck Root CA + Per-Host Leaf Cert + Visual/QR Fingerprint Verification during OS CA Installation** (where the OS/browser enforces TLS trust for HTTPS & WSS, and Root CA changes trigger native browser rejection), and updating `SECURITY.md` §5.3/§5.5 and `TEST_PLAN.md` SEC-017/SEC-018 accordingly?
4. **Q4 (H-3 – Initial CA Certificate Download Flow):** For first-time CA installation on iOS 9 / Android devices, should MintDeck provide (a) manual file export from desktop + HTTPS download endpoint (`/onboarding/ca.crt` / `.mobileconfig`), or (b) also an optional, explicitly user-triggered, short-lived HTTP-only CA-certificate download helper strictly for transferring the public `.crt`/`.mobileconfig` file (never carrying auth tokens or API traffic) in case iOS 9 Safari blocks profile download over untrusted HTTPS?
5. **Q5 (C-5 – Pairing Claim, WebSocket Auth, & Credential Verifier):** Approve:
   - `claim_secret`-bound one-time `POST /api/v1/pairing/claim` for credential issuance;
   - First-message `auth` frame over `wss://` (with 5-second timeout) for WebSocket authentication;
   - 256-bit CSPRNG device tokens verified via `HMAC-SHA256` with a host-local pepper key (stored outside SQLite and backups, `0600` permissions) + constant-time comparison?
6. **Q6 (H-1 – Database Schema Additions):** Approve adding `audit_logs`, action idempotency columns (`execution_id`, `request_id`, `result_json`), active-dashboard tracking, pairing claim columns, and explicit backup stripping of `device_credentials`/`pairing_requests` to `DATABASE.md`? Also, should `pending_confirmations` be ephemeral in-memory (auto-cleared on app restart, with all events logged to `audit_logs`) or persisted in SQLite?
7. **Q7 (H-2 – Tauri Version & Supported Linux Release Matrix):** Confirm **Tauri v2** and specify the exact supported distribution matrix:
   - Option A: Linux Mint 22.x & Ubuntu 24.04 LTS+ (native build on current Mint 22.3 host), or
   - Option B: Also support Linux Mint 21.x & Ubuntu 22.04 LTS (requires building release `.deb` packages on an Ubuntu 22.04 glibc baseline)?
8. **Q8 (M-1 & H-5 – Filename & Roadmap Alignment):** Approve renaming `docs/Requirements.md` to `docs/REQUIREMENTS.md`, designating `DEVELOPMENT_ROADMAP.md` as the single authoritative phase sequence, and moving TLS server/CA setup into **Phase 3** (with trust testing in Phase 7)?
9. **Q9 (M-4, M-5, M-7 – Platform Boundaries):**
   - **Wayland (Ubuntu):** Approve reporting macro key-injection as unsupported on Wayland sessions (rather than requiring root/`uinput`), while supporting X11 (Linux Mint Cinnamon) natively?
   - **Update checks:** Approve making update checks manual or opt-in (disabled by default) to preserve `SECURITY.md` §10.1 ("no unsolicited outbound network communication")?
   - **Complete data removal (`PKG-009`):** Approve providing an in-app "Delete All Local Data" option (plus a documented user cleanup command) rather than having `.deb` maintainer scripts touch `$HOME`?

---

## 12. Phase 0 Completion Status

| Phase 0 Component | Status | Notes |
|---|---|---|
| Project structure & host environment inspection | **Completed** | Read-only inspection verified; case mismatch (`Requirements.md`) and host toolchain gaps (`rustc 1.75.0`, missing Tauri v2 libs) documented. |
| Cross-document consistency audit | **Completed** | All 7 docs + `AGENTS.md` cross-checked; 19 findings classified and documented. |
| Mandatory technical risk investigation (Areas A–G) | **Completed** | TLS/browser pinning, Tauri/Linux Mint, Axum/Tokio lifecycle, iOS 9 Safari, DB schema, security invariants, and 9-step pairing flow fully analyzed. |
| Technical validation report (`docs/PHASE_0_AUDIT_REPORT.md`) | **Completed** | Created without altering existing docs or source code. |
| **Overall Phase 0 Exit Readiness (per `DEVELOPMENT_ROADMAP.md`)** | **PENDING USER APPROVAL & REMEDIATION** | **Not yet ready to start Phase 1.** Blocked on: (1) user approval of Q1–Q9 and applying approved documentation corrections, and (2) installing `rustup` stable + Tauri v2 Linux dev libraries to satisfy the roadmap's build-environment readiness criterion. |

---

## 13. External Technical References

1. **Tauri v2 Linux Prerequisites & WebKitGTK 4.1 (`libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`):** Tauri v2 Official Documentation – Prerequisites & Linux Packaging (`https://v2.tauri.app/start/prerequisites/`, `https://v2.tauri.app/distribute/debian/`).
2. **Tauri v2 System Tray & AppIndicator on Linux:** Tauri v2 System Tray Guide & `tray-icon` crate documentation (`https://v2.tauri.app/learn/system-tray/`).
3. **Browser TLS Inspection & HPKP Deprecation:** RFC 7469 (HPKP) deprecation/removal across Chrome, Firefox, and Safari; OWASP Certificate Pinning & MDN Web API specifications confirming `XMLHttpRequest`, `fetch`, and `WebSocket` do not expose TLS certificates or allow custom `WebSocket` handshake headers.
4. **iOS 9 Safari Web Capabilities (`fetch`, `Promise`, ES5, Flexbox, CSS Grid, Fullscreen API, Wake Lock, WebSocket):** Can I Use (`https://caniuse.com/`) and WebKit/Safari 9 release documentation.
5. **iOS 9 ATS, TLS 1.2 Cipher Suites, & Root Certificate Trust:** Apple Support – *Trust manually installed certificate profiles in iOS and iPadOS* (`https://support.apple.com/en-us/102390`), Apple TLS 1.2 / ATS requirements (SHA-256, RSA >= 2048-bit / ECDSA P-256, ECDHE Forward Secrecy), and Apple 398-day TLS leaf certificate lifetime limit (`https://support.apple.com/en-us/102028`).
6. **`rustls` Default TLS 1.2 Cipher Suites:** `rustls` crate documentation (`https://docs.rs/rustls/latest/rustls/crypto/struct.CryptoProvider.html` — default TLS 1.2 `ECDHE-RSA/ECDSA-AES-128/256-GCM`).
7. **Android Chrome Local CA & SAN Requirements:** Chromium Root/Certificate Policy (SAN `iPAddress` mandatory; CN ignored) and Android Network Security Configuration documentation (`https://developer.android.com/privacy-and-security/security-config`).
8. **Axum Graceful Shutdown & Tokio Cancellation:** Axum `serve::WithGracefulShutdown` (`https://docs.rs/axum/latest/axum/serve/struct.WithGracefulShutdown.html`) and `tokio_util::sync::CancellationToken`.
9. **SQLite WAL Mode & Online Backup API:** SQLite Official Documentation – Write-Ahead Logging (`https://www.sqlite.org/wal.html`) and Online Backup API (`https://www.sqlite.org/backup.html`).
