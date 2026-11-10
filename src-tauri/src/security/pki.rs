//! Local Certificate Authority (CA) and leaf server certificate management.
//!
//! Security & PKI rules:
//! - Algorithm: ECDSA P-256 + SHA-256 (`rcgen::PKCS_ECDSA_P256_SHA256`).
//! - Storage: `$XDG_DATA_HOME/mintdeck/certs/` (`0700`).
//!   - `ca.key` (`0600`, secret — never exported, never logged, never backed up).
//!   - `ca.crt` (`0644`, public — manually exportable via `export_ca_certificate`).
//!   - `server.key` (`0600`, secret — never exported, never logged, never backed up).
//!   - `server.crt` (`0644`, public — served alone without appending Root CA).
//! - Existing CA is reused across launches; partial/corrupted CA files fail closed
//!   instead of silently overwriting existing trust anchors.
//! - `zeroize` is used for temporary Rust-owned secret PEM/DER buffers; it does
//!   not guarantee scrubbing internal third-party library heap copies or OS swap.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose, SanType, PKCS_ECDSA_P256_SHA256,
};
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use serde::Serialize;
use sha2::{Digest, Sha256};
use time::{Duration as TimeDuration, OffsetDateTime};
use tracing::info;
use x509_parser::extensions::GeneralName;
use x509_parser::prelude::{FromDer, X509Certificate};
use zeroize::Zeroizing;

use crate::database::connection::resolve_app_data_dir;
use crate::error::{AppError, AppResult};

pub const CERTS_DIR_NAME: &str = "certs";
pub const CA_CERT_FILE: &str = "ca.crt";
pub const CA_KEY_FILE: &str = "ca.key";
pub const SERVER_CERT_FILE: &str = "server.crt";
pub const SERVER_KEY_FILE: &str = "server.key";

const DIR_MODE_PRIVATE: u32 = 0o700;
const FILE_MODE_SECRET: u32 = 0o600;
const FILE_MODE_PUBLIC: u32 = 0o644;

const CA_VALIDITY_DAYS: i64 = 3650; // 10 years
const LEAF_VALIDITY_DAYS: i64 = 365; // <= 365 days (within Apple 398-day limit)
const LEAF_RENEWAL_THRESHOLD_SECS: i64 = 30 * 24 * 3600; // 30 days

#[cfg(target_os = "linux")]
const O_NOFOLLOW: i32 = 0o400_000;

/// Public metadata about MintDeck's Local Root CA displayed in the desktop UI.
///
/// Only SHA-256 fingerprint is exposed (no legacy SHA-1).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CaCertificateInfo {
    pub subject: String,
    pub serial_hex: String,
    pub sha256_fingerprint: String,
    pub not_before_utc: String,
    pub not_after_utc: String,
    pub algorithm: &'static str,
}

/// Loaded leaf certificate + private key ready for `rustls::ServerConfig`.
///
/// Intentionally contains ONLY the leaf certificate (Root CA is NOT appended).
pub struct LoadedServerTlsMaterial {
    pub leaf_cert_der: CertificateDer<'static>,
    pub leaf_key_der: PrivateKeyDer<'static>,
    pub ca_info: CaCertificateInfo,
}

/// Resolves `$XDG_DATA_HOME/mintdeck/certs/`.
pub fn resolve_certs_dir() -> AppResult<PathBuf> {
    Ok(resolve_app_data_dir()?.join(CERTS_DIR_NAME))
}

/// Ensures `certs_dir` exists, is not a symlink, and has strict `0700` permissions.
pub fn ensure_secure_certs_dir(certs_dir: &Path) -> AppResult<()> {
    if let Ok(meta) = fs::symlink_metadata(certs_dir) {
        if meta.file_type().is_symlink() {
            return Err(AppError::Security(format!(
                "refusing to use symlinked certificate directory '{}'",
                certs_dir.display()
            )));
        }
        if !meta.is_dir() {
            return Err(AppError::Security(format!(
                "certificate path '{}' is not a directory",
                certs_dir.display()
            )));
        }
    } else {
        fs::create_dir_all(certs_dir).map_err(|err| {
            AppError::Filesystem(format!(
                "failed to create certificate directory '{}': {err}",
                certs_dir.display()
            ))
        })?;
    }

    fs::set_permissions(certs_dir, fs::Permissions::from_mode(DIR_MODE_PRIVATE)).map_err(
        |err| {
            AppError::Security(format!(
                "failed to set 0700 permissions on '{}': {err}",
                certs_dir.display()
            ))
        },
    )?;

    Ok(())
}

/// Rejects symlinks at `path` if the path already exists.
fn reject_if_symlink(path: &Path) -> AppResult<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(AppError::Security(format!(
                "refusing to read or overwrite symlink '{}'",
                path.display()
            )));
        }
    }
    Ok(())
}

/// Atomically writes `bytes` to `target_path` using a unique temp file with
/// `O_NOFOLLOW`, `create_new`, explicit Unix mode, `sync_all`, atomic `rename`,
/// and parent directory `sync_all`.
pub fn write_file_atomic_secure(target_path: &Path, bytes: &[u8], mode: u32) -> AppResult<()> {
    reject_if_symlink(target_path)?;

    let parent = target_path.parent().ok_or_else(|| {
        AppError::Filesystem(format!(
            "target path '{}' has no parent directory",
            target_path.display()
        ))
    })?;
    reject_if_symlink(parent)?;

    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            AppError::Filesystem(format!(
                "invalid target filename '{}'",
                target_path.display()
            ))
        })?;

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{nonce}", std::process::id()));

    let mut options = OpenOptions::new();
    options.write(true).create_new(true).mode(mode);
    #[cfg(target_os = "linux")]
    options.custom_flags(O_NOFOLLOW);

    let mut file = options.open(&tmp_path).map_err(|err| {
        AppError::Filesystem(format!(
            "failed to create temp file '{}': {err}",
            tmp_path.display()
        ))
    })?;

    let write_res = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|err| {
            AppError::Filesystem(format!(
                "failed to write and sync temp file '{}': {err}",
                tmp_path.display()
            ))
        });

    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(mode)) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::Security(format!(
            "failed to enforce file mode {:o} on '{}': {err}",
            mode,
            tmp_path.display()
        )));
    }

    if let Err(err) = fs::rename(&tmp_path, target_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::Filesystem(format!(
            "atomic rename to '{}' failed: {err}",
            target_path.display()
        )));
    }

    let dir_file = File::open(parent).map_err(|err| {
        AppError::Filesystem(format!(
            "failed to open parent directory '{}' for sync: {err}",
            parent.display()
        ))
    })?;
    dir_file.sync_all().map_err(|err| {
        AppError::Filesystem(format!(
            "failed to sync parent directory '{}': {err}",
            parent.display()
        ))
    })?;

    Ok(())
}

/// Reads a regular file safely, rejecting symlinks via `O_NOFOLLOW`.
fn read_regular_file(path: &Path) -> AppResult<Vec<u8>> {
    reject_if_symlink(path)?;

    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    options.custom_flags(O_NOFOLLOW);

    let mut file = options.open(path).map_err(|err| {
        AppError::Filesystem(format!("failed to open '{}': {err}", path.display()))
    })?;

    let mut buf = Vec::new();
    file.read_to_end(&mut buf).map_err(|err| {
        AppError::Filesystem(format!("failed to read '{}': {err}", path.display()))
    })?;
    Ok(buf)
}

/// Computes colon-separated uppercase SHA-256 fingerprint of a DER certificate.
pub fn sha256_fingerprint_hex(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    digest
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn parse_single_pem_cert(pem_bytes: &[u8]) -> AppResult<Vec<u8>> {
    let pem_str = std::str::from_utf8(pem_bytes)
        .map_err(|err| AppError::Security(format!("certificate PEM is not valid UTF-8: {err}")))?;
    let parsed = pem::parse(pem_str)
        .map_err(|err| AppError::Security(format!("failed to parse certificate PEM: {err}")))?;
    if parsed.tag() != "CERTIFICATE" {
        return Err(AppError::Security(format!(
            "expected PEM tag CERTIFICATE, got {}",
            parsed.tag()
        )));
    }
    Ok(parsed.into_contents())
}

fn parse_private_key_der_from_pem(pem_str: &str) -> AppResult<PrivateKeyDer<'static>> {
    let parsed = pem::parse(pem_str)
        .map_err(|err| AppError::Security(format!("failed to parse private key PEM: {err}")))?;
    let contents = parsed.into_contents();
    PrivateKeyDer::try_from(contents)
        .map_err(|err| AppError::Security(format!("unsupported private key DER format: {err}")))
}

fn extract_ca_info(ca_der: &[u8]) -> AppResult<CaCertificateInfo> {
    let (_, cert) = X509Certificate::from_der(ca_der)
        .map_err(|err| AppError::Security(format!("failed to parse CA X.509 DER: {err}")))?;

    let bc = cert
        .basic_constraints()
        .map_err(|err| AppError::Security(format!("invalid CA basic constraints: {err}")))?
        .ok_or_else(|| {
            AppError::Security("stored ca.crt is missing BasicConstraints".to_string())
        })?;

    if !bc.value.ca {
        return Err(AppError::Security(
            "stored ca.crt does not have BasicConstraints CA:TRUE".to_string(),
        ));
    }

    Ok(CaCertificateInfo {
        subject: cert.subject().to_string(),
        serial_hex: cert.raw_serial_as_string(),
        sha256_fingerprint: sha256_fingerprint_hex(ca_der),
        not_before_utc: cert.validity().not_before.to_string(),
        not_after_utc: cert.validity().not_after.to_string(),
        algorithm: "ECDSA P-256 + SHA-256",
    })
}

fn verify_cert_matches_keypair(cert_der: &[u8], key_pair: &KeyPair) -> AppResult<()> {
    let (_, cert) = X509Certificate::from_der(cert_der)
        .map_err(|err| AppError::Security(format!("failed to parse X.509 certificate: {err}")))?;
    let cert_spki = cert.public_key().raw;
    let key_spki = key_pair.public_key_der();
    if cert_spki != key_spki.as_slice() {
        return Err(AppError::Security(
            "certificate public key does not match stored private key".to_string(),
        ));
    }
    Ok(())
}

fn generate_local_ca(certs_dir: &Path) -> AppResult<(String, KeyPair, CaCertificateInfo)> {
    let ca_key_pair = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(|err| {
        AppError::Security(format!("failed to generate ECDSA P-256 CA key: {err}"))
    })?;

    let mut params = CertificateParams::default();
    params
        .distinguished_name
        .push(DnType::CommonName, "MintDeck Local Root CA");
    params
        .distinguished_name
        .push(DnType::OrganizationName, "MintDeck");
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];

    let now = OffsetDateTime::now_utc();
    params.not_before = now - TimeDuration::hours(1);
    params.not_after = now + TimeDuration::days(CA_VALIDITY_DAYS);

    let ca_cert = params
        .self_signed(&ca_key_pair)
        .map_err(|err| AppError::Security(format!("failed to self-sign Local Root CA: {err}")))?;

    let ca_cert_pem = ca_cert.pem();
    let ca_key_pem = Zeroizing::new(ca_key_pair.serialize_pem());
    let ca_info = extract_ca_info(ca_cert.der().as_ref())?;

    write_file_atomic_secure(
        &certs_dir.join(CA_KEY_FILE),
        ca_key_pem.as_bytes(),
        FILE_MODE_SECRET,
    )?;
    write_file_atomic_secure(
        &certs_dir.join(CA_CERT_FILE),
        ca_cert_pem.as_bytes(),
        FILE_MODE_PUBLIC,
    )?;

    info!(
        sha256_fingerprint = %ca_info.sha256_fingerprint,
        "Generated new MintDeck Local Root CA (ECDSA P-256 + SHA-256)"
    );

    Ok((ca_cert_pem, ca_key_pair, ca_info))
}

/// Loads an existing Local Root CA or generates one on first run.
///
/// Fails closed if only one of `ca.crt`/`ca.key` exists or if the pair is
/// corrupted/mismatched so an existing trust anchor is never silently replaced.
pub fn load_or_create_ca(certs_dir: &Path) -> AppResult<(String, KeyPair, CaCertificateInfo)> {
    ensure_secure_certs_dir(certs_dir)?;

    let ca_cert_path = certs_dir.join(CA_CERT_FILE);
    let ca_key_path = certs_dir.join(CA_KEY_FILE);

    let cert_exists = fs::symlink_metadata(&ca_cert_path).is_ok();
    let key_exists = fs::symlink_metadata(&ca_key_path).is_ok();

    match (cert_exists, key_exists) {
        (false, false) => generate_local_ca(certs_dir),
        (true, false) | (false, true) => Err(AppError::Security(
            "incomplete Local CA state (missing ca.crt or ca.key); refusing to overwrite existing CA silently"
                .to_string(),
        )),
        (true, true) => {
            let ca_cert_bytes = read_regular_file(&ca_cert_path)?;
            let ca_key_bytes = Zeroizing::new(read_regular_file(&ca_key_path)?);
            let ca_cert_pem = String::from_utf8(ca_cert_bytes).map_err(|err| {
                AppError::Security(format!("ca.crt is not valid UTF-8: {err}"))
            })?;
            let ca_key_pem = Zeroizing::new(String::from_utf8(ca_key_bytes.to_vec()).map_err(
                |err| AppError::Security(format!("ca.key is not valid UTF-8: {err}")),
            )?);

            let ca_der = parse_single_pem_cert(ca_cert_pem.as_bytes())?;
            let ca_info = extract_ca_info(&ca_der)?;
            let ca_key_pair = KeyPair::from_pem(&ca_key_pem).map_err(|err| {
                AppError::Security(format!("failed to parse stored ca.key: {err}"))
            })?;
            verify_cert_matches_keypair(&ca_der, &ca_key_pair)?;

            info!(
                sha256_fingerprint = %ca_info.sha256_fingerprint,
                "Loaded existing MintDeck Local Root CA"
            );

            Ok((ca_cert_pem, ca_key_pair, ca_info))
        }
    }
}

/// Checks whether an existing leaf certificate on disk is valid for `bind_ip`,
/// matches `server.key`, is NOT a CA, has `serverAuth` EKU, and has more than
/// 30 days of validity remaining.
fn is_existing_leaf_valid(
    certs_dir: &Path,
    bind_ip: Ipv4Addr,
) -> AppResult<Option<(CertificateDer<'static>, PrivateKeyDer<'static>)>> {
    let cert_path = certs_dir.join(SERVER_CERT_FILE);
    let key_path = certs_dir.join(SERVER_KEY_FILE);

    if fs::symlink_metadata(&cert_path).is_err() || fs::symlink_metadata(&key_path).is_err() {
        return Ok(None);
    }

    let cert_bytes = read_regular_file(&cert_path)?;
    let key_bytes = Zeroizing::new(read_regular_file(&key_path)?);
    let key_pem = Zeroizing::new(
        String::from_utf8(key_bytes.to_vec())
            .map_err(|err| AppError::Security(format!("server.key is not valid UTF-8: {err}")))?,
    );

    let cert_der = match parse_single_pem_cert(&cert_bytes) {
        Ok(der) => der,
        Err(_) => return Ok(None),
    };
    let key_pair = match KeyPair::from_pem(&key_pem) {
        Ok(kp) => kp,
        Err(_) => return Ok(None),
    };
    if verify_cert_matches_keypair(&cert_der, &key_pair).is_err() {
        return Ok(None);
    }

    let (_, parsed) = match X509Certificate::from_der(&cert_der) {
        Ok(c) => c,
        Err(_) => return Ok(None),
    };

    // Must NOT be a CA.
    if let Ok(Some(bc)) = parsed.basic_constraints() {
        if bc.value.ca {
            return Ok(None);
        }
    }

    // Must have ServerAuth EKU.
    let has_server_auth = parsed
        .extended_key_usage()
        .ok()
        .flatten()
        .map(|eku| eku.value.server_auth)
        .unwrap_or(false);
    if !has_server_auth {
        return Ok(None);
    }

    // Must contain exact bind_ip in SAN.
    let expected_octets = bind_ip.octets();
    let has_matching_ip = parsed
        .subject_alternative_name()
        .ok()
        .flatten()
        .map(|san| {
            san.value.general_names.iter().any(|name| match name {
                GeneralName::IPAddress(bytes) => *bytes == expected_octets.as_slice(),
                _ => false,
            })
        })
        .unwrap_or(false);
    if !has_matching_ip {
        return Ok(None);
    }

    // Must have > 30 days remaining validity.
    let now_ts = OffsetDateTime::now_utc().unix_timestamp();
    let not_after_ts = parsed.validity().not_after.timestamp();
    if not_after_ts - now_ts <= LEAF_RENEWAL_THRESHOLD_SECS {
        return Ok(None);
    }

    let key_der = parse_private_key_der_from_pem(&key_pem)?;
    Ok(Some((CertificateDer::from(cert_der), key_der)))
}

/// Ensures a valid Local Root CA exists and a valid leaf server certificate for
/// `bind_ip` is loaded (generating or renewing the leaf if missing, expired, or
/// bound to a different IPv4 address).
pub fn ensure_server_tls_material(
    certs_dir: &Path,
    bind_ip: Ipv4Addr,
) -> AppResult<LoadedServerTlsMaterial> {
    let (ca_pem, ca_key_pair, ca_info) = load_or_create_ca(certs_dir)?;

    if let Some((leaf_cert_der, leaf_key_der)) = is_existing_leaf_valid(certs_dir, bind_ip)? {
        info!(bind_ip = %bind_ip, "Reusing valid existing leaf server certificate");
        return Ok(LoadedServerTlsMaterial {
            leaf_cert_der,
            leaf_key_der,
            ca_info,
        });
    }

    // Build signing CA representation from stored ca.crt + ca.key.
    let ca_params = CertificateParams::from_ca_cert_pem(&ca_pem).map_err(|err| {
        AppError::Security(format!("failed to reconstruct CA signing params: {err}"))
    })?;
    let ca_issuer_cert = ca_params
        .self_signed(&ca_key_pair)
        .map_err(|err| AppError::Security(format!("failed to prepare CA signing handle: {err}")))?;

    let leaf_key_pair = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(|err| {
        AppError::Security(format!("failed to generate ECDSA P-256 server key: {err}"))
    })?;

    let mut leaf_params = CertificateParams::default();
    leaf_params
        .distinguished_name
        .push(DnType::CommonName, format!("MintDeck Server ({bind_ip})"));
    leaf_params.is_ca = IsCa::NoCa;
    leaf_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    leaf_params.subject_alt_names = vec![SanType::IpAddress(IpAddr::V4(bind_ip))];

    let now = OffsetDateTime::now_utc();
    leaf_params.not_before = now - TimeDuration::hours(1);
    leaf_params.not_after = now + TimeDuration::days(LEAF_VALIDITY_DAYS);

    let leaf_cert = leaf_params
        .signed_by(&leaf_key_pair, &ca_issuer_cert, &ca_key_pair)
        .map_err(|err| {
            AppError::Security(format!("failed to sign leaf server certificate: {err}"))
        })?;

    let leaf_cert_pem = leaf_cert.pem();
    let leaf_key_pem = Zeroizing::new(leaf_key_pair.serialize_pem());
    let leaf_cert_der = CertificateDer::from(leaf_cert.der().as_ref().to_vec());
    let leaf_key_der = parse_private_key_der_from_pem(&leaf_key_pem)?;

    write_file_atomic_secure(
        &certs_dir.join(SERVER_KEY_FILE),
        leaf_key_pem.as_bytes(),
        FILE_MODE_SECRET,
    )?;
    write_file_atomic_secure(
        &certs_dir.join(SERVER_CERT_FILE),
        leaf_cert_pem.as_bytes(),
        FILE_MODE_PUBLIC,
    )?;

    info!(
        bind_ip = %bind_ip,
        validity_days = LEAF_VALIDITY_DAYS,
        "Issued new ECDSA P-256 leaf server certificate signed by Local Root CA"
    );

    Ok(LoadedServerTlsMaterial {
        leaf_cert_der,
        leaf_key_der,
        ca_info,
    })
}

/// Reads public CA certificate metadata (creating the CA if first run).
pub fn get_or_init_ca_info(certs_dir: &Path) -> AppResult<CaCertificateInfo> {
    let (_, _, info) = load_or_create_ca(certs_dir)?;
    Ok(info)
}

/// Exports ONLY the public `ca.crt` file to `destination_path` using symlink-safe
/// atomic write. `ca.key` is never read or touched.
pub fn export_public_ca_cert(certs_dir: &Path, destination_path: &Path) -> AppResult<()> {
    let ca_cert_path = certs_dir.join(CA_CERT_FILE);
    let ca_bytes = read_regular_file(&ca_cert_path)?;
    // Validate it is indeed a valid public CA certificate (never a private key).
    let ca_der = parse_single_pem_cert(&ca_bytes)?;
    let _ = extract_ca_info(&ca_der)?;

    write_file_atomic_secure(destination_path, &ca_bytes, FILE_MODE_PUBLIC)?;
    info!(
        destination = %destination_path.display(),
        "Exported public Local Root CA certificate (ca.crt)"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-pki-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn generates_ecdsa_p256_ca_and_leaf_with_required_extensions_and_permissions() {
        let dir = unique_temp_dir("gen");
        let bind_ip = Ipv4Addr::new(192, 168, 1, 55);

        let material = ensure_server_tls_material(&dir, bind_ip).expect("generate PKI");

        // Verify directory 0700 & file permissions 0600 / 0644.
        let dir_mode = fs::metadata(&dir).expect("dir meta").permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(
            fs::metadata(dir.join(CA_KEY_FILE))
                .expect("ca.key")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(dir.join(SERVER_KEY_FILE))
                .expect("server.key")
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(dir.join(CA_CERT_FILE))
                .expect("ca.crt")
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
        assert_eq!(
            fs::metadata(dir.join(SERVER_CERT_FILE))
                .expect("server.crt")
                .permissions()
                .mode()
                & 0o777,
            0o644
        );

        // Inspect CA certificate X.509 properties.
        let ca_bytes = fs::read(dir.join(CA_CERT_FILE)).expect("read ca.crt");
        let ca_der = parse_single_pem_cert(&ca_bytes).expect("parse ca.crt");
        let (_, ca_x509) = X509Certificate::from_der(&ca_der).expect("ca x509");
        let ca_bc = ca_x509.basic_constraints().expect("bc").expect("some bc");
        assert!(ca_bc.value.ca);
        assert_eq!(ca_bc.value.path_len_constraint, Some(0));
        // ECDSA-SHA256 OID: 1.2.840.10045.4.3.2
        assert_eq!(
            ca_x509.signature_algorithm.algorithm.to_id_string(),
            "1.2.840.10045.4.3.2"
        );
        assert_eq!(material.ca_info.algorithm, "ECDSA P-256 + SHA-256");

        // Inspect Leaf certificate X.509 properties.
        let (_, leaf_x509) =
            X509Certificate::from_der(material.leaf_cert_der.as_ref()).expect("leaf x509");
        if let Ok(Some(bc)) = leaf_x509.basic_constraints() {
            assert!(!bc.value.ca);
        }
        assert_eq!(
            leaf_x509.signature_algorithm.algorithm.to_id_string(),
            "1.2.840.10045.4.3.2"
        );
        let eku = leaf_x509
            .extended_key_usage()
            .expect("eku")
            .expect("some eku");
        assert!(eku.value.server_auth);
        let san = leaf_x509
            .subject_alternative_name()
            .expect("san")
            .expect("some san");
        let has_ip = san.value.general_names.iter().any(|n| match n {
            GeneralName::IPAddress(b) => *b == bind_ip.octets().as_slice(),
            _ => false,
        });
        assert!(has_ip, "leaf cert must include exact bind IP SAN");

        // Verify leaf validity <= 365 days (+ 1h backdate skew).
        let span_secs = leaf_x509.validity().not_after.timestamp()
            - leaf_x509.validity().not_before.timestamp();
        assert!(span_secs <= (LEAF_VALIDITY_DAYS * 86400) + 7200);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reuses_existing_ca_across_launches_and_reissues_leaf_on_ip_change() {
        let dir = unique_temp_dir("reuse");
        let ip1 = Ipv4Addr::new(192, 168, 1, 10);
        let ip2 = Ipv4Addr::new(192, 168, 1, 20);

        let first = ensure_server_tls_material(&dir, ip1).expect("first");
        let second = ensure_server_tls_material(&dir, ip1).expect("second same ip");
        assert_eq!(
            first.ca_info.sha256_fingerprint,
            second.ca_info.sha256_fingerprint
        );
        assert_eq!(first.leaf_cert_der.as_ref(), second.leaf_cert_der.as_ref());

        // IP change must reuse the same CA but issue a new leaf with ip2 SAN.
        let third = ensure_server_tls_material(&dir, ip2).expect("third new ip");
        assert_eq!(
            first.ca_info.sha256_fingerprint,
            third.ca_info.sha256_fingerprint
        );
        assert_ne!(first.leaf_cert_der.as_ref(), third.leaf_cert_der.as_ref());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fails_closed_when_ca_key_missing_or_symlink_present() {
        let dir = unique_temp_dir("failclosed");
        let ip = Ipv4Addr::new(192, 168, 1, 10);
        let _ = ensure_server_tls_material(&dir, ip).expect("initial");

        // Removing ca.key while ca.crt remains must fail closed (never silently overwrite CA).
        fs::remove_file(dir.join(CA_KEY_FILE)).expect("remove ca.key");
        let err = ensure_server_tls_material(&dir, ip);
        assert!(matches!(err, Err(AppError::Security(_))));

        // Exporting to a symlink destination must be rejected.
        let export_target = dir.join("real.crt");
        let symlink_path = dir.join("evil-link.crt");
        fs::write(&export_target, b"placeholder").expect("write target");
        symlink(&export_target, &symlink_path).expect("create symlink");
        let export_err = export_public_ca_cert(&dir, &symlink_path);
        assert!(matches!(export_err, Err(AppError::Security(_))));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn exports_only_public_ca_cert_and_never_private_key() {
        let dir = unique_temp_dir("export");
        let _ = load_or_create_ca(&dir).expect("create ca");

        let exported = dir.join("exported-ca.crt");
        export_public_ca_cert(&dir, &exported).expect("export ca.crt");

        let exported_str = fs::read_to_string(&exported).expect("read exported");
        assert!(exported_str.contains("-----BEGIN CERTIFICATE-----"));
        assert!(!exported_str.contains("PRIVATE KEY"));

        let _ = fs::remove_dir_all(&dir);
    }
}
