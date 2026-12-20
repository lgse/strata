// SPDX-License-Identifier: MIT

//! Multi-MIME clipboard shim on Wayland (`ext`/`wlr` data control or `wl_data_device`) and X11.
//!
//! Rune lacks multi-MIME clipboard writes (e.g. GNOME/KDE file-manager formats beside text),
//! offered-type listing, typed reads with limits, ownership-loss notifications, and X11
//! clipboard-manager hand-off on exit ([anomalyco/rune#523](https://github.com/anomalyco/rune/issues/523));
//! a public `Selection::Primary` API and file-manager `Files` helpers are not yet tracked upstream.
//!
//! Call [`Clipboard::detach`] from each window's `on_close`, and [`shutdown`] on the UI thread
//! before the event loop ends (from `App::on_display_close`, `App::on_quit`, or the last window's
//! `on_close`) so X11 copies hand off to any clipboard manager and the shared Wayland display
//! substrate tears down while winit's display is still alive.

mod api;
mod book;
mod content;
pub mod files;
mod handle;
mod hub;
mod rune_device;

pub use api::{
    Change, Closed, CopyId, CopyState, Data, Error, HandOff, Limits, Lost, Offered, ReadError,
    Route, Selection, Status,
};
pub use content::{Content, KEEP_AFTER_EXIT, TEXT_TYPES};
pub use files::Files;
pub use handle::Clipboard;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use handle::TestRoute;

pub fn shutdown() -> Result<Closed, Error> {
    hub::shutdown()
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn provoke_connection_failure() -> bool {
    crate::transfer::Transfer::current().is_some_and(|t| {
        t.provoke_x11_connection_failure() || t.provoke_protocol_error_on_own_connection()
    })
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn attached_handles() -> usize {
    hub::attached_count()
}

pub fn on_diagnostic(f: impl Fn(&str) + 'static) {
    hub::set_diagnostics(std::rc::Rc::new(f));
}
