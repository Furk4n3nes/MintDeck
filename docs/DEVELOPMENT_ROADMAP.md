# DEVELOPMENT_ROADMAP.md

# MintDeck Development Roadmap

## 1. Purpose

This document is the **single authoritative development roadmap** for MintDeck, defining the implementation sequence, development phases, dependencies, milestones, and completion criteria.

Development must follow this roadmap in order.

The project must not attempt to implement all features simultaneously. Each phase must produce a testable result before the next phase begins.

The approved requirements (`docs/REQUIREMENTS.md`), architecture, database, API, and security documents are authoritative references. Approved platform targets are **Tauri v2**, **Linux Mint 22.x**, and **Ubuntu 24.04 LTS and newer supported releases**.

## 2. Development Principles

1. Implement the smallest functional foundation first.
2. Keep the application modular and maintain clear module boundaries.
3. Do not introduce unapproved frameworks or architectural changes.
4. Do not implement placeholder functionality that appears operational.
5. Every phase must include appropriate tests.
6. Security requirements must be implemented as part of the relevant feature, not postponed until the end.
7. Preserve compatibility with the specified Linux distributions and browser targets.
8. Prioritize low resource consumption.
9. Update project documentation whenever implementation decisions change.
10. Do not proceed to the next phase until the current phase meets its exit criteria.

## 3. Development Phases

### Phase 0 – Project Preparation and Technical Validation

**Goal:** Validate the development environment, dependencies, and technically risky requirements before building the application.

Tasks:

- Inspect the target development environment (Linux Mint 22.x / Ubuntu 24.04 LTS+).
- Verify Tauri v2 (`libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`) and Linux support.
- Verify current stable Rust toolchain compatibility (via `rustup`).
- Verify Axum and single shared Tokio runtime integration within the Tauri v2 application process.
- Verify SQLite and WAL support.
- Verify Linux system monitoring capabilities.
- Investigate NVIDIA, AMD, and Intel GPU monitoring interfaces.
- Verify Linux Mint 22.x Cinnamon system tray integration.
- Identify unavoidable system-level dependencies.
- Investigate Locally Managed CA TLS provisioning, manual public CA transfer, and browser trust limitations (no HTTP CA download helper; no browser-JS pinning claims).
- Investigate iOS 9 Safari compatibility constraints.
- Create and preserve the historical Phase 0 audit report (`docs/PHASE_0_AUDIT_REPORT.md`) and resolve all documentation contradictions before Phase 1.

Expected output:

- A reproducible development environment (`rustup` stable + Tauri v2 Linux prerequisites).
- Dependency inventory.
- Historical Phase 0 audit report and documentation change report.
- Identified blockers and mitigation strategies.

Exit criteria:

- Documentation contradictions are resolved and approved.
- The selected technology stack (Tauri v2 + Rust + Axum/Tokio + SQLite) can be built on the target environment.
- Major technical risks have documented solutions or explicitly identified limitations.
- No unresolved critical issue is silently treated as solved.

### Phase 1 – Application Foundation

**Goal:** Create a minimal Tauri v2 desktop application with the approved architecture on Linux Mint 22.x and Ubuntu 24.04 LTS+.

Tasks:

- Initialize the Tauri v2 project (`libwebkit2gtk-4.1`).
- Configure Rust application entry points.
- Establish the modular Rust project structure.
- Create the vanilla HTML, CSS, and JavaScript frontend.
- Configure the desktop frontend and Rust communication (local Tauri IPC commands and events).
- Add application configuration loading.
- Add structured logging.
- Add initial SQLite database connection.
- Configure database migrations.
- Add application version and environment information.
- Establish error handling conventions.

Initial module structure:

- `app`: application initialization and lifecycle.
- `monitoring`: system monitoring.
- `actions`: action execution.
- `dashboard`: dashboard configuration and delivery.
- `devices`: device management.
- `security`: authentication and authorization.
- `server`: embedded LAN server.
- `database`: SQLite and migrations.
- `backup`: backup and restore.
- `settings`: application settings.
- `tray`: system tray integration.
- `logging`: application and audit logging.

Expected output:

- A launchable desktop application.
- A working Rust backend.
- A functioning vanilla frontend.
- A working SQLite connection.
- A documented module structure.

Exit criteria:

- Application builds successfully.
- Application launches on the development system.
- Desktop frontend communicates with Rust.
- Database migrations execute successfully.
- Logging and error handling work.

### Phase 2 – Application Lifecycle and System Tray

**Goal:** Implement the complete application lifecycle.

Tasks:

- Implement manual application launch.
- Ensure application does not automatically start with the operating system.
- Implement main window creation.
- Implement close-to-tray behavior.
- Add tray icon and context menu.
- Add dashboard, server status, settings, and quit menu entries.
- Implement background operation while the window is hidden.
- Implement controlled application shutdown (including cancelling any in-memory pending dangerous operations with persistent audit logging).
- Stop embedded server during shutdown.
- Close active WebSocket connections cleanly via per-session cancellation tokens.
- Release network ports.
- Checkpoint WAL and close database connections cleanly.

Expected output:

- A desktop application that can remain active in the system tray.
- A reliable shutdown mechanism.

Exit criteria:

- Application does not start automatically after reboot.
- Closing the main window hides it instead of terminating the process.
- Tray menu can reopen the application (menu-driven on Linux AppIndicator).
- Quit fully terminates the application.
- Server and database resources are released correctly.
- Behavior is verified on Linux Mint 22.x Cinnamon.

### Phase 3 – Embedded HTTPS/WSS Server, Local CA TLS, and Network Foundation

**Goal:** Establish and technically validate the encrypted LAN communication infrastructure (HTTPS + WSS backed by a locally managed CA) before building remote pairing or dashboard clients.

Tasks:

- Embed the Axum server inside the Tauri v2 application process using the single shared Tokio runtime (`tauri::async_runtime`).
- Implement the locally managed per-installation Certificate Authority (Local CA) keeping the CA private key strictly on the desktop (`0600` permissions, never exported, excluded from backups).
- Generate and manage CA-signed per-host server leaf certificates under the approved **IP-only architecture** (`SAN: IP:<LAN_IP>`, `EKU: serverAuth`, SHA-256, RSA >= 2048-bit or ECDSA P-256, <= 365 days), including atomic leaf replacement, old leaf key cleanup, same-IP renewal, DHCP LAN IP change renewal, multi-interface default filtering (excluding loopback/virtual bridges), manual interface change rebind, and manual port change rebind (without regenerating the leaf cert; documenting in user docs that router DHCP reservation / static IP is recommended and that IP/port changes require re-pairing due to browser origin isolation). mDNS/`.local` and device re-link flows remain out of current scope.
- Configure TLS termination (`rustls` / `tokio-rustls` supporting TLS 1.2 + 1.3 with iOS 9-compatible ECDHE-GCM cipher suites) for both HTTPS and WSS, with zero silent HTTP/WS fallback.
- Implement desktop certificate metadata display (SHA-256 fingerprint, exported file SHA-256 checksum, Subject, Serial Number, Validity, plus optional legacy SHA-1 labeled display-only) and manual **public** CA certificate export (`.crt`/`.cer`/`.mobileconfig`); **do NOT implement an HTTP certificate download helper**.
- Document and technically validate manual CA certificate transfer, external trusted tool verification (`openssl`/`sha256sum`) for OS installers that omit SHA-256, actual iOS 9 profile installer UI fields on real hardware, and OS/browser trust installation on target browsers (especially iOS 9 Safari `https://` and `wss://`, Android Chrome, and Linux/Windows browsers).
- Implement configurable network interface selection and server port binding (reporting port conflicts or unavailable interfaces clearly).
- Implement public onboarding vs. authenticated HTTPS REST API routing (strictly excluding all local-only Admin endpoints).
- Implement the WSS WebSocket endpoint (`/api/v1/ws`) with per-session cancellation tokens and bounded channels.
- Serve static remote dashboard files over HTTPS.
- Add connection lifecycle management, server status reporting, and graceful server shutdown.
- Add network error handling.

Expected output:

- A LAN-accessible HTTPS/WSS server hosted by the desktop application backed by a locally managed CA.
- Validated manual public CA export and OS certificate trust across target browsers including iOS 9 Safari.
- Working encrypted REST and WebSocket communication without HTTP/WS fallback.

Exit criteria:

- TLS architecture is technically validated on real target browsers (including iOS 9 Safari `wss://` over OS-trusted Local CA).
- Public CA certificate can be exported manually and CA private key is never exported; no HTTP certificate download helper exists.
- A second device on the same network can reach the server over HTTPS and WSS after manual CA trust.
- REST endpoints and WebSocket connections operate cleanly over TLS with no silent HTTP/WS fallback.
- No local-only Admin operations are exposed on the LAN server.
- Server configuration is persisted and server shuts down cleanly with the desktop application.
- No separate daemon or system service is required.

### Phase 4 – Database and Configuration Management

**Goal:** Complete persistent storage before implementing dependent features.

Tasks:

- Implement the approved SQLite schema (`DATABASE.md`), including `devices` (`CHECK (permission_role IN ('viewer', 'controller'))`), `device_credentials` (`HMAC-SHA256` verifiers only), `pairing_requests` (`claim_secret_hash`, `assigned_role`, `claimed_at`), `dashboards` (`is_default`), `dashboard_profiles` (partial unique indexes), `dashboard_buttons`, `action_configs`, `monitoring_history`, `action_logs` (with `execution_id`, `request_id`, `result_json` idempotency), and `audit_logs`.
- Ensure pending dangerous operation requests are **never** persisted as executable requests in SQLite (kept in memory only).
- Implement database migrations.
- Enable WAL mode and foreign key constraints.
- Implement repositories and database access modules (including `audit_repository.rs`).
- Implement application settings persistence.
- Implement dashboard and dashboard profile persistence.
- Implement device record persistence.
- Implement action configuration persistence.
- Implement action history and persistent security audit event persistence.
- Implement monitoring history persistence.
- Implement automatic retention cleanup.

Retention requirements:

- Monitoring history: 7 days.
- Action and security audit logs: 30 days.

Expected output:

- A complete persistent storage layer.
- Reliable database access from application modules.

Exit criteria:

- All approved entities can be stored and retrieved.
- Database constraints work correctly.
- Migrations can upgrade the database safely.
- Retention cleanup removes expired records.
- Database remains consistent after application restart.

### Phase 5 – System Monitoring Engine

**Goal:** Implement the shared system monitoring pipeline.

Tasks:

- Implement CPU monitoring.
- Implement memory monitoring.
- Implement disk usage and I/O monitoring.
- Implement network throughput monitoring.
- Implement process monitoring.
- Implement system information collection.
- Implement GPU provider abstraction.
- Add NVIDIA monitoring support where available.
- Add AMD monitoring support where available.
- Add Intel monitoring support where available.
- Implement temperature and frequency collection where supported.
- Implement fan RPM detection where supported.
- Detect unavailable hardware metrics gracefully.
- Introduce configurable and metric-specific polling intervals.
- Avoid duplicate monitoring work for individual clients.
- Implement change detection before broadcasting updates.

Expected output:

- A reusable monitoring service.
- A structured stream of current system metrics.

Exit criteria:

- Supported metrics are collected correctly.
- Unsupported metrics are reported without crashing.
- Monitoring continues without connected clients.
- Monitoring does not create unnecessary per-client polling.
- Resource usage is measured and documented.

### Phase 6 – Monitoring History and Data Visualization

**Goal:** Provide current and historical monitoring data.

Tasks:

- Persist monitoring samples in SQLite.
- Implement efficient history queries.
- Implement one-hour graph windows.
- Implement the one-second target UI refresh interval.
- Implement gauge visualization.
- Implement line charts.
- Implement bar charts.
- Implement text-based metric widgets.
- Implement historical data loading.
- Implement automatic seven-day retention cleanup.
- Reduce unnecessary database writes through batching or equivalent techniques.

Expected output:

- Current monitoring information.
- Historical monitoring graphs.
- Persistent monitoring history.

Exit criteria:

- Current values update correctly.
- Historical data survives application restarts.
- Graphs display the requested time window.
- Retention cleanup works.
- Database writes do not cause excessive resource usage.

### Phase 7 – Device Pairing and Authentication

**Goal:** Implement secure remote device registration and authentication over HTTPS and WSS.

Tasks:

- Implement short-lived, single-use pairing code generation and QR pairing payload creation (temporary pairing data only; QR display is not browser TLS pinning).
- Implement manual IP-based pairing initiation over HTTPS.
- Implement `POST /api/v1/pairing/request` accepting a client-generated one-time `claim_secret` stored as `HMAC-SHA256(pairing_hmac_key, request_id || ":" || claim_secret)` using an **ephemeral per-process in-memory 256-bit `pairing_hmac_key`** (OS CSPRNG at startup, RAM-only, never written to disk or backups, zeroized on shutdown, separate from `host_pepper`; prior pairing requests invalidate on restart; fail-closed if unavailable).
- Implement `POST /api/v1/pairing/status` verified by `(request_id, claim_secret)`.
- Display pending pairing requests in the desktop application (device name, type, IP address, status).
- Implement local desktop approval and rejection via local Tauri IPC commands with mandatory explicit `Viewer` or `Controller` role selection (never `Admin`).
- Implement `POST /api/v1/pairing/claim` to deliver a 256-bit CSPRNG device token (`<credential_id>.<secret>`) **exactly once**, immediately clearing `claim_secret_hash` to prevent replay.
- Store only `HMAC-SHA256(host_pepper, secret)` verifiers in SQLite (`host_pepper` stored outside SQLite with `0600` permissions; never plaintext tokens).
- Implement constant-time `HMAC-SHA256` authentication for HTTPS REST (`Authorization: Bearer`) and initial WebSocket `auth` message handshake over WSS (with short handshake timeout).
- Implement session management, pairing request expiration, and rate limiting.
- Implement local-only desktop device rename, role change (enforced immediately on active sessions), disconnect, credential rotation, and revocation via Tauri IPC commands.
- Disconnect active WSS sessions immediately after revocation and record all security events in persistent `audit_logs`.

Expected output:

- Secure device registration with one-time `claim_secret` token delivery.
- Authenticated HTTPS REST and WSS WebSocket remote device sessions.

Exit criteria:

- Scanning a QR code does not automatically authorize a device.
- Unapproved devices cannot access protected data or execute actions.
- Local approval via Tauri IPC is required for first pairing with manual `Viewer`/`Controller` selection.
- Remote Admin assignment and remote Admin endpoints are impossible.
- Plaintext device tokens are never stored in SQLite; `POST /api/v1/pairing/claim` cannot be replayed.
- WebSocket sessions authenticate via initial `auth` message over WSS and close on timeout or failure.
- Revocation and role downgrades take effect immediately on active sessions.
- Failed, replayed, and suspicious attempts are recorded in persistent `audit_logs`.

### Phase 8 – Remote Dashboard Client

**Goal:** Build the browser-based interface used by phones, tablets, and computers.

Tasks:

- Create the remote dashboard frontend in pure ES5 JavaScript with `XMLHttpRequest` (no ES6 syntax, no `window.fetch`, no reliance on native `Promise`; `localStorage` wrapped in `try/catch`).
- Implement pairing onboarding, `claim_secret` flow, REST Bearer authentication, and WSS `auth` handshake.
- Implement WebSocket communication with `ping`/`pong` watchdog and automatic reconnection on `focus`/`pageshow`/`visibilitychange`.
- Implement visible connection status.
- Implement deterministic coordinate-based hybrid grid layout (for `1x1`/`2x1`/`1x2`/`2x2` tiles) and `-webkit-` prefixed Flexbox fallbacks (no CSS Grid).
- Implement class-based light and dark themes (no reliance on CSS custom properties unavailable on iOS 9.0–9.2).
- Implement portrait and landscape adaptation.
- Implement feature-detected fullscreen controls (hiding unsupported controls on iOS 9 with Add to Home Screen / manual Auto-Lock guidance).
- Implement scrolling when content exceeds available space.
- Implement lightweight button interaction feedback (minimal CSS color/active-state transitions) and toggle state visualization.
- Implement status widgets and icon/text visibility options.
- Implement `action.cancel` for cancelling the device's own pending dangerous action (never a remote approval control).
- Prevent duplicate action execution after reconnection using unique `request_id`s.
- Implement browser compatibility fallbacks.

Compatibility requirements:

- Android Chrome.
- iOS Safari, including iOS 9.
- iPadOS Safari.
- Windows Chrome and Edge.
- Linux Firefox and Chromium.

The frontend must not assume that modern browser APIs are available.

Expected output:

- A usable remote dashboard accessible through a browser.

Exit criteria:

- Approved devices can access their dashboard.
- Unauthorized devices cannot access protected dashboard data.
- Responsive layouts work on supported screen sizes.
- Reconnection works without duplicate actions.
- iOS 9 Safari compatibility is tested on real hardware or an equivalent validated environment.
- Unsupported browser features degrade gracefully.

### Phase 9 – Dashboard Designer

**Goal:** Implement dashboard creation and configuration in the desktop application.

Tasks:

- Implement dashboard creation.
- Implement dashboard renaming.
- Implement dashboard cloning.
- Implement dashboard deletion.
- Implement dashboard switching.
- Implement dashboard profile management.
- Implement shared dashboard configuration.
- Implement device-specific dashboard overrides.
- Implement hybrid grid layout.
- Implement tile sizes: 1x1, 2x1, 1x2, and 2x2.
- Implement drag and drop.
- Implement resizing.
- Implement button creation and editing.
- Implement custom and built-in icons.
- Implement button colors and borders.
- Implement text size and positioning.
- Implement visibility controls.
- Implement automatic saving.
- Implement layout validation.
- Implement responsive dashboard delivery.

Priority rule:

A device-specific dashboard configuration takes precedence over the shared dashboard configuration. If no device-specific configuration exists, the shared dashboard is used.

Expected output:

- A desktop dashboard designer.
- Multiple configurable dashboards.
- Per-device dashboard customization.

Exit criteria:

- Dashboard changes persist after restart.
- Device-specific settings do not overwrite shared settings.
- Shared settings do not overwrite device-specific settings.
- Dragging and resizing work correctly.
- Remote clients receive the correct dashboard configuration.

### Phase 10 – Action Engine

**Goal:** Implement the approved remote control functionality.

Tasks:

- Implement the action registry.
- Implement action parameter validation.
- Implement command actions.
- Implement audio actions.
- Implement system actions.
- Implement macro actions (supporting X11 keyboard injection; detecting Wayland sessions and clearly reporting keyboard injection as unsupported without silent fallback to root/`uinput` or unreliable methods).
- Implement web actions (with URL scheme validation and SSRF protection).
- Implement monitoring display actions.
- Implement single, toggle, multi, and display behavior types.
- Implement command allowlisting.
- Implement the synchronized **in-memory** pending dangerous-action confirmation registry (never persisted in SQLite as executable requests) with atomic single-winner transitions (`ApprovedForExecution`, `RejectedLocal`, `CancelledRemote`, `CancelledTimeout`, `CancelledShutdown`), strict `origin_device_id` ownership checks on `action.cancel`, `first-commit-wins` tie-breaking with shutdown always overriding approval, at-most-once execution guarantee, and exactly one consistent terminal `audit_logs` + `action_logs` entry per transition.
- Implement execution logging (`action_logs`) and security audit logging (`audit_logs`).
- Implement action result delivery, action timeout, error handling, and `(device_id, request_id)` idempotency protection.

Security requirements:

- Never provide unrestricted remote shell access.
- Execute commands with the current user's permissions.
- Do not use unrestricted sudo.
- Require local desktop confirmation for every dangerous remote operation.
- Never accept dangerous-action approval from a remote device; only `action.cancel` for the device's own pending request is permitted remotely.
- Keep pending dangerous operations in memory only, cancel all pending requests on shutdown, record shutdown invalidation in `audit_logs`, and ensure restart cannot execute prior pending operations.
- If local confirmation is not provided before the timeout, reject/cancel the operation.
- Validate every action and its parameters.

Expected output:

- A functional and controlled action execution engine.

Exit criteria:

- Every supported action type works (and Wayland macro keyboard injection reports unsupported clearly without fallback).
- Unauthorized roles cannot execute restricted actions.
- Dangerous actions require local approval every time, support own-request remote `action.cancel`, and are invalidated on shutdown with persistent audit logging.
- Action results are returned correctly.
- All executions and confirmation outcomes are logged.
- Reconnection does not repeat previously executed actions.

### Phase 11 – Security Hardening and Audit

**Goal:** Verify and strengthen the complete security model.

Tasks:

- Review authentication (`claim_secret`, 256-bit token, `HMAC-SHA256`, WSS `auth`) and authorization.
- Verify Viewer and Controller permission boundaries, including immediate live role-downgrade enforcement on active WSS sessions.
- Verify that Admin operations are restricted exclusively to local Tauri IPC commands and no remote Admin endpoints exist.
- Verify remote API endpoints and DB constraints cannot grant Admin privileges.
- Verify dangerous-action local confirmation, in-memory-only pending storage, remote `action.cancel` ownership scoping, and shutdown invalidation audit logging.
- Verify device revocation and immediate session termination.
- Verify credential storage (no plaintext tokens in SQLite; host pepper key outside DB; `0600` permissions).
- Verify pairing expiration, replay prevention, and rate limiting.
- Verify WebSocket and REST authorization and input validation (including SSRF/URL scheme checks).
- Verify persistent `audit_logs` completeness, secret redaction, and 30-day retention.
- Test unauthorized access, replay, and duplicate action scenarios.
- Re-verify Local CA TLS deployment (implemented in Phase 3), manual public CA export (no HTTP download helper, CA private key never exported), Local CA replacement rejection, and browser-specific trust documentation across all supported browsers including iOS 9 Safari.

Important TLS constraint:

Ordinary browser JavaScript cannot inspect or pin arbitrary TLS certificates, and QR fingerprint display alone does not provide browser-level certificate pinning. TLS trust relies on the OS/browser certificate store with out-of-band SHA-256 fingerprint verification during manual Local CA installation, and must be verified on every supported browser—especially iOS 9 Safari.

Expected output:

- A reviewed security implementation.
- Documented security limitations.
- Security test results.

Exit criteria:

- All approved security requirements and `SEC-001`..`SEC-034` tests pass.
- No remote Admin endpoints or privilege escalation paths exist.
- Dangerous actions cannot execute without local approval and cannot survive shutdown/restart.
- Revoked devices lose access immediately.
- Persistent `audit_logs` cover all required security events without leaking secrets.
- Local CA TLS behavior is technically verified on real target browsers rather than assumed.

### Phase 12 – Backup, Restore, and Data Management

**Goal:** Implement safe configuration backup, restoration, and explicitly confirmed complete local data deletion.

Tasks:

- Implement manual backup initiation.
- Let the user select a destination.
- Generate ZIP backups using SQLite's online backup API into a staging copy, stripping `device_credentials` and `pairing_requests` rows before archiving.
- Include application configurations, dashboards, button definitions, and non-secret device records.
- Exclude `device_credentials`, `pairing_requests`, host-local HMAC pepper key, Local CA private key, and server leaf private key by default.
- Implement backup validation (including ZIP path-traversal protection).
- Implement restore preview.
- Require explicit restore confirmation and warn before overwriting existing configuration.
- Implement explicit user-confirmed complete local data deletion (separate from normal uninstall, which preserves `~/.local/share/mintdeck/`).
- Implement restore error handling and verify database integrity after restoration.

Expected output:

- Reliable manual backup, restore, and explicitly confirmed complete local data deletion.

Exit criteria:

- Backups contain the approved data and exclude all credentials, pepper keys, and private TLS/CA keys.
- Live SQLite data is backed up consistently via online backup API.
- Restore preview works and does not proceed without confirmation.
- Restored configuration is usable.
- Complete local data deletion requires explicit user confirmation and cleanly closes the database before removal.

### Phase 13 – Settings, Notifications, and Updates

**Goal:** Complete application management features.

Tasks:

- Implement Turkish and English language support.
- Implement theme selection.
- Implement network interface selection and server port configuration.
- Implement important-event notifications.
- Implement manual and optional update availability checks (no unsolicited outbound background polling by default).
- Implement manual update download guidance/workflow.
- Preserve application data during updates.
- Implement settings validation.

Notifications must cover:

- New pairing requests.
- Unauthorized connection attempts.
- Unexpected server disconnections.
- Available updates (when manually checked or explicitly opted in).
- Critical operation errors.

Update policy:

Application updates are **manual and optional**. MintDeck notifies the user about available updates (without unsolicited background polling by default) and allows manual download and installation of the new `.deb` package. It must never silently download or install updates.

Expected output:

- Complete application settings.
- Important event notifications.
- Manual, optional, user-controlled update workflow.

Exit criteria:

- Settings persist correctly.
- Turkish and English interfaces work.
- Notifications appear for the defined events.
- No unsolicited background update requests occur by default, and update notifications never trigger silent download or installation.

### Phase 14 – Performance, Stability, and Compatibility Testing

**Goal:** Validate the complete application under realistic operating conditions.

Tasks:

- Run unit tests.
- Run integration tests.
- Run system tests.
- Run security tests.
- Test at least five simultaneous remote devices.
- Perform a 24-hour continuous operation test.
- Measure CPU and RAM usage.
- Monitor database growth.
- Check for memory leaks.
- Check WebSocket stability.
- Test network interruption and reconnection.
- Test application background behavior.
- Test tray lifecycle.
- Test database recovery.
- Test browser compatibility.
- Test iOS 9 Safari behavior.
- Verify low-resource operation.

Expected output:

- Test reports.
- Performance measurements.
- Resolved critical defects.

Exit criteria:

- Five simultaneous devices work reliably.
- The 24-hour stability test completes.
- No critical memory leak or uncontrolled resource growth is detected.
- Database remains consistent.
- Reconnection and lifecycle tests pass.
- All critical security tests pass.

### Phase 15 – Packaging and Distribution

**Goal:** Produce a reliable installable Debian package for **Linux Mint 22.x** and **Ubuntu 24.04 LTS and newer supported releases**.

Tasks:

- Configure Tauri v2 `.deb` packaging targeting Linux Mint 22.x and Ubuntu 24.04 LTS+ (do not claim compatibility with untested older releases).
- Declare unavoidable system dependencies cleanly (`libwebkit2gtk-4.1-0`, `libayatana-appindicator3-1`, `libgtk-3-0`, `librsvg2-2`, `libssl3`) and bundle only where technically and legally appropriate.
- Add desktop menu entry, application icon, installation paths, and application data paths (`~/.local/share/mintdeck/`).
- Implement safe uninstall behavior preserving user data by default (`apt remove` / `dpkg -r` never touches `$HOME`).
- Provide complete local data deletion only via an explicit user-confirmed local desktop action or documented user-run cleanup command (never via `.deb` maintainer scripts silently touching `$HOME`).
- Ensure running application processes terminate safely during removal (via `prerm` graceful signal handling).
- Test installation, upgrade, and manual update on clean **Linux Mint 22.x** and **Ubuntu 24.04 LTS+** systems.

Expected output:

- A distributable `.deb` package for Linux Mint 22.x and Ubuntu 24.04 LTS+.
- Installation, removal, and dependency documentation.

Exit criteria:

- Package installs successfully on Linux Mint 22.x and Ubuntu 24.04 LTS+.
- Desktop menu entry and icon work.
- Application launches correctly after installation.
- Upgrade preserves user data.
- Normal uninstall preserves user data.
- Complete local data removal deletes application data only after explicit user confirmation.
- Clean-system installation tests pass.

## 4. Milestones

| Milestone | Included phases | Result |
|---|---|---|
| M0 – Technical validation | Phase 0 | Risks, docs, and dependencies validated |
| M1 – Desktop foundation | Phases 1–2 | Launchable Tauri v2 tray-based desktop app |
| M2 – Encrypted network foundation | Phase 3 | Embedded HTTPS/WSS server + validated Local CA TLS |
| M3 – Persistent backend | Phases 4–6 | Database (`audit_logs` + idempotency) and monitoring system |
| M4 – Secure connectivity | Phase 7 | Authenticated device pairing (`claim_secret`, `HMAC-SHA256`, WSS `auth`) |
| M5 – Remote dashboard | Phase 8 | iOS 9-compatible ES5 browser client |
| M6 – Dashboard management | Phase 9 | Desktop dashboard designer |
| M7 – Remote control | Phase 10 | Action engine with in-memory dangerous confirmations |
| M8 – Security validation | Phase 11 | Verified security model |
| M9 – Data management | Phase 12 | Sanitized backup, restore, and explicit data deletion |
| M10 – Application completion | Phase 13 | Settings, notifications, manual/optional updates |
| M11 – Release candidate | Phases 14–15 | Tested `.deb` release for Mint 22.x & Ubuntu 24.04 LTS+ |

## 5. Change Management

Any proposed change to the approved architecture or requirements must follow this process:

1. Identify the requirement or technical limitation causing the change.
2. Explain the proposed change.
3. Describe its effect on security, performance, compatibility, and maintenance.
4. Identify affected documentation.
5. Obtain explicit approval before implementing the change.
6. Update the relevant documents.
7. Continue development only after the change is documented.

The implementation must not silently replace approved technologies or remove approved functionality.

## 6. Development Completion Definition

MintDeck is considered ready for its first stable release only when:

- All mandatory requirements are implemented.
- All critical acceptance criteria pass.
- Security requirements are verified.
- Supported browsers have been tested.
- Five simultaneous devices have been tested.
- The 24-hour stability test passes.
- Backup and restore work correctly.
- Linux Mint and Ubuntu package installation tests pass.
- Documentation is updated.
- Known limitations are documented.

## 7. Development Rule

The roadmap defines the implementation order, not permission to implement everything at once.

Each phase must be handled as a separate development task with:

- A clearly defined scope.
- A review of relevant documentation.
- Explicit implementation steps.
- Defined files and modules.
- Tests and verification criteria.
- A completion report.
- Updated documentation where necessary.

Do not begin the next phase until the current phase has been reviewed and approved.