// SPDX-License-Identifier: MIT

use std::path::PathBuf;
use std::time::Duration;

use crate::error::LuauError;
use crate::runtime::PluginManager;
pub use crate::types::ReloadEvent;

pub struct PluginWatcher;

impl PluginWatcher {
    pub fn new(_roots: impl IntoIterator<Item = PathBuf>) -> Result<Self, LuauError> {
        Ok(Self)
    }

    #[must_use]
    pub fn watched_roots(&self) -> &[PathBuf] {
        &[]
    }

    #[must_use]
    pub fn try_recv(&self) -> Option<ReloadEvent> {
        None
    }

    #[must_use]
    pub fn recv_timeout(&self, _timeout: Duration) -> Option<ReloadEvent> {
        None
    }

    #[must_use]
    pub fn drain_events(&self) -> Vec<ReloadEvent> {
        Vec::new()
    }

    pub fn apply_pending_reloads(
        &self,
        _manager: &mut PluginManager,
    ) -> Vec<Result<String, LuauError>> {
        Vec::new()
    }
}
