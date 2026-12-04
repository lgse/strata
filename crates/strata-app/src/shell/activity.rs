// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::Tx;

use crate::{App, slots::WeakLater};

thread_local! {
    static NEXT_ACTIVITY_ID: Cell<u64> = const { Cell::new(1) };
}

fn next_id() -> u64 {
    NEXT_ACTIVITY_ID.with(|next| {
        let id = next.get();
        next.set(id.saturating_add(1));
        id
    })
}

/// Window-scoped stack of in-flight background activities shown in the header bar.
#[derive(Default)]
pub(super) struct ActivityState {
    active: Vec<(u64, String)>,
}

impl ActivityState {
    fn push(&mut self, id: u64, label: String) {
        self.active.push((id, label));
    }

    fn remove(&mut self, id: u64) -> bool {
        let before = self.active.len();
        self.active.retain(|(active_id, _)| *active_id != id);
        self.active.len() != before
    }

    pub(super) fn current_label(&self) -> Option<&str> {
        self.active.last().map(|(_, label)| label.as_str())
    }
}

/// RAII guard for a global header activity indicator; dropping clears this entry and wakes the UI.
pub(crate) struct GlobalActivity {
    later: WeakLater<App>,
    id: u64,
}

impl Drop for GlobalActivity {
    fn drop(&mut self) {
        if let Some(later) = self.later.upgrade() {
            let id = self.id;
            later.then(move |app: &mut App, _: &mut Tx| app.window.activity.remove(id));
            crate::host::queues::wake_pending();
        }
    }
}

/// Registers an activity synchronously on `app`'s window so the header indicator updates immediately.
pub(crate) fn begin_activity(app: &mut App, label: impl Into<String>) -> GlobalActivity {
    let id = next_id();
    app.window.activity.push(id, label.into());
    let later = super::window_later(app).downgrade();
    if let Some(strong) = later.upgrade() {
        strong.then(|_: &mut App, _: &mut Tx| true);
    }
    GlobalActivity { later, id }
}

/// Registers an activity asynchronously for a window reached through `window_later`.
pub(crate) fn begin_activity_later(
    window_later: WeakLater<App>,
    label: impl Into<String>,
) -> GlobalActivity {
    let id = next_id();
    let label = label.into();
    if let Some(later) = window_later.upgrade() {
        later.then(move |app: &mut App, _: &mut Tx| {
            app.window.activity.push(id, label);
            true
        });
        crate::host::queues::wake_pending();
    }
    GlobalActivity {
        later: window_later,
        id,
    }
}

pub(super) fn activity_label(app: &App) -> Option<&str> {
    app.window.activity.current_label()
}
