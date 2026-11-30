//! Abstract OS execution backend for MintDeck actions so automated tests
//! never invoke destructive OS commands (`shutdown`, `reboot`, `xdotool`, etc.).

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::{AppError, AppResult};

/// Default per-command execution timeout (15 seconds).
pub const DEFAULT_ACTION_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum captured stdout/stderr bytes per command (8 KiB).
pub const MAX_ACTION_OUTPUT_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionType {
    X11,
    Wayland,
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

/// Trait abstracting OS command execution, session detection, and HTTP calls.
pub trait ActionExecutorBackend: Send + Sync {
    fn run_command(
        &self,
        program: &str,
        args: &[String],
        timeout: Duration,
        max_output_bytes: usize,
    ) -> AppResult<CommandOutput>;

    /// Spawns a GUI/browser process detached from stdio pipes so it does not
    /// block waiting for child stdout/stderr EOF.
    fn spawn_detached(&self, program: &str, args: &[String]) -> AppResult<CommandOutput> {
        self.run_command(
            program,
            args,
            DEFAULT_ACTION_TIMEOUT,
            MAX_ACTION_OUTPUT_BYTES,
        )
    }

    fn detect_session_type(&self) -> SessionType;

    fn http_request(
        &self,
        method: &str,
        url: &str,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> AppResult<CommandOutput>;
}

/// Real Linux process executor using `std::process::Command` with direct
/// argument arrays (never `sh -c`).
#[derive(Debug, Default)]
pub struct SystemActionExecutor;

impl ActionExecutorBackend for SystemActionExecutor {
    fn run_command(
        &self,
        program: &str,
        args: &[String],
        timeout: Duration,
        max_output_bytes: usize,
    ) -> AppResult<CommandOutput> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| AppError::Runtime(format!("failed to spawn '{program}': {err}")))?;

        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st,
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(AppError::Runtime(format!(
                            "command '{program}' timed out after {}s",
                            timeout.as_secs()
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(err) => {
                    let _ = child.kill();
                    return Err(AppError::Runtime(format!(
                        "failed while waiting for '{program}': {err}"
                    )));
                }
            }
        };

        let mut stdout_buf = Vec::new();
        let mut stderr_buf = Vec::new();
        let mut truncated = false;

        if let Some(out) = child.stdout.take() {
            let mut limited = out.take((max_output_bytes as u64).saturating_add(1));
            let _ = limited.read_to_end(&mut stdout_buf);
            if stdout_buf.len() > max_output_bytes {
                stdout_buf.truncate(max_output_bytes);
                truncated = true;
            }
        }
        if let Some(err) = child.stderr.take() {
            let mut limited = err.take((max_output_bytes as u64).saturating_add(1));
            let _ = limited.read_to_end(&mut stderr_buf);
            if stderr_buf.len() > max_output_bytes {
                stderr_buf.truncate(max_output_bytes);
                truncated = true;
            }
        }

        Ok(CommandOutput {
            exit_code: status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&stdout_buf).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_buf).into_owned(),
            truncated,
        })
    }

    fn spawn_detached(&self, program: &str, args: &[String]) -> AppResult<CommandOutput> {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| AppError::Runtime(format!("failed to spawn '{program}': {err}")))?;
        Ok(CommandOutput {
            exit_code: 0,
            stdout: format!("spawned '{program}' detached"),
            stderr: String::new(),
            truncated: false,
        })
    }

    fn detect_session_type(&self) -> SessionType {
        if let Ok(wayland) = std::env::var("WAYLAND_DISPLAY") {
            if !wayland.trim().is_empty() {
                return SessionType::Wayland;
            }
        }
        let raw = std::env::var("XDG_SESSION_TYPE")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        match raw.as_str() {
            "wayland" => SessionType::Wayland,
            "x11" => SessionType::X11,
            other => SessionType::Unknown(other.to_string()),
        }
    }

    fn http_request(
        &self,
        method: &str,
        url: &str,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> AppResult<CommandOutput> {
        let secs = timeout.as_secs().max(1).to_string();
        let args = vec![
            "--silent".to_string(),
            "--show-error".to_string(),
            "--proto".to_string(),
            "=http,https".to_string(),
            "--max-redirs".to_string(),
            "0".to_string(),
            "--max-time".to_string(),
            secs,
            "--request".to_string(),
            method.to_string(),
            "--".to_string(),
            url.to_string(),
        ];
        self.run_command("curl", &args, timeout, max_response_bytes)
    }
}
