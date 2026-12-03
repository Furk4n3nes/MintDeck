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
    pub icon_data_url: Option<String>,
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
            if let Some((name, icon_key)) = parse_desktop_entry(&content) {
                let icon_data_url = icon_key.as_deref().and_then(resolve_desktop_icon_data_url);
                by_id.insert(
                    desktop_id.clone(),
                    InstalledAppInfo {
                        desktop_id,
                        name,
                        icon_data_url,
                    },
                );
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

fn parse_desktop_entry(content: &str) -> Option<(String, Option<String>)> {
    let mut in_entry = false;
    let mut is_app = false;
    let mut hidden = false;
    let mut name: Option<String> = None;
    let mut icon: Option<String> = None;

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
            "Icon" if icon.is_none() && !val.is_empty() => {
                icon = Some(val.to_string());
            }
            _ => {}
        }
    }

    if is_app && !hidden {
        name.map(|n| (n, icon))
    } else {
        None
    }
}

const MAX_ICON_FILE_BYTES: u64 = 64 * 1024;

fn default_icon_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            let base = PathBuf::from(trimmed).join(".local/share/icons/hicolor");
            for size in ["64x64", "48x48", "128x128", "scalable"] {
                dirs.push(base.join(size).join("apps"));
            }
        }
    }
    let usr_hicolor = PathBuf::from("/usr/share/icons/hicolor");
    for size in ["64x64", "48x48", "128x128", "256x256", "scalable"] {
        dirs.push(usr_hicolor.join(size).join("apps"));
    }
    dirs.push(PathBuf::from("/usr/share/pixmaps"));
    let mint_y = PathBuf::from("/usr/share/icons/Mint-Y/apps");
    for size in ["64", "48", "96"] {
        dirs.push(mint_y.join(size));
    }
    dirs
}

pub fn resolve_desktop_icon_data_url(icon_key: &str) -> Option<String> {
    resolve_desktop_icon_data_url_in_dirs(icon_key, &default_icon_search_dirs())
}

pub fn resolve_desktop_icon_data_url_in_dirs(icon_key: &str, dirs: &[PathBuf]) -> Option<String> {
    let key = icon_key.trim();
    if key.is_empty() {
        return None;
    }

    let key_path = Path::new(key);
    if key_path.is_absolute() {
        if let Some(url) = try_encode_icon_file(key_path) {
            return Some(url);
        }
        if key_path.extension().is_none() {
            for ext in ["png", "svg"] {
                let mut cand = key_path.as_os_str().to_os_string();
                cand.push(".");
                cand.push(ext);
                if let Some(url) = try_encode_icon_file(Path::new(&cand)) {
                    return Some(url);
                }
            }
        }
        return None;
    }

    let has_ext =
        key.to_ascii_lowercase().ends_with(".png") || key.to_ascii_lowercase().ends_with(".svg");
    if has_ext {
        for dir in dirs {
            if let Some(url) = try_encode_icon_file(&dir.join(key)) {
                return Some(url);
            }
        }
        return None;
    }

    // Prioritize PNG first for iOS 9 Safari compatibility, then SVG fallback.
    for ext in ["png", "svg"] {
        let filename = format!("{key}.{ext}");
        for dir in dirs {
            if let Some(url) = try_encode_icon_file(&dir.join(&filename)) {
                return Some(url);
            }
        }
    }
    None
}

fn try_encode_icon_file(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    let mime = match ext.as_str() {
        "png" => "image/png",
        "svg" => "image/svg+xml",
        _ => return None,
    };
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() == 0 || meta.len() > MAX_ICON_FILE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_ICON_FILE_BYTES {
        return None;
    }
    Some(format!("data:{mime};base64,{}", encode_base64(&bytes)))
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = if chunk.len() > 1 {
            chunk[1] as usize
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            chunk[2] as usize
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) & 0x3F] as char);
        out.push(TABLE[(triple >> 12) & 0x3F] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(triple >> 6) & 0x3F] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[triple & 0x3F] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn contains_shell_metacharacters(arg: &str) -> bool {
    arg.contains("$(")
        || arg.contains('`')
        || arg.contains("&&")
        || arg.contains("||")
        || arg.contains(';')
        || arg.contains('|')
}
