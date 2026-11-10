//! Security and Local CA PKI module.
//!
//! Phase 3 implements the Locally Managed Certificate Authority (ECDSA P-256 +
//! SHA-256), leaf server certificate lifecycle, and secure `ca.crt` export.
//! Device pairing, `claim_secret`, and token authentication belong to Phase 7.

pub mod pki;
