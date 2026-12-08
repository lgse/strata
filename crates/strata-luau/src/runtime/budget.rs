// SPDX-License-Identifier: MIT

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mlua::{Lua, VmState};

/// Default CPU interrupt budget for `M.annotate_directory` calls (500ms).
pub const ANNOTATE_INTERRUPT_BUDGET: Duration = Duration::from_millis(500);
/// Hard wall-clock budget for a single `M.annotate_directory` invocation (10s).
pub const ANNOTATE_WALL_CLOCK_BUDGET: Duration = Duration::from_millis(10_000);
/// Default CPU interrupt budget for `M.sidebar_items` and `M.on_sidebar_action` calls (500ms).
pub const SIDEBAR_INTERRUPT_BUDGET: Duration = Duration::from_millis(500);
/// Hard wall-clock budget for a single sidebar hook invocation (8s).
pub const SIDEBAR_WALL_CLOCK_BUDGET: Duration = Duration::from_millis(8_000);

#[derive(Debug, Default)]
struct BudgetState {
    started_at: Option<Instant>,
    budget: Duration,
    wall_clock_budget: Option<Duration>,
    cancel_flag: Option<Arc<AtomicBool>>,
    paused_total: Duration,
    pause_depth: usize,
    paused_since: Option<Instant>,
    aborted: AbortReason,
}

/// Shared CPU-time interrupt budget for a single Luau VM.
///
/// Pausing around synchronous [`crate::PluginHostBridge`] calls excludes host I/O wait
/// time from Luau's execution budget while still aborting pure-Luau loops promptly.
#[derive(Debug, Default)]
pub struct InterruptBudget {
    state: Mutex<BudgetState>,
}

impl InterruptBudget {
    /// Creates a new shared [`InterruptBudget`].
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(crate) fn begin_turn_with_wall_clock(
        &self,
        budget: Duration,
        wall_clock_budget: Option<Duration>,
        cancel_flag: Option<Arc<AtomicBool>>,
    ) {
        let mut s = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.started_at = Some(Instant::now());
        s.budget = budget;
        s.wall_clock_budget = wall_clock_budget;
        s.cancel_flag = cancel_flag;
        s.paused_total = Duration::ZERO;
        s.pause_depth = 0;
        s.paused_since = None;
        s.aborted = AbortReason::None;
    }

    pub(crate) fn end_turn(&self) {
        let mut s = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.started_at = None;
        s.wall_clock_budget = None;
        s.cancel_flag = None;
        s.paused_total = Duration::ZERO;
        s.pause_depth = 0;
        s.paused_since = None;
        s.aborted = AbortReason::None;
    }

    pub(crate) fn mark_aborted(&self, reason: AbortReason) {
        let mut s = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.aborted == AbortReason::None {
            s.aborted = reason;
        }
    }

    pub(crate) fn abort_reason(&self) -> AbortReason {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .aborted
    }

    pub(crate) fn is_wall_clock_exceeded(&self) -> bool {
        let s = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (Some(started), Some(wall)) = (s.started_at, s.wall_clock_budget) else {
            return false;
        };
        Instant::now().saturating_duration_since(started) >= wall
    }

    /// Returns the remaining wall-clock budget for the active turn, or `None` if no
    /// wall-clock cap is configured.
    #[must_use]
    pub fn remaining_wall_clock(&self) -> Option<Duration> {
        let s = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (started, wall) = (s.started_at?, s.wall_clock_budget?);
        let elapsed = Instant::now().saturating_duration_since(started);
        Some(wall.saturating_sub(elapsed))
    }

    /// Checks external cancellation, prior aborts, and CPU/wall-clock budget exhaustion,
    /// marking the budget aborted and returning the uncatchable abort error if triggered.
    pub(crate) fn check_abort(&self) -> mlua::Result<()> {
        let cancelled = {
            let s = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            s.cancel_flag
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Relaxed))
        };
        if cancelled {
            self.mark_aborted(AbortReason::Cancelled);
        }
        if let Some(err) = self.abort_error() {
            return Err(err);
        }
        if self.is_exceeded() {
            self.mark_aborted(AbortReason::TimedOut);
            return Err(self.abort_error().unwrap_or_else(|| {
                mlua::Error::RuntimeError("Luau execution exceeded interrupt budget".to_owned())
            }));
        }
        Ok(())
    }

    pub(crate) fn abort_error(&self) -> Option<mlua::Error> {
        let s = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match s.aborted {
            AbortReason::None => None,
            AbortReason::Cancelled => Some(mlua::Error::RuntimeError(
                "Luau execution cancelled".to_owned(),
            )),
            AbortReason::TimedOut => Some(mlua::Error::RuntimeError(format!(
                "Luau execution exceeded interrupt budget ({}ms)",
                s.budget.as_millis()
            ))),
        }
    }

    /// Pauses CPU budget accounting while a synchronous host bridge call runs.
    #[must_use]
    pub fn pause(self: &Arc<Self>) -> HostPauseGuard {
        let mut s = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.pause_depth == 0 {
            s.paused_since = Some(Instant::now());
        }
        s.pause_depth = s.pause_depth.saturating_add(1);
        HostPauseGuard {
            budget: Arc::clone(self),
        }
    }

    fn resume(&self) {
        let mut s = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.pause_depth > 0 {
            s.pause_depth -= 1;
            if s.pause_depth == 0
                && let Some(since) = s.paused_since.take()
            {
                s.paused_total = s.paused_total.saturating_add(since.elapsed());
            }
        }
    }

    pub(crate) fn is_exceeded(&self) -> bool {
        let s = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(started) = s.started_at else {
            return false;
        };
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(started);
        let current_pause = s
            .paused_since
            .map_or(Duration::ZERO, |since| now.saturating_duration_since(since));
        let paused = s.paused_total.saturating_add(current_pause);
        let cpu_exceeded = elapsed.saturating_sub(paused) >= s.budget;
        let wall_exceeded = s.wall_clock_budget.is_some_and(|wall| elapsed >= wall);
        cpu_exceeded || wall_exceeded
    }
}

/// RAII guard returned by [`InterruptBudget::pause`] that automatically resumes accounting.
pub struct HostPauseGuard {
    budget: Arc<InterruptBudget>,
}

impl Drop for HostPauseGuard {
    fn drop(&mut self) {
        self.budget.resume();
    }
}

/// Outcome flags tracked by [`InterruptGuard`] during a single VM invocation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AbortReason {
    #[default]
    None,
    TimedOut,
    Cancelled,
}

/// RAII guard installing an instruction-level interrupt hook enforcing CPU budget & cancellation.
pub(crate) struct InterruptGuard<'a> {
    lua: &'a Lua,
    tracker: Arc<InterruptBudget>,
    timed_out: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

impl<'a> InterruptGuard<'a> {
    pub(crate) fn new(
        lua: &'a Lua,
        tracker: &Arc<InterruptBudget>,
        budget: Duration,
        cancel_flag: Option<Arc<AtomicBool>>,
    ) -> Self {
        Self::new_with_wall_clock(lua, tracker, budget, None, cancel_flag)
    }

    pub(crate) fn new_with_wall_clock(
        lua: &'a Lua,
        tracker: &Arc<InterruptBudget>,
        budget: Duration,
        wall_clock_budget: Option<Duration>,
        cancel_flag: Option<Arc<AtomicBool>>,
    ) -> Self {
        tracker.begin_turn_with_wall_clock(budget, wall_clock_budget, cancel_flag.clone());
        let timed_out = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));

        let timeout_flag = Arc::clone(&timed_out);
        let cancel_out = Arc::clone(&cancelled);
        let tracker_cb = Arc::clone(tracker);
        let budget_ms = budget.as_millis();

        lua.set_interrupt(move |_| {
            if let Some(ref ext_cancel) = cancel_flag
                && ext_cancel.load(Ordering::Relaxed)
            {
                cancel_out.store(true, Ordering::Relaxed);
                tracker_cb.mark_aborted(AbortReason::Cancelled);
                return Err(mlua::Error::RuntimeError(
                    "Luau execution cancelled".to_owned(),
                ));
            }
            if let Some(err) = tracker_cb.abort_error() {
                return Err(err);
            }
            if tracker_cb.is_exceeded() {
                timeout_flag.store(true, Ordering::Relaxed);
                tracker_cb.mark_aborted(AbortReason::TimedOut);
                return Err(mlua::Error::RuntimeError(format!(
                    "Luau execution exceeded interrupt budget ({budget_ms}ms)"
                )));
            }
            Ok(VmState::Continue)
        });

        Self {
            lua,
            tracker: Arc::clone(tracker),
            timed_out,
            cancelled,
        }
    }

    pub(crate) fn abort_reason(&self) -> AbortReason {
        let tracker_reason = self.tracker.abort_reason();
        if tracker_reason != AbortReason::None {
            return tracker_reason;
        }
        if self.cancelled.load(Ordering::Relaxed) {
            AbortReason::Cancelled
        } else if self.timed_out.load(Ordering::Relaxed) {
            AbortReason::TimedOut
        } else {
            AbortReason::None
        }
    }
}

impl Drop for InterruptGuard<'_> {
    fn drop(&mut self) {
        self.lua.remove_interrupt();
        self.tracker.end_turn();
    }
}
