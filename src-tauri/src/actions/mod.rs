//! Controlled action execution engine and RAM-only confirmation registry
//! (Phase 7.1).

pub mod confirmation;

pub use confirmation::{
    ConfirmationError, ConfirmationOutcomeKind, PendingConfirmationEntry,
    PendingConfirmationRegistry,
};
