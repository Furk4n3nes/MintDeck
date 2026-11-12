# Test Plan

## 1. Purpose

This document defines the testing strategy, test cases, verification procedures, and acceptance criteria for MintDeck.

The objective is to verify that all application features work correctly, securely, efficiently, and reliably.

Testing must cover:

- Functional behavior.
- Integration between modules.
- Security and authorization.
- Hardware monitoring.
- Remote device connectivity.
- Browser compatibility.
- Performance and resource consumption.
- Long-running stability.
- Installation, update, backup, and restore.

No feature is considered complete merely because its implementation compiles.

## 2. Testing Principles

- Test each module independently before integration.
- Use automated tests wherever practical.
- Test critical user workflows end to end.
- Test both successful and failed scenarios.
- Verify backend authorization independently of frontend behavior.
- Never use real destructive operations in automated tests.
- Use mock implementations for dangerous system actions.
- Test hardware-dependent features on real hardware when possible.
- Record test results and reproducible failure details.
- Do not mark failed or untested requirements as completed.

## 3. Testing Levels

### 3.1 Unit Tests

Test individual functions and modules independently.

Required areas:

- Monitoring calculations.
- Metric normalization.
- Sensor value parsing.
- Dashboard layout calculations.
- Action parameter validation.
- Action permission checks.
- Pairing state transitions.
- Credential verification.
- Role authorization.
- Database repositories.
- Backup validation.
- Retention cleanup.
- API request validation.
- WebSocket message serialization.

### 3.2 Integration Tests

Verify interactions between modules.

Required integrations:

- Monitoring and database.
- Monitoring and WebSocket.
- REST handlers and authentication.
- REST handlers and authorization.
- Device pairing and credential issuance.
- Device revocation and WebSocket session termination.
- Dashboard configuration and database.
- Action engine and audit logging.
- Local desktop confirmation and action execution.
- Backup and SQLite online backup.
- Application shutdown and server termination.

### 3.3 System Tests

Test the complete application in realistic environments.

Required scenarios:

- Fresh installation.
- First application launch.
- Manual server startup.
- Device pairing.
- Remote dashboard usage.
- Multiple simultaneous connections.
- Application hide-to-tray behavior.
- Complete application shutdown.
- Update installation.
- Backup and restore.
- Uninstallation.

### 3.4 Security Tests

Test authentication, authorization, credential handling, HTTP/WS Host & Origin validation, pairing, and action execution. (MintDeck yalnızca kullanıcının özel yerel ağı içerisinde kullanılmak üzere tasarlanmıştır; ağ iletişimi HTTP + WebSocket üzerinden gerçekleştirilir; TLS, HTTPS, WSS ve sertifika yönetimi ürün kapsamında bulunmaz.)

All security requirements in `SECURITY.md` must have corresponding tests.

### 3.5 Compatibility Tests

Test the desktop application and remote dashboard on supported operating systems and browsers.

## 4. Functional Test Cases

### 4.1 Desktop Application Lifecycle

| ID | Test | Expected Result |
|---|---|---|
| LIFE-001 | Restart computer without launching MintDeck | MintDeck does not start automatically |
| LIFE-002 | Launch MintDeck manually | Desktop application opens and backend starts |
| LIFE-003 | Close main window | Application remains active in system tray |
| LIFE-004 | Open application from tray | Main window becomes visible |
| LIFE-005 | Open server status from tray | Current server status is displayed |
| LIFE-006 | Open settings from tray | Settings screen opens |
| LIFE-007 | Select Quit from tray | All services shut down and process terminates |
| LIFE-008 | Quit while devices are connected | WebSocket connections close cleanly |
| LIFE-009 | Quit while database is active | WAL checkpoints and database closes without corruption |
| LIFE-010 | Start server on occupied port or unavailable interface | Clear desktop error shown; application stays stable |

Tray behavior must be tested on Linux Mint 22.x Cinnamon (including AppIndicator menu-driven activation).

### 4.2 System Monitoring

| ID | Test | Expected Result |
|---|---|---|
| MON-001 | Read CPU usage | Valid CPU usage percentage |
| MON-002 | Read CPU temperature | Valid value or unsupported status |
| MON-003 | Read CPU frequency | Valid value or unavailable status |
| MON-004 | Read CPU core information | Correct core information |
| MON-005 | Read RAM information | Correct total, used, and free values |
| MON-006 | Read disk usage | Correct disk usage |
| MON-007 | Read disk read/write rates | Correct rates or unavailable status |
| MON-008 | Read network speeds | Correct upload/download rates |
| MON-009 | Read GPU information | Correct supported metrics |
| MON-010 | Read fan RPM | Valid RPM or unsupported status |
| MON-011 | Read process list | Processes and resource usage displayed |
| MON-012 | Read system information | Correct OS, hostname, uptime, and hardware information |
| MON-013 | Simulate missing sensor | Application remains stable |
| MON-014 | Simulate unavailable GPU tool | GPU metrics show unavailable state |

Hardware-dependent tests must be executed on supported NVIDIA, AMD, and Intel systems where available.

Unsupported metrics must not be replaced with fabricated values.

### 4.3 Dashboard Designer

| ID | Test | Expected Result |
|---|---|---|
| DASH-001 | Create dashboard | Dashboard is created |
| DASH-002 | Rename dashboard | New name is saved |
| DASH-003 | Clone dashboard | Independent copy is created |
| DASH-004 | Delete dashboard | Dashboard is removed after confirmation |
| DASH-005 | Add dashboard button | Button appears in layout |
| DASH-006 | Resize button | New dimensions are saved |
| DASH-007 | Move button | New position is saved |
| DASH-008 | Use 1x1 tile | Correct grid placement |
| DASH-009 | Use 2x1 tile | Correct horizontal span |
| DASH-010 | Use 1x2 tile | Correct vertical span |
| DASH-011 | Use 2x2 tile | Correct two-dimensional span |
| DASH-012 | Edit shared dashboard | Shared layout is updated |
| DASH-013 | Edit device-specific dashboard | Only the selected device layout changes |
| DASH-014 | Open dashboard on device with override | Device-specific layout is displayed |
| DASH-015 | Open dashboard without override | Shared layout is displayed |
| DASH-016 | Restart application | Saved layouts are preserved |

Shared dashboard changes must never overwrite device-specific layouts.

### 4.4 Action Engine

| ID | Test | Expected Result |
|---|---|---|
| ACT-001 | Execute configured command | Command executes successfully |
| ACT-002 | Execute non-allowlisted command | Request is rejected |
| ACT-003 | Open configured application | Application opens |
| ACT-004 | Terminate permitted application | Application terminates |
| ACT-005 | Change system volume | Volume changes |
| ACT-006 | Mute and unmute | Correct audio state |
| ACT-007 | Change output device | Selected output device becomes active |
| ACT-008 | Execute macro | Configured sequence runs |
| ACT-009 | Execute invalid macro | Request is rejected |
| ACT-010 | Execute dangerous operation | Local desktop confirmation appears |
| ACT-011 | Reject dangerous operation | Operation is not executed |
| ACT-012 | Allow confirmation to expire | Operation is cancelled |
| ACT-013 | Execute duplicate request | Operation is not executed twice |
| ACT-014 | Execute invalid parameters | Request is rejected |
| ACT-015 | Execute configured web action | Correct configured request is sent |
| ACT-016 | Execute keyboard macro on Wayland session | Clearly reports unsupported without silent root/`uinput` fallback |
| ACT-017 | Send `action.cancel` for own pending dangerous action | Pending request cancelled in memory and logged in `audit_logs` & `action_logs` |
| ACT-018 | Shut down application while dangerous action is pending | Pending request cancelled in memory, logged in `audit_logs`, and never executed after restart |

Destructive operations must use mocked implementations during automated testing.

### 4.5 Device Pairing and Management

| ID | Test | Expected Result |
|---|---|---|
| DEV-001 | Scan valid QR code | Pairing request is created with one-time `claim_secret` |
| DEV-002 | Scan QR without approval | No protected access is granted |
| DEV-003 | Approve pairing locally as Viewer (Tauri IPC) | Device receives Viewer role |
| DEV-004 | Approve pairing locally as Controller (Tauri IPC) | Device receives Controller role |
| DEV-005 | Attempt remote Admin assignment or remote Admin endpoint | Rejected / non-existent on LAN API |
| DEV-006 | Reject pairing request locally | `claim_secret_hash` cleared; device remains unauthorized |
| DEV-007 | Use expired pairing request | Request is rejected |
| DEV-008 | Reuse pairing code or replay `POST /api/v1/pairing/claim` | Request is rejected and audited |
| DEV-009 | Connect approved device again | Device authenticates via Bearer token / WS `auth` frame |
| DEV-010 | Revoke device locally (Tauri IPC) | Active WS session terminated immediately and audited |
| DEV-011 | Reconnect revoked device | Authentication is rejected immediately |
| DEV-012 | Rename device locally (Tauri IPC) | New name is saved |
| DEV-013 | Disconnect device locally (Tauri IPC) | Active session is closed |
| DEV-014 | Connect using manual IP | Pairing workflow starts correctly over HTTP |
| DEV-015 | Claim approved pairing once via valid `claim_secret` | 256-bit token delivered once; second claim rejected |
| DEV-016 | Open WS without sending `auth` within timeout | Connection closed cleanly with zero telemetry sent |

### 4.6 Remote Dashboard

| ID | Test | Expected Result |
|---|---|---|
| REM-001 | Open dashboard from phone | Dashboard loads |
| REM-002 | Open dashboard from tablet | Responsive layout loads |
| REM-003 | Open dashboard from computer | Desktop layout loads |
| REM-004 | Switch light/dark theme | Selected theme is applied |
| REM-005 | Hide button labels | Labels disappear |
| REM-006 | Change orientation | Layout adapts |
| REM-007 | Enter fullscreen | Fullscreen works where supported |
| REM-008 | Lose network connection | Warning is displayed |
| REM-009 | Restore network connection | Client reconnects automatically |
| REM-010 | Reconnect after interruption | Previous actions are not repeated |
| REM-011 | Display toggle button | Current toggle state is visible |
| REM-012 | Display monitoring widget | Current metric is displayed |
| REM-013 | Display oversized dashboard | Scrolling works correctly |

Browser limitations such as iOS fullscreen restrictions must be documented rather than incorrectly reported as application failures.

## 5. Monitoring History Tests

| ID | Test | Expected Result |
|---|---|---|
| HIST-001 | Collect monitoring data | Data is stored correctly |
| HIST-002 | Query last hour | Correct historical range returned |
| HIST-003 | Display line chart | Historical values are plotted correctly |
| HIST-004 | Display gauge | Current metric is displayed |
| HIST-005 | Display bar chart | Values are displayed correctly |
| HIST-006 | Display text widget | Metric value is formatted correctly |
| HIST-007 | Restart application | Historical data remains available |
| HIST-008 | Retain data for seven days | Data inside retention period remains |
| HIST-009 | Delete data older than seven days | Expired records are removed |
| HIST-010 | Run without connected clients | Monitoring continues while MintDeck is running |

The target monitoring update interval is one second.

Actual sensor polling intervals may differ depending on hardware and driver capabilities.

Database writes must be batched where appropriate to avoid unnecessary disk activity.

## 6. Security Test Cases

Security testing must cover every requirement in `SECURITY.md`.

| ID | Test | Expected Result |
|---|---|---|
| SEC-001 | Access API without credential | Rejected |
| SEC-002 | Use invalid credential | Rejected |
| SEC-003 | Use revoked credential | Rejected |
| SEC-004 | Viewer attempts action execution | Forbidden |
| SEC-005 | Controller attempts local-only Admin operation over LAN | Forbidden / route not exposed on LAN API |
| SEC-006 | Remote device requests Admin role | Rejected (DB CHECK constraint and backend validation) |
| SEC-007 | Send arbitrary shell command | Rejected |
| SEC-008 | Execute dangerous action without desktop approval | Not executed |
| SEC-009 | Attempt remote dangerous-action approval | Rejected and recorded in `audit_logs` |
| SEC-010 | Modify parameters after approval | New local approval required |
| SEC-011 | Use expired confirmation | Rejected |
| SEC-012 | Reuse action request ID | Previous cached result returned without re-execution |
| SEC-013 | Send invalid WebSocket message | Rejected |
| SEC-014 | Send oversized message | Rejected |
| SEC-015 | Exceed rate limits | Request throttled or rejected and audited |
| SEC-016 | Send HTTP request with invalid or missing `Host` header | Rejected with `403`/`400` JSON error envelope |
| SEC-017 | Send WebSocket upgrade with missing or mismatched `Origin` header | Rejected with `403 FORBIDDEN` before upgrade |
| SEC-018 | Attempt to bind server to `0.0.0.0` | Refused unconditionally; binds only to selected private IPv4 interface |
| SEC-019 | Attempt HTTP or WS connection/fallback | No unencrypted authenticated communication or fallback |
| SEC-020 | Inspect ordinary backup ZIP and staging SQLite copy | `device_credentials`, `pairing_requests`, and pepper/HMAC keys excluded |
| SEC-021 | Restore malicious ZIP archive | Archive is rejected safely |
| SEC-022 | Attempt ZIP path traversal | Extraction is blocked |
| SEC-023 | Downgrade connected Controller to Viewer locally | Active WS session enforces Viewer immediately without reconnect |
| SEC-024 | Shut down app with in-memory pending dangerous action, then restart | Pending action invalidated on shutdown, logged in `audit_logs`, never runs after restart |
| SEC-025 | Send `action.cancel` for another device's pending action | Rejected (`FORBIDDEN`), state unchanged, audited; own pending action cancels cleanly |
| SEC-026 | Web/HTTP action with disallowed scheme (`file://`, `javascript:`) or unconfigured internal host | Rejected (SSRF protection); device tokens never forwarded |
| SEC-027 | Macro exceeds max duration, recurses, contains dangerous step, or runs on Wayland | Limits enforced; dangerous step requires local confirmation; Wayland reports unsupported |
| SEC-028 | Inspect `audit_logs` across auth/pairing/revocation/cancellation events & 30-day cleanup | All required fields recorded; zero plaintext tokens/secrets; expired records deleted |
| SEC-029 | Start embedded HTTP/WS server without any certificate files | Server starts cleanly on selected IPv4 interface with zero certificate dependencies |
| SEC-030 | Verify Tauri IPC capability isolation | Remote web dashboard has zero access to Tauri commands, local DB, or filesystem |
| SEC-031 | Inspect SQLite `device_credentials` table | Only `HMAC-SHA256` verifier stored; no plaintext tokens exist in SQLite |
| SEC-032 | Verify ephemeral `pairing_hmac_key` lifecycle & fail-closed behavior | Key is RAM-only (never on disk/backups), separate from `host_pepper`, zeroized on shutdown; pre-restart pairing requests become invalid after restart; unavailable key fails closed (`SERVICE_UNAVAILABLE`/`SERVER_ERROR`) and logs security error |
| SEC-033 | Trigger concurrent `action.cancel`, local approval, rejection, timeout, and shutdown on same `execution_id` | Single atomic winner (`first-commit-wins`, shutdown overrides approval); action executes at most once; exactly one consistent terminal `audit_logs` + `action_logs` entry |
| SEC-034 | Simulate DHCP LAN IP change, manual interface change, manual port change, and same-IP leaf cert renewal (IP-only baseline) | Same-IP renewal keeps trust/origin intact; IP change regenerates leaf SAN & deletes old leaf key; port change rebinds without leaf regen; active WS receives `server.warning` & closes cleanly; new IP/port origin requires re-pairing; no mDNS and no silent `0.0.0.0` or HTTP fallback |

## 7. Browser and Operating System Compatibility

### 7.1 Browser Matrix

| Platform | Browser | Requirement |
|---|---|---|
| iPhone 4S | iOS 9 Safari | Strict compatibility target |
| Modern iPhone | Safari | Supported |
| iPad | Safari | Supported |
| Android | Chrome | Supported |
| Windows | Chrome | Supported |
| Windows | Edge | Supported |
| Linux | Firefox | Supported |
| Linux | Chromium | Supported |

### 7.2 iOS 9 Safari Specific Tests

The iPhone 4S / iOS 9 Safari target requires real-device testing.

Test:

- Initial dashboard loading.
- Direct HTTP + `ws://` LAN connectivity without certificate setup.
- QR pairing flow.
- Authentication.
- WebSocket connection.
- Monitoring updates.
- Button execution.
- Toggle state.
- Connection interruption.
- Automatic reconnection.
- Portrait and landscape layouts.
- Scrolling.
- Touch interaction.
- Memory usage and long-running stability.

Implementation requirements:

- Pure ES5 JavaScript with `XMLHttpRequest` (no ES6 syntax, no `window.fetch`, no reliance on native `Promise`; `localStorage` wrapped in `try/catch`).
- Class-based light/dark themes (no reliance on CSS custom properties unavailable on iOS 9.0–9.2).
- Avoid CSS Grid; use deterministic coordinate-based hybrid grid layout for `1x1`/`2x1`/`1x2`/`2x2` tiles and `-webkit-` prefixed Flexbox fallbacks.
- Direct `http://` + `ws://` connection on private LAN (no certificate profile installation required).
- Ping/pong heartbeat watchdog and `focus`/`pageshow`/`visibilitychange` reconnect triggers for iOS background suspension.
- Use feature detection and provide fallbacks for unsupported functionality.
- Avoid mandatory external CDN resources and keep frontend payloads lightweight.

The dashboard must not assume that modern Wake Lock or fullscreen APIs exist.

Keeping the iPhone screen awake may require changing iOS Auto-Lock settings manually.

### 7.3 Desktop Compatibility

The desktop application (built with Tauri v2) must be tested on:

- Linux Mint 22.x (Cinnamon).
- Ubuntu 24.04 LTS and newer supported releases.

Do not claim compatibility with untested older distributions (such as Ubuntu 22.04 or Linux Mint 21.x).

Verify:

- Installation.
- Desktop menu entry.
- Application icon.
- Tray integration.
- Hide-to-tray behavior.
- Server lifecycle.
- Application shutdown.
- Database access.
- Network binding.
- Uninstallation.

## 8. Performance Tests

### 8.1 Resource Consumption

Measure:

- CPU usage while idle.
- CPU usage during active monitoring.
- Memory usage while idle.
- Memory usage with multiple clients.
- Disk writes during monitoring.
- Network traffic per connected device.
- Resource usage during dashboard updates.

The application must prioritize minimum resource consumption.

Avoid:

- Unnecessary CPU polling.
- Redundant sensor queries.
- Unnecessary GPU rendering or computation.
- Excessive animations.
- Repeated transmission of unchanged values.
- Unbounded background tasks.
- Unnecessary database writes.

### 8.2 Concurrent Device Test

The system must support at least five simultaneous remote devices.

Test:

1. Connect five approved devices.
2. Assign different roles where appropriate.
3. Display monitoring data on all devices.
4. Execute permitted actions.
5. Disconnect and reconnect individual devices.
6. Revoke one device while others remain connected.
7. Verify that other devices continue operating normally.

Expected result:

- No unauthorized access.
- No duplicate action execution.
- No significant degradation in responsiveness.
- No cross-device dashboard configuration leakage.
- No interruption of unrelated device sessions.

### 8.3 Network Load

Measure:

- Initial connection payload.
- Monitoring update payload size.
- WebSocket message frequency.
- Reconnection traffic.
- Historical data response size.

Slow clients must not block other clients.

## 9. 24-Hour Stability Test

MintDeck must pass a continuous 24-hour stability test.

### Test Conditions

- Desktop application remains running.
- Monitoring remains enabled.
- At least five devices connect during the test.
- Devices periodically disconnect and reconnect.
- Dashboard updates continue.
- Historical data is stored.
- Audit events are generated.
- Tray lifecycle is exercised.

### Measurements

Record at regular intervals:

- Process memory usage.
- CPU usage.
- Active WebSocket connections.
- Connection failures.
- Reconnection success.
- Database size.
- Database errors.
- Monitoring update failures.
- Action execution failures.
- Background task count where measurable.

### Expected Results

- No application crash.
- No uncontrolled memory growth.
- No continuously increasing background task count.
- No database corruption.
- No unrecovered WebSocket failure.
- No duplicate action execution.
- No unbounded log or history growth.
- No loss of application responsiveness.

All failures must be recorded with timestamps and diagnostic information.

## 10. Database and Backup Tests

| ID | Test | Expected Result |
|---|---|---|
| DB-001 | Initialize database | Schema is created correctly |
| DB-002 | Run schema migration | Migration completes safely |
| DB-003 | Restart application | Data remains consistent |
| DB-004 | Simulate interrupted write | Database integrity is preserved |
| DB-005 | Create manual backup | ZIP archive is created |
| DB-006 | Preview backup | Contents are listed |
| DB-007 | Restore backup | Configuration is restored |
| DB-008 | Restore with overwrite warning | User must confirm |
| DB-009 | Open malformed backup | Restore is rejected |
| DB-010 | Verify WAL handling | Backup is consistent |
| DB-011 | Run 7-day monitoring retention cleanup | Expired `monitoring_history` records are removed without blocking monitoring |
| DB-012 | Run 30-day action & audit log retention cleanup | Expired `action_logs` and `audit_logs` records are removed cleanly |
| DB-013 | Trigger complete local data deletion | Requires explicit user confirmation before deleting local data; recorded/handled safely |

Backup testing must use SQLite's online backup mechanism into a staging copy that strips `device_credentials` and `pairing_requests` rows before archiving.

Copying a live SQLite database file without handling WAL state is not an acceptable backup strategy.

## 11. Packaging and Installation Tests

Test on clean **Linux Mint 22.x** and **Ubuntu 24.04 LTS+** environments.

| ID | Test | Expected Result |
|---|---|---|
| PKG-001 | Install `.deb` package | Installation succeeds |
| PKG-002 | Launch from desktop menu | Application opens |
| PKG-003 | Verify application icon | Icon is displayed |
| PKG-004 | Verify runtime dependencies (`libwebkit2gtk-4.1-0`, `libayatana-appindicator3-1`, etc.) | Required dependencies are declared and resolved |
| PKG-005 | Update using new `.deb` | Application updates correctly |
| PKG-006 | Update existing installation | User data is preserved |
| PKG-007 | Uninstall application | Application is removed |
| PKG-008 | Inspect user data after normal uninstall | User data (`~/.local/share/mintdeck/`) is preserved |
| PKG-009 | Perform complete local data removal | Removed only after explicit user confirmation via local desktop option / user cleanup (not silent `.deb` script touching `$HOME`) |
| PKG-010 | Remove while application is running | Processes terminate safely (via `prerm` graceful signal) |
| PKG-011 | Verify manual/optional update behavior | No unsolicited outbound requests on boot/launch; manual check notifies user without silent download or install |

Do not assume every Linux system dependency can be bundled.

Document unavoidable system dependencies and test installation on clean environments.

## 12. Test Environments

Maintain separate test environments where practical:

- Development machine.
- Clean Linux Mint virtual machine.
- Clean Ubuntu virtual machine.
- iPhone 4S running iOS 9.
- Modern iPhone or iPad.
- Android device.
- Windows device.
- Systems with NVIDIA, AMD, and Intel graphics hardware where available.

Hardware-specific test results must identify the hardware and driver environment.

## 13. Test Reporting

Every test run must record:

- Test ID.
- Test name.
- Test date.
- Application version.
- Operating system.
- Hardware environment where relevant.
- Result: Pass, Fail, or Blocked.
- Failure details.
- Reproduction steps.
- Relevant log references.

A feature must not be marked complete if its mandatory tests are failing or have not been executed.

## 14. Acceptance Criteria

The application is ready for release only when:

1. All critical unit tests pass.
2. All required integration tests pass.
3. Lifecycle tests pass on Linux Mint 22.x Cinnamon.
4. Monitoring tests pass for available hardware metrics.
5. Dashboard persistence and device-specific overrides work correctly.
6. Action execution follows the security requirements (including Wayland macro limitation reporting).
7. Device pairing (`claim_secret`, `HMAC-SHA256`, WS `auth`) and immediate revocation tests pass.
8. Viewer and Controller permissions are enforced (including live role downgrades).
9. Remote Admin access is impossible (no remote Admin endpoints or role assignment).
10. Dangerous actions require local desktop confirmation every time, live in memory only, support remote `action.cancel` for own pending requests, and are invalidated on shutdown with persistent audit logging.
11. Embedded HTTP/WS LAN server, strict `Host`/`Origin` validation, IPv4-only binding (`0.0.0.0` rejected), and graceful shutdown tests pass without any certificate dependencies.
12. iPhone 4S / iOS 9 Safari compatibility tests pass on real hardware.
13. At least five simultaneous devices operate correctly.
14. The 24-hour stability test passes.
15. Database integrity, audit logging, and sanitized backup tests pass.
16. Installation, manual/optional update, and uninstall tests pass on Linux Mint 22.x and Ubuntu 24.04 LTS+.
17. No known critical or high-severity security issue remains unresolved.

## 15. Test Execution Policy

Testing must happen throughout development, not only at the end.

For each implementation phase:

1. Define the requirements being implemented.
2. Write or identify the corresponding tests.
3. Implement the feature.
4. Run unit tests.
5. Run relevant integration tests.
6. Run security tests where applicable.
7. Record results.
8. Fix failures before moving to dependent phases.

The final release test must execute the complete applicable test suite.

Antigravity must never report a test as passed unless it was actually executed and its result verified.