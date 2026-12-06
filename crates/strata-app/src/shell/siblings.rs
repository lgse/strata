// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::atomic::{AtomicU64, Ordering},
};

use rune::Tx;
use strata_fs::app::Browser;

use crate::{
    App,
    settings::Saved,
    slots::{Later, WeakLater},
};

struct RegisteredWindow {
    id: u64,
    later: WeakLater<App>,
    browsers: Vec<Weak<Browser>>,
    activity: Vec<Weak<Cell<usize>>>,
    formatting: Vec<Weak<Cell<usize>>>,
}

impl RegisteredWindow {
    fn is_busy(&mut self) -> bool {
        self.browsers.retain(|held| held.strong_count() > 0);
        let browser_busy = self.browsers.iter().any(|held| {
            held.upgrade().is_some_and(|browser| {
                browser.has_background_operations() || browser.has_foreground_operation()
            })
        });
        self.activity.retain(|held| held.strong_count() > 0);
        let activity_busy = self
            .activity
            .iter()
            .any(|held| held.upgrade().is_some_and(|count| count.get() > 0));
        browser_busy || activity_busy
    }

    fn is_formatting(&mut self) -> bool {
        self.formatting.retain(|held| held.strong_count() > 0);
        self.formatting
            .iter()
            .any(|held| held.upgrade().is_some_and(|count| count.get() > 0))
    }
}

thread_local! {
    static OPEN: RefCell<Vec<RegisteredWindow>> = const { RefCell::new(Vec::new()) };
    static RESTART_IN_FLIGHT: Cell<bool> = const { Cell::new(false) };
}

/// A window id no other window of the process has.
pub(super) fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Which of the process's windows `app` is.
pub(crate) fn window_id(app: &App) -> u64 {
    app.window.id
}

pub(crate) fn window_later(app: &App) -> Later<App> {
    app.window.events.later()
}

/// The same settings for another window of the process ([`Saved::share`]).
pub(crate) fn share_settings(app: &App) -> Saved {
    app.window.settings.share()
}

/// The process-wide `(check_for_updates, release_channel)` from the shared settings store.
pub(crate) fn live_update_preferences(app: &App) -> (bool, strata_desktop::services::Channel) {
    app.window.settings.live_update_preferences()
}

pub(super) fn register(id: u64, later: &Later<App>, browser: &Rc<Browser>) {
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        open.retain(|window| window.id != id && window.later.is_live());
        open.push(RegisteredWindow {
            id,
            later: later.downgrade(),
            browsers: vec![Rc::downgrade(browser)],
            activity: Vec::new(),
            formatting: Vec::new(),
        });
    });
}

fn with_window(id: u64, update: impl FnOnce(&mut RegisteredWindow)) {
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        open.retain(|window| window.later.is_live());
        if let Some(window) = open.iter_mut().find(|window| window.id == id) {
            update(window);
        }
    });
}

fn push_weak<T>(list: &mut Vec<Weak<T>>, item: &Rc<T>) {
    list.retain(|held| held.strong_count() > 0);
    list.push(Rc::downgrade(item));
}

pub(super) fn register_tab_browser(id: u64, browser: &Rc<Browser>) {
    with_window(id, |window| push_weak(&mut window.browsers, browser));
}

pub(super) fn register_tab_activity(id: u64, count: &Rc<Cell<usize>>) {
    with_window(id, |window| push_weak(&mut window.activity, count));
}

pub(crate) fn register_formatting(id: u64, count: &Rc<Cell<usize>>) {
    with_window(id, |window| push_weak(&mut window.formatting, count));
}

pub(super) fn unregister(id: u64) {
    let _ = OPEN.try_with(|open| {
        let Ok(mut open) = open.try_borrow_mut() else {
            return;
        };
        open.retain(|window| window.id != id && window.later.is_live());
        if open.is_empty() {
            let _ = RESTART_IN_FLIGHT.try_with(|flag| flag.set(false));
        }
    });
}

pub(super) fn any_other_window_busy(except_id: u64) -> bool {
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        open.retain(|window| window.later.is_live());
        open.iter_mut()
            .filter(|window| window.id != except_id)
            .any(RegisteredWindow::is_busy)
    })
}

pub(super) fn any_other_window_formatting(except_id: u64) -> bool {
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        open.retain(|window| window.later.is_live());
        open.iter_mut()
            .filter(|window| window.id != except_id)
            .any(RegisteredWindow::is_formatting)
    })
}

pub(super) fn close_other_windows(except_id: u64) {
    let targets: Vec<Later<App>> = OPEN.with(|open| {
        let mut open = open.borrow_mut();
        open.retain(|window| window.later.is_live());
        open.iter()
            .filter(|window| window.id != except_id)
            .filter_map(|window| window.later.upgrade())
            .collect()
    });
    for later in targets {
        later.then(|app: &mut App, tx: &mut Tx| {
            super::close_window_for_restart(app, tx);
            false
        });
    }
    crate::host::queues::wake_pending();
}

/// Runs `update` on every live open window in the process and wakes pending queues.
pub(crate) fn notify_all_windows(update: impl Fn(&mut App, &mut Tx) -> bool + Clone + 'static) {
    let targets: Vec<Later<App>> = OPEN.with(|open| {
        let mut open = open.borrow_mut();
        open.retain(|window| window.later.is_live());
        open.iter()
            .filter_map(|window| window.later.upgrade())
            .collect()
    });
    for later in targets {
        let update = update.clone();
        later.then(move |app: &mut App, tx: &mut Tx| update(app, tx));
    }
    crate::host::queues::wake_pending();
}

/// Every live [`Browser`] across all open windows and tabs in the process.
pub(crate) fn all_browsers() -> Vec<Rc<Browser>> {
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        open.retain(|window| window.later.is_live());
        let mut browsers = Vec::new();
        for window in open.iter_mut() {
            window.browsers.retain(|held| held.strong_count() > 0);
            for held in &window.browsers {
                if let Some(browser) = held.upgrade()
                    && !browsers.iter().any(|known| Rc::ptr_eq(known, &browser))
                {
                    browsers.push(browser);
                }
            }
        }
        browsers
    })
}

pub(super) fn begin_restart() -> bool {
    RESTART_IN_FLIGHT.with(|flag| !flag.replace(true))
}

pub(super) fn cancel_restart() {
    RESTART_IN_FLIGHT.with(|flag| flag.set(false));
}

#[cfg(test)]
mod tests;
