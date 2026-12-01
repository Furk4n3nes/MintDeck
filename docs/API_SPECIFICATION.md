# API Specification

**Document:** API_SPECIFICATION.md  
**Project:** MintDeck  
**Version:** 1.1  
**Status:** Aligned with Phase 0 approved decisions  

## 1. Purpose

This document defines the remote communication contract between the MintDeck desktop application and remote devices (`Viewer` and `Controller`) connected through the local network.

The API is hosted by the embedded Rust (Axum + Tokio) backend inside the Tauri v2 desktop application.

The remote API consists of:

- REST API over **HTTPS** for pairing, dashboard retrieval, monitoring queries, and permitted action execution.
- WebSocket API over **WSS** for authenticated real-time monitoring, connection status, action execution/results, and pending action cancellation (`action.cancel`).
- JSON as the standard data exchange format.

Remote clients must never access the SQLite database directly.

Local administrative operations (Admin role) are **never** exposed over the LAN REST or WebSocket API; they are invoked exclusively through local Tauri IPC commands inside the MintDeck desktop application.

## 2. General API Rules

### 2.1 Base URL and Private LAN Transport

> **MintDeck yalnızca kullanıcının özel yerel ağı içerisinde kullanılmak üzere tasarlanmıştır. Ağ iletişimi HTTP + WebSocket üzerinden gerçekleştirilir. TLS, HTTPS, WSS ve sertifika yönetimi ürün kapsamında bulunmaz.**

Default HTTP REST base address:

`http://<HOST_IP>:<PORT>/api/v1`

Default WS WebSocket endpoint:

`ws://<HOST_IP>:<PORT>/api/v1/ws`

Default port:

`8765`

The host IP and port must be configurable through local desktop application settings.

The server binds strictly to the selected private IPv4 LAN interface and unconditionally refuses `0.0.0.0`.

Transport and network change rules:

- All remote REST and WebSocket communication uses plain HTTP and WS on the user's private local network. HTTP/WS traffic is **unencrypted** (see `SECURITY.md` §5.2).
- Every HTTP request must carry a valid `Host: <HOST_IP>:<PORT>` header; every WebSocket upgrade must carry a valid `Origin: http://<HOST_IP>:<PORT>` header. Permissive CORS is not enabled.
- When the bound LAN IP or port changes, the server closes active WebSocket sessions cleanly and rebinds to the new address/port. Because browser `localStorage` is origin-scoped (`http://<HOST_IP>:<PORT>`), navigating to a new IP or port starts a fresh browser origin and requires re-pairing (a router DHCP reservation or static LAN IP is recommended). mDNS/`.local` discovery and device re-link flows are out of current scope.

### 2.2 Data Format

- Request format: JSON
- Response format: JSON
- Character encoding: UTF-8
- Timestamp format: UTC Unix milliseconds
- Resource identifiers: UUID
- Boolean values: JSON boolean

Example response:

```json
{
  "success": true,
  "data": {},
  "error": null,
  "timestamp": 1795600000000
}
```

### 2.3 API Versioning

All REST endpoints must use the `/api/v1` prefix.

Breaking API changes require a new version.

### 2.4 Common Error Format

```json
{
  "success": false,
  "data": null,
  "error": {
    "code": "UNAUTHORIZED",
    "message": "Authentication required"
  },
  "timestamp": 1795600000000
}
```

Standard error codes:

- `BAD_REQUEST`
- `UNAUTHORIZED`
- `FORBIDDEN`
- `NOT_FOUND`
- `CONFLICT`
- `RATE_LIMITED`
- `VALIDATION_ERROR`
- `ACTION_FAILED`
- `SERVER_ERROR`
- `SERVICE_UNAVAILABLE`

Use appropriate HTTP status codes.

### 2.5 Public Onboarding vs. Authenticated Routes

Only the following routes may be accessed without an existing device token (all over HTTPS, strictly rate-limited, returning zero system telemetry or protected configuration):

- `GET /dashboard` and static remote dashboard assets (`/dashboard/css/*`, `/dashboard/js/*`, `/dashboard/assets/*`)
- `POST /api/v1/pairing/request`
- `POST /api/v1/pairing/status`
- `POST /api/v1/pairing/claim`

Every other `/api/v1/*` REST endpoint and `/api/v1/ws` requires a valid, non-revoked remote device token (`Viewer` or `Controller`).

## 3. Authentication

### 3.1 Device Authentication

Every approved remote device must authenticate using its own 256-bit cryptographically random device-specific token formatted as `<credential_id>.<secret>`.

Authentication must not rely on IP address alone.

Credentials must:

- Be unique per device and generated via OS CSPRNG (256-bit secret).
- Be issued only after local desktop approval with explicit `Viewer` or `Controller` role selection.
- Be delivered **once** via `POST /api/v1/pairing/claim` authenticated with a one-time `claim_secret`.
- Be stored server-side solely as an `HMAC-SHA256(host_pepper, secret)` verifier in SQLite (never plaintext).
- Be verified in constant time while checking device and credential revocation/expiration status.
- Never be returned in ordinary API responses or written to logs.
- Be invalidated immediately (along with all active WebSocket sessions) when a device is revoked.

### 3.2 REST and WebSocket Authentication Mechanisms

Authenticated HTTPS REST requests use:

`Authorization: Bearer <DEVICE_TOKEN>`

Authenticated WSS WebSocket connections use an **initial Client-to-Server `auth` message** sent over `wss://` immediately after connecting (within a short handshake timeout, e.g., 5 seconds), because browser `WebSocket` APIs cannot set custom `Authorization` headers.

Do not put reusable access tokens or `claim_secret` values in URLs or query parameters.

The complete credential lifecycle (issuance, delivery, storage, verification, failure handling, replay prevention, rotation/revocation, and session invalidation) is defined in `SECURITY.md` §3.2–3.3.

### 3.3 Remote Roles

Only **two** permission levels exist for remote devices:

| Remote Role | Permissions |
|---|---|
| `Viewer` | View assigned dashboards, server status/info, current monitoring snapshots, live monitoring updates, and permitted historical monitoring data |
| `Controller` | All `Viewer` permissions + execute permitted actions, query own execution status, and cancel own pending dangerous action (`action.cancel`) |

**Admin is NOT a remote API role.** Administrative privileges exist exclusively in the local MintDeck desktop application via local Tauri IPC commands. Remote devices can never be assigned `Admin` and can never invoke administrative operations over the LAN API.

Every endpoint and WebSocket message must enforce its permission requirements on the Rust backend.

Hiding a button in the frontend is not an authorization mechanism.

## 4. REST API Endpoints

### 4.1 Server Information

#### GET `/api/v1/server/status`

Returns server status.

Permission: `Viewer` (minimum authenticated remote role).

Example:

```json
{
  "success": true,
  "data": {
    "status": "running",
    "version": "1.0.0",
    "uptime_ms": 3600000,
    "connected_devices": 2
  },
  "error": null,
  "timestamp": 1795600000000
}
```

#### GET `/api/v1/server/info`

Returns basic system and server information available to the requesting role.

Permission: `Viewer`.

### 4.2 Local-Only Administrative Operations (Not Exposed Over LAN REST)

Per `SECURITY.md` Decision 3 (Q1), administrative operations must **never** be exposed via LAN REST or WebSocket endpoints. The following Admin operations exist **exclusively** as local Tauri IPC commands callable only by the local MintDeck desktop frontend:

- List registered and connected devices, inspect device details.
- Approve or reject pending pairing requests (with mandatory explicit `Viewer` or `Controller` role selection).
- Rename devices, change remote device roles (`Viewer` / `Controller`), disconnect active sessions, rotate or revoke device credentials.
- Approve or reject in-memory pending dangerous-action confirmations.
- Create, edit, clone, rename, and delete dashboards, profiles, buttons, and action allowlists.
- Modify application settings, network interface/port, and update checks.
- Export the public Local CA certificate (never the CA private key) and trigger Local CA rotation.
- Create/preview/restore backups and perform explicitly confirmed complete local data deletion.
- View persistent action logs and security audit logs.

### 4.3 Pairing

#### QR Pairing Payload Format

The desktop application generates a short-lived, single-use `pairing_code` and encodes only temporary pairing connection data in the QR code, for example:

`https://<HOST_IP>:<PORT>/dashboard?pair=<TEMPORARY_PAIRING_CODE>`

Rules:

- The QR code must never contain a reusable device token, `claim_secret`, Admin credential, or private key.
- Scanning the QR code only pre-fills the server address and temporary `pairing_code` to initiate a pairing request.
- Fingerprint verification during manual CA setup must not assume every OS installer displays SHA-256 (users verify via OS installer details where available and/or a separate trusted tool such as `openssl` or `sha256sum`); QR display alone does not perform browser-level TLS certificate pinning (see `SECURITY.md` §5.3–5.4).

#### POST `/api/v1/pairing/request`

Creates a pending pairing request.

Permission: Unauthenticated (rate-limited, HTTPS only).

The remote client generates a high-entropy one-time `claim_secret` (>= 256 bits, base64url) locally in memory and submits it over HTTPS along with the temporary single-use `pairing_code`.

Example request:

```json
{
  "pairing_code": "TEMPORARY_SINGLE_USE_CODE",
  "claim_secret": "CLIENT_GENERATED_256BIT_BASE64URL_SECRET",
  "device_name": "iPhone",
  "device_type": "phone",
  "client_version": "1.0.0"
}
```

Rules:

- The `pairing_code` is single-use and short-lived; reusing, guessing, or submitting an expired code is rejected and rate-limited.
- The backend stores only `claim_secret_hash = HMAC-SHA256(pairing_hmac_key, request_id || ":" || claim_secret)` in `pairing_requests`, using an **ephemeral per-process in-memory 256-bit `pairing_hmac_key`** generated via OS CSPRNG at startup, never written to disk or backups, and zeroized on shutdown (Decision A — Option A Approved, separate from `host_pepper`; see `SECURITY.md` §3.2). Prior pairing requests automatically become invalid across application restarts, requiring a fresh pairing request.
- If `pairing_hmac_key` is unavailable or fails initialization, pairing endpoints must fail closed (`503 SERVICE_UNAVAILABLE` / `500 SERVER_ERROR`), record a security error in `audit_logs`, and never fall back to plaintext, raw `host_pepper`, or unkeyed verification.
- This endpoint never grants access to monitoring data, dashboards, or actions.

Example response:

```json
{
  "success": true,
  "data": {
    "request_id": "UUID",
    "status": "pending",
    "expires_at": 1795600300000
  },
  "error": null,
  "timestamp": 1795600000000
}
```

#### POST `/api/v1/pairing/status`

Checks the current status of a pairing request without placing secrets in URLs.

Permission: Unauthenticated caller proving possession of `(request_id, claim_secret)` over HTTPS (rate-limited).

Example request:

```json
{
  "request_id": "UUID",
  "claim_secret": "CLIENT_GENERATED_256BIT_BASE64URL_SECRET"
}
```

Example response:

```json
{
  "success": true,
  "data": {
    "request_id": "UUID",
    "status": "pending",
    "expires_at": 1795600300000
  },
  "error": null,
  "timestamp": 1795600000000
}
```

Possible statuses:

- `pending`
- `approved` (ready for one-time claim)
- `claimed`
- `rejected`
- `expired`

Rules:

- Verify `claim_secret` in constant time against `claim_secret_hash` before returning status.
- Never reveal system information or device tokens from this endpoint.

#### POST `/api/v1/pairing/claim`

Completes pairing and delivers the device-specific token **exactly once** after local desktop approval.

Permission: Unauthenticated caller proving possession of `(request_id, claim_secret)` over HTTPS (rate-limited).

Example request:

```json
{
  "request_id": "UUID",
  "claim_secret": "CLIENT_GENERATED_256BIT_BASE64URL_SECRET"
}
```

Example response:

```json
{
  "success": true,
  "data": {
    "device_id": "UUID",
    "role": "controller",
    "device_token": "<credential_id>.<256bit_base64url_secret>"
  },
  "error": null,
  "timestamp": 1795600005000
}
```

Rules:

- Succeeds only if the pairing request is in `approved` state, not expired, and `claim_secret` matches `claim_secret_hash` in constant time.
- Atomically marks the pairing request `claimed`, clears `claim_secret_hash`, and records a persistent audit log event.
- Any subsequent claim attempt with the same `request_id` is rejected (`CONFLICT` or `UNAUTHORIZED`) and audited as a replay attempt.

### 4.4 Dashboards

#### GET `/api/v1/dashboards`

Returns dashboards available to the requesting device in the standard response envelope (`data.dashboards`).

Permission: `Viewer` or `Controller`.

#### GET `/api/v1/dashboards/active`

Returns the active dashboard configuration resolved for the requesting device (`dashboard`, `profile`, and `buttons` with their configured `action`).

Permission: `Viewer` or `Controller`.

Selection priority:

1. Device-specific `device` profile override for the active dashboard.
2. `shared` profile configuration for the active dashboard.

If no device-specific configuration exists, the `shared` configuration is used.

#### GET `/api/v1/dashboards/{dashboard_id}`

Returns dashboard metadata and layout resolved for the requesting device (`device` profile prioritized over `shared`), or `404 NOT_FOUND` if not found.

Permission: `Viewer` or `Controller`.

#### POST `/api/v1/dashboards/{dashboard_id}/buttons/{button_id}/execute`

Executes the action assigned to a dashboard button (canonical button-triggered endpoint).

Permission: `Controller` (`Viewer` requests return `403 FORBIDDEN` and are logged in `audit_logs`).

Example request:

```json
{
  "request_id": "UUID"
}
```

The backend:

- Verifies device authentication and `Controller` permission.
- Verifies the button exists on a profile accessible to the requesting device for `dashboard_id` and loads its configured action.
- Validates all parameters against the action type, Wayland/session rules, URL scheme/SSRF rules, and command allowlist rules (`400 BAD_REQUEST` or `422 UNSUPPORTED` on invalid/unsupported requests).
- Enforces idempotency on `(device_id, request_id)` via `action_logs` to prevent duplicate execution.
- Checks whether the action is dangerous; if so, creates an **in-memory** pending confirmation record in `PendingConfirmationRegistry` for local desktop approval (never persisted as an executable request) and returns `status: "pending_confirmation"`.
- Records terminal outcomes in persistent `action_logs` and `audit_logs`.

Dangerous operations never execute before local desktop approval is obtained (see `SECURITY.md` §7.4).

### 4.5 Actions

#### POST `/api/v1/actions/execute`

Executes an authorized configured action by `action_id` using the same validation, `(device_id, request_id)` idempotency, and local confirmation pipeline as button execution.

Permission: `Controller` (`Viewer` requests return `403 FORBIDDEN` and are logged in `audit_logs`).

Example request:

```json
{
  "request_id": "UUID",
  "action_id": "UUID"
}
```

Example response (immediate execution):

```json
{
  "success": true,
  "data": {
    "status": "executed",
    "execution_id": "UUID",
    "cached": false,
    "result_json": "{\"ok\":true}"
  },
  "error": null,
  "timestamp": 1795600000000
}
```

Example response (dangerous action awaiting local desktop approval):

```json
{
  "success": true,
  "data": {
    "status": "pending_confirmation",
    "execution_id": "UUID",
    "expires_at_ms": 1795600060000
  },
  "error": null,
  "timestamp": 1795600000000
}
```

Possible execution statuses (aligned with `DATABASE.md` §6.10):

- `pending_confirmation` (transient in-memory state awaiting local desktop approval; cancelled automatically on shutdown)
- `running` (transient runtime execution state)
- `success` (terminal, persisted in `action_logs`)
- `failed` (terminal, persisted in `action_logs`)
- `rejected` (terminal — denied by authorization, validation, or local desktop rejection; persisted in `action_logs`)
- `cancelled` (terminal — cancelled by originating device via `action.cancel`, timed out, or invalidated on shutdown; persisted in `action_logs`)

The backend must never accept arbitrary unauthenticated shell commands.

#### GET `/api/v1/actions/{execution_id}`

Returns the execution status and sanitized result (`execution_id`, `action_id`, `action_type`, `status`, `result_json`, `failure_reason`, `executed_at`, `duration_ms`) of an action initiated by the requesting device.

Permission: `Controller` (strictly scoped to executions owned by the requesting `device_id`; queries for another device's `execution_id` or missing IDs return `404 NOT_FOUND`; local Admin views all execution logs via Tauri IPC).

### 4.6 Monitoring

#### GET `/api/v1/monitoring/current`

Returns the latest available monitoring snapshot.

Permission: `Viewer`.

Example response:

```json
{
  "success": true,
  "data": {
    "cpu": {
      "usage_percent": 24.5,
      "temperature": 52,
      "frequency_mhz": 1800
    },
    "memory": {
      "total_bytes": 16000000000,
      "used_bytes": 8000000000,
      "free_bytes": 8000000000
    },
    "network": {
      "upload_bytes_per_second": 12000,
      "download_bytes_per_second": 85000
    }
  },
  "error": null,
  "timestamp": 1795600000000
}
```

Unavailable hardware metrics must be represented as `null`, not fabricated values.

The response may contain additional fields for GPU, disk, fan, process, and system information.

#### GET `/api/v1/monitoring/history`

Returns historical monitoring data across the 24-hour `60s` roll-up / `10s` split boundary.

Permission: `Viewer` or `Controller` (`Authorization: Bearer <TOKEN>`).

Query parameters:

- `from` (required): start timestamp in UTC Unix milliseconds (`from < to`, non-negative, not in the future).
- `to` (required): end timestamp in UTC Unix milliseconds (`to - from <= 7 days`, `to <= now + 60_000`).
- `series` (required unless `metric` is provided): comma-separated list of `metric_key` or `metric_key|source` (1 to 8 series per request, e.g. `cpu.usage,disk.read_speed|disk:total,network.download_speed|net:eth0`).
- `metric` + optional `source`: shorthand for a single series when `series` is omitted.

Strict 14-metric allowlist:

- `cpu.usage`, `cpu.frequency`, `cpu.temperature` (`source`: `""`)
- `memory.used`, `memory.total`, `memory.usage_percent` (`source`: `""`)
- `gpu.usage`, `gpu.temperature`, `gpu.vram_used`, `gpu.vram_total` (`source`: `"gpu:<id>"`)
- `disk.read_speed`, `disk.write_speed` (`source`: `"disk:total"`)
- `network.download_speed`, `network.upload_speed` (`source`: `"net:total"` or `"net:<if_name>"`)

Downsampling & limits:

- Enforces the 7-day retention window (`MAX_HISTORY_RANGE_MS = 604_800_000`).
- Maximum **8** `(metric_key, source)` series per request (`400 BAD_REQUEST` otherwise).
- Each series is deterministically downsampled to at most **500** points (`max_points_per_series: 500`, `downsampled: true` when reduced), preserving `sample_count`-weighted `avg_value`, true `min_value`/`max_value`, and derived `status` (`ok`, `partial`, `error`).

Response envelope:

```json
{
  "success": true,
  "data": {
    "from_ms": 1795600000000,
    "to_ms": 1795603600000,
    "max_points_per_series": 500,
    "series": [
      {
        "metric_key": "cpu.usage",
        "source": "",
        "unit": "%",
        "downsampled": false,
        "points": [
          {
            "recorded_at": 1795600000000,
            "avg_value": 24.5,
            "min_value": 18.0,
            "max_value": 34.2,
            "sample_count": 10,
            "error_count": 0,
            "bucket_secs": 10,
            "status": "ok"
          }
        ]
      }
    ]
  },
  "error": null,
  "timestamp": 1795603600123
}
```

#### GET `/api/v1/monitoring/history/sources`

Discovers distinct `(metric_key, source, unit)` series available within `[from, to]`.

Permission: `Viewer` or `Controller` (`Authorization: Bearer <TOKEN>`).

Query parameters: `from`, `to` (UTC Unix milliseconds, max 7 days).

#### GET `/dashboard/js/charts.js`

Serves the static pure-ES5 2D Canvas chart engine (`application/javascript; charset=utf-8`) shared by the desktop UI and the iOS 9 Safari-compatible LAN dashboard.

## 5. WebSocket API

### 5.1 Endpoint

`wss://<HOST_IP>:<PORT>/api/v1/ws`

The WebSocket connection provides real-time updates to authenticated `Viewer` and `Controller` devices over TLS (WSS). Plain `ws://` is prohibited.

### 5.2 Connection Lifecycle

1. Remote device opens a `wss://` connection to `/api/v1/ws` (TLS certificate validated by the client OS/browser against the installed Local CA).
2. Within the handshake timeout (default 5 seconds), the client sends a Client-to-Server `auth` message containing its `device_token`.
3. Backend verifies the token via constant-time `HMAC-SHA256`, confirms the device and credential are not revoked/expired, and loads the device's current role (`viewer` or `controller`).
4. Before `auth` succeeds, the server sends no monitoring or dashboard data and rejects all other message types.
5. On successful authentication, the server registers the session in the runtime session manager, sends `connection.ready` (including `device_id` and `role`), and delivers an initial `monitoring.snapshot`.
6. Client may send permitted requests according to its current role (`Viewer` or `Controller`).
7. Server closes the connection immediately if authentication fails or times out, if the device is revoked locally, or during application shutdown. If a local Admin changes the device's role, the new role is enforced on the active session immediately without waiting for reconnect.

### 5.3 Standard Message Envelope

All WebSocket messages must use a consistent JSON structure.

```json
{
  "type": "monitoring.update",
  "request_id": null,
  "timestamp": 1795600000000,
  "data": {}
}
```

Fields:

- `type`: message type.
- `request_id`: request correlation identifier (UUID), when applicable.
- `timestamp`: UTC Unix milliseconds.
- `data`: message payload.

### 5.4 Server-to-Client Messages

Supported message types:

| Message type | Purpose |
|---|---|
| `connection.ready` | Connection authenticated and ready (includes `device_id`, `role`) |
| `monitoring.update` | Updated monitoring values (changed fields) |
| `monitoring.snapshot` | Initial full monitoring snapshot after authentication |
| `device.status` | Device role or connection status changed |
| `dashboard.updated` | Dashboard configuration resolved for the authenticated device's own profile (`device` override > `shared`), sent in response to `dashboard.refresh` and pushed live to all authenticated WS sessions after local desktop dashboard/button mutations (add, move, edit, delete, profile reset) |
| `action.result` | Action execution result (`status`: `"success"` with `execution_id`, `cached`, `result`; or `"cancelled"` with `execution_id`) |
| `action.confirmation_required` | Informational notice that a dangerous action is awaiting local desktop approval (`execution_id`, `status: "pending_confirmation"`, `expires_at_ms`; cannot be approved remotely) |
| `server.warning` | Important server warning (e.g., shutdown notice) |
| `server.error` | Server-side error |
| `pong` | Heartbeat response |

Example monitoring update:

```json
{
  "type": "monitoring.update",
  "request_id": null,
  "timestamp": 1795600000000,
  "data": {
    "cpu": {
      "usage_percent": 24.5,
      "temperature": 52
    },
    "memory": {
      "used_bytes": 8000000000
    }
  }
}
```

Only relevant changed values should be sent when possible.

The first successful connection must receive a complete monitoring snapshot after `connection.ready`.

### 5.5 Client-to-Server Messages

Supported message types:

| Message type | Required Role | Purpose |
|---|---|---|
| `auth` | Unauthenticated (initial frame only) | Authenticate the WSS connection using `device_token` |
| `ping` | `Viewer` | Connection heartbeat |
| `monitoring.subscribe` | `Viewer` | Subscribe to monitoring updates |
| `monitoring.unsubscribe` | `Viewer` | Stop receiving monitoring updates |
| `dashboard.refresh` | `Viewer` / `Controller` | Request refreshed active dashboard configuration (`dashboard.updated`) |
| `action.execute` | `Controller` | Request execution of a configured action by `action_id` or `(dashboard_id, button_id)` with optional `request_id` |
| `action.cancel` | `Controller` | Cancel **this device's own** in-memory pending dangerous action request (`execution_id`; never approves) |

Example `auth` message (sent immediately after `ws://` open):

```json
{
  "type": "auth",
  "request_id": "UUID",
  "timestamp": 1795600000000,
  "data": {
    "device_token": "<credential_id>.<256bit_base64url_secret>"
  }
}
```

Example `action.execute` message:

```json
{
  "type": "action.execute",
  "request_id": "UUID",
  "data": {
    "dashboard_id": "UUID",
    "button_id": "UUID"
  }
}
```

Example `action.cancel` message:

```json
{
  "type": "action.cancel",
  "request_id": "UUID_OF_PENDING_ACTION_REQUEST",
  "timestamp": 1795600005000,
  "data": {
    "execution_id": "UUID"
  }
}
```

Rules:

- Every client message must be validated against the authenticated device's current role (`Viewer` or `Controller`).
- Remote devices must **never** be allowed to approve or reject dangerous operations; forbidden approval message types (`action.confirmation`, `action.approve`, `action.reject`) are immediately rejected with `server.error` (`FORBIDDEN`) and logged in `audit_logs` (`action_remote_approval_forbidden`).
- **`action.cancel` ownership, atomicity, and concurrency rules (see `SECURITY.md` §7.4):**
  - The backend first verifies `pending_entry.origin_device_id == authenticated_session.device_id`. If the pending action belongs to another device, the backend does **not** mutate state, sends `server.error` with code `FORBIDDEN`, and logs an unauthorized attempt in `audit_logs`.
  - Transitions out of in-memory `PendingConfirmation` (`ApprovedForExecution`, `RejectedLocal`, `CancelledRemote`, `CancelledTimeout`, `CancelledShutdown`) are serialized through a single atomic registry lock/remove operation so a pending action executes **at most once**.
  - **Concurrent `action.cancel` vs. local approval (`first-commit-wins`, shutdown overrides approval):**
    - If `action.cancel` commits first, the entry transitions to `CancelledRemote`, the desktop confirmation prompt is dismissed, the concurrent local approval fails safely without executing the action, one `audit_logs` (`confirmation.cancelled_remote`) and one `action_logs` (`cancelled`) record are written, and the client receives `action.result` (`status: "cancelled"`).
    - If local approval commits first (and shutdown is not active), execution proceeds and the concurrent `action.cancel` receives `server.error` with code `CONFLICT` (never falsely reporting `cancelled`).
    - If timeout or application shutdown commits first, `CancelledTimeout` or `CancelledShutdown` wins and any subsequent `action.cancel` or local approval is rejected safely without executing the action.

### 5.6 Heartbeat

The server and client must use a heartbeat mechanism to detect broken connections.

- Heartbeat messages must be lightweight.
- A disconnected client must not keep an active session indefinitely.
- Reconnection must use the existing device authentication process.
- The server must clean up stale sessions.

Heartbeat intervals and timeout values must be configurable internally and validated during performance testing.

### 5.7 Reconnection

Remote clients must automatically attempt reconnection after an unexpected connection loss.

Reconnection requirements:

- Use increasing retry delays.
- Avoid unlimited rapid reconnection attempts.
- Reauthenticate after reconnecting.
- Request a fresh monitoring snapshot.
- Refresh dashboard state when necessary.
- Never automatically repeat an action just because the connection was interrupted.

Action requests must use unique `request_id` values.

## 6. Idempotency and Duplicate Prevention

Action execution must be protected against duplicate requests.

Every action request must include a unique UUID `request_id`.

The backend must:

1. Check whether the request ID has already been processed.
2. Return the previous result if the same request is received again.
3. Never execute the same request twice.
4. Persist enough information to prevent duplicate execution across relevant reconnect scenarios.

The idempotency scope must include the authenticated device.

This is especially important for shutdown, restart, macro, and other non-repeatable actions.

## 7. Rate Limiting

Rate limits must be applied to:

- Pairing requests.
- Authentication attempts.
- Failed authentication attempts.
- Action execution requests.
- Other resource-intensive endpoints.

Limits must be configurable and enforced by the backend.

Repeated suspicious requests must generate security audit events.

## 8. Static Dashboard Assets

The embedded HTTPS server serves the remote dashboard frontend.

Example route:

`/dashboard`

Static assets must be bundled with the application.

The frontend must not require an external CDN or internet connection.

All remote dashboard resources must work over the local network via HTTPS.

MintDeck must not provide an HTTP CA-certificate download helper; public CA certificate export and transfer are handled manually from the desktop application.

## 9. Legacy Browser Compatibility

The remote dashboard must support iOS 9 Safari, including iPhone 4S.

Requirements:

- Use pure ES5-compatible JavaScript (no ES6 syntax, no `window.fetch`, no reliance on native `Promise`; use `XMLHttpRequest` and ES5 callbacks).
- Avoid unsupported JavaScript syntax and APIs; wrap `localStorage` access in `try/catch` for iOS 9 Private Browsing.
- Use class-based theme stylesheets (not CSS custom properties, which are absent on iOS 9.0–9.2).
- Do not depend on CSS Grid; use deterministic JS-calculated coordinate layout (for `1x1`, `2x1`, `1x2`, `2x2` tiles) and `-webkit-` prefixed Flexbox fallbacks where appropriate.
- Use `wss://` over OS-trusted Local CA certificates, with application-level `ping`/`pong` watchdog and `focus`/`pageshow`/`visibilitychange` reconnection triggers for iOS background suspension.
- Feature-detect fullscreen and wake APIs (hide unsupported fullscreen button on iOS 9 and document Add to Home Screen / Auto-Lock behavior).
- Keep JSON payloads and frontend processing lightweight.
- Test on an actual iPhone 4S running iOS 9 Safari.

The API must remain independent of frontend framework choices.

## 10. Performance Requirements

- Monitoring updates should target a one-second interval.
- Only connected clients should receive live updates.
- The monitoring pipeline must be shared; each client must not trigger its own hardware polling.
- Send changed values instead of repeatedly transmitting unchanged full snapshots.
- Avoid excessive JSON payload sizes.
- Historical data must be retrieved on demand.
- Slow clients must not block other connected clients.
- The system must support at least five simultaneous devices.

## 11. API Security Requirements

- Every protected endpoint must authenticate the requesting device.
- Every request must be authorized by role and resource ownership.
- Validate all request bodies and query parameters.
- Never trust client-supplied device IDs as proof of identity.
- Never expose database credentials or access tokens.
- Never expose unrestricted shell execution.
- Do not leak sensitive information in error responses.
- Apply security checks to both REST and WebSocket messages.
- Log important security events.

Detailed credential storage, transport security, pairing authorization, and dangerous-action confirmation rules are defined in `SECURITY.md`.

## 12. Implementation Requirements

The API implementation must follow the modular Rust architecture.

Suggested responsibilities:

- `server/rest`: REST endpoint handlers.
- `server/websocket`: WebSocket connection and message handling.
- `server/middleware`: Authentication, authorization, rate limiting.
- `server/dto`: Request and response structures.
- `server/errors`: Standard API errors.
- `server/routes`: API route registration.
- `devices`: Device identity and session management.
- `dashboard`: Dashboard retrieval and configuration.
- `actions`: Action validation and execution.
- `monitoring`: Monitoring snapshots and subscriptions.
- `security`: Authentication and permission enforcement.
- `database`: Repository and persistence operations.

Handlers must not contain business logic that belongs to other modules.

Database access must go through repository or service interfaces.

## 13. Acceptance Criteria

The API implementation is accepted only when:

1. All REST and WebSocket endpoints run exclusively over HTTPS/WSS and follow this specification (with zero remote Admin endpoints and no HTTP CA download helper).
2. WebSocket messages use the standard envelope and authenticate via an initial `auth` message over WSS.
3. Pairing uses short-lived single-use codes, one-time `claim_secret` verification, and single-use `POST /api/v1/pairing/claim` token delivery.
4. `Viewer` and `Controller` authentication and role checks (including immediate live role downgrades) are enforced by the backend.
5. Unapproved devices cannot access monitoring information or protected dashboards.
6. Revoked devices lose active WebSocket and REST access immediately.
7. Remote devices can never approve dangerous operations; `action.cancel` cancels only the requesting device's own in-memory pending request.
8. Duplicate action requests cannot cause duplicate execution (`(device_id, request_id)` idempotency).
9. Monitoring updates are delivered to connected devices without needlessly transmitting unchanged values.
10. Reconnection does not repeat previous actions.
11. Dashboard assets work over local HTTPS without internet access.
12. iOS 9 Safari compatibility is verified on real hardware.
13. At least five simultaneous devices can connect.
14. API errors follow the common error format and security-sensitive operations are recorded in persistent `audit_logs`.
15. All endpoints and message types have automated tests.