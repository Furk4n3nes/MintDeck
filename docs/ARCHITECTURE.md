# MintDeck – Technical Architecture

**Document:** ARCHITECTURE.md  
**Project:** MintDeck  
**Version:** 1.1  
**Status:** Aligned with Phase 0 approved decisions  
**Related document:** REQUIREMENTS.md

---

# 1. Architecture Overview

MintDeck will use a modular monolithic architecture targeting **Linux Mint 22.x** and **Ubuntu 24.04 LTS and newer supported releases**.

The application will run as a single desktop application process containing:

- Tauri v2 desktop runtime (WebKitGTK 4.1 on Linux).
- Rust application core.
- Embedded HTTPS (REST) and WSS (WebSocket) server (Axum + Tokio + TLS).
- Locally managed Certificate Authority (CA) and leaf TLS certificate manager.
- Monitoring engine.
- Action engine (with in-memory pending dangerous-action confirmation queue).
- Security and authorization manager.
- SQLite database access layer (WAL mode).
- Background application tasks.

Remote devices will connect to the embedded network server through a web browser.

The architecture must prioritize:

1. Low resource consumption.
2. Clear separation of responsibilities.
3. Secure communication.
4. Predictable application lifecycle.
5. Maintainability.
6. Compatibility with older browsers.
7. Reliable long-running operation.

Microservices and independently deployed backend services are not part of the initial architecture.

# 2. High-Level Architecture

```text
                    MINTDECK APPLICATION
                ┌──────────────────────────┐
                │       Tauri Runtime      │
                │                          │
                │  Desktop HTML/CSS/JS     │
                │  System Tray             │
                │  Window Management      │
                └────────────┬─────────────┘
                             │
                      Tauri Commands
                             │
                ┌────────────▼─────────────┐
                │      Rust Application   │
                │           Core          │
                └────────────┬─────────────┘
                             │
        ┌────────────────────┼────────────────────┐
        │                    │                    │
┌───────▼────────┐  ┌────────▼────────┐  ┌────────▼────────┐
│ Monitoring     │  │ Action Engine   │  │ Security        │
│ Engine         │  │                 │  │ Manager         │
└───────┬────────┘  └────────┬────────┘  └────────┬────────┘
        │                    │                    │
        └────────────────────┼────────────────────┘
                             │
                   ┌─────────▼─────────┐
                   │ Application Core  │
                   │ Event / State     │
                   │ Coordination      │
                   └─────────┬─────────┘
                             │
               ┌─────────────┴─────────────┐
               │                           │
      ┌────────▼────────┐        ┌─────────▼────────┐
      │ Axum HTTPS/WSS  │        │ SQLite           │
      │ REST + WebSocket│        │ Database (WAL)   │
      └────────┬────────┘        └──────────────────┘
               │
          Local Network
               │
       ┌───────┼────────┐
       │       │        │
     Phone   Tablet  Computer
       │       │        │
       └───────┴────────┘
          Browser Dashboard
```

# 3. Application Layers

## 3.1 Desktop Layer

Responsible for the native desktop experience.

Responsibilities:

- Main application window.
- Application menu integration.
- System tray integration.
- Window visibility management.
- Desktop settings interface.
- Dashboard Designer interface.
- Communication with Rust through Tauri commands and events.

The desktop frontend must not directly access the SQLite database or execute system commands.

All privileged and administrative (Admin) operations—including pairing approval, device management, role changes, revocation, dangerous-action confirmation, dashboard design, settings, public CA export, backups, and explicitly confirmed complete local data deletion—must go exclusively through local Tauri IPC commands to the Rust backend and must never be exposed over the remote LAN API.

## 3.2 Application Core

The central coordination layer.

Responsibilities:

- Application initialization.
- Module initialization.
- Background task management.
- Shared application state.
- Event coordination.
- Error propagation.
- Graceful shutdown.

The core must coordinate modules without becoming a large collection of unrelated business logic.

Modules must expose controlled interfaces.

## 3.3 Monitoring Engine

Responsible for collecting system metrics.

Submodules:

```text
monitoring/
├── cpu/
├── gpu/
├── memory/
├── disk/
├── network/
├── sensors/
└── processes/
```

Responsibilities:

- Collect hardware and operating system metrics.
- Detect available monitoring capabilities.
- Normalize metric formats.
- Handle unavailable sensors.
- Maintain current monitoring state.
- Publish monitoring updates.

GPU monitoring must use provider-specific implementations where necessary.

Supported GPU vendors:

- NVIDIA.
- AMD.
- Intel.

The monitoring system must use capability detection instead of assuming every system exposes the same sensors.

### Monitoring data flow

```text
Operating System / Hardware
           │
           ▼
   Monitoring Providers
           │
           ▼
    Data Normalization
           │
           ▼
    Monitoring State
           │
       ┌───┴───────────┐
       │               │
       ▼               ▼
   SQLite History   WebSocket
                       │
                       ▼
                Connected Clients
```

Monitoring collection must be independent of the number of connected dashboard clients.

A client connection must not create a separate full hardware polling loop.

Different metrics may use different collection intervals according to their hardware characteristics.

## 3.4 Action Engine

Responsible for executing configured dashboard actions.

Submodules:

```text
actions/
├── command/
├── audio/
├── system/
├── macro/
├── web/
├── monitor/
└── execution/
```

Responsibilities:

- Receive action requests.
- Validate action definitions.
- Check device permissions.
- Validate parameters.
- Request local desktop confirmation for dangerous operations via a synchronized **in-memory pending confirmation registry** (never persisted in SQLite as executable requests).
- Enforce an atomic single-winner state machine (`PendingConfirmation` → `ApprovedForExecution` | `RejectedLocal` | `CancelledRemote` | `CancelledTimeout` | `CancelledShutdown`) guaranteeing **at-most-once execution**, strict `origin_device_id` ownership checks on `action.cancel`, `first-commit-wins` concurrency resolution with shutdown always overriding pending approvals, and exactly one terminal `audit_logs` + `action_logs` emission per transition (see `SECURITY.md` §7.4).
- Execute approved actions.
- Return execution results.
- Publish action status.
- Record terminal execution logs (`action_logs`) and security audit events (`audit_logs`).

Display server constraint:

- Macro keyboard injection is supported on X11 (Linux Mint Cinnamon default) and **unsupported on Wayland**. The Action Engine must detect the active display server, report unsupported status clearly on Wayland, and never silently fall back to insecure (e.g., root/`uinput`) or unreliable injection methods.

The Action Engine must never expose unrestricted shell execution to remote devices.

All action execution must pass through centralized authorization and validation.

## 3.5 Security Manager

Responsible for authentication, authorization, and local PKI/TLS management.

Responsibilities:

- Locally managed per-installation Certificate Authority (Local CA) whose private key stays strictly on the desktop (`0600` permissions, never exported, excluded from backups).
- Per-host CA-signed server leaf certificate issuance, atomic replacement, old leaf key cleanup, and LAN IP change renewal under the approved **IP-only architecture** (`SAN: IP:<LAN_IP>`, SHA-256, RSA >= 2048-bit or ECDSA P-256, <= 365 days; mDNS/`.local` and re-link flows are out of current scope; user docs recommend router DHCP reservation / static IP and document re-pairing on IP or port change).
- Manual public CA certificate export (no HTTP certificate download helper) with desktop display of SHA-256 fingerprint, file checksum, Serial Number, and Subject (acknowledging that not all OS installers display SHA-256 and supporting external tool verification).
- Device pairing with short-lived single-use pairing codes and one-time `claim_secret` verified via `HMAC-SHA256(pairing_hmac_key, request_id || ":" || claim_secret)` using an **ephemeral per-process in-memory 256-bit `pairing_hmac_key`** (OS CSPRNG at startup, RAM-only, never persisted or backed up, zeroized on shutdown, separate from `host_pepper`; prior pairing requests invalidate on restart; fail-closed if unavailable).
- Pairing request expiration and replay prevention.
- Manual desktop approval with explicit `Viewer` or `Controller` role selection (never `Admin`).
- 256-bit cryptographically random device token issuance (`<credential_id>.<secret>`) and constant-time `HMAC-SHA256` verification against a host-local `host_pepper` key stored outside SQLite.
- Role-based permissions (`Viewer` and `Controller` remotely; `Admin` exclusively local desktop).
- Immediate access revocation and active WebSocket session invalidation.
- Rate limiting.
- Synchronized in-memory dangerous-action confirmation state machine and shutdown invalidation.
- Unauthorized access detection and persistent `audit_logs` recording.

The Security Manager must be used by both HTTPS REST and WSS WebSocket communication paths as well as local Tauri command boundaries.

## 3.6 Device Manager

Responsible for registered and connected remote devices.

Responsibilities:

- Device registration.
- Device identification.
- Device naming.
- Device type information.
- IP information.
- Last connection time.
- Connection status.
- Device-specific settings.
- Device disconnection.
- Credential revocation.

Device records and active network connections must be managed separately.

A registered device is not necessarily connected.

## 3.7 Dashboard Manager

Responsible for dashboard configuration and resolution.

Responsibilities:

- Dashboard creation.
- Dashboard deletion.
- Dashboard cloning.
- Dashboard renaming.
- Button configuration.
- Grid layout management.
- Shared dashboard configuration.
- Device-specific dashboard overrides.
- Automatic saving.

### Dashboard resolution

When a device requests its dashboard:

1. Identify the authenticated device.
2. Check whether a device-specific dashboard override exists.
3. If an override exists, use it.
4. Otherwise, use the shared dashboard configuration.
5. Return the resolved dashboard.

Shared configuration changes must never silently overwrite device-specific overrides.

## 3.8 Network Server

The network server is embedded in the Rust application inside the Tauri v2 process.

Technology:

- Axum for HTTPS routing.
- Tokio (shared single runtime via `tauri::async_runtime`—no nested Tokio runtimes) for asynchronous execution.
- TLS termination (`rustls` / `tokio-rustls` supporting TLS 1.2 + TLS 1.3 with iOS 9-compatible ECDHE-GCM cipher suites) using the locally managed CA's leaf certificate.
- Secure WebSocket (WSS) support for persistent connections with initial `auth` message handshake.

Responsibilities:

- HTTPS REST API (strictly scoped to onboarding/pairing and authenticated `Viewer`/`Controller` operations; no Admin endpoints).
- WSS WebSocket connections with per-session `CancellationToken` tracking and bounded per-client outbound channels so slow clients never block others.
- Authentication middleware and constant-time HMAC-SHA256 verification.
- Authorization checks (`Viewer` / `Controller` only; live role updates enforced immediately).
- Static dashboard asset delivery over HTTPS (no HTTP CA-certificate download helper).
- Device connection management and immediate disconnection on revocation.
- Network interface/port binding and lifecycle management:
  - Exclude loopback and virtual/container/VPN interfaces from automatic default selection; bind only to the single selected LAN interface by default.
  - Handle DHCP IP changes and manual interface changes by issuing a new leaf certificate (signed by the existing Local CA with updated `SAN: IP:<LAN_IP>`), deleting the superseded leaf key, sending `server.warning` to active WebSocket clients where reachable, closing active sockets cleanly, and rebinding the listener.
  - Handle manual port changes (`1024–65535`) without regenerating the leaf certificate, notifying and closing active WebSockets cleanly before rebinding (documenting that browser `localStorage` is origin-scoped `https://<IP>:<PORT>`, so IP or port changes start a fresh browser origin).
  - Support in-place leaf renewal on the same IP/port via dynamic `rustls` certificate resolution without forcing clients to re-pair.
  - Report port conflicts (`EADDRINUSE`) or unavailable interfaces clearly without falling back to `0.0.0.0` or plain HTTP.
- Graceful server shutdown (broadcasting WS Close frames with bounded drain timeout, stopping listener, and releasing ports before SQLite close).

The server must not run as a separate system service.

Its lifecycle is controlled by the MintDeck application core.

## 3.9 Database Layer

A single SQLite database is used.

Responsibilities:

- Database initialization.
- Schema management.
- Data access.
- Transactions.
- History storage.
- Action logs.
- Device records.
- Dashboard configuration.
- Application settings.

WAL mode must be enabled.

Database access must be centralized behind repository or equivalent data-access interfaces.

Other modules must not create independent database files.

# 4. Frontend Architecture

The project contains two frontend applications.

```text
frontend/
├── desktop/
└── dashboard/
```

## 4.1 Desktop Frontend

Runs inside the Tauri WebView.

Responsibilities:

- Application dashboard.
- System monitoring overview.
- Dashboard Designer.
- Device management.
- Settings.
- Pairing approval.
- Backup and restore interface.
- Application notifications.

Desktop frontend communication:

```text
Desktop JavaScript
       │
       ▼
Tauri Commands / Events
       │
       ▼
Rust Backend
```

## 4.2 Remote Dashboard Frontend

Runs in the browser of phones, tablets and computers.

It is served by the embedded Axum server.

Responsibilities:

- Display dashboard layouts.
- Display monitoring widgets.
- Render configurable buttons.
- Execute authorized remote actions.
- Show action feedback.
- Display connection state.
- Reconnect after connection loss.
- Support fullscreen where available.

Remote clients must not have direct database access.

They must communicate with the backend through authenticated network interfaces.

## 4.3 Legacy Browser Compatibility

Strict iOS 9 Safari compatibility (iPhone 4S) is required.

Frontend architecture must:

- Ship pure ES5 JavaScript with `XMLHttpRequest` and ES5 callbacks (no ES6 syntax, no `window.fetch`, no reliance on native `Promise`; wrap `localStorage` in `try/catch` for Private Browsing).
- Use class-based theme styles instead of CSS custom properties (unavailable on iOS 9.0–9.2).
- Provide CSS fallbacks and avoid CSS Grid entirely; use deterministic JS-calculated coordinate layout (for `1x1`, `2x1`, `1x2`, `2x2` tiles) and `-webkit-` prefixed Flexbox fallbacks where appropriate.
- Avoid mandatory dependencies on unsupported browser APIs (HTML5 Fullscreen API and Screen Wake Lock API do not exist on iOS 9; guide users to Add to Home Screen and manual Auto-Lock settings).
- Implement `wss://` with client-side `ping`/`pong` watchdog and `focus`/`pageshow`/`visibilitychange` reconnect triggers to recover from iOS background suspension.
- Direct `http://` and `ws://` LAN connectivity without certificate setup.
- Test on actual iPhone 4S / iOS 9 Safari hardware.

Modern desktop browsers may receive enhanced presentation, but core dashboard functionality must remain available on iOS 9.

# 5. Communication Architecture

> **MintDeck yalnızca kullanıcının özel yerel ağı içerisinde kullanılmak üzere tasarlanmıştır. Ağ iletişimi HTTP + WebSocket üzerinden gerçekleştirilir. TLS, HTTPS, WSS ve sertifika yönetimi ürün kapsamında bulunmaz.**

Two communication boundaries exist:

- **Local desktop administration (Admin):** Tauri IPC commands and events between the local desktop frontend and Rust backend (pairing approval/rejection, device management, role changes, revocation, dangerous-action approval/rejection, dashboard designer CRUD, settings, backup/restore, explicit complete local data deletion, and audit log viewing).
- **Remote LAN clients (`Viewer` and `Controller`):** HTTP REST API and WS WebSocket hosted by the embedded Axum server on the selected private IPv4 interface.

## 5.1 Remote HTTP REST API

HTTP REST is used for remote request/response operations. Local-only Admin operations are never exposed here.

Main responsibility groups:

```text
/api/v1/
├── pairing       (unauthenticated request, claim_secret-verified status & one-time claim)
├── server        (Viewer: status, info)
├── dashboards    (Viewer: list, get, active; Controller: button execute)
├── monitoring    (Viewer: current snapshot, history)
└── actions       (Controller: execute, own execution status)
```

Exact endpoint names, HTTP methods, payloads, authentication rules, and status codes are defined in `API_SPECIFICATION.md`.

## 5.2 Remote WS WebSocket

WS WebSocket (`/api/v1/ws`) is used for persistent real-time communication on the private local network.

Client-to-Server messages:

```text
auth
ping
monitoring.subscribe
monitoring.unsubscribe
dashboard.refresh
action.execute
action.cancel
```

Server-to-Client messages:

```text
connection.ready
monitoring.snapshot
monitoring.update
device.status
dashboard.updated
action.confirmation_required
action.result
server.warning
server.error
pong
```

Exact payload schemas and role checks are defined in `API_SPECIFICATION.md`. Remote approval messages are forbidden.

## 5.3 Monitoring Updates

The monitoring engine maintains a current state.

Authenticated WebSocket clients (after successful `auth` and `connection.ready`) receive:

- Initial `monitoring.snapshot` after successful authentication.
- Subsequent `monitoring.update` messages containing changed values.
- Connection and server status information.

Updates should avoid sending unchanged values unnecessarily.

The backend must not create independent monitoring collectors for every connected device.

## 5.4 Remote Action Flow

```text
Remote Button Press (Controller)
        │
        ▼
WSS action.execute / HTTPS POST
        │
        ▼
Authentication (HMAC-SHA256 / WSS auth)
        │
        ▼
Authorization (Controller role check)
        │
        ▼
Parameter Validation & Idempotency Check
        │
        ▼
Dangerous Action?
   ├─ No  ─────────────────────────┐
   └─ Yes                          │
       ▼                           │
  In-Memory Pending Registry       │
  (atomic single-winner lock)      │
  (informational WS notice)        │
       │                           │
  Atomic Terminal Transition:      │
  - ApprovedForExecution (local)   │
  - RejectedLocal (local)          │
  - CancelledRemote (own cancel)   │
  - CancelledTimeout               │
  - CancelledShutdown (always wins │
    if shutting_down is set)       │
       │                           │
       ▼ (only winner of           │
          ApprovedForExecution)    │
  Action Engine ◄──────────────────┘
        │
        ▼
Execution Result
        │
        ├────────► Persistent action_logs & audit_logs
        │
        ▼
WSS action.result / HTTPS Response
        │
        ▼
Remote Dashboard Feedback
```

A failed authorization must prevent execution.

A connection interruption must not cause automatic duplicate execution of a previously submitted action.

# 6. Authentication and Pairing Architecture

## 6.1 Initial Pairing

```text
Prerequisite: User exports public Local CA cert from desktop,
              transfers manually (no HTTP helper), verifies SHA-256
              fingerprint, and trusts CA in client OS/browser.

Remote Device
     │
     ▼
Scan QR Code (temporary single-use pairing_code) or Enter Host IP
     │
     ▼
POST /api/v1/pairing/request (pairing_code + client-generated claim_secret)
     │
     ▼
Pending Request (claim_secret stored as HMAC-SHA256 hash only)
     │
     ▼
Desktop Approval Interface (Local Tauri Command)
     │  (Local Admin explicitly selects Viewer or Controller)
   ┌─┴────────┐
   │          │
Approve     Reject
   │          │
   ▼          ▼
POST /api/v1/pairing/claim   Clear claim_secret_hash
(verifies claim_secret,      & Reject Request
 issues 256-bit token ONCE,
 stores HMAC-SHA256 verifier)
```

QR information is temporary single-use pairing information, not a permanent authentication credential, and does not perform browser-level TLS pinning.

A pending device must not receive monitoring data or execute actions.

## 6.2 Subsequent Connections

An approved device reconnects over HTTPS/WSS using its 256-bit device-specific token (`Authorization: Bearer` for REST; initial `auth` message over WSS).

The backend verifies the token in constant time via `HMAC-SHA256` against the host-local pepper key and checks revocation/role state before granting access.

## 6.3 Permission Levels

The authorization system contains:

- `Viewer` (remote device role).
- `Controller` (remote device role).
- `Admin` (**local desktop application only** — never assignable to remote devices and never exposed over LAN APIs).

Permissions must be checked on the Rust backend.

Hiding a button in the frontend is not an authorization mechanism.

## 6.4 Revocation

When access is revoked:

1. Mark the device credential invalid.
2. Terminate active connections.
3. Reject future authentication attempts using that credential.
4. Record the revocation event.

# 7. Application Lifecycle Architecture

## 7.1 Startup

```text
User Launches MintDeck
          │
          ▼
Initialize Tauri
          │
          ▼
Initialize Rust Core
          │
          ▼
Load Application Settings
          │
          ▼
Initialize SQLite
          │
          ▼
Initialize Security Manager & Local CA / TLS Certificates
          │
          ▼
Initialize Monitoring Engine
          │
          ▼
Start Axum HTTPS/WSS Server
          │
          ▼
Initialize System Tray (libayatana-appindicator3)
          │
          ▼
Application Ready
```

Startup failures (including port conflicts or invalid network interfaces) must be reported clearly.

A failed optional hardware provider must not prevent unrelated application features from starting.

## 7.2 Window Close

```text
Main Window Close (CloseRequested)
        │
        ▼
api.prevent_close() & Hide Main Window
        │
        ▼
Prevent Exit While Hidden (RunEvent::ExitRequested)
        │
        ▼
Continue Background Tasks
        │
        ▼
Remain in System Tray (Menu-driven on Linux AppIndicator)
```

## 7.3 Complete Shutdown

```text
User Selects Quit (or OS SIGTERM/SIGINT)
        │
        ▼
Set Atomic Shutdown State
        │
        ▼
Reject New Actions & Cancel All In-Memory Pending Dangerous Confirmations
        │ (Record every shutdown invalidation in persistent audit_logs)
        ▼
Stop Monitoring & Persistence Tasks (flush bounded queue)
        │
        ▼
Broadcast Close Frames & Cancel Active WebSocket Session Tokens
        │
        ▼
Stop Axum HTTPS/WSS Server (bounded drain timeout) & Release Port
        │
        ▼
SQLite WAL Checkpoint (TRUNCATE) & Close Database Safely
        │
        ▼
Release Resources & Terminate Application
```

Shutdown must be coordinated and idempotent.

Repeated shutdown requests must not cause inconsistent application state.

# 8. Background Task Architecture

Long-running operations must be managed by the application core.

Expected background task groups:

- Monitoring collection.
- Historical data persistence.
- Automatic history cleanup.
- HTTPS/WSS server.
- WebSocket connection management.
- Pairing request expiration.
- Notification handling.

Tasks must have explicit lifecycle management.

The application must not create unlimited background tasks.

Intervals must be configurable where appropriate.

No busy waiting or unnecessary high-frequency polling is permitted.

# 9. Data Flow and Persistence

The application uses a single SQLite database.

Logical data groups:

```text
SQLite Database
│
├── Application Settings
├── Devices
├── Device Credentials Metadata
├── Pairing Requests
├── Permissions
├── Dashboards
├── Dashboard Buttons
├── Dashboard Layouts
├── Monitoring History
├── Action Logs (with idempotency results)
└── Security Audit Logs (audit_logs)
```

Pending dangerous operation confirmations are **not** stored in SQLite; they live in memory only and are invalidated on shutdown.

Local cryptographic key files (Local CA private key, server leaf private key, and host-local HMAC credential pepper key) are stored outside SQLite with `0600` filesystem permissions and are excluded from ordinary backups.

The exact schema and relationships belong in `DATABASE.md`.

Sensitive authentication secrets (`device_credentials`, `pairing_requests`, private keys, and pepper key) must not be included in normal backups. Backup manifest metadata lives inside the exported ZIP archive rather than a separate SQLite table.

The database layer must provide safe transaction handling and consistent backup operations.

# 10. Error Handling Architecture

Errors must be handled at the module boundary.

Error categories:

- Configuration errors.
- Database errors.
- Hardware monitoring errors.
- Network errors.
- Authentication errors.
- Authorization errors.
- Action execution errors.
- Packaging/runtime errors.

Rules:

- Optional hardware failures must not crash the application.
- Failed remote actions must return a meaningful result.
- Authentication failures must not expose sensitive internal details.
- Critical errors must be logged.
- Important failures must be reported to the desktop interface.
- Unexpected task termination must be detected and handled where recovery is safe.

# 11. Security Boundaries

The architecture must enforce the following boundaries:

1. Remote clients cannot access SQLite directly.
2. Remote clients cannot execute arbitrary shell commands.
3. Every remote request must be authenticated where required.
4. Every privileged operation must be authorized server-side.
5. Dangerous actions require explicit confirmation.
6. Device revocation invalidates credentials and active sessions.
7. Pairing requests do not grant access.
8. REST and WebSocket must share the same authorization rules.
9. Secrets must not be written into ordinary logs.
10. LAN access must not imply unrestricted access.

Detailed implementation rules belong in SECURITY.md.

# 12. Performance Architecture

The architecture must prioritize low resource consumption.

Required principles:

- One shared monitoring pipeline.
- No per-client hardware polling loops.
- Asynchronous network operations.
- Bounded message queues.
- Avoid unnecessary database writes.
- Avoid broadcasting unchanged monitoring values.
- Controlled historical data persistence.
- Controlled cleanup operations.
- No unnecessary GPU rendering or computation.
- Graceful behavior with zero connected clients.

The system must support at least five simultaneous remote devices and pass a 24-hour stability test.

# 13. Module Dependency Rules

The architecture must follow controlled dependency directions.

```text
Desktop Frontend
       │
       ▼
Tauri Interface
       │
       ▼
Application Core
       │
       ├── Monitoring
       ├── Actions
       ├── Dashboard
       ├── Devices
       ├── Security
       ├── Server
       ├── Database
       ├── Backup
       ├── Settings
       ├── Tray
       └── Logging
```

Rules:

- UI code must not directly access database internals.
- Monitoring must not depend on dashboard presentation.
- Action execution must not bypass Security Manager.
- Network handlers must not contain large business logic implementations.
- Database access must be centralized.
- Shared data structures must have clearly defined ownership.
- Circular module dependencies must be avoided.

# 14. Initial Source Organization

The initial project organization:

```text
mintdeck/
├── src-tauri/
│   ├── src/
│   │   ├── main.rs
│   │   ├── lib.rs
│   │   ├── app/
│   │   ├── monitoring/
│   │   ├── actions/
│   │   ├── dashboard/
│   │   ├── devices/
│   │   ├── security/
│   │   ├── server/
│   │   ├── database/
│   │   ├── backup/
│   │   ├── settings/
│   │   ├── tray/
│   │   └── logging/
│   ├── capabilities/
│   ├── icons/
│   └── tauri.conf.json
├── frontend/
│   ├── desktop/
│   └── dashboard/
├── tests/
├── docs/
├── scripts/
├── packaging/
├── AGENTS.md
├── README.md
└── LICENSE
```

Individual module files and internal folder structures will be defined during implementation planning.

# 15. Technical Decisions Resolved and Deferred

Resolved during Phase 0:

- Desktop framework and OS targets: Tauri v2 (WebKitGTK 4.1), Linux Mint 22.x, Ubuntu 24.04 LTS and newer supported releases.
- Transport & PKI: HTTPS/WSS via locally managed CA, manual public CA export (no HTTP download helper), OS certificate trust.
- Remote roles & Admin boundary: `Viewer` and `Controller` remotely; `Admin` exclusively local desktop via Tauri IPC.
- Authentication: short-lived pairing + one-time `claim_secret` + 256-bit random token + `HMAC-SHA256` verifier + initial WSS `auth` message.
- Dangerous operations: in-memory pending confirmations only, local desktop approval only, remote `action.cancel` for own pending request, shutdown invalidation with persistent audit logging.
- Platform limits & update policy: Wayland macro keyboard injection unsupported; manual/optional updates; normal uninstall preserves data; explicit confirmation required for complete local data deletion.

Remaining implementation details to finalize in their respective phases (must not be guessed):

- Exact Rust crate version pins (Phase 0/1 dependency inventory).
- Exact monitoring polling and batch persistence intervals (Phases 5–6).
- Hardware-specific GPU provider implementation details (Phase 5).
- Exact UI layout polish and localization strings (Phases 8, 9, 13).

# 16. Architecture Acceptance Criteria

The architecture is considered correctly implemented when:

1. MintDeck runs as one Tauri v2 desktop application process on Linux Mint 22.x and Ubuntu 24.04 LTS+.
2. The Rust backend is embedded in the Tauri application using a single shared Tokio runtime.
3. The local HTTPS and WSS server starts with the application using the locally managed CA.
4. Remote dashboard assets are served over HTTPS through the embedded server (with no HTTP CA download helper).
5. The desktop frontend communicates through local Tauri IPC commands, and all Admin operations are strictly local-only.
6. Remote clients cannot access internal database operations directly.
7. Monitoring uses a shared collection pipeline.
8. Device authorization (`Viewer`/`Controller`) and in-memory dangerous-action confirmation are enforced server-side.
9. Window close hides the application without stopping services.
10. Tray Quit cancels in-memory pending confirmations (with audit logging) and shuts down all application components cleanly.
11. The architecture supports five simultaneous devices.
12. The design accommodates strict iOS 9 Safari compatibility.
13. Module dependencies remain controlled and testable.

---

**End of Architecture Document**

**Next document:** DATABASE.md

**Implementation status:** Not started. This document defines the intended architecture, not proof of an implemented system.