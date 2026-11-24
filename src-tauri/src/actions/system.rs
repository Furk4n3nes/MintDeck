//! System power, lock, and screenshot action executor (`system` category).

use serde::{Deserialize, Serialize};

use crate::actions::executor::{
    ActionExecutorBackend, CommandOutput, DEFAULT_ACTION_TIMEOUT, MAX_ACTION_OUTPUT_BYTES,
};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct SystemActionConfig {
    pub operation: String,
}

impl SystemActionConfig {
    pub fn validate(&self) -> AppResult<()> {
        match self.operation.as_str() {
            "shutdown" | "restart" | "suspend" | "lock_screen" | "screenshot" => Ok(()),
            other => Err(AppError::Validation(format!(
                "unsupported system operation '{other}'"
            ))),
        }
    }

    /// Backend security rule: power and lock-screen actions ALWAYS require
    /// local desktop confirmation regardless of DB `requires_confirmation`.
    pub fn is_dangerous(&self) -> bool {
        matches!(
            self.operation.as_str(),
            "shutdown" | "restart" | "suspend" | "lock_screen"
        )
    }

    pub fn execute(&self, backend: &dyn ActionExecutorBackend) -> AppResult<CommandOutput> {
        self.validate()?;
        let (program, args): (&str, Vec<String>) = match self.operation.as_str() {
            "shutdown" => ("systemctl", vec!["poweroff".to_string()]),
            "restart" => ("systemctl", vec!["reboot".to_string()]),
            "suspend" => ("systemctl", vec!["suspend".to_string()]),
            "lock_screen" => ("loginctl", vec!["lock-session".to_string()]),
            "screenshot" => ("gnome-screenshot", Vec::new()),
            _ => unreachable!("validated above"),
        };

        backend.run_command(
            program,
            &args,
            DEFAULT_ACTION_TIMEOUT,
            MAX_ACTION_OUTPUT_BYTES,
        )
    }
}
