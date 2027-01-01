// SPDX-License-Identifier: MIT

//! Dedicated search-provider plugin subsystem (`strata-luau-search` worker).

mod service;
pub(crate) mod worker;

#[cfg(test)]
mod tests;

pub(super) use service::dispatch_search_event;
pub(crate) use worker::{SearchCancel, SearchCmd, SearchEvent, SearchInit, spawn_search_worker};

use strata_plugin_ir::SearchResponse;

/// One active search provider listed for the Ctrl+K source switcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SearchProviderInfo {
    pub id: String,
    pub label: String,
}

/// What a search provider query answered. Every request gets exactly one.
#[derive(Debug, Clone)]
pub(crate) enum SearchOutcome {
    Results(SearchResponse),
    Failed(String),
    /// The provider is switched off, unhealthy, or gone, or plugins are off.
    Unavailable,
    /// A newer query from the same requester, a reload, or shutdown dropped this one.
    Cancelled,
}
