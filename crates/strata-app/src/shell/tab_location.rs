// SPDX-License-Identifier: MIT

use strata_core::model::Location;
use strata_fs::app::Browser;

/// Identifier of one tab-location hold, used so stale releases never cancel a newer press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HoldId(u64);

/// Navigation context captured when a held press dispatches its folder activation.
pub(crate) struct NavigateToken {
    id: HoldId,
    generation_before: u64,
    parent: Option<(usize, Location)>,
}

/// Per-tab published location state that holds the tab name and window title across a
/// Columns folder press and any pending remote URI validation.
#[derive(Default)]
pub(crate) struct TabLocation {
    published: Option<Location>,
    next_id: u64,
    pending: Option<Pending>,
}

struct Pending {
    id: HoldId,
    phase: Phase,
}

enum Phase {
    Pressed,
    Dispatching,
    Awaiting {
        generation: u64,
        parent: Option<(usize, Location)>,
    },
}

impl TabLocation {
    /// Holds the currently published location across a pending Columns folder press.
    pub(crate) fn hold(&mut self, browser: &Browser, awaited: Option<&Location>) -> HoldId {
        if self.pending.is_none() && !browser.navigation_update_in_progress() {
            self.published = browser.active_location().or_else(|| awaited.cloned());
        }
        self.next_id += 1;
        let id = HoldId(self.next_id);
        self.pending = Some(Pending {
            id,
            phase: Phase::Pressed,
        });
        id
    }

    /// Marks `id` as dispatching a navigation from `parent_depth` so intermediate row teardown
    /// or press-end signals cannot drop the hold before validation state is inspected.
    pub(crate) fn begin_navigate(
        &mut self,
        id: HoldId,
        browser: &Browser,
        parent_depth: usize,
    ) -> Option<NavigateToken> {
        let pending = self.pending.as_mut().filter(|pending| pending.id == id)?;
        pending.phase = Phase::Dispatching;
        let parent = browser
            .location_at(parent_depth)
            .map(|location| (parent_depth, location));
        Some(NavigateToken {
            id,
            generation_before: browser.navigation_generation(),
            parent,
        })
    }

    /// Transitions a dispatched hold to `Awaiting` if async validation started, or releases it.
    pub(crate) fn finish_navigate(
        &mut self,
        token: NavigateToken,
        browser: &Browser,
        awaited: Option<&Location>,
    ) -> bool {
        let validation = browser.pending_navigation_generation();
        if let Some(pending) = self.pending.as_mut()
            && pending.id == token.id
        {
            if let Some(generation) =
                validation.filter(|generation| *generation != token.generation_before)
            {
                pending.phase = Phase::Awaiting {
                    generation,
                    parent: token.parent,
                };
            } else {
                self.pending = None;
            }
        }
        self.refresh(browser, awaited)
    }

    /// Releases `id` if it is still in the `Pressed` phase and refreshes the published location.
    pub(crate) fn release_pressed(
        &mut self,
        id: HoldId,
        browser: &Browser,
        awaited: Option<&Location>,
    ) -> bool {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.id == id && matches!(pending.phase, Phase::Pressed))
        {
            self.pending = None;
        }
        self.publish(browser, awaited)
    }

    /// Releases any active `Pressed` hold (leaving `Awaiting` remote validation intact).
    pub(crate) fn release_any_pressed(
        &mut self,
        browser: &Browser,
        awaited: Option<&Location>,
    ) -> bool {
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| matches!(pending.phase, Phase::Pressed))
        {
            self.pending = None;
        }
        self.publish(browser, awaited)
    }

    /// Cancels any active hold (pressed or awaiting) and publishes the browser's live location.
    pub(crate) fn cancel(&mut self, browser: &Browser, awaited: Option<&Location>) -> bool {
        self.pending = None;
        self.publish(browser, awaited)
    }

    /// Checks whether an `Awaiting` hold has settled and updates the published location if unheld.
    pub(crate) fn refresh(&mut self, browser: &Browser, awaited: Option<&Location>) -> bool {
        if browser.navigation_update_in_progress() {
            return false;
        }
        let finished = self.pending.as_ref().is_some_and(|pending| {
            if let Phase::Awaiting { generation, parent } = &pending.phase {
                browser.pending_navigation_generation() != Some(*generation)
                    || parent.as_ref().is_some_and(|(depth, location)| {
                        browser.location_at(*depth).as_ref() != Some(location)
                    })
            } else {
                false
            }
        });
        if finished {
            self.pending = None;
        }
        self.publish(browser, awaited)
    }

    /// Returns the held location while a hold or navigation update is active, else the live one.
    pub(crate) fn current(
        &self,
        browser: &Browser,
        awaited: Option<&Location>,
    ) -> Option<Location> {
        if self.pending.is_some() || browser.navigation_update_in_progress() {
            return self.published.clone();
        }
        browser.active_location().or_else(|| awaited.cloned())
    }

    fn publish(&mut self, browser: &Browser, awaited: Option<&Location>) -> bool {
        if browser.navigation_update_in_progress() || self.pending.is_some() {
            return false;
        }
        let current = browser.active_location().or_else(|| awaited.cloned());
        if self.published == current {
            return false;
        }
        self.published = current;
        true
    }
}

#[cfg(test)]
mod tests;
