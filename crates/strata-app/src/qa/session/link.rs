// SPDX-License-Identifier: MIT

use std::{
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use rune::AppHandle;
use serde_json::Value;

use super::super::{elements, stage, tree::Drawn};
use crate::App;

const ANSWER_LIMIT: Duration = Duration::from_secs(10);

/// One frame the window drew, as the session reads it.
pub(super) struct Frame {
    pub(super) serial: u64,
    pub(super) tree: Value,
    pub(super) drawn: Drawn,
}

/// The latest frame the window drew.
#[derive(Default)]
pub(super) struct Frames {
    latest: Mutex<Option<Arc<Frame>>>,
    drawn: Condvar,
    /// One-shot request from `{"query": "elements"}`; zero cost on ordinary frames.
    capture_elements: AtomicBool,
    elements: Mutex<Option<Value>>,
    elements_ready: Condvar,
}

impl Frames {
    pub(super) fn record(&self, runtime: &rune::Runtime<App>) {
        let tree = crate::host::offscreen::snapshot_json(runtime.accessibility_json());
        let drawn = stage::drawn_with_busy(
            &runtime.elements(),
            &runtime.state,
            &runtime.accessibility_tree(),
        );
        if self.capture_elements.load(Ordering::Acquire)
            && self.capture_elements.swap(false, Ordering::AcqRel)
        {
            let captured = elements::from_runtime(runtime);
            let mut slot = self.elements.lock().unwrap_or_else(PoisonError::into_inner);
            *slot = Some(captured);
            self.elements_ready.notify_all();
        }
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        let serial = latest.as_ref().map_or(1, |frame| frame.serial + 1);
        *latest = Some(Arc::new(Frame {
            serial,
            tree,
            drawn,
        }));
        self.drawn.notify_all();
    }

    pub(super) fn request_elements(&self) {
        *self.elements.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.capture_elements.store(true, Ordering::Release);
    }

    pub(super) fn cancel_elements(&self) {
        self.capture_elements.store(false, Ordering::Release);
        *self.elements.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Waits up to `limit` for the requested element snapshot. Clears the capture flag on timeout.
    pub(super) fn wait_elements(&self, limit: Duration) -> Option<Value> {
        let deadline = Instant::now() + limit;
        let mut slot = self.elements.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(captured) = slot.take() {
                return Some(captured);
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                self.capture_elements.store(false, Ordering::Release);
                return None;
            };
            slot = self
                .elements_ready
                .wait_timeout(slot, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    pub(super) fn latest(&self) -> Option<Arc<Frame>> {
        self.latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The serial of the latest frame; 0 before the first.
    pub(super) fn serial(&self) -> u64 {
        self.latest().map_or(0, |frame| frame.serial)
    }

    /// Waits up to `limit` for a frame after `serial`. False when none came.
    pub(super) fn wait_past(&self, serial: u64, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if latest.as_ref().is_some_and(|frame| frame.serial > serial) {
                return true;
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            latest = self
                .drawn
                .wait_timeout(latest, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

#[derive(Clone)]
pub(super) struct Link {
    handle: AppHandle<App>,
    pub(super) frames: Arc<Frames>,
}

impl Link {
    pub(super) fn new(handle: AppHandle<App>, frames: Arc<Frames>) -> Self {
        Self { handle, frames }
    }

    /// Runs `read` on the window's thread and returns its answer.
    pub(super) fn ask<T: Send + 'static>(
        &self,
        read: impl FnOnce(&mut App) -> T + Send + 'static,
    ) -> Result<T, String> {
        self.run(|app, _| read(app), false)
    }

    /// [`Link::ask`] for a change: the window draws a frame after it.
    pub(super) fn change<T: Send + 'static>(
        &self,
        change: impl FnOnce(&mut App) -> T + Send + 'static,
    ) -> Result<T, String> {
        self.run(|app, _| change(app), true)
    }

    /// [`Link::change`] with access to the update transaction.
    pub(super) fn change_tx<T: Send + 'static>(
        &self,
        change: impl FnOnce(&mut App, &mut rune::Tx) -> T + Send + 'static,
    ) -> Result<T, String> {
        self.run(change, true)
    }

    fn run<T: Send + 'static>(
        &self,
        call: impl FnOnce(&mut App, &mut rune::Tx) -> T + Send + 'static,
        changes: bool,
    ) -> Result<T, String> {
        let (answer, answered) = mpsc::sync_channel(1);
        self.handle.update_if(move |app, tx| {
            // The session may have stopped waiting; the answer is then nobody's.
            let _ = answer.send(call(app, tx));
            changes
        });
        answered
            .recv_timeout(ANSWER_LIMIT)
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => format!(
                    "the window's loop did not answer within {} s",
                    ANSWER_LIMIT.as_secs()
                ),
                mpsc::RecvTimeoutError::Disconnected => "the window's loop has ended".to_owned(),
            })
    }

    /// Ends the window's loop, and so the process.
    pub(super) fn quit(&self) {
        self.handle.quit();
    }
}
