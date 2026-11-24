//! Controlled action execution engine and RAM-only confirmation registry
//! (Phases 7.1–7.2).

pub mod audio;
pub mod command;
pub mod confirmation;
pub mod engine;
pub mod executor;
pub mod macro_action;
pub mod system;
pub mod web;

pub use confirmation::{
    ConfirmationError, ConfirmationOutcomeKind, PendingConfirmationEntry,
    PendingConfirmationRegistry,
};
pub use engine::{ActionConfigRecord, ActionEngine, ActionExecuteOutcome, ActionExecuteRequest};
pub use executor::{ActionExecutorBackend, CommandOutput, SessionType, SystemActionExecutor};
