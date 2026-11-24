//! Audio and media control action executor (`audio` category).

use serde::{Deserialize, Serialize};

use crate::actions::executor::{
    ActionExecutorBackend, CommandOutput, DEFAULT_ACTION_TIMEOUT, MAX_ACTION_OUTPUT_BYTES,
};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct AudioActionConfig {
    pub operation: String,
    #[serde(default)]
    pub value: Option<u8>,
    #[serde(default)]
    pub device: Option<String>,
}

impl AudioActionConfig {
    pub fn validate(&self) -> AppResult<()> {
        match self.operation.as_str() {
            "volume_up" | "volume_down" => {
                if let Some(step) = self.value {
                    if step == 0 || step > 50 {
                        return Err(AppError::Validation(
                            "volume step must be between 1 and 50".to_string(),
                        ));
                    }
                }
            }
            "set_volume" => {
                let Some(pct) = self.value else {
                    return Err(AppError::Validation(
                        "set_volume requires numeric value 0..=100".to_string(),
                    ));
                };
                if pct > 100 {
                    return Err(AppError::Validation(
                        "set_volume value must be between 0 and 100".to_string(),
                    ));
                }
            }
            "set_output_device" => {
                let Some(dev) = &self.device else {
                    return Err(AppError::Validation(
                        "set_output_device requires a device sink name".to_string(),
                    ));
                };
                let trimmed = dev.trim();
                if trimmed.is_empty()
                    || trimmed.len() > 128
                    || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
                {
                    return Err(AppError::Validation(
                        "audio output device name contains invalid characters".to_string(),
                    ));
                }
            }
            "mute_toggle" | "play_pause" | "next" | "previous" | "stop" => {}
            other => {
                return Err(AppError::Validation(format!(
                    "unsupported audio/media operation '{other}'"
                )));
            }
        }
        Ok(())
    }

    pub fn execute(&self, backend: &dyn ActionExecutorBackend) -> AppResult<CommandOutput> {
        self.validate()?;
        let (program, args): (&str, Vec<String>) = match self.operation.as_str() {
            "volume_up" => {
                let step = self.value.unwrap_or(5);
                (
                    "pactl",
                    vec![
                        "set-sink-volume".to_string(),
                        "@DEFAULT_SINK@".to_string(),
                        format!("+{step}%"),
                    ],
                )
            }
            "volume_down" => {
                let step = self.value.unwrap_or(5);
                (
                    "pactl",
                    vec![
                        "set-sink-volume".to_string(),
                        "@DEFAULT_SINK@".to_string(),
                        format!("-{step}%"),
                    ],
                )
            }
            "set_volume" => {
                let pct = self.value.unwrap_or(0);
                (
                    "pactl",
                    vec![
                        "set-sink-volume".to_string(),
                        "@DEFAULT_SINK@".to_string(),
                        format!("{pct}%"),
                    ],
                )
            }
            "mute_toggle" => (
                "pactl",
                vec![
                    "set-sink-mute".to_string(),
                    "@DEFAULT_SINK@".to_string(),
                    "toggle".to_string(),
                ],
            ),
            "set_output_device" => (
                "pactl",
                vec![
                    "set-default-sink".to_string(),
                    self.device.as_deref().unwrap_or("").trim().to_string(),
                ],
            ),
            "play_pause" => ("playerctl", vec!["play-pause".to_string()]),
            "next" => ("playerctl", vec!["next".to_string()]),
            "previous" => ("playerctl", vec!["previous".to_string()]),
            "stop" => ("playerctl", vec!["stop".to_string()]),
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
