//! X11-only keyboard macro executor (`macro` category).
//!
//! Security & compatibility rules (`AGENTS.md` §8.4):
//! - Wayland sessions MUST fail clearly with `AppError::Unsupported` (never fall
//!   back to root/`uinput` or unreliable injection).
//! - Maximum 20 steps and maximum 10,000 ms total delay.
//! - No recursion.

use serde::{Deserialize, Serialize};

use crate::actions::executor::{
    ActionExecutorBackend, CommandOutput, SessionType, DEFAULT_ACTION_TIMEOUT,
    MAX_ACTION_OUTPUT_BYTES,
};
use crate::error::{AppError, AppResult};

pub const MAX_MACRO_STEPS: usize = 20;
pub const MAX_MACRO_DURATION_MS: u64 = 10_000;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MacroStep {
    Key { combo: String },
    Type { text: String },
    Delay { ms: u64 },
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct MacroActionConfig {
    pub steps: Vec<MacroStep>,
}

impl MacroActionConfig {
    pub fn validate(&self) -> AppResult<()> {
        if self.steps.is_empty() || self.steps.len() > MAX_MACRO_STEPS {
            return Err(AppError::Validation(format!(
                "macro steps count must be between 1 and {MAX_MACRO_STEPS}"
            )));
        }

        let mut total_delay_ms = 0u64;
        for step in &self.steps {
            match step {
                MacroStep::Key { combo } => validate_key_combo(combo)?,
                MacroStep::Type { text } => {
                    if text.is_empty() || text.len() > 256 || text.chars().any(|c| c.is_control()) {
                        return Err(AppError::Validation(
                            "macro type text must be 1..=256 printable characters".to_string(),
                        ));
                    }
                }
                MacroStep::Delay { ms } => {
                    total_delay_ms = total_delay_ms.saturating_add(*ms);
                    if total_delay_ms > MAX_MACRO_DURATION_MS {
                        return Err(AppError::Validation(format!(
                            "macro total delay exceeds maximum {MAX_MACRO_DURATION_MS} ms"
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn execute(&self, backend: &dyn ActionExecutorBackend) -> AppResult<CommandOutput> {
        self.validate()?;

        match backend.detect_session_type() {
            SessionType::Wayland => {
                return Err(AppError::Unsupported(
                    "Wayland session detected: macro keyboard injection is unsupported on Wayland"
                        .to_string(),
                ));
            }
            SessionType::X11 => {}
            SessionType::Unknown(other) => {
                return Err(AppError::Unsupported(format!(
                    "Unsupported or unknown display session '{other}' for macro injection (X11 required)"
                )));
            }
        }

        let mut last = CommandOutput {
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
            truncated: false,
        };

        for step in &self.steps {
            match step {
                MacroStep::Key { combo } => {
                    last = backend.run_command(
                        "xdotool",
                        &[
                            "key".to_string(),
                            "--clearmodifiers".to_string(),
                            combo.clone(),
                        ],
                        DEFAULT_ACTION_TIMEOUT,
                        MAX_ACTION_OUTPUT_BYTES,
                    )?;
                }
                MacroStep::Type { text } => {
                    last = backend.run_command(
                        "xdotool",
                        &[
                            "type".to_string(),
                            "--clearmodifiers".to_string(),
                            text.clone(),
                        ],
                        DEFAULT_ACTION_TIMEOUT,
                        MAX_ACTION_OUTPUT_BYTES,
                    )?;
                }
                MacroStep::Delay { ms } => {
                    std::thread::sleep(std::time::Duration::from_millis(*ms));
                }
            }
        }

        Ok(last)
    }
}

fn validate_key_combo(combo: &str) -> AppResult<()> {
    let trimmed = combo.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(AppError::Validation(
            "macro key combo must be 1..=64 characters".to_string(),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '_' | '-'))
    {
        return Err(AppError::Validation(format!(
            "invalid macro key combo '{trimmed}'"
        )));
    }
    Ok(())
}
