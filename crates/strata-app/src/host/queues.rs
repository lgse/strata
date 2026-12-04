// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use rune::AppHandle;

use crate::{App, shell, slots::WeakLater};

struct Queue {
    id: u64,
    later: WeakLater<App>,
    wake: Rc<dyn Fn()>,
}

thread_local! {
    static QUEUES: RefCell<Vec<Queue>> = const { RefCell::new(Vec::new()) };
}

/// Follows window `app`'s queue so updates from GLib or sibling windows wake it via `update_if`.
pub(crate) fn follow(app: &App, handle: AppHandle<App>) {
    let id = shell::window_id(app);
    let later = shell::window_later(app).downgrade();
    register(id, later, Rc::new(move || handle.update_if(shell::settle)));
}

#[cfg(test)]
pub(crate) fn follow_with(id: u64, later: WeakLater<App>, wake: impl Fn() + 'static) {
    register(id, later, Rc::new(wake));
}

fn register(id: u64, later: WeakLater<App>, wake: Rc<dyn Fn()>) {
    QUEUES.with(|queues| {
        let mut queues = queues.borrow_mut();
        queues.retain(|queue| queue.id != id);
        queues.push(Queue { id, later, wake });
    });
}

/// Stops following window `id` when it closes.
pub(crate) fn forget(id: u64) {
    QUEUES.with(|queues| {
        if let Ok(mut queues) = queues.try_borrow_mut() {
            queues.retain(|queue| queue.id != id);
        }
    });
}

/// Wakes every live window whose inbox has queued updates.
pub(crate) fn wake_pending() {
    let pending: Vec<Rc<dyn Fn()>> = QUEUES.with(|queues| {
        let Ok(mut queues) = queues.try_borrow_mut() else {
            return Vec::new();
        };
        queues.retain(|queue| queue.later.is_live());
        queues
            .iter()
            .filter(|queue| queue.later.is_pending())
            .map(|queue| queue.wake.clone())
            .collect()
    });
    for wake in pending {
        wake();
    }
}
