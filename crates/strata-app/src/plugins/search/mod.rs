// SPDX-License-Identifier: MIT

//! Dedicated search-provider plugin subsystem (`strata-luau-search` worker).

pub(crate) mod worker;

#[cfg(test)]
mod tests;

pub(crate) use worker::{SearchCancel, SearchCmd, SearchEvent, SearchInit, spawn_search_worker};

use strata_plugin_ir::SearchResponse;

/// One active search provider listed for the Ctrl+K source switcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SearchProviderInfo {
    pub id: String,
    pub label: String,
}

/// What a search provider query answered.
#[derive(Debug, Clone)]
pub(crate) enum SearchOutcome {
    Results(SearchResponse),
    Failed(String),
}
