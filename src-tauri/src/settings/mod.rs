//! Application configuration loading, defaults, and validation.
//!
//! Sensitive authentication secrets, pepper keys, and TLS/CA private keys must
//! never be stored in `app_settings`.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::database::repositories::settings_repository::{self, SettingRecord};
use crate::database::Database;
use crate::error::{AppError, AppResult};

pub const DEFAULT_LANGUAGE: &str = "en";
pub const DEFAULT_THEME: &str = "dark";
pub const DEFAULT_SERVER_PORT: u16 = 8765;
pub const DEFAULT_NETWORK_INTERFACE: &str = "auto";
pub const DEFAULT_MONITORING_ENABLED: bool = true;

const KEY_LANGUAGE: &str = "application_language";
const KEY_THEME: &str = "application_theme";
const KEY_SERVER_PORT: &str = "server_port";
const KEY_NETWORK_INTERFACE: &str = "network_interface";
const KEY_MONITORING_ENABLED: &str = "monitoring_enabled";
const KEY_ONBOARDING_COMPLETED: &str = "onboarding_completed";
const KEY_USER_DISPLAY_NAME: &str = "user_display_name";
const KEY_AUTOSTART_ENABLED: &str = "autostart_enabled";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSettings {
    pub application_language: String,
    pub application_theme: String,
    pub server_port: u16,
    pub network_interface: String,
    pub monitoring_enabled: bool,
    pub onboarding_completed: bool,
    pub user_display_name: String,
    pub autostart_enabled: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            application_language: DEFAULT_LANGUAGE.to_string(),
            application_theme: DEFAULT_THEME.to_string(),
            server_port: DEFAULT_SERVER_PORT,
            network_interface: DEFAULT_NETWORK_INTERFACE.to_string(),
            monitoring_enabled: DEFAULT_MONITORING_ENABLED,
            onboarding_completed: false,
            user_display_name: String::new(),
            autostart_enabled: false,
        }
    }
}

impl AppSettings {
    /// Validates all configuration values against MintDeck rules.
    pub fn validate(&self) -> AppResult<()> {
        if !matches!(self.application_language.as_str(), "en" | "tr") {
            return Err(AppError::Validation(
                "application_language must be 'en' or 'tr'".to_string(),
            ));
        }

        if !matches!(self.application_theme.as_str(), "dark" | "light") {
            return Err(AppError::Validation(
                "application_theme must be 'dark' or 'light'".to_string(),
            ));
        }

        if self.server_port < 1024 {
            return Err(AppError::Validation(
                "server_port must be an unprivileged port between 1024 and 65535".to_string(),
            ));
        }

        let iface = self.network_interface.trim();
        if iface.is_empty() || iface.len() > 64 {
            return Err(AppError::Validation(
                "network_interface must be between 1 and 64 characters".to_string(),
            ));
        }

        Ok(())
    }
}

fn utc_now_ms() -> AppResult<i64> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| AppError::Runtime(format!("system clock before UNIX_EPOCH: {err}")))?;
    i64::try_from(duration.as_millis())
        .map_err(|_| AppError::Runtime("timestamp overflow".to_string()))
}

/// Seeds missing default settings into SQLite and loads the validated [`AppSettings`].
pub fn load_or_initialize(db: &Database) -> AppResult<AppSettings> {
    let now_ms = utc_now_ms()?;
    let defaults = AppSettings::default();

    let default_records = [
        SettingRecord {
            key: KEY_LANGUAGE.to_string(),
            value: defaults.application_language.clone(),
            value_type: "string".to_string(),
            updated_at: now_ms,
        },
        SettingRecord {
            key: KEY_THEME.to_string(),
            value: defaults.application_theme.clone(),
            value_type: "string".to_string(),
            updated_at: now_ms,
        },
        SettingRecord {
            key: KEY_SERVER_PORT.to_string(),
            value: defaults.server_port.to_string(),
            value_type: "integer".to_string(),
            updated_at: now_ms,
        },
        SettingRecord {
            key: KEY_NETWORK_INTERFACE.to_string(),
            value: defaults.network_interface.clone(),
            value_type: "string".to_string(),
            updated_at: now_ms,
        },
        SettingRecord {
            key: KEY_MONITORING_ENABLED.to_string(),
            value: if defaults.monitoring_enabled {
                "1"
            } else {
                "0"
            }
            .to_string(),
            value_type: "boolean".to_string(),
            updated_at: now_ms,
        },
    ];

    let rows = db.with_connection(|conn| {
        let tx = conn
            .transaction()
            .map_err(|err| AppError::Database(format!("failed to start settings tx: {err}")))?;
        for rec in &default_records {
            settings_repository::insert_if_missing(&tx, rec)?;
        }
        tx.commit()
            .map_err(|err| AppError::Database(format!("failed to commit settings seed: {err}")))?;
        settings_repository::list_all(conn)
    })?;

    let application_language = rows
        .get(KEY_LANGUAGE)
        .map(|r| r.value.clone())
        .unwrap_or(defaults.application_language);

    let application_theme = rows
        .get(KEY_THEME)
        .map(|r| r.value.clone())
        .unwrap_or(defaults.application_theme);

    let server_port = match rows.get(KEY_SERVER_PORT) {
        Some(r) => r.value.parse::<u16>().map_err(|err| {
            AppError::Config(format!(
                "invalid persisted server_port '{}': {err}",
                r.value
            ))
        })?,
        None => defaults.server_port,
    };

    let network_interface = rows
        .get(KEY_NETWORK_INTERFACE)
        .map(|r| r.value.clone())
        .unwrap_or(defaults.network_interface);

    let monitoring_enabled = match rows.get(KEY_MONITORING_ENABLED) {
        Some(r) => match r.value.as_str() {
            "1" | "true" => true,
            "0" | "false" => false,
            other => {
                return Err(AppError::Config(format!(
                    "invalid persisted monitoring_enabled '{other}'"
                )));
            }
        },
        None => defaults.monitoring_enabled,
    };

    let onboarding_completed = rows
        .get(KEY_ONBOARDING_COMPLETED)
        .map(|r| r.value == "1" || r.value.eq_ignore_ascii_case("true"))
        .unwrap_or(defaults.onboarding_completed);

    let user_display_name = rows
        .get(KEY_USER_DISPLAY_NAME)
        .map(|r| r.value.clone())
        .unwrap_or(defaults.user_display_name);

    let autostart_enabled = rows
        .get(KEY_AUTOSTART_ENABLED)
        .map(|r| r.value == "1" || r.value.eq_ignore_ascii_case("true"))
        .unwrap_or(defaults.autostart_enabled);

    let settings = AppSettings {
        application_language,
        application_theme,
        server_port,
        network_interface,
        monitoring_enabled,
        onboarding_completed,
        user_display_name,
        autostart_enabled,
    };

    settings.validate()?;
    Ok(settings)
}

/// Persists onboarding step 1 (`user_display_name`, `autostart_enabled`, `onboarding_completed = true`).
pub fn persist_onboarding_step1(db: &Database, user_name: &str, autostart: bool) -> AppResult<()> {
    let trimmed = user_name.trim();
    if trimmed.is_empty() || trimmed.len() > 64 || trimmed.chars().any(|c| c.is_control()) {
        return Err(AppError::Validation(
            "Kullanıcı adı 1..=64 karakter olmalıdır".to_string(),
        ));
    }
    let now_ms = utc_now_ms()?;
    let auto_str = if autostart { "true" } else { "false" };
    db.with_connection(|conn| {
        settings_repository::upsert(
            conn,
            &SettingRecord {
                key: KEY_USER_DISPLAY_NAME.to_string(),
                value: trimmed.to_string(),
                value_type: "string".to_string(),
                updated_at: now_ms,
            },
        )?;
        settings_repository::upsert(
            conn,
            &SettingRecord {
                key: KEY_AUTOSTART_ENABLED.to_string(),
                value: auto_str.to_string(),
                value_type: "boolean".to_string(),
                updated_at: now_ms,
            },
        )?;
        Ok(())
    })
}

/// Marks onboarding as completed in `app_settings`.
pub fn persist_onboarding_completed(db: &Database) -> AppResult<()> {
    let now_ms = utc_now_ms()?;
    db.with_connection(|conn| {
        settings_repository::upsert(
            conn,
            &SettingRecord {
                key: KEY_ONBOARDING_COMPLETED.to_string(),
                value: "true".to_string(),
                value_type: "boolean".to_string(),
                updated_at: now_ms,
            },
        )?;
        Ok(())
    })
}

/// Validates and persists a new `network_interface` setting (`"auto"` or a
/// specific Linux interface name) into SQLite.
pub fn persist_network_interface(db: &Database, interface_name: &str) -> AppResult<String> {
    let trimmed = interface_name.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || trimmed.chars().any(|c| c.is_control() || c == '/')
    {
        return Err(AppError::Validation(
            "network_interface must be 1..=64 printable characters without '/'".to_string(),
        ));
    }

    let now_ms = utc_now_ms()?;
    db.with_connection(|conn| {
        settings_repository::upsert(
            conn,
            &SettingRecord {
                key: KEY_NETWORK_INTERFACE.to_string(),
                value: trimmed.to_string(),
                value_type: "string".to_string(),
                updated_at: now_ms,
            },
        )
    })?;

    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::connection::DATABASE_FILE_NAME;
    use std::fs;
    use std::path::PathBuf;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-cfg-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn defaults_pass_validation() {
        assert!(AppSettings::default().validate().is_ok());
    }

    #[test]
    fn rejects_invalid_language_theme_and_privileged_port() {
        let bad_lang = AppSettings {
            application_language: "de".to_string(),
            ..AppSettings::default()
        };
        assert!(matches!(bad_lang.validate(), Err(AppError::Validation(_))));

        let bad_theme = AppSettings {
            application_theme: "neon".to_string(),
            ..AppSettings::default()
        };
        assert!(matches!(bad_theme.validate(), Err(AppError::Validation(_))));

        let bad_port = AppSettings {
            server_port: 80,
            ..AppSettings::default()
        };
        assert!(matches!(bad_port.validate(), Err(AppError::Validation(_))));
    }

    #[test]
    fn seeds_and_reloads_settings_from_sqlite() {
        let dir = unique_temp_dir("seed");
        let db = Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db");

        let loaded = load_or_initialize(&db).expect("seed and load");
        assert_eq!(loaded, AppSettings::default());

        // Persist a custom valid setting and confirm reload preserves it.
        db.with_connection(|conn| {
            settings_repository::upsert(
                conn,
                &SettingRecord {
                    key: KEY_LANGUAGE.to_string(),
                    value: "tr".to_string(),
                    value_type: "string".to_string(),
                    updated_at: 1_700_000_000_000,
                },
            )
        })
        .expect("upsert language");

        let reloaded = load_or_initialize(&db).expect("reload");
        assert_eq!(reloaded.application_language, "tr");
        assert_eq!(reloaded.server_port, DEFAULT_SERVER_PORT);

        drop(db);
        let _ = fs::remove_dir_all(&dir);
    }
}
