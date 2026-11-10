//! Coordinated, idempotent application lifecycle and shutdown management.
//!
//! Designed to stay focused on Phase 2 needs while providing a clean ordered
//! shutdown entry point that future phases (Phase 3 HTTPS/WSS server &
//! `SIGTERM`/`SIGINT` handlers, Phase 5 monitoring tasks, Phase 10 in-memory
//! pending confirmation cancellation) can invoke directly.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

use tracing::{error, info, warn};

use crate::error::AppResult;

const STATE_RUNNING: u8 = 0;
const STATE_SHUTTING_DOWN: u8 = 1;
const STATE_TERMINATED: u8 = 2;

/// High-level lifecycle state of the MintDeck desktop application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleState {
    Running,
    ShuttingDown,
    Terminated,
}

/// Deterministic decision for handling a main-window close request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCloseDecision {
    HideToTray,
    AllowClose,
}

/// Named shutdown hook executed in registration order during controlled shutdown.
struct ShutdownHook {
    name: &'static str,
    action: Box<dyn FnOnce() -> AppResult<()> + Send>,
}

/// Summary returned by [`LifecycleCoordinator::execute_shutdown`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShutdownReport {
    /// `true` if this call actually drove the shutdown sequence; `false` if
    /// another caller already initiated or completed shutdown.
    pub executed: bool,
    pub hooks_succeeded: usize,
    pub hooks_failed: usize,
}

/// Thread-safe, idempotent shutdown coordinator shared across `AppState`,
/// tray callbacks, Tauri `RunEvent` handlers, and future async signal handlers.
pub struct LifecycleCoordinator {
    state: AtomicU8,
    shutdown_lock: Mutex<()>,
    hooks: Mutex<Vec<ShutdownHook>>,
}

impl Default for LifecycleCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl LifecycleCoordinator {
    pub fn new() -> Self {
        Self {
            state: AtomicU8::new(STATE_RUNNING),
            shutdown_lock: Mutex::new(()),
            hooks: Mutex::new(Vec::new()),
        }
    }

    pub fn state(&self) -> LifecycleState {
        match self.state.load(Ordering::Acquire) {
            STATE_RUNNING => LifecycleState::Running,
            STATE_SHUTTING_DOWN => LifecycleState::ShuttingDown,
            _ => LifecycleState::Terminated,
        }
    }

    pub fn is_shutting_down(&self) -> bool {
        self.state.load(Ordering::Acquire) != STATE_RUNNING
    }

    /// Decides whether closing the main window should hide to tray or allow close.
    pub fn window_close_decision(&self) -> WindowCloseDecision {
        decide_window_close(self.state())
    }

    /// Registers a named shutdown step to run in FIFO order before final termination.
    pub fn register_shutdown_hook<F>(&self, name: &'static str, action: F)
    where
        F: FnOnce() -> AppResult<()> + Send + 'static,
    {
        if let Ok(mut guard) = self.hooks.lock() {
            guard.push(ShutdownHook {
                name,
                action: Box::new(action),
            });
        } else {
            error!(
                hook = name,
                "Failed to register shutdown hook: hook mutex poisoned"
            );
        }
    }

    /// Executes the controlled shutdown sequence at most once.
    ///
    /// Concurrent callers wait on `shutdown_lock` until the winning shutdown
    /// completes so the process never exits prematurely while cleanup is still
    /// running. A failing hook is logged and never blocks remaining hooks or
    /// `final_step` (e.g., SQLite WAL checkpoint).
    pub fn execute_shutdown<F>(&self, final_step: F) -> ShutdownReport
    where
        F: FnOnce() -> AppResult<()>,
    {
        let _guard = match self.shutdown_lock.lock() {
            Ok(g) => g,
            Err(poisoned) => {
                warn!("Shutdown lock was poisoned; proceeding with cleanup");
                poisoned.into_inner()
            }
        };

        if self
            .state
            .compare_exchange(
                STATE_RUNNING,
                STATE_SHUTTING_DOWN,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return ShutdownReport {
                executed: false,
                hooks_succeeded: 0,
                hooks_failed: 0,
            };
        }

        info!("Initiating controlled MintDeck shutdown sequence");

        let pending_hooks = match self.hooks.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(poisoned) => {
                warn!("Shutdown hooks lock was poisoned; draining remaining hooks");
                std::mem::take(&mut *poisoned.into_inner())
            }
        };

        let mut hooks_succeeded = 0usize;
        let mut hooks_failed = 0usize;

        for hook in pending_hooks {
            match (hook.action)() {
                Ok(()) => {
                    info!(hook = hook.name, "Shutdown hook completed");
                    hooks_succeeded += 1;
                }
                Err(err) => {
                    error!(
                        hook = hook.name,
                        error = %err,
                        "Shutdown hook failed; continuing remaining cleanup"
                    );
                    hooks_failed += 1;
                }
            }
        }

        match final_step() {
            Ok(()) => {
                info!("Final shutdown cleanup step completed");
                hooks_succeeded += 1;
            }
            Err(err) => {
                error!(error = %err, "Final shutdown cleanup step failed");
                hooks_failed += 1;
            }
        }

        self.state.store(STATE_TERMINATED, Ordering::Release);
        info!(
            hooks_succeeded,
            hooks_failed, "MintDeck controlled shutdown sequence finished"
        );

        ShutdownReport {
            executed: true,
            hooks_succeeded,
            hooks_failed,
        }
    }
}

/// Pure helper mapping lifecycle state to window-close behavior.
pub fn decide_window_close(state: LifecycleState) -> WindowCloseDecision {
    match state {
        LifecycleState::Running => WindowCloseDecision::HideToTray,
        LifecycleState::ShuttingDown | LifecycleState::Terminated => {
            WindowCloseDecision::AllowClose
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AppError;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn window_close_hides_while_running_and_allows_close_on_shutdown() {
        assert_eq!(
            decide_window_close(LifecycleState::Running),
            WindowCloseDecision::HideToTray
        );
        assert_eq!(
            decide_window_close(LifecycleState::ShuttingDown),
            WindowCloseDecision::AllowClose
        );
        assert_eq!(
            decide_window_close(LifecycleState::Terminated),
            WindowCloseDecision::AllowClose
        );
    }

    #[test]
    fn shutdown_hooks_run_in_order_and_failures_do_not_block_remaining_steps() {
        let coordinator = LifecycleCoordinator::new();
        let trace = Arc::new(Mutex::new(Vec::<&'static str>::new()));

        let t1 = Arc::clone(&trace);
        coordinator.register_shutdown_hook("cancel_pending_actions", move || {
            t1.lock().expect("lock").push("first");
            Ok(())
        });

        let t2 = Arc::clone(&trace);
        coordinator.register_shutdown_hook("failing_service", move || {
            t2.lock().expect("lock").push("second_fail");
            Err(AppError::Runtime("simulated failure".to_string()))
        });

        let t3 = Arc::clone(&trace);
        coordinator.register_shutdown_hook("stop_server", move || {
            t3.lock().expect("lock").push("third");
            Ok(())
        });

        let t_final = Arc::clone(&trace);
        let report = coordinator.execute_shutdown(move || {
            t_final.lock().expect("lock").push("sqlite_wal_checkpoint");
            Ok(())
        });

        assert!(report.executed);
        assert_eq!(report.hooks_succeeded, 3);
        assert_eq!(report.hooks_failed, 1);
        assert_eq!(coordinator.state(), LifecycleState::Terminated);
        assert_eq!(
            *trace.lock().expect("lock"),
            vec!["first", "second_fail", "third", "sqlite_wal_checkpoint"]
        );
    }

    #[test]
    fn concurrent_and_repeated_shutdown_requests_execute_exactly_once() {
        let coordinator = Arc::new(LifecycleCoordinator::new());
        let counter = Arc::new(AtomicUsize::new(0));

        let c_hook = Arc::clone(&counter);
        coordinator.register_shutdown_hook("single_run", move || {
            c_hook.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });

        let mut handles = Vec::new();
        for _ in 0..4 {
            let coord = Arc::clone(&coordinator);
            let c_final = Arc::clone(&counter);
            handles.push(thread::spawn(move || {
                coord.execute_shutdown(move || {
                    c_final.fetch_add(10, Ordering::SeqCst);
                    Ok(())
                })
            }));
        }

        let mut executed_count = 0usize;
        for h in handles {
            let report = h.join().expect("thread join");
            if report.executed {
                executed_count += 1;
            }
        }

        assert_eq!(executed_count, 1);
        assert_eq!(counter.load(Ordering::SeqCst), 11);
        assert_eq!(coordinator.state(), LifecycleState::Terminated);

        // A subsequent call after termination is also a safe idempotent no-op.
        let repeat = coordinator.execute_shutdown(|| Ok(()));
        assert!(!repeat.executed);
    }
}
