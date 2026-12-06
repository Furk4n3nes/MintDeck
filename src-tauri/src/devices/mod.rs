//! Device pairing, credential verification, and active WebSocket session registry.
//!
//! Architecture & security rules:
//! - Active pending pairing requests live **in RAM only** (`pending` map) and are
//!   automatically invalidated on application shutdown (with audit log entries).
//! - `claim_secret` is stored only as `HMAC-SHA256(pairing_hmac_key, request_id:claim_secret)`
//!   and is invalidated immediately upon one-time claim.
//! - Approved devices receive a 256-bit CSPRNG `<credential_id>.<secret>` token
//!   exactly once; only `HMAC-SHA256(host_pepper, secret)` is persisted in SQLite.
//! - Revoking a device immediately cancels all active WebSocket sessions for that device.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::database::repositories::devices_repository::{self, DeviceRecord};
use crate::database::Database;
use crate::error::{AppError, AppResult};
use crate::security::auth::{
    generate_device_token, parse_device_token, random_hex, HostPepper, PairingHmacKey, RemoteRole,
};

/// Default lifetime of a pending pairing request (120 seconds).
pub const DEFAULT_PAIRING_TTL: Duration = Duration::from_secs(120);

/// Maximum pairing requests allowed per device/source within the rate-limit window.
const RATE_LIMIT_MAX_ATTEMPTS: usize = 10;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingStatus {
    Pending,
    Approved,
    Rejected,
    Expired,
    Claimed,
    CancelledShutdown,
}

impl PairingStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
            Self::Claimed => "claimed",
            Self::CancelledShutdown => "cancelled_shutdown",
        }
    }
}

/// Public snapshot of a pending pairing request shown in the local desktop UI.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PendingPairingInfo {
    pub request_id: String,
    pub device_id: String,
    pub device_name: String,
    pub remote_hint: String,
    pub created_at: i64,
    pub expires_at: i64,
}

/// Response returned to a remote device after creating a pairing request.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PairingRequestCreated {
    pub request_id: String,
    pub status: PairingStatus,
    pub expires_in_secs: u64,
}

/// Response returned to a remote device polling `/api/v1/pairing/status`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PairingStatusResponse {
    pub request_id: String,
    pub status: PairingStatus,
    pub assigned_role: Option<RemoteRole>,
}

/// One-time credential delivery payload returned by `/api/v1/pairing/claim`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PairingClaimResponse {
    pub device_id: String,
    pub role: RemoteRole,
    pub token: String,
}

/// Verified device identity returned after authenticating a Bearer token or WS `auth`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AuthenticatedDevice {
    pub device_id: String,
    pub credential_id: String,
    pub role: RemoteRole,
}

/// Paired device view for the local desktop UI (includes live WS connection flag).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PairedDeviceView {
    pub id: String,
    pub device_name: String,
    pub permission_role: String,
    pub status: String,
    pub first_seen_at: i64,
    pub last_seen_at: i64,
    pub paired_at: i64,
    pub connected: bool,
}

struct InMemoryPairingEntry {
    request_id: String,
    device_id: String,
    device_name: String,
    remote_hint: String,
    claim_secret_hash: String,
    status: PairingStatus,
    assigned_role: Option<RemoteRole>,
    created_at_ms: i64,
    expires_at_ms: i64,
    expires_instant: Instant,
    claimed: bool,
}

#[derive(Default)]
struct PairingState {
    entries: HashMap<String, InMemoryPairingEntry>,
    rate_buckets: HashMap<String, Vec<Instant>>,
    active_ws_sessions: HashMap<String, Vec<CancellationToken>>,
}

/// Central coordinator for Phase 4 device pairing, token verification, and revocation.
pub struct DevicePairingService {
    database: Arc<Database>,
    host_pepper: HostPepper,
    pairing_hmac_key: PairingHmacKey,
    pairing_ttl: Duration,
    state: Mutex<PairingState>,
}

impl DevicePairingService {
    pub fn new(database: Arc<Database>, host_pepper: HostPepper) -> AppResult<Self> {
        Self::with_ttl(database, host_pepper, DEFAULT_PAIRING_TTL)
    }

    pub fn with_ttl(
        database: Arc<Database>,
        host_pepper: HostPepper,
        pairing_ttl: Duration,
    ) -> AppResult<Self> {
        let pairing_hmac_key = PairingHmacKey::generate_ephemeral()?;
        Ok(Self {
            database,
            host_pepper,
            pairing_hmac_key,
            pairing_ttl,
            state: Mutex::new(PairingState::default()),
        })
    }

    /// Creates a new RAM-only pending pairing request for a remote device.
    pub fn create_pairing_request(
        &self,
        device_id: &str,
        device_name: &str,
        claim_secret: &str,
        remote_hint: &str,
    ) -> AppResult<PairingRequestCreated> {
        let device_id = validate_identifier(device_id, "device_id", 8, 64)?;
        let device_name = validate_display_name(device_name, "device_name", 1, 64)?;
        let claim_secret = claim_secret.trim();
        if claim_secret.len() < 16 || claim_secret.len() > 256 {
            return Err(AppError::Validation(
                "claim_secret must be between 16 and 256 characters".to_string(),
            ));
        }

        let now_ms = utc_now_ms()?;
        let now_inst = Instant::now();
        let request_id = format!("pair_{}", random_hex(16)?);
        let claim_secret_hash = self
            .pairing_hmac_key
            .hash_claim_secret(&request_id, claim_secret)?;
        let expires_at_ms = now_ms + self.pairing_ttl.as_millis() as i64;

        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| AppError::Runtime("pairing state lock poisoned".to_string()))?;

            // Simple per-device / per-source rate limiting.
            check_rate_limit(&mut guard.rate_buckets, device_id, now_inst)?;
            expire_stale_entries(&mut guard.entries, now_inst);

            if let Some(existing) = guard.entries.values_mut().find(|e| {
                e.status == PairingStatus::Pending
                    && (e.device_id == device_id
                        || (e.remote_hint == remote_hint && e.device_name == device_name))
            }) {
                existing.claim_secret_hash = self
                    .pairing_hmac_key
                    .hash_claim_secret(&existing.request_id, claim_secret)?;
                existing.expires_at_ms = expires_at_ms;
                existing.expires_instant = now_inst + self.pairing_ttl;
                return Ok(PairingRequestCreated {
                    request_id: existing.request_id.clone(),
                    status: PairingStatus::Pending,
                    expires_in_secs: self.pairing_ttl.as_secs(),
                });
            }

            guard.entries.insert(
                request_id.clone(),
                InMemoryPairingEntry {
                    request_id: request_id.clone(),
                    device_id: device_id.to_string(),
                    device_name: device_name.to_string(),
                    remote_hint: remote_hint.to_string(),
                    claim_secret_hash: claim_secret_hash.clone(),
                    status: PairingStatus::Pending,
                    assigned_role: None,
                    created_at_ms: now_ms,
                    expires_at_ms,
                    expires_instant: now_inst + self.pairing_ttl,
                    claimed: false,
                },
            );
        }

        // Persist non-executable audit/history record in SQLite.
        let _ = self.database.with_connection(|conn| {
            devices_repository::record_pairing_request(
                conn,
                &request_id,
                device_id,
                device_name,
                &claim_secret_hash,
                PairingStatus::Pending.as_str(),
                None,
                now_ms,
                expires_at_ms,
                None,
                None,
            )?;
            devices_repository::insert_audit_log(
                conn,
                "pairing.requested",
                "remote",
                Some(device_id),
                &format!("Pairing request {request_id} created for '{device_name}'"),
                now_ms,
            )
        });

        info!(
            request_id = %request_id,
            device_id = %device_id,
            device_name = %device_name,
            "Created pending pairing request"
        );

        Ok(PairingRequestCreated {
            request_id,
            status: PairingStatus::Pending,
            expires_in_secs: self.pairing_ttl.as_secs(),
        })
    }

    /// Checks the status of a pairing request after verifying `claim_secret`.
    pub fn check_pairing_status(
        &self,
        request_id: &str,
        claim_secret: &str,
    ) -> AppResult<PairingStatusResponse> {
        let now_inst = Instant::now();
        let mut guard = self
            .state
            .lock()
            .map_err(|_| AppError::Runtime("pairing state lock poisoned".to_string()))?;
        expire_stale_entries(&mut guard.entries, now_inst);

        let entry = guard
            .entries
            .get(request_id)
            .ok_or_else(|| AppError::Security("unknown or expired pairing request".to_string()))?;

        if !self.pairing_hmac_key.verify_claim_secret(
            request_id,
            claim_secret,
            &entry.claim_secret_hash,
        ) {
            return Err(AppError::Security("invalid claim_secret".to_string()));
        }

        Ok(PairingStatusResponse {
            request_id: entry.request_id.clone(),
            status: entry.status,
            assigned_role: entry.assigned_role,
        })
    }

    /// Lists all currently active pending pairing requests for the local desktop UI.
    pub fn list_pending_pairings(&self) -> AppResult<Vec<PendingPairingInfo>> {
        let now_inst = Instant::now();
        let mut guard = self
            .state
            .lock()
            .map_err(|_| AppError::Runtime("pairing state lock poisoned".to_string()))?;
        expire_stale_entries(&mut guard.entries, now_inst);

        let mut list: Vec<PendingPairingInfo> = guard
            .entries
            .values()
            .filter(|e| e.status == PairingStatus::Pending)
            .map(|e| PendingPairingInfo {
                request_id: e.request_id.clone(),
                device_id: e.device_id.clone(),
                device_name: e.device_name.clone(),
                remote_hint: e.remote_hint.clone(),
                created_at: e.created_at_ms,
                expires_at: e.expires_at_ms,
            })
            .collect();
        list.sort_by_key(|p| p.created_at);
        Ok(list)
    }

    /// Local-only desktop approval with explicit `Viewer` or `Controller` role.
    pub fn approve_pairing(&self, request_id: &str, role: RemoteRole) -> AppResult<()> {
        let now_ms = utc_now_ms()?;
        let now_inst = Instant::now();

        let (device_id, device_name, claim_hash, created_at, expires_at) = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| AppError::Runtime("pairing state lock poisoned".to_string()))?;
            expire_stale_entries(&mut guard.entries, now_inst);

            let entry = guard.entries.get_mut(request_id).ok_or_else(|| {
                AppError::Validation("pairing request not found or expired".to_string())
            })?;

            if entry.status != PairingStatus::Pending {
                return Err(AppError::Validation(format!(
                    "pairing request is not pending (current status: {})",
                    entry.status.as_str()
                )));
            }

            entry.status = PairingStatus::Approved;
            entry.assigned_role = Some(role);
            (
                entry.device_id.clone(),
                entry.device_name.clone(),
                entry.claim_secret_hash.clone(),
                entry.created_at_ms,
                entry.expires_at_ms,
            )
        };

        self.database.with_connection(|conn| {
            devices_repository::record_pairing_request(
                conn,
                request_id,
                &device_id,
                &device_name,
                &claim_hash,
                PairingStatus::Approved.as_str(),
                Some(role.as_str()),
                created_at,
                expires_at,
                Some(now_ms),
                None,
            )?;
            devices_repository::insert_audit_log(
                conn,
                "pairing.approved",
                "local_admin",
                Some(&device_id),
                &format!(
                    "Approved pairing request {request_id} with role '{}'",
                    role.as_str()
                ),
                now_ms,
            )
        })?;

        info!(
            request_id = %request_id,
            device_id = %device_id,
            role = role.as_str(),
            "Local admin approved pairing request"
        );
        Ok(())
    }

    /// Local-only desktop rejection of a pending pairing request.
    pub fn reject_pairing(&self, request_id: &str) -> AppResult<()> {
        let now_ms = utc_now_ms()?;
        let now_inst = Instant::now();

        let (device_id, device_name, claim_hash, created_at, expires_at) = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| AppError::Runtime("pairing state lock poisoned".to_string()))?;
            expire_stale_entries(&mut guard.entries, now_inst);

            let entry = guard.entries.get_mut(request_id).ok_or_else(|| {
                AppError::Validation("pairing request not found or expired".to_string())
            })?;

            if entry.status != PairingStatus::Pending {
                return Err(AppError::Validation(format!(
                    "pairing request is not pending (current status: {})",
                    entry.status.as_str()
                )));
            }

            entry.status = PairingStatus::Rejected;
            (
                entry.device_id.clone(),
                entry.device_name.clone(),
                entry.claim_secret_hash.clone(),
                entry.created_at_ms,
                entry.expires_at_ms,
            )
        };

        self.database.with_connection(|conn| {
            devices_repository::record_pairing_request(
                conn,
                request_id,
                &device_id,
                &device_name,
                &claim_hash,
                PairingStatus::Rejected.as_str(),
                None,
                created_at,
                expires_at,
                Some(now_ms),
                None,
            )?;
            devices_repository::insert_audit_log(
                conn,
                "pairing.rejected",
                "local_admin",
                Some(&device_id),
                &format!("Rejected pairing request {request_id}"),
                now_ms,
            )
        })?;

        info!(
            request_id = %request_id,
            device_id = %device_id,
            "Local admin rejected pairing request"
        );
        Ok(())
    }

    /// One-time credential delivery for an approved pairing request.
    ///
    /// Immediately invalidates `claim_secret` so replay attempts fail closed.
    pub fn claim_pairing(
        &self,
        request_id: &str,
        claim_secret: &str,
    ) -> AppResult<PairingClaimResponse> {
        let now_ms = utc_now_ms()?;
        let now_inst = Instant::now();

        let (device_id, device_name, role, claim_hash, created_at, expires_at) = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| AppError::Runtime("pairing state lock poisoned".to_string()))?;
            expire_stale_entries(&mut guard.entries, now_inst);

            let entry = guard.entries.get_mut(request_id).ok_or_else(|| {
                AppError::Security("unknown or expired pairing request".to_string())
            })?;

            if !self.pairing_hmac_key.verify_claim_secret(
                request_id,
                claim_secret,
                &entry.claim_secret_hash,
            ) {
                return Err(AppError::Security("invalid claim_secret".to_string()));
            }

            if entry.claimed || entry.status == PairingStatus::Claimed {
                let _ = self.database.with_connection(|conn| {
                    devices_repository::insert_audit_log(
                        conn,
                        "pairing.claim_replay",
                        "remote",
                        Some(&entry.device_id),
                        &format!("Blocked replay claim attempt on {request_id}"),
                        now_ms,
                    )
                });
                return Err(AppError::Security(
                    "pairing claim has already been used".to_string(),
                ));
            }

            if entry.status != PairingStatus::Approved {
                return Err(AppError::Security(format!(
                    "pairing request is not approved (status: {})",
                    entry.status.as_str()
                )));
            }

            let role = entry.assigned_role.ok_or_else(|| {
                AppError::Security("approved pairing missing assigned role".to_string())
            })?;

            // Immediately invalidate one-time claim state before releasing lock.
            entry.claimed = true;
            entry.status = PairingStatus::Claimed;

            (
                entry.device_id.clone(),
                entry.device_name.clone(),
                role,
                entry.claim_secret_hash.clone(),
                entry.created_at_ms,
                entry.expires_at_ms,
            )
        };

        let (credential_id, secret, full_token) = generate_device_token()?;
        let secret_hmac = self.host_pepper.hmac_secret_hex(&secret)?;

        let device_record = DeviceRecord {
            id: device_id.clone(),
            device_name: device_name.clone(),
            permission_role: role.as_str().to_string(),
            status: "active".to_string(),
            first_seen_at: created_at,
            last_seen_at: now_ms,
            paired_at: now_ms,
        };

        self.database.with_connection(|conn| {
            devices_repository::upsert_active_device(conn, &device_record)?;
            devices_repository::insert_credential(
                conn,
                &credential_id,
                &device_id,
                &secret_hmac,
                now_ms,
            )?;
            devices_repository::record_pairing_request(
                conn,
                request_id,
                &device_id,
                &device_name,
                &claim_hash,
                PairingStatus::Claimed.as_str(),
                Some(role.as_str()),
                created_at,
                expires_at,
                Some(now_ms),
                Some(now_ms),
            )?;
            devices_repository::insert_audit_log(
                conn,
                "pairing.claimed",
                "remote",
                Some(&device_id),
                &format!(
                    "Delivered one-time credential '{credential_id}' for role '{}'",
                    role.as_str()
                ),
                now_ms,
            )
        })?;

        info!(
            request_id = %request_id,
            device_id = %device_id,
            role = role.as_str(),
            "Pairing claimed and device credential issued"
        );

        Ok(PairingClaimResponse {
            device_id,
            role,
            token: full_token.to_string(),
        })
    }

    /// Authenticates a `<credential_id>.<secret>` token using constant-time HMAC
    /// verification and checks that neither the device nor the credential is revoked.
    pub fn authenticate_token(
        &self,
        raw_token: &str,
        claimed_device_id: Option<&str>,
    ) -> AppResult<AuthenticatedDevice> {
        let Some((credential_id, secret)) = parse_device_token(raw_token) else {
            return Err(AppError::Security("malformed device token".to_string()));
        };

        let lookup = self
            .database
            .with_connection(|conn| devices_repository::find_credential(conn, credential_id))?;

        let Some(rec) = lookup else {
            return Err(AppError::Security("unknown device credential".to_string()));
        };

        if rec.credential_revoked_at.is_some() || rec.device_status != "active" {
            return Err(AppError::Security(
                "device credential has been revoked".to_string(),
            ));
        }

        if !self.host_pepper.verify_secret_hex(secret, &rec.secret_hmac) {
            return Err(AppError::Security("invalid device token".to_string()));
        }

        if let Some(expected_dev) = claimed_device_id {
            if expected_dev.trim() != rec.device_id {
                return Err(AppError::Security(
                    "token does not belong to the specified device_id".to_string(),
                ));
            }
        }

        let role = RemoteRole::parse_strict(&rec.device_role)?;
        if let Ok(now_ms) = utc_now_ms() {
            let _ = self.database.with_connection(|conn| {
                devices_repository::touch_device_last_seen(conn, &rec.device_id, now_ms)
            });
        }

        Ok(AuthenticatedDevice {
            device_id: rec.device_id,
            credential_id: rec.credential_id,
            role,
        })
    }

    /// Registers an active authenticated WebSocket session token so revocation
    /// can terminate it immediately.
    pub fn register_ws_session(&self, device_id: &str, cancel_token: CancellationToken) {
        if let Ok(mut guard) = self.state.lock() {
            guard
                .active_ws_sessions
                .entry(device_id.to_string())
                .or_default()
                .push(cancel_token);
        }
    }

    /// Unregisters a closed WebSocket session token.
    pub fn unregister_ws_session(&self, device_id: &str, cancel_token: &CancellationToken) {
        if let Ok(mut guard) = self.state.lock() {
            if let Some(list) = guard.active_ws_sessions.get_mut(device_id) {
                list.retain(|t| !t.is_cancelled() && !std::ptr::eq(t, cancel_token));
                if list.is_empty() {
                    guard.active_ws_sessions.remove(device_id);
                }
            }
        }
    }

    /// Lists all paired devices from SQLite along with their live WS connection state.
    pub fn list_paired_devices(&self) -> AppResult<Vec<PairedDeviceView>> {
        let records = self
            .database
            .with_connection(|conn| devices_repository::list_devices(conn))?;
        let connected_ids: HashMap<String, bool> = self
            .state
            .lock()
            .map(|g| {
                g.active_ws_sessions
                    .iter()
                    .map(|(k, v)| (k.clone(), v.iter().any(|t| !t.is_cancelled())))
                    .collect()
            })
            .unwrap_or_default();

        Ok(records
            .into_iter()
            .map(|r| {
                let connected = connected_ids.get(&r.id).copied().unwrap_or(false);
                PairedDeviceView {
                    id: r.id,
                    device_name: r.device_name,
                    permission_role: r.permission_role,
                    status: r.status,
                    first_seen_at: r.first_seen_at,
                    last_seen_at: r.last_seen_at,
                    paired_at: r.paired_at,
                    connected,
                }
            })
            .collect())
    }

    /// Revokes a paired device and its credentials in SQLite, immediately
    /// cancelling all active WebSocket sessions for that device.
    pub fn revoke_device(&self, device_id: &str) -> AppResult<bool> {
        let now_ms = utc_now_ms()?;
        let revoked = self.database.with_connection(|conn| {
            let ok = devices_repository::revoke_device_and_credentials(conn, device_id, now_ms)?;
            if ok {
                devices_repository::insert_audit_log(
                    conn,
                    "device.revoked",
                    "local_admin",
                    Some(device_id),
                    "Revoked device and invalidated active sessions",
                    now_ms,
                )?;
            }
            Ok(ok)
        })?;

        if let Ok(mut guard) = self.state.lock() {
            if let Some(tokens) = guard.active_ws_sessions.remove(device_id) {
                for tok in tokens {
                    tok.cancel();
                }
            }
        }

        if revoked {
            info!(device_id = %device_id, "Revoked device and terminated active WS sessions");
        }
        Ok(revoked)
    }

    /// Permanently deletes a paired device and its credentials, cancelling active WS sessions.
    pub fn delete_device(&self, device_id: &str) -> AppResult<bool> {
        let now_ms = utc_now_ms()?;
        let deleted = self.database.with_connection(|conn| {
            let ok = devices_repository::delete_device_and_credentials(conn, device_id)?;
            if ok {
                devices_repository::insert_audit_log(
                    conn,
                    "device.deleted",
                    "local_admin",
                    Some(device_id),
                    "Permanently deleted device and credentials",
                    now_ms,
                )?;
            }
            Ok(ok)
        })?;

        if let Ok(mut guard) = self.state.lock() {
            if let Some(tokens) = guard.active_ws_sessions.remove(device_id) {
                for tok in tokens {
                    tok.cancel();
                }
            }
        }

        if deleted {
            info!(device_id = %device_id, "Deleted device and terminated active WS sessions");
        }
        Ok(deleted)
    }

    /// Invalidates all in-memory pending/unclaimed pairing requests during
    /// application shutdown and writes audit log entries.
    pub fn invalidate_pending_on_shutdown(&self) -> usize {
        let now_ms = utc_now_ms().unwrap_or(0);
        let cancelled_items: Vec<(String, String, String, String, i64, i64)> = {
            let Ok(mut guard) = self.state.lock() else {
                return 0;
            };
            let mut list = Vec::new();
            for entry in guard.entries.values_mut() {
                if matches!(
                    entry.status,
                    PairingStatus::Pending | PairingStatus::Approved
                ) {
                    entry.status = PairingStatus::CancelledShutdown;
                    list.push((
                        entry.request_id.clone(),
                        entry.device_id.clone(),
                        entry.device_name.clone(),
                        entry.claim_secret_hash.clone(),
                        entry.created_at_ms,
                        entry.expires_at_ms,
                    ));
                }
            }
            guard.entries.clear();
            list
        };

        let count = cancelled_items.len();
        if count > 0 {
            let _ = self.database.with_connection(|conn| {
                for (req_id, dev_id, dev_name, hash, created_at, expires_at) in &cancelled_items {
                    let _ = devices_repository::record_pairing_request(
                        conn,
                        req_id,
                        dev_id,
                        dev_name,
                        hash,
                        PairingStatus::CancelledShutdown.as_str(),
                        None,
                        *created_at,
                        *expires_at,
                        Some(now_ms),
                        None,
                    );
                    let _ = devices_repository::insert_audit_log(
                        conn,
                        "pairing.cancelled_shutdown",
                        "system",
                        Some(dev_id),
                        &format!("Invalidated pending pairing request {req_id} on shutdown"),
                        now_ms,
                    );
                }
                Ok(())
            });
            warn!(count, "Invalidated pending pairing requests on shutdown");
        }
        count
    }
}

fn expire_stale_entries(entries: &mut HashMap<String, InMemoryPairingEntry>, now: Instant) {
    for entry in entries.values_mut() {
        if matches!(
            entry.status,
            PairingStatus::Pending | PairingStatus::Approved
        ) && now >= entry.expires_instant
        {
            entry.status = PairingStatus::Expired;
        }
    }
}

fn check_rate_limit(
    buckets: &mut HashMap<String, Vec<Instant>>,
    key: &str,
    now: Instant,
) -> AppResult<()> {
    let list = buckets.entry(key.to_string()).or_default();
    list.retain(|&t| now.saturating_duration_since(t) < RATE_LIMIT_WINDOW);
    if list.len() >= RATE_LIMIT_MAX_ATTEMPTS {
        return Err(AppError::Security(
            "too many pairing requests; please wait before trying again".to_string(),
        ));
    }
    list.push(now);
    Ok(())
}

fn validate_identifier<'a>(
    raw: &'a str,
    field: &str,
    min: usize,
    max: usize,
) -> AppResult<&'a str> {
    let trimmed = raw.trim();
    if trimmed.len() < min
        || trimmed.len() > max
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(AppError::Validation(format!(
            "{field} must be {min}..={max} ASCII alphanumeric, '-' or '_' characters"
        )));
    }
    Ok(trimmed)
}

fn validate_display_name<'a>(
    raw: &'a str,
    field: &str,
    min: usize,
    max: usize,
) -> AppResult<&'a str> {
    let trimmed = raw.trim();
    if trimmed.len() < min || trimmed.len() > max || trimmed.chars().any(|c| c.is_control()) {
        return Err(AppError::Validation(format!(
            "{field} must be {min}..={max} printable characters"
        )));
    }
    Ok(trimmed)
}

fn utc_now_ms() -> AppResult<i64> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| AppError::Runtime(format!("system clock before UNIX_EPOCH: {err}")))?;
    i64::try_from(duration.as_millis())
        .map_err(|_| AppError::Runtime("timestamp overflow".to_string()))
}
