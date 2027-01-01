// SPDX-License-Identifier: MIT

//! The UI-thread side of search providers: listing them, asking them, and answering callers.

use std::rc::Weak;

use strata_plugin_ir::{PluginHealth, PluginKind};

use super::{SearchCmd, SearchEvent, SearchOutcome, SearchProviderInfo};
use crate::plugins::{PluginService, PluginText, SERVICES, descriptors};

impl PluginService {
    /// Active `PluginKind::Search` providers, sorted by display label for the Ctrl+K switcher.
    /// `selected` stays listed after a hook of its own failed, so its error can be read.
    pub(crate) fn search_providers(&self, selected: &str) -> Vec<SearchProviderInfo> {
        if !self.globally_enabled() {
            return Vec::new();
        }
        let cfg = self.config.borrow();
        let mut providers: Vec<SearchProviderInfo> = self
            .descriptors()
            .iter()
            .filter(|desc| {
                let listed = match desc.health {
                    PluginHealth::Active => true,
                    PluginHealth::Error { .. } => desc.manifest.id == selected,
                    _ => false,
                };
                listed
                    && desc.manifest.has_kind(PluginKind::Search)
                    && descriptors::enabled_in(&cfg, desc)
            })
            .filter_map(|desc| {
                let search = desc.manifest.search.as_ref()?;
                Some(SearchProviderInfo {
                    id: desc.manifest.id.clone(),
                    label: PluginText::of(desc).title(&search.label),
                })
            })
            .collect();
        providers.sort_by(|a, b| {
            a.label
                .to_lowercase()
                .cmp(&b.label.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        providers
    }

    /// Sends `query` to the search provider `plugin_id` and hands its one outcome to
    /// `on_result` on the UI thread. `requester` names the asking window: its newer request
    /// cancels its older one, and leaves other windows' requests running.
    pub(crate) fn request_search(
        &self,
        requester: u64,
        plugin_id: &str,
        query: &str,
        on_result: impl FnOnce(SearchOutcome) + 'static,
    ) {
        let request_id = self.next_search_id.get();
        self.next_search_id.set(request_id.wrapping_add(1).max(1));
        self.search_pending
            .borrow_mut()
            .insert(request_id, Box::new(on_result));
        self.search_cancel.cancel_requester(requester);
        let sent = self.search_tx.send(SearchCmd::Query {
            requester,
            plugin_id: plugin_id.to_owned(),
            query: query.to_owned(),
            request_id,
        });
        if sent.is_err() {
            self.answer_search(request_id, SearchOutcome::Unavailable);
        }
    }

    /// Stops a running hook of `plugin_id` before the search worker reloads or drops it.
    pub(in crate::plugins) fn cancel_search_plugin(&self, plugin_id: &str) {
        self.search_cancel.cancel_plugin(plugin_id);
    }

    /// Answers every request still waiting, as the worker will not.
    pub(in crate::plugins) fn cancel_pending_searches(&self) {
        let pending = std::mem::take(&mut *self.search_pending.borrow_mut());
        for callback in pending.into_values() {
            callback(SearchOutcome::Cancelled);
        }
    }

    fn answer_search(&self, request_id: u64, outcome: SearchOutcome) {
        let callback = self.search_pending.borrow_mut().remove(&request_id);
        if let Some(callback) = callback {
            callback(outcome);
        }
    }

    fn handle_search_event(&self, event: SearchEvent) {
        match event {
            SearchEvent::Answered {
                request_id,
                outcome,
            } => self.answer_search(request_id, outcome),
            SearchEvent::Change(change) => {
                self.listeners.notify(|cb| cb(change.clone()));
            }
            SearchEvent::Wake => self.redraw_windows(),
        }
        crate::host::queues::wake_pending();
    }

    #[cfg(test)]
    pub(crate) fn pending_search_count(&self) -> usize {
        self.search_pending.borrow().len()
    }
}

pub(in crate::plugins) fn dispatch_search_event(service_id: u64, event: SearchEvent) {
    let service = SERVICES.with(|map| map.borrow().get(&service_id).and_then(Weak::upgrade));
    if let Some(service) = service {
        service.handle_search_event(event);
    }
}
