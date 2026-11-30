// SPDX-License-Identifier: MIT

//! Active formatting progress card (in `ProgressDock`) and window close-guard tracking.

use std::{cell::Cell, future::Future, pin::Pin, rc::Rc};

use rune::Tx;

use crate::{
    App,
    drive_ops::{self, DriveOpError},
    shell, transfer,
};

struct FormatGuard(Rc<Cell<usize>>);

impl FormatGuard {
    fn acquire(count: &Rc<Cell<usize>>) -> Self {
        count.set(count.get().saturating_add(1));
        Self(Rc::clone(count))
    }
}

impl Drop for FormatGuard {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}

pub(super) fn start(
    app: &mut App,
    display_name: String,
    task: Pin<Box<dyn Future<Output = Result<(), DriveOpError>>>>,
    tx: &mut Tx,
) {
    if !app.drive_dialogs.registered_siblings {
        shell::register_formatting(shell::window_id(app), &app.drive_dialogs.formatting_count);
        app.drive_dialogs.registered_siblings = true;
    }
    let guard = FormatGuard::acquire(&app.drive_dialogs.formatting_count);
    let op_id = transfer::start_drive_format(app, &display_name, tx);
    let window_later = shell::window_later(app).downgrade();

    glib::MainContext::default().spawn_local(async move {
        let result = task.await;
        drop(guard);
        let Some(later) = window_later.upgrade() else {
            return;
        };
        later.then(move |app: &mut App, tx: &mut Tx| {
            match result {
                Ok(()) => {
                    transfer::complete_drive_format(app, op_id, tx);
                }
                Err(error) => {
                    transfer::remove_drive_format(app, op_id);
                    drive_ops::report_result(app, &display_name, Err(error));
                }
            }
            true
        });
        crate::host::queues::wake_pending();
    });
}
