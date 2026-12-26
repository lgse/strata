// SPDX-License-Identifier: MIT

//! Multi-MIME clipboard shim on Wayland (`ext`/`wlr` data control or `wl_data_device`) and X11.
//!
//! Rune ships multi-MIME offers, reads by MIME type, loss and change notices, and X11
//! clipboard-manager hand-off ([anomalyco/rune#523](https://github.com/anomalyco/rune/issues/523)).
//! It still lacks read limits the caller sets, with typed errors
//! ([anomalyco/rune#10646](https://github.com/anomalyco/rune/issues/10646)): a read is capped at a
//! fixed 32 MiB and every failure reads as no data. It also lacks taking back an offer
//! ([#12136](https://github.com/anomalyco/rune/issues/12136)) and a change notice that says which
//! selection changed, what it offers and whether the app owns it
//! ([#12137](https://github.com/anomalyco/rune/issues/12137)). Not yet tracked upstream: a hand-off
//! wait the caller sets, `PRIMARY` writes other than text, and file-manager `Files` helpers.
//! Copies stay in the shim with reads: an offer made through Rune would reach the shim as another
//! app's, and a cut would lose its marks.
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
