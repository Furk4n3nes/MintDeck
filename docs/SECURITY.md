# Security Specification

## 1. Purpose

This document defines the security architecture, authentication mechanisms, authorization rules, and operational security requirements of MintDeck.

MintDeck can monitor system resources and execute operations on the host computer through remote devices. These operations include application control, command execution, audio control, macros, shutdown, and restart.

Security must be enforced by the Rust backend, not merely by frontend restrictions.

The implementation must follow the principles of least privilege, defense in depth, secure defaults, and fail-closed authorization.

All requirements in this document are mandatory.

## 2. Security Principles

- Deny access by default.
- Require authentication for protected resources.
- Enforce authorization on the backend.
- Give every approved device an independent identity and credential.
- Apply the minimum permissions necessary.
- Validate all incoming data.
- Never execute arbitrary unauthenticated commands.
- Record security-sensitive operations.
- Revoke compromised devices immediately.
- Do not expose the server to the public internet by default.
- Never store reusable credentials in plaintext.
- Exclude secrets from ordinary backups.
- Require local desktop approval for every dangerous operation.
- Restrict Admin privileges to the local MintDeck desktop application.

## 3. Device Identity and Authentication

### 3.1 Device Identity

Every approved remote device must have:

- Unique device UUID.
- Device display name.
- Device type.
- Assigned permission role.
- Creation timestamp.
- Last successful connection timestamp.
- Credential status.
- Optional client version.

Device identity must not be determined by IP address or device name.

### 3.2 Device Credentials

Each approved remote device must receive its own cryptographically random credential.

#### Token Issuance

- A device credential is generated **only** after explicit local desktop approval with manual role selection (`Viewer` or `Controller`).
- Generate 256 bits (32 bytes) of cryptographic randomness from the OS CSPRNG.
- Format the bearer token as `<credential_id>.<secret>`, where `<credential_id>` is the UUID primary key of the `device_credentials` row and `<secret>` is the base64url-encoded 256-bit random value (no padding).

#### Token Delivery and `claim_secret` HMAC Verification Key

- During pairing initiation (`POST /api/v1/pairing/request`), the remote client generates a high-entropy one-time `claim_secret` (at least 256 bits, base64url-encoded) and submits it over HTTPS.
- The server computes `claim_secret_hash = HMAC-SHA256(pairing_hmac_key, request_id || ":" || claim_secret)` and stores only `claim_secret_hash` in `pairing_requests`, never the plaintext `claim_secret`. Binding `request_id` into the HMAC input prevents cross-request verifier substitution.
- **Key separation and approved lifecycle (Decision A — Option A Approved):**
  - MintDeck must **not** reuse the long-lived `host_pepper` key for `claim_secret` verification.
  - On every application startup, MintDeck generates a fresh, ephemeral **256-bit `pairing_hmac_key`** via the OS CSPRNG.
  - `pairing_hmac_key` is kept **strictly in RAM** — it is never written to disk, never logged, never exported, and never included in backups.
  - During application shutdown, `pairing_hmac_key` must be securely zeroized from memory.
  - Because the key is ephemeral per process, any prior uncompleted pairing requests automatically become invalid and non-claimable after an application restart; the remote device must initiate a new pairing request.
- **Verification:** On `POST /api/v1/pairing/status` and `POST /api/v1/pairing/claim`, recompute `HMAC-SHA256(pairing_hmac_key, request_id || ":" || claim_secret)` and compare against `pairing_requests.claim_secret_hash` using a constant-time byte comparison (`subtle` or equivalent). Reject immediately if `claim_secret_hash` is `NULL` (already claimed, rejected, or expired).
- **Unavailable or corrupted key handling (fail closed):**
  - If `pairing_hmac_key` fails CSPRNG initialization or is unavailable/invalid in memory, MintDeck must **fail closed**: reject `POST /api/v1/pairing/request`, `POST /api/v1/pairing/status`, and `POST /api/v1/pairing/claim` with `SERVICE_UNAVAILABLE` / `SERVER_ERROR`, record a security error in persistent `audit_logs`, and surface a clear local desktop error.
  - Never fall back to plaintext comparison, unkeyed hashing, raw `host_pepper`, or a hardcoded/default key.
- Once the local desktop user approves the pairing request and selects `Viewer` or `Controller`, the remote client invokes `POST /api/v1/pairing/claim` with `(request_id, claim_secret)` over HTTPS.
- The server verifies `claim_secret` in constant time, creates/activates the device credential, returns the plaintext device token **exactly once**, immediately transitions the pairing request to `claimed`, and clears/invalidates `claim_secret_hash`.
- Plaintext device tokens must never be returned by any other endpoint or written to logs.

#### Token Storage

- **Server side:** Never store reusable plaintext device tokens in SQLite. Store only `<credential_id>` and `HMAC-SHA256(host_pepper, secret)` in `device_credentials.credential_hash`.
- The `host_pepper` is a 256-bit CSPRNG secret generated per MintDeck installation and stored outside SQLite in a local key file with strict `0600` filesystem permissions (e.g., `~/.local/share/mintdeck/keys/credential_pepper.key`).
- Never include `host_pepper`, `device_credentials`, or `pairing_requests` in ordinary backup archives.
- **Client side:** The remote browser dashboard stores its issued device token in `localStorage` (wrapped in `try/catch` to handle iOS 9 Private Browsing mode with a clear user warning) and never embeds tokens in URLs or query parameters.

#### Credential Verification

1. Extract `<credential_id>.<secret>` from `Authorization: Bearer <TOKEN>` (HTTPS REST) or from the initial `auth` message (WSS WebSocket).
2. Look up `device_credentials` joined with `devices` by `credential_id`.
3. Confirm the credential is active (`revoked_at IS NULL` and `expires_at` not elapsed) and the parent device is active (`devices.revoked_at IS NULL`) with a valid remote role (`viewer` or `controller`).
4. Compute `HMAC-SHA256(host_pepper, secret)` and compare against `credential_hash` using a constant-time byte comparison.
5. Update `last_used_at` / `last_connected_at` safely without blocking request processing.

#### Authentication Failure

- Fail closed on any malformed token, unknown `credential_id`, revoked/expired credential, revoked device, or HMAC mismatch.
- Return a generic `UNAUTHORIZED` error without leaking whether the `credential_id` exists or why verification failed.
- Apply rate limiting to failed authentication attempts.
- Record every authentication failure in persistent `audit_logs` (without logging the token).
- Immediately close unauthenticated or failed WebSocket connections.

#### Replay Prevention

- Pairing codes are short-lived and single-use; once consumed, expired, or rejected, they cannot create another pairing request.
- `claim_secret` is bound to a single `request_id` and invalidated immediately upon the first successful claim, rejection, or expiration; repeated `POST /api/v1/pairing/claim` requests are rejected and audited.
- Pairing request identifiers (`request_id`) never function as reusable credentials.

#### Token Rotation and Revocation

- Token rotation and device revocation are **local-only Admin operations** invoked exclusively through the local desktop application (Tauri IPC commands).
- Rotation issues a new credential for an approved device (or requires re-pairing) and revokes the previous credential atomically inside a SQLite transaction.
- Revocation marks `devices.revoked_at` and all active `device_credentials.revoked_at` inside a single SQLite transaction and records a persistent audit log event.

#### Session Invalidation

- Immediately after committing a revocation transaction, the runtime session manager cancels every active WebSocket session belonging to that device (sending a Close frame and dropping the connection) and evicts any cached auth state.
- All subsequent REST and WebSocket requests using the revoked credential are rejected immediately; invalidation must never wait for a periodic check.
- When a local Admin changes a device's role (e.g., downgrading `Controller` to `Viewer`), active WebSocket sessions must enforce the updated role immediately without requiring a reconnect.

### 3.3 Credential Lifecycle

Credential states in `device_credentials`:

- `active` (`revoked_at IS NULL` and not expired)
- `revoked` (`revoked_at IS NOT NULL`)
- `expired` (`expires_at IS NOT NULL` and elapsed)

Credentials are created only after successful manual desktop approval (pending state belongs exclusively to `pairing_requests`, never to reusable credentials).

When a device is revoked:

1. Mark the device and its credentials as revoked atomically in SQLite.
2. Invalidate all active sessions in runtime state.
3. Close all active WebSocket connections for that device immediately.
4. Reject subsequent REST and WebSocket requests.
5. Record the revocation in persistent `audit_logs`.
6. Require the device to complete pairing again before regaining access.

Revocation must take effect immediately and must not depend on waiting for a periodic authentication check.

## 4. Pairing Security

### 4.1 QR Code

The QR code must contain only temporary pairing information.

It must never contain:

- Reusable device access tokens.
- Administrator credentials.
- Passwords.
- Database information.
- Unrestricted access permissions.
- Private TLS keys.

Pairing information must expire after a short period and must be single-use.

### 4.2 Pairing Request

Scanning a QR code only initiates a pairing request.

It does not automatically authorize the device.

Before approval, the requesting device must not be able to:

- Read system monitoring information.
- Retrieve protected dashboard contents.
- Execute actions.
- Access device management endpoints.
- Obtain a reusable access credential.

The desktop application must display:

- Device name.
- Device type.
- Requesting IP address.
- Request time.
- Pairing request status.

### 4.3 Manual Approval and Role Selection

Every first-time device pairing requires manual approval from the local MintDeck desktop application.

During approval, the desktop user must explicitly select the device's role.

Available remote device roles:

- Viewer
- Controller

Admin must not be available in the remote device role selector.

The selected role becomes effective only after pairing is successfully completed.

No remote device receives permissions automatically.

### 4.4 Pairing Expiration and Abuse Protection

- Pending pairing requests expire automatically.
- Expired requests cannot be approved.
- Pairing codes are single-use.
- Repeated failed attempts are rate-limited.
- Suspicious pairing attempts are recorded.
- Rejected devices cannot gain access by reusing the same pairing request.
- Pairing request identifiers must not function as reusable credentials.

## 5. TLS Certificate Management and Transport Security

### 5.1 Encrypted Communication

All REST and WebSocket communication must use encrypted transport.

Required protocols:

- HTTPS for REST.
- WSS for WebSocket.

Plain HTTP and WS must not be used for authenticated application communication.

If a secure connection cannot be established, MintDeck must display a clear connection error.

There must be no automatic fallback to unencrypted communication.

### 5.2 Locally Managed Certificate Authority and Leaf Certificates

MintDeck must use a locally managed, per-installation Certificate Authority (Local CA).

The application must:

- Generate a unique per-installation Local Root CA (`BasicConstraints: CA:TRUE`, SHA-256 signature, RSA >= 2048-bit or ECDSA P-256).
- Keep the CA private key strictly on the desktop application side (`0600` filesystem permissions in the local application data directory).
- Never export the CA private key.
- Exclude the CA private key and server leaf private key from ordinary backup archives.
- Issue a CA-signed per-host server leaf certificate with:
  - `Subject Alternative Name (SAN)` matching the configured LAN IP address(es) (and optional local hostname), because modern browsers ignore `Common Name (CN)`.
  - `Extended Key Usage: serverAuth`.
  - Validity period <= 365 days (within Apple/browser 398-day limits).
  - SHA-256 signature and RSA >= 2048-bit or ECDSA P-256 key.
- Detect leaf certificate expiration or LAN IP changes and re-issue leaf certificates signed by the existing Local CA.
- Support explicit Local CA rotation/replacement and warn the user that all client devices must re-install and re-trust the new CA certificate.

### 5.3 Certificate Fingerprint Verification and Browser Trust Limitations

Ordinary browser JavaScript (`XMLHttpRequest`, `fetch`, `WebSocket`) **cannot inspect, read, or pin arbitrary TLS certificates** presented during a browser TLS handshake, and HTTP Public Key Pinning (HPKP) has been deprecated and removed from browsers.

Therefore:

- MintDeck must **not** claim that browser JavaScript inspects or pins TLS certificates.
- MintDeck must **not** claim that QR fingerprint display alone provides browser-level certificate pinning.
- Cryptographic TLS verification is enforced by the client operating system and browser TLS stack against the user-installed Local Root CA.
- **Do not assume that every OS certificate installer displays a SHA-256 fingerprint.** Verification capabilities must be clearly distinguished:
  1. **What the MintDeck desktop application can display:**
     - Local Root CA Subject / Common Name, Serial Number, and Validity Period (`NotBefore` / `NotAfter`).
     - Authoritative **SHA-256 certificate fingerprint** (and SHA-256 file checksum of the exported public `.crt`/`.cer`/`.mobileconfig` file).
     - Optional SHA-1 thumbprint **strictly labeled as legacy UI cross-check only** (never as a cryptographic security guarantee), because older OS certificate viewers may only show SHA-1.
  2. **What OS / browser certificate installers can display (varies by platform):**
     - **iOS 9 (iPhone 4S):** Profile installer ("More Details") displays Subject, Issuer, Serial Number, Validity Period, and historically displayed SHA-1; whether SHA-256 is displayed on iOS 9.3.6 **remains unverified on real hardware** and must be checked in Phase 3.
     - **Modern iOS 10.3+ / iPadOS:** Profile installer shows certificate details and requires a separate manual full-trust toggle under *Settings > General > About > Certificate Trust Settings*; exact displayed fingerprint fields vary by iOS version.
     - **Android:** Stock *Install a certificate > CA certificate* flows typically ask for a nickname/warning and **frequently omit raw SHA-256 fingerprints** during and after installation depending on OEM/Android version.
     - **Windows:** Certificate Import Wizard does not display fingerprints on primary wizard screens; `certmgr.msc` *Details* shows *Thumbprint* (historically SHA-1 on older Windows) plus Serial Number and Subject.
     - **Linux Firefox / Chromium:** Firefox Certificate Manager (*Authorities > View*) displays both SHA-256 and SHA-1 fingerprints; desktop Linux system CA import tools have no universal GUI fingerprint prompt.
  3. **What the user can verify through a separate trusted tool:**
     - Before or after transferring the exported public CA file, the user can verify the exact SHA-256 certificate fingerprint or file checksum with a separate trusted tool (e.g., `openssl x509 -noout -fingerprint -sha256 -in mintdeck-ca.crt` or `sha256sum mintdeck-ca.crt`) against the SHA-256 digest displayed on the MintDeck desktop application.
  4. **What iOS 9 Safari is known to support vs. what remains unverified:**
     - *Known from Apple/WebKit specifications:* TLS 1.2 with Forward Secrecy (ECDHE + AES-GCM, SHA-256 signature, RSA >= 2048-bit or ECDSA P-256/P-384); `wss://` fails silently on raw self-signed certificates and requires an OS-trusted Local Root CA; browser JS cannot inspect or pin TLS certificates.
     - *Remains unverified until real iPhone 4S / iOS 9 hardware testing in Phase 3:* Exact fingerprint fields displayed by iOS 9's on-device profile installer UI, practical `.crt` vs `.mobileconfig` manual transfer UX on iOS 9, and live `wss://` handshake interoperability with MintDeck's `rustls` + IP-SAN leaf certificate.
- The TLS architecture must be technically validated on real target browsers (including iOS 9 Safari) in Phase 3 before dependent phases proceed.

### 5.4 Manual CA Certificate Export and Transfer

MintDeck must support exporting the **public** Local CA certificate (`.crt` / `.cer`, and `.mobileconfig` profile format for iOS where appropriate) from the desktop application.

Mandatory rules:

- **Do NOT implement an HTTP certificate download helper.** MintDeck must not serve an unauthenticated plain-HTTP endpoint for downloading CA certificates.
- **Never export the CA private key.**
- Provide a clear, secure manual transfer workflow:
  1. Export the public CA certificate file from the MintDeck desktop application and note the displayed SHA-256 fingerprint (and file checksum, Serial Number, and Subject).
  2. Transfer the public certificate file to the client device via a user-controlled channel (such as USB cable, local file share, AirDrop, or local network transfer tool).
  3. Verify the transferred certificate's integrity using the client OS installer details where available **and/or** a separate trusted tool (`openssl x509 -fingerprint -sha256` or `sha256sum`) when the OS installer omits SHA-256.
  4. Complete the OS- and browser-specific trust installation steps.
- Do not assume that manual certificate installation or fingerprint display works identically on every operating system. Document platform-specific procedures and limitations clearly:
  - **iOS 9 Safari (iPhone 4S):** Install the Local Root CA profile (`.crt`/`.mobileconfig`). Raw self-signed server certificates fail silently on `wss://` even after bypassing Safari's HTTPS warning; a trusted Local Root CA is mandatory for `wss://`. Exact installer UI fields remain to be verified on real hardware in Phase 3.
  - **iOS 10.3+ / iPadOS Safari:** Installing the profile alone does not enable TLS trust; the user must additionally enable full trust under *Settings > General > About > Certificate Trust Settings*.
  - **Android Chrome:** Install as a CA certificate under Android's *Encryption & credentials / Install a certificate > CA certificate*. Behavior can vary across Android versions/OEMs, stock Android UI often hides raw SHA-256 fingerprints, and Chrome requires a valid `IP` SAN on the leaf certificate.
  - **Windows Chrome / Edge & Linux Chromium:** Import the public Local Root CA into the OS/browser Trusted Root Certification Authorities store.
  - **Linux Firefox:** Firefox uses its own NSS certificate store by default (unless configured to trust OS roots); import the public Local Root CA under Firefox *Settings > Privacy & Security > View Certificates > Authorities*.

### 5.5 Certificate Changes, Renewal, and LAN IP / Network Lifecycle

- **Server leaf certificate renewal (same Local CA, same IP and port):** When the server leaf certificate approaches expiration (e.g., <= 30 days remaining) and is re-issued signed by the same Local Root CA, the new leaf cert/key are written atomically (`0600` permissions on the private key), validated, and loaded into the TLS configuration (`rustls` dynamic certificate resolver or orderly reload), after which the old leaf private key file is securely removed from disk. Existing trusted clients continue validating TLS seamlessly without re-installing the CA and without losing browser `localStorage` credentials.
- **Old leaf certificate invalidation / replacement:** MintDeck does not operate a local CRL or OCSP responder. Old leaf certificates are retired operationally by deleting the superseded leaf private key immediately upon successful replacement and keeping leaf validity bounded (<= 365 days). If Local CA private key compromise is suspected, the user must rotate the Local Root CA.
- **Local Root CA replacement:** If the Local Root CA itself is replaced:
  - Client operating systems and browsers natively reject the new certificate chain with a hard TLS validation error.
  - Clients must never silently fall back to HTTP or WS.
  - The desktop application must inform the user that CA trust must be re-established manually on all remote devices.
  - Existing device credentials must not be treated as proof of a new CA's identity.

#### 5.5.1 Network Interface, Port, and LAN IP Change Behavior

Because server leaf certificates bind `SAN: IP:<LAN_IP>` and MintDeck does **not** assume mDNS or external DNS infrastructure:

- **DHCP address changes:** MintDeck monitors the bound interface's active IP address (via OS netlink event or lightweight periodic check—never busy waiting). When the LAN IP changes, MintDeck issues a new leaf certificate signed by the existing Local Root CA with `SAN: IP:<NEW_LAN_IP>`, removes the old leaf key, rebinds the HTTPS/WSS listener on the new IP + configured port, updates the desktop server address/QR display, notifies the desktop user, and logs the change in `audit_logs`.
- **Multiple active network interfaces:** Exclude loopback (`lo`) and virtual/container/VPN bridge interfaces (`docker*`, `virbr*`, `veth*`, etc.) from automatic default selection. Bind only to the **single selected active LAN interface** by default (never `0.0.0.0` unless explicitly configured by the local user). The leaf certificate SAN must contain only the actively bound LAN IP(s); if the user explicitly opts into binding multiple/all interfaces, include only the bound LAN IPs in SAN and warn about broader exposure.
- **Manual network interface selection:** When changed via local desktop settings (Tauri IPC), validate that the interface exists and has an assigned IP, issue a leaf certificate for that IP signed by the existing Local Root CA, send `server.warning` to connected clients and close active WebSocket sessions cleanly, rebind the listener, persist the setting, and log in `audit_logs`. If binding fails, display a clear desktop error without falling back to `0.0.0.0` or plain HTTP.
- **Manual port changes:** X.509 certificates do not bind TCP ports, so changing the port does **not** require regenerating the leaf certificate or re-trusting the Local CA. Validate an unprivileged port (`1024–65535`), verify availability (reporting `EADDRINUSE` cleanly), send `server.warning` and close active WebSocket sessions, rebind the HTTPS/WSS listener on the new port, update the desktop URL/QR display, persist the setting, and audit the change.
- **Existing connected clients during renewal vs. address/port change:**
  - *Same IP and port renewal:* Existing WSS sessions stay open until normal close/reconnect; new HTTPS requests and reconnecting WSS clients immediately receive the new leaf certificate with zero re-pairing.
  - *IP or port change:* Active WSS sessions receive `server.warning` (when reachable) and close cleanly as the listener rebinds.
- **Recovery when the desktop becomes reachable at a new IP address (or new port) (Decision B — Option 1 Approved: IP-Only Architecture):**
  - **Approved IP-only scope:** MintDeck preserves its IP-only addressing architecture (`SAN: IP:<LAN_IP>`). mDNS (`.local` hostnames), external DNS infrastructure, and device re-link migration flows are **out of current scope** and must not be added without separate future approval.
  - **Browser same-origin constraint:** Browser `localStorage` is strictly isolated per origin (`https://<HOST_IP>:<PORT>`). When either the LAN IP or port changes, the remote browser sees a **new origin** whose `localStorage` does not contain the previously stored device token.
  - **Expected recovery workflow:** Remote clients display the connection-loss warning on the old address. After the user navigates to the updated desktop URL (by scanning the updated QR code or entering the new IP/port manually), **TLS succeeds automatically** (because the new leaf chains to the already-trusted Local Root CA), and the device **must complete pairing again** on the new origin.
  - **User documentation guidance:** User setup documentation must explicitly recommend assigning a **DHCP reservation or static LAN IP** on the router to prevent unexpected IP changes and avoid unnecessary re-pairing, and must clearly explain that IP or port changes require re-pairing.

### 5.6 Legacy Browser Compatibility

The iPhone 4S running iOS 9 Safari is a strict compatibility target.

The TLS configuration must be validated on actual hardware.

Requirements:

- Use TLS 1.2 (alongside TLS 1.3 for modern clients) with Forward Secrecy cipher suites compatible with iOS 9 Safari (such as `TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256`, `TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384`, `TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256`, `TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384` — supported natively by `rustls` default TLS 1.2 suites without weakening cryptography).
- Require SHA-256 signatures and >= 2048-bit RSA or >= 256-bit ECDSA (P-256/P-384) keys to satisfy iOS 9 App Transport Security / Safari rules.
- Do not globally weaken encryption for legacy compatibility.
- Do not silently fall back to HTTP or WS.
- Document unsupported browser or operating-system combinations and manual trust limitations.
- Provide a clear compatibility error when secure communication cannot be established.

Certificate trust behavior must be tested on iOS 9 Safari, Android Chrome, iPadOS Safari, Windows Chrome/Edge, and Linux Firefox/Chromium.

### 5.7 Certificate Trust Implementation Constraint

All implementations and documentation must respect browser security boundaries:

- Ordinary browser JavaScript cannot inspect or override the browser's TLS certificate validation process.
- QR fingerprint display is a visual verification aid during setup, not browser-level certificate pinning.
- Any unresolved browser-specific TLS trust limitation discovered during Phase 3 or real-device testing must be documented explicitly and approved before modifying requirements.

## 6. Authorization and Permission Levels

MintDeck has three permission levels.

### 6.1 Viewer

Allowed:

- View dashboards.
- View current monitoring information.
- View permitted historical monitoring information.
- Receive live monitoring updates.

Not allowed:

- Execute actions.
- Change dashboard configuration.
- Manage devices.
- Change application settings.
- Change permissions.

### 6.2 Controller

Includes all Viewer permissions.

Additionally allowed:

- Execute actions assigned to the device.
- Use permitted macros.
- Control permitted audio functions.
- Execute permitted system operations, subject to confirmation rules.

Not allowed:

- Manage devices.
- Change user roles.
- Modify security configuration.
- Change global application settings.
- Revoke other devices.
- Perform Admin operations.

### 6.3 Admin

Admin privileges are restricted exclusively to the local MintDeck desktop application.

Admin is not assignable to remote phones, tablets, or computers.

The local desktop application is the only interface allowed to perform administrative management operations, including:

- Approve or reject pairing requests.
- Manage devices.
- Rename devices.
- Change remote device roles.
- Disconnect devices.
- Revoke device credentials.
- Manage application configuration.
- Manage dashboard configurations.
- Configure action definitions and permissions.
- Create and restore backups.
- Manage security settings.

The remote dashboard must never expose an Admin role or Admin management interface.

### 6.4 Local Administrative Authority

Administrative operations must be authorized through the local desktop application and its trusted Tauri-to-Rust command interface.

Remote clients cannot obtain Admin authority by changing request payloads, modifying frontend code, or sending forged API requests.

The backend must distinguish local desktop administrative requests from remote device requests.

### 6.5 Backend Enforcement

Every protected operation must verify:

1. Device or local desktop identity.
2. Credential validity, where applicable.
3. Current permission role.
4. Required permission.
5. Resource ownership where applicable.
6. Action-specific restrictions.

Frontend visibility is not an authorization mechanism.

## 7. Action Execution Security

### 7.1 General Rules

All actions must be validated by the Rust backend.

The backend must verify:

- Action identifier.
- Action category.
- Parameters.
- Requesting device identity.
- Permission level.
- Action configuration.
- Confirmation requirements.
- Execution limits.

A remote device must never be allowed to provide an arbitrary shell command and execute it directly.

### 7.2 Command Execution

Command actions must use an explicit allowlist.

Requirements:

- Only explicitly configured commands may be executed.
- Validate command arguments separately.
- Avoid shell string concatenation.
- Prefer direct process execution with structured arguments.
- Do not execute commands through unrestricted shell interpolation.
- Run with the current user's permissions.
- Do not request unrestricted root privileges.
- Do not introduce an unrestricted `sudo` execution mechanism.
- Apply execution timeouts.
- Capture exit status and relevant output safely.
- Limit output size.
- Record execution results.

### 7.3 Dangerous Operations

The following operations are considered dangerous:

- Shutdown.
- Restart.
- Sleep or suspend.
- Lock screen.
- Process termination when it may cause data loss.
- Arbitrary configured scripts.
- Commands with destructive or privileged effects.

Every dangerous operation requires confirmation through the local MintDeck desktop application.

This requirement cannot be disabled through remote device settings.

### 7.4 Mandatory Local Desktop Confirmation Workflow

The following workflow is mandatory:

1. A remote device requests a dangerous action.
2. The backend authenticates the requesting device.
3. The backend verifies its Controller permission.
4. The backend validates the action and parameters.
5. The backend creates a pending confirmation record **in memory only** (never persisted in SQLite as an executable pending request) and notifies the requesting device via `action.confirmation_required` (informational only).
6. The local MintDeck desktop application displays a confirmation dialog.
7. The dialog shows:
   - Action name.
   - Action parameters or relevant details.
   - Requesting device name.
   - Requesting device type.
   - Request time.
8. The local user explicitly approves or rejects the request (or the originating remote device may cancel its own pending request via `action.cancel`).
9. The backend executes the action only after local desktop approval.
10. The result (approved/executed, rejected, remote-cancelled, expired, or cancelled due to shutdown) is returned to the requesting device where still connected and recorded in persistent `audit_logs` and `action_logs`.

Pending dangerous operation storage, atomic state transitions, and shutdown rules:

- Pending dangerous operation requests must be kept **in memory only** inside a single synchronized confirmation registry (keyed by `execution_id`) and must never be persisted as executable requests in SQLite.
- **At-most-once execution guarantee (Atomic State Machine):**
  - Every pending request starts in `PendingConfirmation` and may execute **at most one** transition to a mutually exclusive resolution state:
    1. `ApprovedForExecution` (local desktop approval → dispatches Action Engine → terminal `success` or `failed`)
    2. `RejectedLocal` (local desktop rejection → terminal `rejected`)
    3. `CancelledRemote` (originating remote device `action.cancel` → terminal `cancelled`)
    4. `CancelledTimeout` (confirmation timer elapsed → terminal `cancelled`)
    5. `CancelledShutdown` (application shutdown → terminal `cancelled`)
  - Every transition acquires the registry's synchronization lock (or performs a single atomic remove/CAS out of the `PendingConfirmation` map). **Only the single caller that atomically removes the entry from `PendingConfirmation` wins.** Execution is dispatched exclusively by the caller that wins `PendingConfirmation → ApprovedForExecution`.
- **Ownership verification (mandatory before state mutation):**
  - On `action.cancel`, the backend must verify `pending_entry.origin_device_id == authenticated_session.device_id` before removing or mutating the entry.
  - If a device attempts to cancel another device's pending request, the entry remains untouched in `PendingConfirmation`, the caller receives `FORBIDDEN`, and an unauthorized cancellation attempt is recorded in persistent `audit_logs`.
- **Deterministic concurrency tie-break rules:**
  - **Shutdown always overrides approval:** Before `local_approve` can commit `ApprovedForExecution`, it must check the global atomic `shutting_down` flag under lock; if shutdown is active, `local_approve` fails closed and `CancelledShutdown` wins.
  - **Concurrent `action.cancel` vs. local approval (`first-commit-wins` at the atomic lock boundary):**
    - If `action.cancel` commits first: state becomes `CancelledRemote`, the desktop confirmation dialog is dismissed, the concurrent `local_approve` finds no pending entry and returns a safe notice ("Already cancelled by remote device"), and **the action does NOT execute**.
    - If `local_approve` commits first (and shutdown is not active): state becomes `ApprovedForExecution` and execution begins; the concurrent `action.cancel` finds the entry is no longer `PendingConfirmation`, receives `CONFLICT` (indicating the action was already approved/resolved), and does not claim cancellation succeeded.
    - If `timeout` commits first: `CancelledTimeout` wins and any subsequent `local_approve` or `action.cancel` fails safely with conflict/expired status.
- **Consistent terminal auditing:** Exactly one terminal `audit_logs` record (`confirmation.approved` + execution audit, `confirmation.rejected`, `confirmation.cancelled_remote`, `confirmation.expired`, or `confirmation.cancelled_shutdown`) and one terminal `action_logs` row are emitted by the winning transition—never duplicate or conflicting terminal records.
- All pending requests must be cancelled automatically during application shutdown, and each shutdown invalidation must be recorded in persistent `audit_logs` before closing SQLite.
- Application restart must never resume or execute an old pending operation.

Confirmation must expire after a short configurable timeout.

If the user rejects the request, the remote device sends `action.cancel`, the confirmation expires, or the application shuts down, the action must not execute.

Approval must be bound to:

- Exact action identifier.
- Exact action parameters.
- Requesting device.
- Unique request identifier.
- In-memory pending confirmation record.

Any change to the action or its parameters requires a new confirmation.

Remote devices cannot approve their own dangerous operations.

A remote device may only send `action.cancel` to cancel its own pending action request (never another device's request, and never to approve any action).

No remote message may ever substitute for local desktop approval (remote approval messages are forbidden).

### 7.5 Macro Security

Macros must:

- Have a configured sequence of operations.
- Validate each operation.
- Have a maximum execution duration.
- Support cancellation where possible.
- Avoid uncontrolled recursive execution.
- Apply action permission checks.
- Require local desktop confirmation if they contain dangerous operations.
- Be logged as an operation with relevant execution details.

Display server limitation:

- Macro keyboard injection is supported on X11 sessions (Linux Mint Cinnamon default).
- **Wayland macro keyboard injection is unsupported.** MintDeck must detect Wayland sessions, clearly report the unsupported status, and must not silently fall back to insecure (such as root/`uinput`) or unreliable injection methods.

## 8. Web and HTTP Action Security

Web actions can open URLs or send configured HTTP requests.

Requirements:

- Validate URL schemes.
- Reject dangerous or unsupported schemes.
- Restrict HTTP requests to explicitly configured destinations.
- Do not expose arbitrary internal network access through unrestricted remote requests.
- Prevent access to sensitive local services unless explicitly configured.
- Validate request methods, headers, and payload sizes.
- Never forward device credentials to unrelated destinations.

The implementation must consider server-side request forgery risks when executing HTTP actions.

## 9. WebSocket Security

WebSocket connections must follow the same authentication and authorization rules as REST.

Requirements:

- Require WSS (TLS) transport for all WebSocket connections; never allow plain WS.
- Authenticate each connection via an initial Client-to-Server `auth` message containing the device token sent over WSS within a short handshake timeout (e.g., 5 seconds).
- Never pass device tokens in WebSocket URLs or query parameters, and do not depend on custom browser WebSocket handshake headers.
- Do not send monitoring snapshots, updates, or dashboard data before `auth` succeeds and `connection.ready` is issued.
- Verify the device credential via constant-time HMAC-SHA256 verification.
- Check the device's current role on every protected message.
- Validate every incoming message.
- Reject unsupported message types (including any forbidden remote approval attempt).
- Enforce message size limits.
- Apply rate limits.
- Close invalid, timed-out, or revoked sessions immediately.
- Do not trust client-supplied device IDs.
- Prevent unauthorized subscriptions to protected monitoring channels.

A WebSocket connection must not retain permissions after the associated device has been revoked or downgraded.

## 10. Network Security

### 10.1 Default Network Scope

MintDeck operates on the local network by default.

- No public internet exposure.
- No automatic router port forwarding.
- No cloud relay.
- No external authentication service dependency.
- No unsolicited outbound network communication by default.
- Application updates are manual and optional: MintDeck checks for available updates only on explicit user action (or explicit opt-in) over HTTPS, notifies the user when a newer version is available, and never silently downloads or installs updates.

### 10.2 Network Binding

The server must use the configured network interface and port.

The default configuration must avoid unintended exposure on public network interfaces.

If the network interface changes or becomes unavailable, the application must handle the condition safely.

### 10.3 Firewall

The application must not silently disable or bypass the host firewall.

If a firewall rule is required, explain the necessary port and purpose to the user.

## 11. Input Validation and Abuse Protection

All external input must be considered untrusted.

Validate:

- JSON structure.
- String lengths.
- Numeric ranges.
- UUID formats.
- Enum values.
- Action parameters.
- File paths.
- URL values.
- Device identifiers.
- Dashboard configuration.
- WebSocket message types.

Protection must include:

- Rate limiting.
- Request size limits.
- Connection limits.
- Pairing attempt limits.
- Action execution limits.
- Safe error messages.

Invalid requests must not crash the application.

## 12. Audit Logging

MintDeck must record security-sensitive and operational events.

### 12.1 Events to Record

At minimum:

- Successful and failed authentication.
- Pairing request creation.
- Pairing approval and rejection.
- Device connection and disconnection.
- Device credential revocation.
- Role and permission changes.
- Action execution requests.
- Action confirmation, rejection, remote cancellation (`action.cancel`), timeout, and shutdown invalidation.
- Action execution results.
- Configuration changes.
- Backup, restore, and explicit local data deletion operations.
- Unauthorized access attempts.
- Security-related errors.

Security audit records must be persisted in SQLite (`audit_logs` table, see `DATABASE.md`).

### 12.2 Log Fields

Each audit event should contain:

- Event UUID.
- UTC timestamp.
- Origin device UUID, if known.
- Origin IP address, if available.
- Event category.
- Event type.
- Target resource, if applicable.
- Result.
- Failure reason, if applicable.
- Relevant non-secret metadata.

Never record:

- Reusable access tokens.
- Passwords.
- Private keys.
- Full pairing secrets.
- Sensitive command arguments unless explicitly sanitized and justified.

### 12.3 Retention

Audit logs must be retained for 30 days.

Older records must be deleted automatically.

The logging mechanism must not grow without bounds.

## 13. Secret and Backup Management

Backup archives must exclude reusable device credentials and other secrets by default.

Requirements:

- Do not export plaintext access credentials.
- Exclude `device_credentials` and `pairing_requests` rows from backup SQLite copies.
- Do not include the Local CA private key, server leaf private key, or host-local HMAC credential pepper key in ordinary backups.
- Never export the CA private key through any interface.
- Do not expose secrets in backup previews.
- Warn users before restoring configuration.
- Validate backup contents before applying them.
- Prevent path traversal during ZIP extraction.
- Do not overwrite active application files through a backup restore.
- Preserve database integrity.

If a backup requires security credentials, the application must use a separately designed secure export process requiring explicit user action.

## 14. Local Desktop Security

The desktop application must:

- Run under the current user's account.
- Avoid unnecessary root privileges.
- Keep Tauri frontend capabilities restricted.
- Expose only required Tauri commands.
- Validate all arguments passed to Tauri commands.
- Prevent untrusted remote content from accessing privileged desktop commands.
- Keep the remote dashboard isolated from desktop-specific privileges.
- Avoid exposing filesystem access to remote devices.

The remote web dashboard must never receive direct access to Tauri APIs or local database files.

Admin operations must only be accessible through the trusted local desktop application.

## 15. Security Failure Handling

If a security check fails:

- Deny the requested operation.
- Do not partially execute the action.
- Return a safe error response.
- Record the relevant security event.
- Preserve application stability.
- Avoid revealing sensitive internal details.

If the authentication or authorization subsystem fails, protected operations must fail closed.

If TLS verification fails, the application must not silently downgrade to an unencrypted connection.

## 16. Security Testing

### 16.1 Authentication

- Unapproved device cannot access protected endpoints.
- Invalid credential is rejected.
- Revoked credential is rejected immediately.
- Expired pairing request cannot be approved.
- Reused pairing code is rejected.
- Each device has an independent credential.

### 16.2 Pairing

- QR scanning alone does not grant access.
- Pairing requires local desktop approval.
- The desktop user must select the role manually.
- Admin is not available in the remote device role selector.
- Pairing requests expire correctly.
- Pairing replay attempts are rejected.

### 16.3 Authorization

- Viewer cannot execute actions.
- Controller cannot manage devices.
- Remote devices cannot perform Admin operations.
- Local desktop application can perform authorized Admin operations.
- Frontend manipulation cannot bypass backend permissions.
- Role changes take effect for existing sessions.

### 16.4 TLS and Certificate Security

- HTTPS and WSS are used exclusively for application communication.
- Invalid or untrusted certificates are rejected by the browser/OS TLS stack.
- Manual export of the public Local CA certificate works and never exports the CA private key.
- No HTTP certificate download helper exists.
- Out-of-band SHA-256 fingerprint verification during manual OS CA installation is documented and tested.
- Local Root CA replacement causes client browsers to reject the connection and require trust re-establishment.
- No automatic HTTP/WS fallback occurs.
- TLS compatibility is tested on actual target devices, including iPhone 4S with iOS 9 Safari.

### 16.5 Action Security

- Arbitrary shell execution is rejected.
- Invalid command parameters are rejected.
- Dangerous actions cannot execute without local desktop approval.
- Remote confirmation cannot approve a dangerous operation.
- Remote `action.cancel` cancels only the originating device's own pending request and is logged in `audit_logs`.
- Application shutdown cancels all in-memory pending dangerous operations and records invalidation in `audit_logs`; restart cannot execute prior pending requests.
- Modified action parameters invalidate previous confirmation.
- Expired confirmations cannot execute actions.
- Duplicate requests do not execute twice.
- Macro limits are enforced and Wayland macro keyboard injection reports unsupported clearly without fallback.

### 16.6 Network and WebSocket

- Unauthorized WebSocket connections are rejected.
- Revoked devices lose active WebSocket access.
- Invalid message types are rejected.
- Oversized messages are rejected.
- Rate limits are enforced.
- Unencrypted communication is not silently enabled.

### 16.7 Backup

- Secrets are excluded by default.
- Malformed archives are rejected.
- ZIP path traversal is prevented.
- Restore does not corrupt the database.

## 17. Acceptance Criteria

The security implementation is accepted only when:

1. Every remote device has an independent credential.
2. First-time pairing requires manual desktop approval.
3. The desktop user explicitly selects Viewer or Controller during pairing.
4. Remote devices cannot receive Admin privileges.
5. Admin management is restricted to the local desktop application.
6. Unapproved devices cannot access system information.
7. Revocation immediately terminates active access.
8. All protected endpoints enforce backend authorization.
9. Every dangerous operation requires local desktop confirmation.
10. Remote devices cannot approve their own dangerous operations.
11. Arbitrary remote shell execution is impossible.
12. Command execution follows an explicit allowlist.
13. REST and WebSocket communication use encrypted transport (HTTPS and WSS) with initial WebSocket authentication via `auth` over WSS.
14. A locally managed CA issues server leaf certificates while keeping the CA private key strictly on the desktop.
15. Manual export of the public CA certificate (with no HTTP download helper) and out-of-band SHA-256 fingerprint verification are supported and documented.
16. Local CA replacement is rejected by client OS/browser TLS stacks without silent fallback.
17. Security-sensitive events (including remote `action.cancel` and shutdown invalidation of in-memory pending confirmations) are recorded in persistent `audit_logs`.
18. Credentials, host pepper key, and private TLS/CA keys are excluded from ordinary backups.
19. Security tests pass.
20. iOS 9 Safari compatibility is tested without weakening transport security.
21. The application operates without public internet exposure or unsolicited outbound connections by default.

## 18. Final Approved Security Decisions

The following decisions have been explicitly approved (including Phase 0 refinements Q1–Q9) and must not be changed without user approval.

### Decision 1: Dangerous Operation Confirmation (Updated with Q2 & Q6)

**Approved: Local desktop confirmation only; in-memory pending queue; remote `action.cancel` only.**

- Every dangerous operation requested remotely must be approved through the local MintDeck desktop application.
- Remote devices cannot approve dangerous operations (remote approval messages are forbidden).
- A remote device may send `action.cancel` solely to cancel its own pending action request.
- Pending dangerous operation requests are kept **in memory only** (never persisted as executable requests), are cancelled on application shutdown, and every cancellation/invalidation is recorded in persistent `audit_logs`.

### Decision 2: Initial Device Role (Updated with Q5)

**Approved: Manual role selection during pairing + `claim_secret` one-time token delivery + HMAC-SHA256 verification.**

- During first-time pairing approval, the local desktop user explicitly selects the remote device's role (`Viewer` or `Controller`; no automatic role assignment).
- Pairing uses a short-lived single-use pairing code and one-time `claim_secret` to deliver a 256-bit cryptographically random device token once after approval.
- Device credentials are verified via constant-time `HMAC-SHA256` against a host-local pepper key; plaintext tokens are never stored in SQLite.
- WebSocket sessions authenticate via an initial `auth` message over WSS.

### Decision 3: Admin Privileges (Reinforced by Q1)

**Approved: Admin is restricted exclusively to the local desktop application.**

- Remote phones, tablets, and computers cannot be assigned Admin privileges.
- All administrative management (pairing approval, device management, revocation, role changes, dashboards, settings, backups) must be performed exclusively through the local MintDeck desktop application via local Tauri IPC commands.
- No remote Admin REST or WebSocket endpoints may exist.

### Decision 4: TLS Certificate Management (Updated with Q3 & Q4)

**Approved: Locally managed CA + OS certificate trust + manual public CA export with visual fingerprint verification.**

- MintDeck operates a locally managed per-installation Certificate Authority whose private key never leaves the desktop application and is never exported.
- The desktop application supports exporting the **public** CA certificate for secure manual transfer and OS/browser trust installation. **Do not implement an HTTP certificate download helper.**
- Out-of-band SHA-256 fingerprint verification is supported during manual trust installation; MintDeck does not claim that ordinary browser JavaScript can inspect or pin TLS certificates, nor that QR fingerprint display alone provides certificate pinning.
- OS/browser-specific trust steps and limitations (including iOS 9 Safari) must be documented and technically validated before implementation.
- Certificate validation failures must never result in silent unencrypted HTTP/WS fallback.

These decisions are final and approved. Implementation must follow them exactly.