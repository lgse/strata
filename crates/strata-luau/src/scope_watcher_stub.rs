// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::error::LuauError;
pub use crate::types::{
    DEFAULT_MAX_RECURSIVE_DIRS, DEFAULT_SCOPE_DEBOUNCE, MAX_WATCHED_SCOPE_ROOTS, ScopeWatchSpec,
};

pub struct ScopeWatcher;

impl ScopeWatcher {
    pub fn new(_wake: Option<Arc<dyn Fn() + Send + Sync>>) -> Result<Self, LuauError> {
        Ok(Self)
    }

    pub fn with_config(
        _debounce: Duration,
        _max_scope_roots: usize,
        _wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, LuauError> {
        Ok(Self)
    }

    pub fn sync_scopes(&mut self, _specs: Vec<ScopeWatchSpec>) {}

    pub fn watch_scope(&mut self, _spec: ScopeWatchSpec) {}

    pub fn unwatch_scope(&mut self, _scope_root: &Path) {}

    pub fn clear(&mut self) {}

    #[must_use]
    pub fn active_scope_count(&self) -> usize {
        0
    }

    #[must_use]
    pub fn is_watching(&self, _scope_root: &Path) -> bool {
        false
    }

    #[must_use]
    pub fn is_degraded(&self) -> bool {
        false
    }

    pub fn drain_ready(&mut self) -> Vec<PathBuf> {
        Vec::new()
    }

    pub fn next_debounce_wait(&mut self) -> Option<Duration> {
        None
    }
}
