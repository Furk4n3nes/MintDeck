# AGENTS.md

# MintDeck – AI Agent Development Instructions

## 1. Project Overview

MintDeck is a lightweight Linux desktop application that provides system monitoring, remote dashboards, and controlled remote actions.

The application runs on **Linux Mint 22.x** and **Ubuntu 24.04 LTS and newer supported releases**. Do not claim compatibility with untested older versions.

Its main components are:

- A native desktop application built with **Tauri v2** (WebKitGTK 4.1 on Linux) and Rust.
- An embedded backend running inside the desktop application process.
- An encrypted LAN server using Axum, Tokio (single shared runtime), and TLS backed by a locally managed CA (HTTPS + WSS).
- A single SQLite database (WAL mode).
- A vanilla HTML, CSS, and JavaScript desktop frontend.
- A browser-based remote dashboard for phones, tablets, and computers (ES5-compatible for iOS 9 Safari).

The application must prioritize security, stability, low resource consumption, and compatibility.

## 2. Mandatory First Step: Read Project Documentation

Before performing any implementation task, inspect the relevant project documents.

The documentation directory is the primary source of project requirements.

Read the following documents when they exist:

1. `docs/REQUIREMENTS.md`
2. `docs/ARCHITECTURE.md`
3. `docs/DATABASE.md`
4. `docs/API_SPECIFICATION.md`
5. `docs/SECURITY.md`
6. `docs/TEST_PLAN.md`
7. `docs/DEVELOPMENT_ROADMAP.md`

Do not assume that previous conversation context is more authoritative than the current project documentation.

If two documents conflict:

1. Identify the conflict.
2. Explain which requirements are affected.
3. Do not silently choose one interpretation.
4. Ask for clarification before implementing the conflicting behavior.

Do not invent missing requirements.

## 3. Architecture Rules

The following architectural decisions are approved and must be preserved.

| Component | Approved technology |
|---|---|
| Main language | Rust |
| Desktop framework | Tauri v2 (WebKitGTK 4.1 on Linux) |
| Desktop frontend | Vanilla HTML, CSS, JavaScript |
| Remote frontend | Vanilla HTML, CSS, JavaScript (pure ES5 for iOS 9 Safari) |
| Embedded server | Axum (HTTPS + WSS via locally managed CA) |
| Async runtime | Tokio (single shared runtime via `tauri::async_runtime`) |
| Database | SQLite |
| Database mode | WAL |
| API | HTTPS REST + WSS WebSocket (remote `Viewer`/`Controller` & pairing); Tauri IPC (local Admin) |
| Packaging | Debian `.deb` |
| Target systems | Linux Mint 22.x and Ubuntu 24.04 LTS and newer supported releases |

### 3.1 Architecture constraints

- Use a modular monolith architecture.
- Keep the backend inside the Tauri v2 application process.
- Do not create a separate backend daemon.
- Do not introduce an independent database server.
- Use one SQLite database.
- Remote clients must never access SQLite directly.
- All protected remote communication must go through authenticated HTTPS REST or WSS WebSocket endpoints (only documented onboarding/pairing routes are unauthenticated).
- All Admin operations must go exclusively through local Tauri IPC commands and local desktop interfaces—never over remote LAN APIs.
- Reuse the same monitoring pipeline for every connected device.
- Do not create separate monitoring loops for individual clients.
- Use Tauri commands and events for desktop frontend communication.
- Use HTTPS REST and WSS WebSocket for remote client communication.

### 3.2 Forbidden unapproved architectural changes

Do not introduce these technologies without explicit approval:

- React
- Vue
- Angular
- Electron
- PostgreSQL
- MongoDB
- Redis
- Separate backend microservices
- Docker-based runtime dependencies
- Cloud-hosted mandatory backend services

A technology may be proposed if a genuine technical limitation requires it, but it must not be adopted without approval.

## 4. Development Workflow

Every development task must follow this workflow.

### Step 1 – Understand the task

- Read the user's task carefully.
- Identify the expected behavior.
- Identify affected modules.
- Identify relevant requirements.
- Identify relevant security implications.
- Identify dependencies on previous implementation phases.

Do not begin coding immediately.

### Step 2 – Inspect the existing project

Before changing files:

- Inspect the current directory structure.
- Inspect relevant source files.
- Inspect existing dependencies.
- Inspect related tests.
- Inspect existing documentation.
- Determine what is already implemented.

Do not recreate working functionality without a reason.

Do not overwrite existing code blindly.

### Step 3 – Prepare an implementation plan

Before substantial implementation, provide a concise plan containing:

1. Objective.
2. Files to create.
3. Files to modify.
4. Module responsibilities.
5. Implementation order.
6. Dependencies.
7. Security considerations.
8. Verification criteria.

For large tasks, divide implementation into smaller steps.

Wait for approval if the task changes approved requirements, architecture, security behavior, or project scope.

### Step 4 – Implement incrementally

- Implement one logical component at a time.
- Keep functions and modules focused.
- Avoid unnecessary abstractions.
- Avoid duplicated business logic.
- Follow existing project conventions.
- Keep error handling explicit.
- Do not leave fake or misleading implementations.
- Do not silently ignore errors.

Do not modify unrelated modules.

### Step 5 – Verify implementation

After implementation:

- Run relevant unit tests.
- Run relevant integration tests.
- Run formatting and lint checks.
- Run compilation checks.
- Test expected behavior.
- Test failure scenarios.
- Check resource usage where relevant.
- Check compatibility requirements.

Never report a test as successful unless it was actually executed and passed.

If a test cannot be executed, state why.

### Step 6 – Report completion

Every completed task must include:

- What was implemented.
- Files created.
- Files modified.
- Important design decisions.
- Tests executed.
- Test results.
- Known limitations.
- Remaining work.

Do not claim that the entire project is complete when only one phase has been implemented.

## 5. Roadmap Compliance

Follow `docs/DEVELOPMENT_ROADMAP.md` in order.

Do not skip phases without explicit approval.

Do not implement later-phase functionality prematurely unless the current task explicitly requires a documented prerequisite.

At the beginning of each phase:

- Review its objective.
- Review its dependencies.
- Identify its acceptance criteria.
- Confirm the necessary earlier phases are complete.

At the end of each phase:

- Run the required tests.
- Compare implementation against acceptance criteria.
- Update documentation.
- Report incomplete items.
- Wait for approval before proceeding.

## 6. Rust Coding Standards

- Use clear and descriptive names.
- Keep modules independent where practical.
- Avoid oversized source files.
- Use appropriate Rust ownership and borrowing.
- Avoid unnecessary cloning.
- Handle `Result` and `Option` explicitly.
- Do not use `unwrap()` or `expect()` in production paths unless failure is genuinely impossible and documented.
- Use structured error types where appropriate.
- Avoid blocking operations inside asynchronous tasks.
- Do not create uncontrolled background tasks.
- Ensure background tasks have a defined shutdown mechanism.
- Avoid unnecessary mutex contention.
- Keep shared state management explicit.

### 6.1 Asynchronous programming

- Use Tokio for asynchronous server operations.
- Do not block the async runtime with long-running synchronous operations.
- Use bounded channels where appropriate.
- Handle cancellation and shutdown.
- Avoid unbounded queues.
- Ensure WebSocket tasks terminate when their sessions close.
- Prevent orphaned background tasks.

## 7. Frontend Standards

The frontend must use vanilla HTML, CSS, and JavaScript.

### 7.1 General rules

- Do not introduce frontend frameworks.
- Keep HTML semantic and accessible.
- Separate structure, styling, and application logic.
- Avoid unnecessary DOM updates.
- Avoid expensive rendering loops.
- Avoid unnecessary animations.
- Keep frontend communication asynchronous.
- Handle API and WebSocket failures visibly.
- Never assume a remote device has a permanent connection.

### 7.2 Browser compatibility

iOS 9 Safari is a strict compatibility target.

Therefore:

- Avoid unsupported JavaScript syntax; write pure ES5 with `XMLHttpRequest` (do not rely on `window.fetch` or native `Promise`; wrap `localStorage` in `try/catch`).
- Use class-based theme stylesheets instead of CSS custom properties (unavailable on iOS 9.0–9.2).
- Provide fallbacks for unsupported browser APIs.
- Avoid CSS Grid entirely; use deterministic coordinate-based hybrid grid layout for `1x1`/`2x1`/`1x2`/`2x2` tiles and `-webkit-` prefixed Flexbox fallbacks where appropriate.
- Feature-detect browser capabilities.
- Do not assume modern fullscreen or screen wake APIs exist (guide users to Add to Home Screen and manual Auto-Lock settings).
- Handle iOS background WebSocket suspension via ping/pong watchdogs and `focus`/`pageshow`/`visibilitychange` reconnect triggers.
- Test on actual target browsers whenever possible.

Do not claim iOS 9 compatibility based only on testing in a modern desktop browser.

## 8. Security Rules

Security requirements in `docs/SECURITY.md` are mandatory.

### 8.1 Device roles

Remote devices may only have:

- `Viewer`
- `Controller`

Admin privileges belong exclusively to the local MintDeck desktop application.

- Never assign Admin privileges to a remote phone, tablet, or computer (enforce in SQLite `CHECK` constraints and backend code).
- Never expose local-only administrative operations through remote REST or WebSocket APIs; use local Tauri IPC commands exclusively.

### 8.2 Pairing and device authentication

- QR scanning only initiates pairing; it must never authorize a device by itself.
- Pairing requests are short-lived and include a client-generated one-time `claim_secret` stored server-side only as `HMAC-SHA256(pairing_hmac_key, request_id || ":" || claim_secret)` using an **ephemeral per-process in-memory 256-bit `pairing_hmac_key`** generated via OS CSPRNG on every startup, kept strictly in RAM (never stored on disk or in backups, securely zeroized on shutdown), and separate from `host_pepper` (prior pairing requests automatically invalidate on restart; fail closed if unavailable).
- First-time pairing requires manual local desktop approval (via Tauri IPC) with explicit `Viewer` or `Controller` role selection.
- After approval, deliver a 256-bit cryptographically random device token (`<credential_id>.<secret>`) **exactly once** via `POST /api/v1/pairing/claim`, immediately invalidating `claim_secret` to prevent replay.
- Store only `HMAC-SHA256(host_pepper, secret)` verifiers in SQLite (`host_pepper` stored outside SQLite with `0600` permissions); never store plaintext device tokens in SQLite.
- Authenticate HTTPS REST via `Authorization: Bearer <TOKEN>` and WSS WebSocket via an initial `auth` message sent over WSS (never put tokens in URLs/query parameters).
- Expire pending pairing requests and rate-limit suspicious pairing or authentication attempts.

### 8.3 Dangerous operations

Every dangerous remote operation requires confirmation through the local desktop application.

- Remote devices cannot approve dangerous operations; remote approval messages are forbidden.
- A remote `Controller` may only send `action.cancel` to cancel its **own** pending action request (verify `origin_device_id` before any state mutation; reject mismatches with `FORBIDDEN` and audit).
- Keep pending dangerous operation requests **in memory only** inside a single atomic confirmation registry; never persist pending approvals as executable requests in SQLite.
- Enforce atomic single-winner transitions (`ApprovedForExecution`, `RejectedLocal`, `CancelledRemote`, `CancelledTimeout`, `CancelledShutdown`) so every pending action executes **at most once**, using `first-commit-wins` at the lock boundary with shutdown always overriding pending approvals.
- Cancel all in-memory pending requests during application shutdown and emit exactly one consistent terminal `audit_logs` + `action_logs` entry per winning transition.
- Ensure application restart cannot execute an old pending operation.
- Do not execute an operation before local approval; reject/cancel if approval times out; do not reuse previous approvals.

### 8.4 Command and macro execution

- Never expose unrestricted remote shell access.
- Use explicit command allowlists and validate all command parameters.
- Use current-user permissions by default; do not provide unrestricted sudo execution.
- Log all executions and prevent command injection.
- **Wayland macro keyboard injection is unsupported:** detect Wayland sessions, report the limitation clearly, and never silently fall back to insecure (e.g., root/`uinput`) or unreliable injection methods.

### 8.5 Authentication and communication

- Authenticate HTTPS REST and WSS WebSocket connections (initial `auth` frame over WSS).
- Validate authorization on every protected operation and enforce live role downgrades immediately on active WebSocket sessions.
- Never trust client-provided roles or device IDs.
- Never expose secrets in logs or backups.
- Never store plaintext device credentials in SQLite.
- Invalidate revoked device credentials and active WebSocket sessions immediately.
- Do not silently fall back from HTTPS/WSS to insecure HTTP or WS.

### 8.6 TLS, Local CA, certificate transfer, and LAN IP lifecycle

- Use a locally managed per-installation Certificate Authority (Local CA) issuing CA-signed per-host leaf certificates (`SAN: IP:<LAN_IP>`, SHA-256, RSA >= 2048-bit or ECDSA P-256, <= 365 days).
- Keep the CA private key strictly on the desktop (`0600` permissions); **never export the CA private key** and exclude it from ordinary backups.
- Support manual export of the **public** CA certificate for secure manual transfer and OS/browser certificate trust installation.
- **Do NOT implement an HTTP certificate download helper.**
- Do not assume every OS certificate installer displays a SHA-256 fingerprint (support separate trusted tool verification such as `openssl`/`sha256sum`, distinguish desktop display vs. OS installer vs. unverified iOS 9 behavior), do not claim ordinary browser JavaScript can inspect or pin arbitrary TLS certificates, and do not claim QR fingerprint display alone provides certificate pinning.
- Preserve the approved **IP-only architecture** (`SAN: IP:<LAN_IP>`): handle DHCP LAN IP changes, multi-interface selection, manual port changes, atomic leaf replacement, and old leaf key cleanup explicitly per `SECURITY.md` §5.5.1; document that router DHCP reservation / static IP is recommended and IP or port changes require re-pairing; keep mDNS/`.local` discovery and device re-link flows out of current scope.
- Document OS- and browser-specific trust installation steps and limitations (especially iOS 9 Safari) and validate the TLS design technically in Phase 3 before dependent implementation.

## 9. Performance Rules

MintDeck must remain lightweight.

- Avoid unnecessary CPU polling.
- Use metric-specific collection intervals.
- Avoid redundant sensor queries.
- Reuse collected monitoring data.
- Broadcast only relevant changes when practical.
- Avoid unnecessary database writes.
- Use bounded background tasks.
- Avoid unbounded memory buffers.
- Avoid unnecessary GPU rendering or processing.
- Avoid excessive WebSocket traffic.
- Avoid unnecessary frontend animations.
- Release resources when clients disconnect.

Never sacrifice stability or security merely to improve a benchmark.

## 10. Database Rules

- Use the approved single SQLite database.
- Keep WAL mode enabled.
- Use database migrations for schema changes.
- Enable foreign key constraints.
- Use parameterized queries.
- Handle database errors explicitly.
- Avoid unnecessary transactions.
- Use a consistent backup mechanism (SQLite online backup API into a staging copy that strips `device_credentials` and `pairing_requests` rows, and excludes private TLS/CA keys and the host pepper key).
- Never copy a live SQLite database without accounting for WAL state.
- Preserve user data during normal application updates and uninstall operations.
- Require explicit user confirmation for complete local data deletion (via local desktop option or documented user-run cleanup, not `.deb` scripts deleting `$HOME`).
- Keep application updates manual and optional: notify the user about available updates (without unsolicited background polling by default) and never silently download or install updates.

Retention requirements:

- Monitoring history (`monitoring_history`): 7 days.
- Action logs (`action_logs`) and security audit logs (`audit_logs`): 30 days.

Do not delete user configuration as part of automatic retention cleanup.

## 11. Logging and Audit Rules

Log relevant application events in structured logs and persistent `audit_logs`.

Audit records must cover required security and operational events, including:

- Pairing requests, approvals, claims, rejections, expirations, and replay attempts.
- Authentication successes and failures.
- Unauthorized access attempts.
- Device revocation and credential rotation.
- Role changes.
- Action executions.
- Dangerous-action local approvals, rejections, remote cancellations (`action.cancel`), timeouts, and application shutdown invalidations.
- Configuration changes.
- Backup, restore, and explicit local data deletion operations.
- Critical errors.

Logs must not contain passwords, authentication tokens, `claim_secret`, host pepper keys, private keys, or other secrets.

## 12. Error Handling

- Never silently ignore critical errors.
- Return useful error messages.
- Keep internal error details separate from user-facing messages.
- Do not expose stack traces or secrets to remote clients.
- Handle network interruptions.
- Handle unavailable hardware sensors.
- Handle database failures.
- Handle malformed requests.
- Handle application shutdown safely.

If a feature is unsupported by hardware or browser capabilities, report it clearly rather than presenting fabricated data.

## 13. Dependency Management

Before adding a dependency:

1. Explain why it is needed.
2. Check whether the existing stack already provides the capability.
3. Consider maintenance and security.
4. Consider binary size and resource usage.
5. Consider Linux compatibility.
6. Consider licensing.
7. Avoid adding unnecessary dependencies.

Do not upgrade major dependency versions without checking compatibility.

Keep dependency versions controlled and reproducible.

## 14. Documentation Maintenance

Update relevant documents whenever implementation changes affect:

- Requirements.
- Architecture.
- Database schema.
- API behavior.
- Security.
- Testing.
- Packaging.
- Development roadmap.

Do not let documentation describe behavior that the application does not implement.

Document authority rules:

- `docs/REQUIREMENTS.md` is the single authoritative requirements document.
- `docs/DEVELOPMENT_ROADMAP.md` is the single authoritative development roadmap.
- `docs/PHASE_0_AUDIT_REPORT.md` is preserved as an immutable historical Phase 0 audit report.

If implementation reveals a technical limitation, document it and request approval before changing an approved requirement.

## 15. Scope Control

The user is responsible for approving project requirements and architectural changes.

The agent must not independently:

- Remove approved functionality.
- Change approved technologies.
- Change permission levels.
- Weaken security requirements.
- Add cloud dependencies.
- Enable automatic startup.
- Change data retention rules.
- Change backup behavior.
- Expand the project scope with unrelated features.

Suggestions are welcome, but implementation requires approval when a suggestion changes an approved decision.

## 16. Completion Checklist

Before marking any development task complete, verify:

- [ ] Task requirements were reviewed.
- [ ] Relevant documentation was inspected.
- [ ] Existing implementation was inspected.
- [ ] Implementation stayed within the approved scope.
- [ ] Security requirements were respected.
- [ ] Error handling was implemented.
- [ ] Tests were executed.
- [ ] Formatting and lint checks were executed where applicable.
- [ ] No unrelated functionality was broken.
- [ ] Documentation was updated where necessary.
- [ ] Known limitations were reported.
- [ ] Completion report was provided.

## 17. Final Instruction

MintDeck must be developed as a reliable, secure, lightweight, and maintainable application.

Do not optimize for writing code quickly.

Optimize for correctness, predictable behavior, clear architecture, security, and long-term maintainability.

Work incrementally. Verify every meaningful change. Never assume that an implementation works without testing it.

When a requirement is ambiguous or technically impossible, stop and explain the issue instead of inventing a solution.