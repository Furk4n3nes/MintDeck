//! Allowlisted command action validator and executor (`command` category).
//!
//! Security rules (`SECURITY.md` & `AGENTS.md` §8.4):
//! - Never invokes a shell (`sh -c`, `bash -c`, etc.).
//! - Never allows unrestricted `sudo`/`su`/`pkexec`/`doas`/`env`/`eval`.
//! - Uses explicit program allowlist + validated argument array.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::actions::executor::{
    ActionExecutorBackend, CommandOutput, DEFAULT_ACTION_TIMEOUT, MAX_ACTION_OUTPUT_BYTES,
};
use crate::error::{AppError, AppResult};

/// Built-in default allowlist of safe user-space programs.
pub const ALLOWED_COMMAND_PROGRAMS: &[&str] = &[
    "notify-send",
    "pactl",
    "wpctl",
    "playerctl",
    "xdg-open",
    "google-chrome",
    "google-chrome-stable",
    "xdg-screensaver",
    "gnome-screenshot",
    "systemctl",
    "loginctl",
    "echo",
    "date",
    "uname",
    "uptime",
];

const FORBIDDEN_PROGRAMS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "fish", "ash", "ksh", "csh", "tcsh", "sudo", "su", "pkexec",
    "doas", "env", "eval", "xargs", "python", "python3", "perl", "ruby", "node",
];

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct CommandActionConfig {
    #[serde(alias = "executable")]
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub dangerous: Option<bool>,
    #[serde(default)]
    pub detached: Option<bool>,
}

impl CommandActionConfig {
    pub fn validate(&self) -> AppResult<()> {
        let prog = self.program.trim();
        if prog.is_empty() || prog.len() > 256 || prog.chars().any(|c| c.is_control()) {
            return Err(AppError::Validation(
                "command program must be a non-empty printable string".to_string(),
            ));
        }

        let basename = Path::new(prog)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(prog);

        if FORBIDDEN_PROGRAMS.contains(&basename) {
            return Err(AppError::Security(format!(
                "program '{basename}' is forbidden for remote command execution"
            )));
        }

        if !ALLOWED_COMMAND_PROGRAMS.contains(&basename) {
            return Err(AppError::Validation(format!(
                "program '{basename}' is not in the command allowlist"
            )));
        }

        if self.args.len() > 32 {
            return Err(AppError::Validation(
                "command argument count exceeds maximum (32)".to_string(),
            ));
        }

        for arg in &self.args {
            if arg.len() > 512 || arg.chars().any(|c| c.is_control()) {
                return Err(AppError::Validation(
                    "command arguments must be <= 512 printable characters".to_string(),
                ));
            }
            if contains_shell_metacharacters(arg) {
                return Err(AppError::Security(
                    "command argument contains forbidden shell metacharacters".to_string(),
                ));
            }
        }

        Ok(())
    }

    pub fn is_dangerous(&self) -> bool {
        if self.dangerous == Some(true) {
            return true;
        }
        let basename = Path::new(self.program.trim())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        matches!(basename, "systemctl" | "loginctl")
    }

    pub fn execute(&self, backend: &dyn ActionExecutorBackend) -> AppResult<CommandOutput> {
        self.validate()?;
        if self.detached == Some(true) {
            backend.spawn_detached(self.program.trim(), &self.args)
        } else {
            backend.run_command(
                self.program.trim(),
                &self.args,
                DEFAULT_ACTION_TIMEOUT,
                MAX_ACTION_OUTPUT_BYTES,
            )
        }
    }
}

fn contains_shell_metacharacters(arg: &str) -> bool {
    arg.contains("$(")
        || arg.contains('`')
        || arg.contains("&&")
        || arg.contains("||")
        || arg.contains(';')
        || arg.contains('|')
}
