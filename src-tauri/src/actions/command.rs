//! Allowlisted command action validator and executor (`command` category).
//!
//! Security rules (`SECURITY.md` & `AGENTS.md` §8.4):
//! - Never invokes a shell (`sh -c`, `bash -c`, etc.).
//! - Never allows unrestricted `sudo`/`su`/`pkexec`/`doas`/`env`/`eval`.
//! - Uses explicit program allowlist + validated argument array.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
pub struct InstalledAppInfo {
    pub desktop_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct CommandActionConfig {
    #[serde(default, alias = "executable")]
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub dangerous: Option<bool>,
    #[serde(default)]
    pub detached: Option<bool>,
    #[serde(default)]
    pub desktop_id: Option<String>,
}

impl CommandActionConfig {
    pub fn validate(&self) -> AppResult<()> {
        self.validate_with_desktop_dirs(&default_desktop_entry_dirs())
    }

    pub fn validate_with_desktop_dirs(&self, desktop_dirs: &[PathBuf]) -> AppResult<()> {
        if let Some(ref raw_id) = self.desktop_id {
            return validate_desktop_id_in_dirs(raw_id, desktop_dirs).map(|_| ());
        }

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
        if self.desktop_id.is_some() {
            return false;
        }
        let basename = Path::new(self.program.trim())
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        matches!(basename, "systemctl" | "loginctl")
    }

    pub fn execute(&self, backend: &dyn ActionExecutorBackend) -> AppResult<CommandOutput> {
        self.execute_with_desktop_dirs(backend, &default_desktop_entry_dirs())
    }

    pub fn execute_with_desktop_dirs(
        &self,
        backend: &dyn ActionExecutorBackend,
        desktop_dirs: &[PathBuf],
    ) -> AppResult<CommandOutput> {
        self.validate_with_desktop_dirs(desktop_dirs)?;
        if let Some(ref raw_id) = self.desktop_id {
            let clean_id = raw_id.trim().to_string();
            return backend.spawn_detached("gtk-launch", &[clean_id]);
        }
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

pub fn default_desktop_entry_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed).join(".local/share/applications"));
        }
    }
    dirs.push(PathBuf::from("/usr/share/applications"));
    dirs
}

pub fn validate_desktop_id_syntax(raw_id: &str) -> AppResult<String> {
    let id = raw_id.trim();
    if id.is_empty() || id.len() > 128 {
        return Err(AppError::Validation(
            "desktop_id must be 1..=128 characters".to_string(),
        ));
    }
    if id.contains('/') || id.contains('\\') || id.contains("..") {
        return Err(AppError::Security(
            "desktop_id must not contain path separators or '..'".to_string(),
        ));
    }
    if !id.ends_with(".desktop") {
        return Err(AppError::Validation(
            "desktop_id must end with '.desktop'".to_string(),
        ));
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(AppError::Security(
            "desktop_id contains forbidden characters".to_string(),
        ));
    }
    Ok(id.to_string())
}

pub fn validate_desktop_id_in_dirs(raw_id: &str, dirs: &[PathBuf]) -> AppResult<String> {
    let clean_id = validate_desktop_id_syntax(raw_id)?;
    let exists = dirs.iter().any(|dir| dir.join(&clean_id).is_file());
    if !exists {
        return Err(AppError::Validation(format!(
            "desktop entry '{clean_id}' was not found in installed application directories"
        )));
    }
    Ok(clean_id)
}

pub fn list_installed_desktop_apps() -> Vec<InstalledAppInfo> {
    scan_installed_desktop_apps(&default_desktop_entry_dirs())
}

pub fn scan_installed_desktop_apps(dirs: &[PathBuf]) -> Vec<InstalledAppInfo> {
    let mut by_id: BTreeMap<String, InstalledAppInfo> = BTreeMap::new();

    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let Ok(desktop_id) = validate_desktop_id_syntax(file_name) else {
                continue;
            };
            if by_id.contains_key(&desktop_id) {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            if let Some(name) = parse_desktop_entry_name(&content) {
                by_id.insert(desktop_id.clone(), InstalledAppInfo { desktop_id, name });
            }
        }
    }

    let mut apps: Vec<InstalledAppInfo> = by_id.into_values().collect();
    apps.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.desktop_id.cmp(&b.desktop_id))
    });
    apps
}

fn parse_desktop_entry_name(content: &str) -> Option<String> {
    let mut in_entry = false;
    let mut is_app = false;
    let mut hidden = false;
    let mut name: Option<String> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            if line == "[Desktop Entry]" {
                in_entry = true;
                continue;
            } else if in_entry {
                break;
            } else {
                continue;
            }
        }
        if !in_entry {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "Type" => is_app = val == "Application",
            "NoDisplay" | "Hidden" => {
                if val.eq_ignore_ascii_case("true") {
                    hidden = true;
                }
            }
            "Name" if name.is_none() && !val.is_empty() => {
                name = Some(val.to_string());
            }
            _ => {}
        }
    }

    if is_app && !hidden {
        name
    } else {
        None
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
