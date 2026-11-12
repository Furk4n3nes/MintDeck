//! Cryptographic primitives for Phase 4 device pairing and token verification.
//!
//! Security rules:
//! - `HostPepper`: 256-bit CSPRNG key stored outside SQLite (`host_pepper.key`, `0600`).
//! - `PairingHmacKey`: ephemeral per-process 256-bit CSPRNG key kept strictly in
//!   RAM (`Zeroizing<[u8; 32]>`); never written to disk; automatically invalidates
//!   prior pending pairing requests on restart.
//! - Device tokens use `<credential_id>.<secret>` (256-bit CSPRNG secret);
//!   only `HMAC-SHA256(host_pepper, secret)` is stored in SQLite.
//! - Constant-time comparison (`subtle::ConstantTimeEq`) is used for all HMAC checks.
//! - Remote roles are strictly `Viewer` or `Controller` (`Admin` is never allowed).

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::database::connection::resolve_app_data_dir;
use crate::error::{AppError, AppResult};

type HmacSha256 = Hmac<Sha256>;

pub const HOST_PEPPER_FILE_NAME: &str = "host_pepper.key";

/// Remote device permission roles (strictly `Viewer` or `Controller`).
///
/// `Admin` is exclusively local to the desktop Tauri application and is
/// intentionally absent from this enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteRole {
    Viewer,
    Controller,
}

impl RemoteRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Controller => "controller",
        }
    }

    pub fn parse_strict(raw: &str) -> AppResult<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "viewer" => Ok(Self::Viewer),
            "controller" => Ok(Self::Controller),
            other => Err(AppError::Validation(format!(
                "invalid remote role '{other}'; only 'viewer' or 'controller' is permitted"
            ))),
        }
    }
}

/// Persistent 256-bit host pepper stored outside SQLite with `0600` permissions.
pub struct HostPepper {
    key: Zeroizing<[u8; 32]>,
}

impl HostPepper {
    /// Loads or creates `$XDG_DATA_HOME/mintdeck/host_pepper.key` (`0600`).
    pub fn load_or_create_default() -> AppResult<Self> {
        let dir = resolve_app_data_dir()?;
        Self::load_or_create_at(&dir.join(HOST_PEPPER_FILE_NAME))
    }

    /// Loads or creates the host pepper file at `path` (`0600`).
    pub fn load_or_create_at(path: &Path) -> AppResult<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                AppError::Filesystem(format!(
                    "failed to create pepper directory '{}': {err}",
                    parent.display()
                ))
            })?;
        }

        if path.exists() {
            let mut file = fs::File::open(path).map_err(|err| {
                AppError::Security(format!("failed to open host pepper file: {err}"))
            })?;
            let mut buf = Zeroizing::new(Vec::new());
            file.read_to_end(&mut buf).map_err(|err| {
                AppError::Security(format!("failed to read host pepper file: {err}"))
            })?;
            if buf.len() != 32 {
                return Err(AppError::Security(
                    "corrupted host_pepper.key (expected 32 bytes)".to_string(),
                ));
            }
            let mut key = Zeroizing::new([0u8; 32]);
            key.copy_from_slice(&buf);
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
            return Ok(Self { key });
        }

        let mut key = Zeroizing::new([0u8; 32]);
        fill_csprng(&mut *key)?;

        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|err| {
                AppError::Security(format!("failed to create host_pepper.key: {err}"))
            })?;
        file.write_all(&*key)
            .and_then(|_| file.sync_all())
            .map_err(|err| AppError::Security(format!("failed to write host_pepper.key: {err}")))?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(|err| {
            AppError::Security(format!("failed to set 0600 on host_pepper.key: {err}"))
        })?;

        Ok(Self { key })
    }

    /// Computes `HMAC-SHA256(host_pepper, secret)` as lowercase hex.
    pub fn hmac_secret_hex(&self, secret: &str) -> AppResult<String> {
        hmac_sha256_hex(&*self.key, secret.as_bytes())
    }

    /// Constant-time verification of `secret` against a stored hex HMAC verifier.
    pub fn verify_secret_hex(&self, secret: &str, expected_hex: &str) -> bool {
        let Ok(computed) = self.hmac_secret_hex(secret) else {
            return false;
        };
        constant_time_eq_str(&computed, expected_hex)
    }
}

/// Ephemeral per-process 256-bit key kept strictly in RAM for `claim_secret` HMACs.
pub struct PairingHmacKey {
    key: Zeroizing<[u8; 32]>,
}

impl PairingHmacKey {
    pub fn generate_ephemeral() -> AppResult<Self> {
        let mut key = Zeroizing::new([0u8; 32]);
        fill_csprng(&mut *key)?;
        Ok(Self { key })
    }

    /// Computes `HMAC-SHA256(pairing_hmac_key, request_id || ":" || claim_secret)`.
    pub fn hash_claim_secret(&self, request_id: &str, claim_secret: &str) -> AppResult<String> {
        let mut msg = Zeroizing::new(String::with_capacity(
            request_id.len() + 1 + claim_secret.len(),
        ));
        msg.push_str(request_id);
        msg.push(':');
        msg.push_str(claim_secret);
        hmac_sha256_hex(&*self.key, msg.as_bytes())
    }

    pub fn verify_claim_secret(
        &self,
        request_id: &str,
        claim_secret: &str,
        expected_hex: &str,
    ) -> bool {
        let Ok(computed) = self.hash_claim_secret(request_id, claim_secret) else {
            return false;
        };
        constant_time_eq_str(&computed, expected_hex)
    }
}

/// Generates a random hex string of `num_bytes` CSPRNG bytes.
pub fn random_hex(num_bytes: usize) -> AppResult<String> {
    let mut buf = Zeroizing::new(vec![0u8; num_bytes]);
    fill_csprng(&mut buf)?;
    Ok(hex_encode(&buf))
}

/// Generates a 256-bit device credential pair: `(credential_id, secret, full_token)`.
///
/// `full_token` has the format `<credential_id>.<secret>`.
pub fn generate_device_token() -> AppResult<(String, Zeroizing<String>, Zeroizing<String>)> {
    let credential_id = format!("cred_{}", random_hex(16)?);
    let secret = Zeroizing::new(random_hex(32)?); // 256-bit CSPRNG secret
    let full_token = Zeroizing::new(format!("{credential_id}.{}", secret.as_str()));
    Ok((credential_id, secret, full_token))
}

/// Parses `<credential_id>.<secret>` into `(credential_id, secret)`.
pub fn parse_device_token(token: &str) -> Option<(&str, &str)> {
    let trimmed = token.trim();
    let (cred_id, secret) = trimmed.split_once('.')?;
    if cred_id.is_empty() || secret.len() < 32 || secret.contains('.') {
        return None;
    }
    Some((cred_id, secret))
}

/// Resolves the pepper file path sibling to a database file path (for tests).
pub fn pepper_path_for_db(db_path: &Path) -> PathBuf {
    db_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(HOST_PEPPER_FILE_NAME)
}

fn fill_csprng(dest: &mut [u8]) -> AppResult<()> {
    getrandom::getrandom(dest)
        .map_err(|err| AppError::Security(format!("OS CSPRNG unavailable: {err}")))
}

fn hmac_sha256_hex(key: &[u8], data: &[u8]) -> AppResult<String> {
    let mut mac = HmacSha256::new_from_slice(key)
        .map_err(|err| AppError::Security(format!("HMAC-SHA256 init failed: {err}")))?;
    mac.update(data);
    let result = mac.finalize().into_bytes();
    Ok(hex_encode(&result))
}

fn constant_time_eq_str(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_role_rejects_admin() {
        assert_eq!(
            RemoteRole::parse_strict("viewer").unwrap(),
            RemoteRole::Viewer
        );
        assert_eq!(
            RemoteRole::parse_strict("controller").unwrap(),
            RemoteRole::Controller
        );
        assert!(RemoteRole::parse_strict("admin").is_err());
        assert!(RemoteRole::parse_strict("ADMIN").is_err());
    }

    #[test]
    fn token_hmac_roundtrip_and_constant_time_verify() {
        let key = PairingHmacKey::generate_ephemeral().expect("ephemeral key");
        let h = key.hash_claim_secret("req-1", "secret-abc").expect("hash");
        assert!(key.verify_claim_secret("req-1", "secret-abc", &h));
        assert!(!key.verify_claim_secret("req-1", "wrong", &h));
        assert!(!key.verify_claim_secret("req-2", "secret-abc", &h));

        let (cid, sec, tok) = generate_device_token().expect("token");
        let (parsed_cid, parsed_sec) = parse_device_token(&tok).expect("parse");
        assert_eq!(parsed_cid, cid);
        assert_eq!(parsed_sec, sec.as_str());
    }
}
