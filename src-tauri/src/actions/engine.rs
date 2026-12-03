//! Phase 7.2 `ActionEngine` orchestration:
//! - Role enforcement (`RemoteRole::Controller` required; `Viewer` -> Forbidden + audit)
//! - `(device_id, request_id)` idempotency via `action_logs_repository`
//! - Backend-enforced dangerous-action confirmation via `PendingConfirmationRegistry`
//! - `single`, `toggle`, `multi` (max 10 steps, no recursion), and `display` behaviors
//! - All 6 categories: `command`, `audio`, `system`, `macro`, `web`, `monitor`

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::actions::audio::AudioActionConfig;
use crate::actions::command::CommandActionConfig;
use crate::actions::confirmation::{
    ConfirmationError, PendingConfirmationEntry, PendingConfirmationRegistry,
};
use crate::actions::executor::{ActionExecutorBackend, CommandOutput};
use crate::actions::macro_action::MacroActionConfig;
use crate::actions::system::SystemActionConfig;
use crate::actions::web::WebActionConfig;
use crate::database::repositories::action_logs_repository::{
    find_by_device_request_id, insert_terminal_log, ActionExecutionStatus, NewActionLogInput,
};
use crate::database::repositories::devices_repository::insert_audit_log;
use crate::database::Database;
use crate::error::{AppError, AppResult};
use crate::security::auth::RemoteRole;

/// Default confirmation timeout for dangerous actions (30 seconds).
pub const DEFAULT_CONFIRMATION_TIMEOUT_MS: i64 = 30_000;

/// Maximum number of sub-steps in a `multi` action.
pub const MAX_MULTI_STEPS: usize = 10;

/// Maximum sanitized output characters stored in `action_logs.result_json`.
const MAX_RESULT_SNIPPET_CHARS: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionConfigRecord {
    pub id: String,
    pub action_type: String,
    pub behavior_type: String,
    pub configuration_json: String,
    pub requires_confirmation: bool,
    pub enabled: bool,
    pub action_name: String,
}

#[derive(Debug, Clone)]
pub struct ActionExecuteRequest {
    pub device_id: String,
    pub role: RemoteRole,
    pub request_id: Option<String>,
    pub action: ActionConfigRecord,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ActionExecuteOutcome {
    Executed {
        execution_id: String,
        cached: bool,
        result_json: String,
    },
    PendingConfirmation {
        execution_id: String,
        expires_at_ms: i64,
    },
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct MultiStepSpec {
    pub action_type: String,
    #[serde(default = "default_single_behavior")]
    pub behavior_type: String,
    pub configuration_json: serde_json::Value,
}

fn default_single_behavior() -> String {
    "single".to_string()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct MultiActionConfig {
    pub steps: Vec<MultiStepSpec>,
}

#[derive(Debug, Clone)]
enum ValidatedAction {
    Command(CommandActionConfig),
    Audio(AudioActionConfig),
    System(SystemActionConfig),
    Macro(MacroActionConfig),
    Web(WebActionConfig),
    Monitor,
    Multi(Vec<ValidatedAction>),
}

impl ValidatedAction {
    fn is_dangerous(&self) -> bool {
        match self {
            Self::Command(c) => c.is_dangerous(),
            Self::Audio(_) => false,
            Self::System(s) => s.is_dangerous(),
            Self::Macro(_) => false,
            Self::Web(_) => false,
            Self::Monitor => false,
            Self::Multi(steps) => steps.iter().any(Self::is_dangerous),
        }
    }

    fn execute(&self, backend: &dyn ActionExecutorBackend) -> AppResult<CommandOutput> {
        match self {
            Self::Command(c) => c.execute(backend),
            Self::Audio(a) => a.execute(backend),
            Self::System(s) => s.execute(backend),
            Self::Macro(m) => m.execute(backend),
            Self::Web(w) => w.execute(backend),
            Self::Monitor => Ok(CommandOutput {
                exit_code: 0,
                stdout: "monitor".to_string(),
                stderr: String::new(),
                truncated: false,
            }),
            Self::Multi(steps) => {
                let mut last = CommandOutput {
                    exit_code: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                    truncated: false,
                };
                for step in steps {
                    last = step.execute(backend)?;
                    if last.exit_code != 0 {
                        return Ok(last);
                    }
                }
                Ok(last)
            }
        }
    }
}

pub struct ActionEngine {
    database: Arc<Database>,
    confirmations: Arc<PendingConfirmationRegistry>,
    backend: Arc<dyn ActionExecutorBackend>,
    toggle_states: Mutex<HashMap<String, bool>>,
}

impl ActionEngine {
    pub fn new(
        database: Arc<Database>,
        confirmations: Arc<PendingConfirmationRegistry>,
        backend: Arc<dyn ActionExecutorBackend>,
    ) -> Self {
        Self {
            database,
            confirmations,
            backend,
            toggle_states: Mutex::new(HashMap::new()),
        }
    }

    pub fn confirmations(&self) -> Arc<PendingConfirmationRegistry> {
        Arc::clone(&self.confirmations)
    }

    /// Executes or queues a remote action request with strict RBAC,
    /// idempotency, validation, and backend dangerous-action enforcement.
    pub fn execute_request(&self, req: ActionExecuteRequest) -> AppResult<ActionExecuteOutcome> {
        self.execute_request_at(req, current_unix_ms())
    }

    /// Deterministic clock-injectable variant of [`Self::execute_request`].
    pub fn execute_request_at(
        &self,
        req: ActionExecuteRequest,
        now_ms: i64,
    ) -> AppResult<ActionExecuteOutcome> {
        // 1. RBAC: only Controller may execute actions.
        if req.role != RemoteRole::Controller {
            let _ = self.database.with_connection(|conn| {
                insert_audit_log(
                    conn,
                    "action_execute_forbidden",
                    "remote_device",
                    Some(&req.device_id),
                    &format!(
                        "role '{}' attempted action_id={}",
                        req.role.as_str(),
                        req.action.id
                    ),
                    now_ms,
                )
            });
            return Err(AppError::Security(
                "Forbidden: Controller role required to execute actions".to_string(),
            ));
        }

        // 2. Enabled & behavior checks.
        if !req.action.enabled {
            return Err(AppError::Validation("action is disabled".to_string()));
        }
        if req.action.behavior_type == "display" {
            return Err(AppError::Validation(
                "display actions cannot be executed".to_string(),
            ));
        }

        // 3. Idempotency check by (device_id, request_id).
        if let Some(ref rid) = req.request_id {
            if let Some(existing) = self
                .database
                .with_connection(|conn| find_by_device_request_id(conn, &req.device_id, rid))?
            {
                return Ok(ActionExecuteOutcome::Executed {
                    execution_id: existing.execution_id,
                    cached: true,
                    result_json: existing.result_json.unwrap_or_else(|| "{}".to_string()),
                });
            }
        }

        // 4. Parse & validate configuration (prevents invalid/recursive configs).
        let validated = parse_and_validate_action(
            &req.action.action_type,
            &req.action.behavior_type,
            &req.action.configuration_json,
        )?;

        let execution_id = generate_execution_id();

        // 5. Enforce dangerous-action confirmation (backend rule overrides DB flag).
        if req.action.requires_confirmation || validated.is_dangerous() {
            let expires_at_ms = now_ms.saturating_add(DEFAULT_CONFIRMATION_TIMEOUT_MS);
            self.confirmations
                .register_pending(PendingConfirmationEntry {
                    execution_id: execution_id.clone(),
                    request_id: req.request_id.clone(),
                    origin_device_id: req.device_id.clone(),
                    action_id: Some(req.action.id.clone()),
                    action_type: req.action.action_type.clone(),
                    action_name: req.action.action_name.clone(),
                    created_at_ms: now_ms,
                    expires_at_ms,
                })
                .map_err(map_confirmation_err)?;

            let _ = self.database.with_connection(|conn| {
                insert_audit_log(
                    conn,
                    "action_confirmation_requested",
                    "remote_device",
                    Some(&req.device_id),
                    &format!(
                        "execution_id={execution_id} action_type={} awaiting local approval",
                        req.action.action_type
                    ),
                    now_ms,
                )
            });

            return Ok(ActionExecuteOutcome::PendingConfirmation {
                execution_id,
                expires_at_ms,
            });
        }

        // 6. Execute non-dangerous action immediately and persist terminal logs.
        self.run_and_persist(
            &execution_id,
            req.request_id.as_deref(),
            Some(&req.device_id),
            &req.action,
            &validated,
            now_ms,
        )
    }

    /// Approves a pending confirmation locally and executes it at most once.
    pub fn approve_and_execute(
        &self,
        execution_id: &str,
        action: &ActionConfigRecord,
        now_ms: i64,
    ) -> AppResult<ActionExecuteOutcome> {
        let entry = self
            .confirmations
            .local_approve(execution_id, now_ms)
            .map_err(map_confirmation_err)?;

        let validated = parse_and_validate_action(
            &action.action_type,
            &action.behavior_type,
            &action.configuration_json,
        )?;

        self.run_and_persist(
            &entry.execution_id,
            entry.request_id.as_deref(),
            Some(&entry.origin_device_id),
            action,
            &validated,
            now_ms,
        )
    }

    fn run_and_persist(
        &self,
        execution_id: &str,
        request_id: Option<&str>,
        device_id: Option<&str>,
        action: &ActionConfigRecord,
        validated: &ValidatedAction,
        started_ms: i64,
    ) -> AppResult<ActionExecuteOutcome> {
        let exec_res = validated.execute(self.backend.as_ref());
        let finished_ms = current_unix_ms().max(started_ms);
        let duration_ms = finished_ms.saturating_sub(started_ms);

        match exec_res {
            Ok(out) => {
                let is_ok = out.exit_code == 0;
                let status = if is_ok {
                    ActionExecutionStatus::Success
                } else {
                    ActionExecutionStatus::Failed
                };

                let toggle_val = if is_ok && action.behavior_type == "toggle" {
                    let mut guard = self
                        .toggle_states
                        .lock()
                        .map_err(|_| AppError::Runtime("toggle state lock poisoned".into()))?;
                    let next = !*guard.get(&action.id).unwrap_or(&false);
                    guard.insert(action.id.clone(), next);
                    Some(next)
                } else {
                    None
                };

                let result_json = json!({
                    "exit_code": out.exit_code,
                    "stdout": truncate_chars(&out.stdout, MAX_RESULT_SNIPPET_CHARS),
                    "stderr": truncate_chars(&out.stderr, MAX_RESULT_SNIPPET_CHARS),
                    "truncated": out.truncated,
                    "toggled_state": toggle_val,
                })
                .to_string();

                let failure_reason = if is_ok {
                    None
                } else {
                    Some(format!("process exited with code {}", out.exit_code))
                };

                self.persist_terminal(
                    execution_id,
                    request_id,
                    device_id,
                    action,
                    status,
                    Some(&result_json),
                    failure_reason.as_deref(),
                    finished_ms,
                    duration_ms,
                )?;

                Ok(ActionExecuteOutcome::Executed {
                    execution_id: execution_id.to_string(),
                    cached: false,
                    result_json,
                })
            }
            Err(err) => {
                let err_msg = truncate_chars(&err.to_string(), 512);
                self.persist_terminal(
                    execution_id,
                    request_id,
                    device_id,
                    action,
                    ActionExecutionStatus::Failed,
                    None,
                    Some(&err_msg),
                    finished_ms,
                    duration_ms,
                )?;
                Err(err)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn persist_terminal(
        &self,
        execution_id: &str,
        request_id: Option<&str>,
        device_id: Option<&str>,
        action: &ActionConfigRecord,
        status: ActionExecutionStatus,
        result_json: Option<&str>,
        failure_reason: Option<&str>,
        executed_at: i64,
        duration_ms: i64,
    ) -> AppResult<()> {
        self.database.with_connection(|conn| {
            let tx = conn
                .transaction()
                .map_err(|e| AppError::Database(format!("failed to start action_log tx: {e}")))?;
            insert_terminal_log(
                &tx,
                &NewActionLogInput {
                    execution_id: execution_id.to_string(),
                    request_id: request_id.map(ToString::to_string),
                    device_id: device_id.map(ToString::to_string),
                    action_id: Some(action.id.clone()),
                    action_type: action.action_type.clone(),
                    action_name: Some(action.action_name.clone()),
                    execution_status: status,
                    result_json: result_json.map(ToString::to_string),
                    failure_reason: failure_reason.map(ToString::to_string),
                    executed_at,
                    duration_ms: Some(duration_ms),
                },
            )?;
            insert_audit_log(
                &tx,
                if status == ActionExecutionStatus::Success {
                    "action_executed"
                } else {
                    "action_failed"
                },
                "action_engine",
                device_id,
                &format!(
                    "execution_id={execution_id} action_type={} status={}",
                    action.action_type,
                    status.as_str()
                ),
                executed_at,
            )?;
            tx.commit()
                .map_err(|e| AppError::Database(format!("failed to commit action_log tx: {e}")))?;
            Ok(())
        })
    }
}

fn parse_and_validate_action(
    action_type: &str,
    behavior_type: &str,
    configuration_json: &str,
) -> AppResult<ValidatedAction> {
    if !matches!(behavior_type, "single" | "toggle" | "multi" | "display") {
        return Err(AppError::Validation(format!(
            "unsupported behavior_type '{behavior_type}'"
        )));
    }

    if behavior_type == "multi" {
        let multi: MultiActionConfig = serde_json::from_str(configuration_json)
            .map_err(|e| AppError::Validation(format!("invalid multi configuration_json: {e}")))?;
        if multi.steps.is_empty() || multi.steps.len() > MAX_MULTI_STEPS {
            return Err(AppError::Validation(format!(
                "multi action steps must be between 1 and {MAX_MULTI_STEPS}"
            )));
        }
        let mut parsed_steps = Vec::with_capacity(multi.steps.len());
        for step in multi.steps {
            if step.behavior_type == "multi" || step.action_type == "multi" {
                return Err(AppError::Validation(
                    "nested multi actions (recursion) are forbidden".to_string(),
                ));
            }
            let step_json = serde_json::to_string(&step.configuration_json)
                .map_err(|e| AppError::Validation(format!("invalid multi step json: {e}")))?;
            parsed_steps.push(parse_single_action(&step.action_type, &step_json)?);
        }
        return Ok(ValidatedAction::Multi(parsed_steps));
    }

    parse_single_action(action_type, configuration_json)
}

fn parse_single_action(action_type: &str, configuration_json: &str) -> AppResult<ValidatedAction> {
    match action_type {
        "command" => {
            let cfg: CommandActionConfig = serde_json::from_str(configuration_json)
                .map_err(|e| AppError::Validation(format!("invalid command config: {e}")))?;
            cfg.validate()?;
            Ok(ValidatedAction::Command(cfg))
        }
        "audio" => {
            let cfg: AudioActionConfig = serde_json::from_str(configuration_json)
                .map_err(|e| AppError::Validation(format!("invalid audio config: {e}")))?;
            cfg.validate()?;
            Ok(ValidatedAction::Audio(cfg))
        }
        "system" => {
            let cfg: SystemActionConfig = serde_json::from_str(configuration_json)
                .map_err(|e| AppError::Validation(format!("invalid system config: {e}")))?;
            cfg.validate()?;
            Ok(ValidatedAction::System(cfg))
        }
        "macro" => {
            let cfg: MacroActionConfig = serde_json::from_str(configuration_json)
                .map_err(|e| AppError::Validation(format!("invalid macro config: {e}")))?;
            cfg.validate()?;
            Ok(ValidatedAction::Macro(cfg))
        }
        "web" => {
            let cfg: WebActionConfig = serde_json::from_str(configuration_json)
                .map_err(|e| AppError::Validation(format!("invalid web config: {e}")))?;
            cfg.validate()?;
            Ok(ValidatedAction::Web(cfg))
        }
        "monitor" => Ok(ValidatedAction::Monitor),
        other => Err(AppError::Validation(format!(
            "unsupported action_type '{other}'"
        ))),
    }
}

fn map_confirmation_err(err: ConfirmationError) -> AppError {
    match err {
        ConfirmationError::Forbidden => {
            AppError::Security("Forbidden: confirmation ownership mismatch".to_string())
        }
        ConfirmationError::ShuttingDown => {
            AppError::Runtime("Application is shutting down".to_string())
        }
        ConfirmationError::Expired => AppError::Validation("Confirmation timed out".to_string()),
        ConfirmationError::Conflict(_) => {
            AppError::Validation("Confirmation already resolved".to_string())
        }
        ConfirmationError::NotFound => AppError::Validation("Confirmation not found".to_string()),
        ConfirmationError::Database(msg) => AppError::Database(msg),
    }
}

fn generate_execution_id() -> String {
    let mut bytes = [0u8; 16];
    let _ = getrandom::getrandom(&mut bytes);
    let mut hex = String::with_capacity(37);
    hex.push_str("exec_");
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        s.chars().take(max_chars).collect()
    }
}

fn current_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::executor::SessionType;
    use crate::actions::macro_action::MacroStep;
    use crate::database::connection::DATABASE_FILE_NAME;
    use crate::database::repositories::devices_repository::count_audit_logs_by_event;
    use rusqlite::params;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    struct MockBackend {
        session: SessionType,
        calls: AtomicUsize,
    }

    impl MockBackend {
        fn new(session: SessionType) -> Self {
            Self {
                session,
                calls: AtomicUsize::new(0),
            }
        }
    }

    impl ActionExecutorBackend for MockBackend {
        fn run_command(
            &self,
            program: &str,
            _args: &[String],
            _timeout: Duration,
            _max_output_bytes: usize,
        ) -> AppResult<CommandOutput> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(CommandOutput {
                exit_code: 0,
                stdout: format!("mock:{program}"),
                stderr: String::new(),
                truncated: false,
            })
        }

        fn detect_session_type(&self) -> SessionType {
            self.session.clone()
        }

        fn http_request(
            &self,
            method: &str,
            url: &str,
            _timeout: Duration,
            _max_response_bytes: usize,
        ) -> AppResult<CommandOutput> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(CommandOutput {
                exit_code: 0,
                stdout: format!("{method} {url}"),
                stderr: String::new(),
                truncated: false,
            })
        }
    }

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "mintdeck-engine-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    fn setup_engine(
        label: &str,
        session: SessionType,
    ) -> (PathBuf, Arc<Database>, Arc<MockBackend>, ActionEngine) {
        let dir = unique_temp_dir(label);
        let db = Arc::new(Database::initialize_at(dir.join(DATABASE_FILE_NAME)).expect("init db"));
        db.with_connection(|c| {
            c.execute(
                "INSERT INTO devices (id, device_name, permission_role, status, first_seen_at, last_seen_at, paired_at)
                 VALUES ('dev_ctrl', 'Phone', 'controller', 'active', 1, 2, 3),
                        ('dev_view', 'Tablet', 'viewer', 'active', 1, 2, 3)",
                params![],
            )
            .map_err(|e| AppError::Database(e.to_string()))?;
            Ok(())
        })
        .unwrap();

        let conf = Arc::new(PendingConfirmationRegistry::new(Arc::clone(&db)));
        let backend = Arc::new(MockBackend::new(session));
        let engine = ActionEngine::new(
            Arc::clone(&db),
            conf,
            Arc::clone(&backend) as Arc<dyn ActionExecutorBackend>,
        );
        (dir, db, backend, engine)
    }

    #[test]
    fn viewer_role_is_forbidden_from_executing_actions() {
        let (dir, db, backend, engine) = setup_engine("viewer-forbid", SessionType::X11);
        let res = engine.execute_request_at(
            ActionExecuteRequest {
                device_id: "dev_view".to_string(),
                role: RemoteRole::Viewer,
                request_id: Some("req_v1".to_string()),
                action: ActionConfigRecord {
                    id: "act_1".to_string(),
                    action_type: "audio".to_string(),
                    behavior_type: "single".to_string(),
                    configuration_json: r#"{"operation":"mute_toggle"}"#.to_string(),
                    requires_confirmation: false,
                    enabled: true,
                    action_name: "Mute".to_string(),
                },
            },
            10_000,
        );
        assert!(matches!(res, Err(AppError::Security(_))));
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
        let audits = db
            .with_connection(|c| count_audit_logs_by_event(c, "action_execute_forbidden"))
            .unwrap();
        assert_eq!(audits, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn duplicate_request_id_returns_cached_result_without_reexecution() {
        let (dir, _db, backend, engine) = setup_engine("idemp", SessionType::X11);
        let req = ActionExecuteRequest {
            device_id: "dev_ctrl".to_string(),
            role: RemoteRole::Controller,
            request_id: Some("req_dup_1".to_string()),
            action: ActionConfigRecord {
                id: "act_mute".to_string(),
                action_type: "audio".to_string(),
                behavior_type: "single".to_string(),
                configuration_json: r#"{"operation":"mute_toggle"}"#.to_string(),
                requires_confirmation: false,
                enabled: true,
                action_name: "Mute".to_string(),
            },
        };

        let first = engine.execute_request_at(req.clone(), 10_000).unwrap();
        let second = engine.execute_request_at(req, 11_000).unwrap();
        assert_eq!(backend.calls.load(Ordering::SeqCst), 1);

        match (first, second) {
            (
                ActionExecuteOutcome::Executed {
                    execution_id: id1,
                    cached: c1,
                    result_json: r1,
                },
                ActionExecuteOutcome::Executed {
                    execution_id: id2,
                    cached: c2,
                    result_json: r2,
                },
            ) => {
                assert!(!c1);
                assert!(c2);
                assert_eq!(id1, id2);
                assert_eq!(r1, r2);
            }
            other => panic!("unexpected outcomes: {other:?}"),
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dangerous_system_action_always_requires_confirmation_even_if_flag_false() {
        let (dir, _db, backend, engine) = setup_engine("danger", SessionType::X11);
        let action = ActionConfigRecord {
            id: "act_shut".to_string(),
            action_type: "system".to_string(),
            behavior_type: "single".to_string(),
            configuration_json: r#"{"operation":"shutdown"}"#.to_string(),
            requires_confirmation: false, // DB flag false, backend MUST still enforce confirmation
            enabled: true,
            action_name: "Shutdown".to_string(),
        };

        let out = engine
            .execute_request_at(
                ActionExecuteRequest {
                    device_id: "dev_ctrl".to_string(),
                    role: RemoteRole::Controller,
                    request_id: Some("req_shut".to_string()),
                    action: action.clone(),
                },
                10_000,
            )
            .unwrap();
        let exec_id = match out {
            ActionExecuteOutcome::PendingConfirmation { execution_id, .. } => execution_id,
            other => panic!("expected PendingConfirmation, got {other:?}"),
        };
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);

        let executed = engine
            .approve_and_execute(&exec_id, &action, 15_000)
            .unwrap();
        assert!(matches!(
            executed,
            ActionExecuteOutcome::Executed { cached: false, .. }
        ));
        assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn command_rejects_shell_interpolation_sudo_and_unlisted_binaries() {
        assert!(CommandActionConfig {
            program: "sh".to_string(),
            args: vec!["-c".to_string(), "echo hi".to_string()],
            dangerous: None,
            detached: None,
            desktop_id: None,
        }
        .validate()
        .is_err());

        assert!(CommandActionConfig {
            program: "sudo".to_string(),
            args: vec!["systemctl".to_string()],
            dangerous: None,
            detached: None,
            desktop_id: None,
        }
        .validate()
        .is_err());

        assert!(CommandActionConfig {
            program: "rm".to_string(),
            args: vec!["-rf".to_string()],
            dangerous: None,
            detached: None,
            desktop_id: None,
        }
        .validate()
        .is_err());

        assert!(CommandActionConfig {
            program: "echo".to_string(),
            args: vec!["hi; rm -rf /".to_string()],
            dangerous: None,
            detached: None,
            desktop_id: None,
        }
        .validate()
        .is_err());

        assert!(CommandActionConfig {
            program: "google-chrome".to_string(),
            args: vec!["https://example.com".to_string()],
            dangerous: None,
            detached: Some(true),
            desktop_id: None,
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn desktop_id_rejects_traversal_and_launches_valid_entry_detached() {
        let bad_cases = [
            "../evil.desktop",
            "/usr/bin/sh",
            "/usr/share/applications/foo.desktop",
            "foo;rm.desktop",
            "not_a_desktop_file.sh",
        ];
        for bad in bad_cases {
            let cfg = CommandActionConfig {
                program: String::new(),
                args: Vec::new(),
                dangerous: None,
                detached: None,
                desktop_id: Some(bad.to_string()),
            };
            assert!(cfg.validate().is_err(), "expected error for {bad}");
        }

        let dir = std::env::temp_dir().join("mintdeck_desktop_id_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("my-test-app.desktop"),
            "[Desktop Entry]\nType=Application\nName=My Test App\nExec=echo hi\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("hidden-app.desktop"),
            "[Desktop Entry]\nType=Application\nName=Hidden\nNoDisplay=true\n",
        )
        .unwrap();

        let scanned =
            crate::actions::command::scan_installed_desktop_apps(std::slice::from_ref(&dir));
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].desktop_id, "my-test-app.desktop");
        assert_eq!(scanned[0].name, "My Test App");

        let icon_dir = dir.join("icons");
        std::fs::create_dir_all(&icon_dir).unwrap();
        std::fs::write(icon_dir.join("sample.svg"), b"<svg></svg>").unwrap();
        std::fs::write(icon_dir.join("sample.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        let data_url = crate::actions::command::resolve_desktop_icon_data_url_in_dirs(
            "sample",
            std::slice::from_ref(&icon_dir),
        )
        .unwrap();
        assert!(data_url.starts_with("data:image/png;base64,"));

        std::fs::write(icon_dir.join("huge.png"), vec![0u8; 65 * 1024]).unwrap();
        assert!(
            crate::actions::command::resolve_desktop_icon_data_url_in_dirs(
                "huge",
                std::slice::from_ref(&icon_dir),
            )
            .is_none()
        );

        let backend = MockBackend::new(SessionType::X11);
        let valid_cfg = CommandActionConfig {
            program: String::new(),
            args: Vec::new(),
            dangerous: None,
            detached: None,
            desktop_id: Some("my-test-app.desktop".to_string()),
        };
        let out = valid_cfg
            .execute_with_desktop_dirs(&backend, std::slice::from_ref(&dir))
            .unwrap();
        assert_eq!(out.exit_code, 0);
        assert_eq!(out.stdout, "mock:gtk-launch");
        assert_eq!(backend.calls.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn macro_reports_unsupported_on_wayland_without_fallback() {
        let (dir, _db, backend, engine) = setup_engine("wayland-macro", SessionType::Wayland);
        let res = engine.execute_request_at(
            ActionExecuteRequest {
                device_id: "dev_ctrl".to_string(),
                role: RemoteRole::Controller,
                request_id: Some("req_macro_wl".to_string()),
                action: ActionConfigRecord {
                    id: "act_macro".to_string(),
                    action_type: "macro".to_string(),
                    behavior_type: "single".to_string(),
                    configuration_json: r#"{"steps":[{"kind":"key","combo":"ctrl+c"}]}"#
                        .to_string(),
                    requires_confirmation: false,
                    enabled: true,
                    action_name: "Copy".to_string(),
                },
            },
            10_000,
        );
        assert!(matches!(res, Err(AppError::Unsupported(_))));
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn macro_enforces_max_steps_and_duration_limits() {
        let too_many_steps = MacroActionConfig {
            steps: (0..21)
                .map(|_| MacroStep::Key {
                    combo: "a".to_string(),
                })
                .collect(),
        };
        assert!(too_many_steps.validate().is_err());

        let too_long_delay = MacroActionConfig {
            steps: vec![
                MacroStep::Delay { ms: 6_000 },
                MacroStep::Delay { ms: 5_000 },
            ],
        };
        assert!(too_long_delay.validate().is_err());
    }

    #[test]
    fn web_action_rejects_disallowed_schemes_and_ssrf_targets() {
        assert!(WebActionConfig {
            mode: "open_url".to_string(),
            url: "file:///etc/passwd".to_string(),
            method: None,
            allow_local: None,
        }
        .validate()
        .is_err());

        assert!(WebActionConfig {
            mode: "open_url".to_string(),
            url: "javascript:alert(1)".to_string(),
            method: None,
            allow_local: None,
        }
        .validate()
        .is_err());

        assert!(WebActionConfig {
            mode: "http_request".to_string(),
            url: "http://169.254.169.254/latest/meta-data/".to_string(),
            method: Some("GET".to_string()),
            allow_local: None,
        }
        .validate()
        .is_err());

        assert!(WebActionConfig {
            mode: "http_request".to_string(),
            url: "http://127.0.0.1:8080/admin".to_string(),
            method: Some("GET".to_string()),
            allow_local: None,
        }
        .validate()
        .is_err());

        assert!(WebActionConfig {
            mode: "open_url".to_string(),
            url: "https://example.com/docs".to_string(),
            method: None,
            allow_local: None,
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn multi_action_rejects_recursion_and_propagates_dangerous_confirmation() {
        let (dir, _db, backend, engine) = setup_engine("multi", SessionType::X11);

        let recursive = engine.execute_request_at(
            ActionExecuteRequest {
                device_id: "dev_ctrl".to_string(),
                role: RemoteRole::Controller,
                request_id: Some("req_rec".to_string()),
                action: ActionConfigRecord {
                    id: "act_rec".to_string(),
                    action_type: "multi".to_string(),
                    behavior_type: "multi".to_string(),
                    configuration_json: r#"{"steps":[{"action_type":"multi","behavior_type":"multi","configuration_json":{"steps":[]}}]}"#.to_string(),
                    requires_confirmation: false,
                    enabled: true,
                    action_name: "Recursive".to_string(),
                },
            },
            10_000,
        );
        assert!(matches!(recursive, Err(AppError::Validation(_))));

        // Multi containing a dangerous system step MUST require confirmation even if flag is false.
        let dangerous_multi = engine
            .execute_request_at(
                ActionExecuteRequest {
                    device_id: "dev_ctrl".to_string(),
                    role: RemoteRole::Controller,
                    request_id: Some("req_multi_danger".to_string()),
                    action: ActionConfigRecord {
                        id: "act_multi_d".to_string(),
                        action_type: "multi".to_string(),
                        behavior_type: "multi".to_string(),
                        configuration_json: r#"{"steps":[{"action_type":"audio","configuration_json":{"operation":"mute_toggle"}},{"action_type":"system","configuration_json":{"operation":"suspend"}}]}"#.to_string(),
                        requires_confirmation: false,
                        enabled: true,
                        action_name: "Mute and Sleep".to_string(),
                    },
                },
                10_000,
            )
            .unwrap();
        assert!(matches!(
            dangerous_multi,
            ActionExecuteOutcome::PendingConfirmation { .. }
        ));
        assert_eq!(backend.calls.load(Ordering::SeqCst), 0);

        let _ = fs::remove_dir_all(&dir);
    }
}
