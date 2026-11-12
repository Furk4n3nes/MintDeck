# MintDeck – Project Requirements

**Document:** REQUIREMENTS.md  
**Project:** MintDeck (working name)  
**Version:** 1.1  
**Status:** Requirements approved – aligned with Phase 0 decisions

---

# 1. Project Overview

MintDeck is a lightweight Linux desktop application that transforms a Linux Mint computer into a system monitoring and remote control server.

The application provides:

- A native desktop management interface.
- Real-time system monitoring.
- A customizable Stream Deck-like dashboard.
- Remote control through phones, tablets and other computers on the local network.
- Device pairing, authentication and permission management.
- Historical monitoring data and graphical reports.
- Configurable actions, macros and system controls.

The application will be developed primarily in Rust, using Tauri v2 for the desktop application.

The project prioritizes low resource consumption, security, reliability and compatibility with older devices.

# 2. Target Platform and Technologies

## 2.1 Target operating systems

- Primary development and testing platform: Linux Mint 22.x (Cinnamon desktop environment).
- Supported distribution targets:
  - Linux Mint 22.x.
  - Ubuntu 24.04 LTS and newer supported releases.
- Desktop environment: Linux Mint Cinnamon is the primary testing environment.
- Compatibility with older, untested distribution releases (such as Ubuntu 22.04 or Linux Mint 21.x) must not be claimed without dedicated verification.

## 2.2 Technology decisions

| Component | Technology |
|---|---|
| Main language | Rust |
| Desktop framework | Tauri v2 (WebKitGTK 4.1 on Linux) |
| Frontend | Vanilla HTML, CSS and JavaScript |
| Backend | Embedded Rust backend |
| HTTP server | Axum (HTTP + WebSocket on private local IPv4 LAN; no TLS/HTTPS/WSS or certificates) |
| Async runtime | Tokio |
| Database | SQLite |
| Database mode | WAL |
| Communication | REST API (HTTP) + WebSocket (WS) for remote clients; Tauri IPC for local desktop |
| Desktop package | DEB |

No frontend framework such as React, Vue or Angular will be used.

# 3. Application Lifecycle

## 3.1 Manual startup

- The application must not start automatically when the computer boots.
- No background service should be activated before the user manually launches MintDeck.
- The application must be accessible from the desktop application menu.

## 3.2 Background operation

After manual startup:

- The desktop window opens.
- The Rust backend starts.
- The local network server starts.
- Monitoring tasks begin.
- Authorized remote devices can connect.

Closing the main window must hide it rather than terminate the application.

MintDeck must continue running in the system tray, similar to Spotify.

## 3.3 System tray

The tray menu must include:

- Open Dashboard
- Server Status
- Settings
- Quit

The exact labels may be localized.

## 3.4 Complete shutdown

When the user selects Quit:

- Monitoring tasks must stop.
- The HTTP/WS server must shut down.
- WebSocket connections must close.
- Background tasks must terminate.
- Database connections must close safely.
- Network ports must be released.
- The application process must terminate completely.

Tray behavior must be tested on Linux Mint Cinnamon.

# 4. System Monitoring

MintDeck must collect and display system information.

## 4.1 CPU

- Usage percentage.
- Temperature when available.
- Frequency.
- Core information.

## 4.2 GPU

- GPU usage.
- Temperature.
- VRAM usage.
- Frequency.
- Support for NVIDIA, AMD and Intel GPUs.

GPU detection must not be hardcoded for a single manufacturer.

Hardware-specific providers or adapters should be used where necessary.

## 4.3 Memory

- Total RAM.
- Used RAM.
- Available/free RAM.
- Usage percentage.

## 4.4 Storage

- Disk usage.
- Read speed.
- Write speed.

## 4.5 Network

- Upload speed.
- Download speed.

## 4.6 Fan sensors

- Detect available fan sensors automatically.
- Display RPM when hardware exposes the required information.
- If unavailable, display an appropriate unsupported/unavailable state.
- Missing fan information must not interrupt other monitoring functions.

## 4.7 Processes

- Running process list.
- CPU consumption per process.
- RAM consumption per process.

## 4.8 System information

- System uptime.
- Operating system version.
- Hostname.
- Hardware information.

## 4.9 Monitoring behavior

- Monitoring must continue while MintDeck is running, even when no remote devices are connected.
- Target dashboard update interval: 1 second.
- Hardware sensor polling intervals may differ according to sensor capabilities.
- Avoid unnecessary hardware polling.
- Data should be distributed to connected clients without redundant updates.

Unavailable hardware values must be handled gracefully.

# 5. Dashboard Designer

The desktop application must include a dashboard editor.

Dashboard configuration is performed from the Linux desktop application, not from remote mobile clients.

## 5.1 Layout system

A hybrid grid layout must be used.

Supported tile sizes:

- 1x1
- 2x1
- 1x2
- 2x2

Users must be able to:

- Drag and drop tiles.
- Resize tiles.
- Rearrange dashboard elements.
- Create multiple dashboards.

## 5.2 Multiple dashboards

Users must be able to:

- Create dashboards.
- Rename dashboards.
- Clone dashboards.
- Delete dashboards.
- Switch between dashboards.
- Configure different button layouts.

Changes must be saved automatically.

## 5.3 Shared and device-specific layouts

Two configuration levels are required:

1. Shared dashboard configuration.
2. Device-specific dashboard overrides.

Device-specific configuration takes priority when available.

If no device-specific configuration exists, the shared dashboard must be used.

Changes to the shared dashboard must not overwrite device-specific layouts.

## 5.4 Button customization

Each button must support:

- Title.
- Built-in icon.
- Custom image icon.
- Background color.
- Text color.
- Dimensions.
- Text size.
- Text position.
- Border configuration.
- Independent visibility controls for icon and text.

Buttons must support drag-and-drop positioning.

# 6. Action Engine

The Action Engine executes user-configured actions.

## 6.1 Supported action categories

### Command actions

- Execute Linux commands.
- Open applications.
- Terminate applications.
- Execute shell scripts.

### Audio actions

- Increase volume.
- Decrease volume.
- Mute/unmute.
- Set volume.
- Change audio output device.

### System actions

- Take screenshots.
- Lock screen.
- Suspend/sleep.
- Shut down.
- Restart.

### Macro actions

- Keyboard shortcuts.
- Multiple key combinations.
- Sequential commands.
- Configurable delays.

Platform limitation:

- Macro keyboard injection is supported on X11 sessions (the Linux Mint Cinnamon default).
- Macro keyboard injection on Wayland sessions is **unsupported**. MintDeck must detect the display server, clearly report the unsupported status on Wayland, and must not silently fall back to insecure (e.g., root/`uinput`) or unreliable injection methods.

### Web actions

- Open URLs.
- Send HTTP requests.
- Send LAN requests.
- Trigger webhooks.

### Monitoring actions

- CPU gauges.
- GPU gauges.
- RAM gauges.
- GPU temperature.
- Network speed.
- Text values.
- Graphs.

## 6.2 Action behavior types

Actions must support:

- Single execution.
- Toggle.
- Multi-action execution.
- Display-only behavior.

## 6.3 Security requirements

- Dangerous operations must require local desktop confirmation every time.
- Remote devices must never approve dangerous operations. A remote device may only cancel its own pending action request (`action.cancel`).
- Pending dangerous operation requests are held in memory only (not persisted as executable requests), are cancelled automatically on application shutdown, and cannot execute after an application restart.
- Unrestricted sudo execution must not be implemented.
- Arbitrary unauthenticated remote shell execution is forbidden.
- Commands must be restricted through an explicit allowlist or user-configured command definitions.
- Actions must execute with the current user's permissions by default.
- Action executions, confirmations, rejections, cancellations, and shutdown invalidations must be logged in persistent audit records.
- Parameters must be validated.

# 7. Device Pairing and Network Access

## 7.1 Network access and transport security

- **MintDeck yalnızca kullanıcının özel yerel ağı içerisinde kullanılmak üzere tasarlanmıştır. Ağ iletişimi HTTP + WebSocket üzerinden gerçekleştirilir. TLS, HTTPS, WSS ve sertifika yönetimi ürün kapsamında bulunmaz.**
- Remote devices connect through the user's private local network over unencrypted HTTP (REST) and WS (WebSocket) bound strictly to the selected local IPv4 interface (never `0.0.0.0`).
- Plain HTTP and WS must not be used for authenticated communication, and there must be no silent unencrypted fallback.
- LAN access is enabled by default.
- Internet exposure is disabled by default.
- Automatic and manual network interface/port configuration must be supported.
- No certificate authority, server certificate, or client certificate installation is required or supported. HTTP/WS traffic is unencrypted; see `docs/SECURITY.md` for LAN transport risk boundaries.

## 7.2 QR pairing

QR scanning only initiates a pairing request.

It must not grant access automatically.

The QR code must contain temporary single-use pairing information, not a permanent device access token.

## 7.3 Manual approval

When a new device submits a pairing request (including a one-time `claim_secret`), the desktop application must display:

- Device name.
- Device type.
- IP address.
- Pairing request status.

The local desktop user must explicitly approve or reject the request and manually select the remote device's role (`Viewer` or `Controller`; `Admin` is never available for remote devices).

Before approval, the requesting device must not be able to access system information or execute actions.

After approval, a 256-bit cryptographically random device-specific token is delivered once through the authenticated claim flow using the one-time `claim_secret`. Only an HMAC-SHA256 verifier (never the plaintext token) is stored in SQLite.

## 7.4 Subsequent connections

- Previously approved devices authenticate using their device-specific token (`Authorization: Bearer` for HTTP REST; initial `auth` message over WS for WebSocket).
- Repeated manual approval must not be necessary unless access is revoked or credentials become invalid.

## 7.5 Device management

Device management is a local-only Admin capability performed exclusively through the MintDeck desktop application (via local Tauri commands), never via remote APIs.

Local desktop users must be able to:

- View registered and connected devices.
- View device name, type, role, and IP address.
- View last connection time.
- Rename devices.
- Change remote device roles (`Viewer` or `Controller`).
- Disconnect devices.
- Revoke device access (invalidating credentials and active sessions immediately).
- Allow remote devices to initiate pairing manually using the host IP address and temporary pairing code.

Multiple devices must be supported simultaneously.

Pending pairing requests must expire automatically.

Rate limiting must protect against repeated suspicious pairing attempts.

# 8. Remote Dashboard UI/UX

## 8.1 Themes

- Light theme.
- Dark theme.

## 8.2 Button labels

- Icons and text can independently be shown or hidden.

## 8.3 Interaction feedback

Buttons must provide both:

- Lightweight active-state visual feedback (minimal CSS transitions safe for low-resource devices and iOS 9 Safari, avoiding excessive animations).
- Color-change feedback.

## 8.4 Fullscreen and screen awake limitations

- Automatic fullscreen behavior where supported by the browser.
- Manual fullscreen control where the standard Fullscreen API is available.
- On iOS 9 Safari (where the HTML5 Fullscreen API and Screen Wake Lock API are unsupported), MintDeck must degrade gracefully by hiding unsupported fullscreen controls, providing Add to Home Screen (`apple-mobile-web-app-capable`) guidance, and noting that keeping the screen awake requires manual iOS Auto-Lock configuration.

## 8.5 Responsive layout

- Phone support.
- Tablet support.
- Desktop browser support.
- Automatic portrait/landscape adaptation.
- Scrolling when content does not fit.

## 8.6 Connection management

- Automatic reconnection.
- Visible connection-loss warning.
- Connection state indicators.
- Reconnection must not cause duplicate action execution.

## 8.7 Multiple clients

At least five simultaneous remote devices must be supported.

# 9. Monitoring Graphs and Historical Data

## 9.1 Data visualization

The dashboard must support:

- Gauges.
- Line charts.
- Bar charts.
- Text values.

## 9.2 Historical data

- Current values and historical values must be available.
- Graphs must display the last one hour of history.
- Target update interval: 1 second.
- Historical data must persist across application restarts.

## 9.3 Storage

Historical data must be stored in SQLite.

## 9.4 Monitoring lifecycle

Monitoring continues continuously while MintDeck is running, even without connected clients.

# 10. Application Settings

## 10.1 Language

- Turkish.
- English.

## 10.2 Startup

- Manual startup only.
- No automatic startup at boot.

## 10.3 Network configuration

- Automatic defaults.
- Manual network interface override.
- Manual port override.

## 10.4 Backup

All application configurations must be included in backups, except security credentials and secrets by default.

## 10.5 Restore

- Display backup contents before restoration.
- Require explicit confirmation.
- Warn before overwriting existing data.

## 10.6 Updates

- Application updates are manual and optional.
- MintDeck must not make unsolicited outbound background update requests by default.
- When the user manually checks for updates (or enables optional update checks), MintDeck notifies the user when a new version is available.
- The user explicitly controls downloading and installing the new `.deb` package; MintDeck must never silently download or install updates.

## 10.7 Notifications

Only important events should trigger notifications:

- New pairing request.
- Unauthorized connection attempt.
- Unexpected server disconnection.
- New version available.
- Critical operation errors.

# 11. Data Management and Storage

## 11.1 Database

- Single SQLite database.
- WAL mode enabled.
- Safe database shutdown.
- Data integrity must be protected against unexpected application termination.

## 11.2 History retention

- Monitoring history retention: 7 days.
- Older records must be deleted automatically.
- Cleanup must avoid unnecessary performance impact.

## 11.3 Backup

- Manual backup only.
- User selects backup destination.
- ZIP archive format.
- Backup includes configurations, dashboards, buttons, application settings and device records.
- Authentication keys and secrets are excluded by default.

Backups must use a consistent SQLite backup procedure. Copying a live database without accounting for WAL data is not acceptable.

# 12. Security, Permissions and Audit Logs

## 12.1 Permission levels

Three permission levels are required:

### Viewer

- Can view system information and dashboard data.
- Cannot execute control actions.

### Controller

- Can execute permitted dashboard actions.
- Cannot administer device permissions or application configuration.

### Admin

- Restricted exclusively to the local MintDeck desktop application.
- Remote phones, tablets, and computers can never be assigned Admin privileges.
- Can manage devices, remote permissions (`Viewer`/`Controller`), dashboards, security settings, backups, and application configuration through local Tauri commands.

The exact permission matrix is detailed in `SECURITY.md` and `API_SPECIFICATION.md`.

## 12.2 Action and security audit logs

All action executions and security-sensitive events must be logged persistently.

Logs must cover:

- Action executions (originating device, action type, timestamp, execution result, failure reason when applicable).
- Dangerous-action approvals, rejections, remote cancellations (`action.cancel`), timeouts, and shutdown invalidations.
- Security audit events (pairing, authentication, authorization failures, revocation, role changes, configuration changes, backup/restore).

## 12.3 Log retention

- Action logs and security audit logs are retained for 30 days.
- Expired records are automatically cleaned.

## 12.4 Dangerous operations

- Every dangerous remote operation requires explicit local desktop confirmation every time.
- Remote devices cannot approve dangerous operations; they may only cancel their own pending request.
- Pending dangerous operation requests are kept in memory only, are invalidated on application shutdown (with audit logging), and cannot survive application restart.
- Previous confirmations must not authorize future executions.

## 12.5 Access revocation

When device access is revoked:

- Active connection is terminated immediately.
- Device authentication credentials are invalidated.
- The revoked device cannot reconnect without completing pairing again.

# 13. Testing, Performance and Compatibility

## 13.1 Browser compatibility

Strict iOS 9 Safari compatibility is a project requirement.

Additional target browsers:

- Android Chrome.
- iOS Safari.
- iPadOS Safari.
- Windows Chrome and Edge.
- Linux Firefox and Chromium.

Modern browser APIs and JavaScript/CSS features must not be assumed to exist on iOS 9.

Fallback implementations must be provided where necessary.

Real-device testing is required.

## 13.2 Simultaneous connections

The system must support at least five simultaneous remote devices.

## 13.3 Long-running stability

A minimum 24-hour continuous operation test must be performed.

The test must check:

- Memory leaks.
- Increasing resource consumption.
- WebSocket stability.
- Reconnection behavior.
- Database stability.
- Background task lifecycle.

## 13.4 Performance priority

Minimum resource consumption is the primary performance objective.

The implementation must avoid:

- Unnecessary CPU polling.
- Redundant sensor queries.
- Unnecessary GPU usage.
- Excessive animations.
- Unnecessary network traffic.
- Unbounded background tasks.

## 13.5 Test coverage

The project must include:

- Unit tests.
- Integration tests.
- System tests.
- Security tests.

# 14. Packaging, Installation and Distribution

## 14.1 Package format

Only the DEB package format will be distributed.

## 14.2 Target distributions

- Linux Mint 22.x.
- Ubuntu 24.04 LTS and newer supported releases.

Compatibility with older untested distributions must not be claimed.

## 14.3 Dependencies

- Bundle dependencies where technically and legally appropriate.
- Check system-level dependencies during installation.
- Clearly report missing dependencies.
- Minimize additional manual installation requirements.

## 14.4 Desktop integration

The package must provide:

- Application menu entry.
- Desktop application icon.
- Required desktop integration files.

## 14.5 Uninstallation

By default, uninstalling MintDeck must preserve user data.

Preserved data includes:

- Application settings.
- Dashboard configurations.
- Device records.
- Historical data.
- Other user configuration.

A separate local option (for example, an explicit in-app "Delete All Local Data" action or documented user-run cleanup command) must allow complete removal of local application data, and must require explicit user confirmation before deleting anything. Debian package maintainer scripts must not silently delete files in user home directories.

All running application processes must be terminated safely during removal.

## 14.6 Updates

- Application updates are manual and optional.
- Notify the user when a new version is available (without unsolicited background outbound polling by default).
- Allow the user to manually download the new DEB package.
- Installation is performed manually by the user; MintDeck must never silently download or install updates.
- Existing user data must remain intact during upgrades.

# 15. Architecture and Code Organization

## 15.1 Rust organization

Use a modular single-application architecture.

Separate responsibilities into modules such as:

- Application lifecycle.
- Monitoring.
- Actions.
- Dashboard.
- Devices.
- Security.
- Network server.
- Database.
- Backup.
- Settings.
- Tray.
- Logging.

Avoid unnecessary abstractions and uncontrolled module dependencies.

## 15.2 Frontend

Use vanilla HTML, CSS and JavaScript.

Avoid unnecessary frontend frameworks and dependencies.

Keep compatibility with older browsers in mind.

## 15.3 Backend

The Rust backend must be embedded within the Tauri application.

It must start and stop according to the desktop application's lifecycle.

## 15.4 Database

Use a single SQLite database with logically separated tables.

Database access must be managed through a centralized module.

## 15.5 Communication

- Local desktop frontend ↔ Rust backend: Tauri IPC commands and events (used for all Admin operations, settings, dashboard design, pairing approval, dangerous-action confirmation, and local monitoring display).
- Remote clients ↔ Embedded Axum server: REST API (HTTP) and WebSocket (WS) on private local IPv4 LAN.
  - REST is used for pairing initiation/status/claim, dashboard retrieval, monitoring snapshots/history, and permitted action requests/status.
  - WebSocket is used for live monitoring updates, connection status, dashboard refresh notifications, permitted action execution/results, and cancellation of a device's own pending action (`action.cancel`).
  - Local-only Admin management operations must never be exposed via remote REST or WebSocket endpoints.

Authentication and authorization must be enforced on both communication channels.

# 16. Project Structure

The initial proposed project structure is:

```text
mintdeck/
├── src-tauri/
│   ├── src/
│   │   ├── main.rs
│   │   ├── lib.rs
│   │   ├── app/
│   │   ├── monitoring/
│   │   │   ├── cpu/
│   │   │   ├── gpu/
│   │   │   ├── memory/
│   │   │   ├── disk/
│   │   │   ├── network/
│   │   │   ├── sensors/
│   │   │   └── processes/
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
│   │   ├── index.html
│   │   ├── css/
│   │   ├── js/
│   │   └── assets/
│   └── dashboard/
│       ├── index.html
│       ├── css/
│       ├── js/
│       └── assets/
├── tests/
│   ├── unit/
│   ├── integration/
│   ├── security/
│   └── system/
├── docs/
├── scripts/
├── packaging/
├── AGENTS.md
├── README.md
└── LICENSE
```

This structure is the initial organizational proposal. Technical design may refine individual module boundaries without changing approved project requirements.

# 17. Development Roadmap

Development must proceed incrementally according to `docs/DEVELOPMENT_ROADMAP.md`, which is the single authoritative development roadmap for MintDeck (Phases 0–15).

Each phase must be implemented, tested, verified against its exit criteria, and approved before moving to the next phase.

Do not implement the entire project in a single coding step.

# 18. General Development Rules

- Approved requirements must not be silently changed.
- Technical assumptions must be documented.
- Security must not be sacrificed for convenience.
- Keep the application lightweight.
- Avoid unnecessary dependencies.
- Prefer maintainable and testable modules.
- Do not leave placeholder implementations while claiming a feature is complete.
- Every implementation phase must include verification.
- Update documentation when architecture or behavior changes.
- Do not proceed to the next development phase while critical tests are failing.

---

**End of Requirements Document**

**Document status:** Approved requirements consolidated and aligned with Phase 0 decisions. Implementation has not started.