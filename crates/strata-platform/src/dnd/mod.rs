// SPDX-License-Identifier: MIT

//! Multi-MIME drag and drop shim on Wayland and X11 for Rune apps.
//!
//! Rune ships Linux `drag_out` with custom MIME data and copy/move/ask/link negotiation, and
//! drop targets for local files and text ([anomalyco/rune#171](https://github.com/anomalyco/rune/issues/171),
//! [#526](https://github.com/anomalyco/rune/issues/526),
//! [#532](https://github.com/anomalyco/rune/issues/532)). Rune also supports bounded MIME reads
//! ([#10645](https://github.com/anomalyco/rune/issues/10645)), URI hover previews
//! ([#13077](https://github.com/anomalyco/rune/issues/13077)) and lazy custom producers
//! ([#13109](https://github.com/anomalyco/rune/issues/13109)). Rune distinguishes confirmed
//! and inferred moves ([#10644](https://github.com/anomalyco/rune/issues/10644)), negotiates X11
//! target actions ([#12139](https://github.com/anomalyco/rune/issues/12139)), and can start a
//! drag from a press the app already owns
//! ([#12138](https://github.com/anomalyco/rune/issues/12138)). Source and target stay here together,
//! because the target recognizes the shim's own source and two data devices on one window can
//! refuse a drag.
//!
//! Call [`Dnd::detach`] from each window's `on_close`, and [`shutdown`] on the UI thread before
//! the event loop tears down the display (from `App::on_display_close`, `App::on_quit`, or the
//! last window's `on_close`). On X11, apps must forward `on_focus` to [`Dnd::window_focus`].
//!
//! On Wayland, starting a drag cancels Rune's held pointer capture with `Tx::cancel_pointer` and
//! swallows the resulting cancelled `Phase::Up`.

mod api;
mod hub;
mod icon;
mod local;
pub mod negotiate;
mod registry;
mod session;
mod wayland;
mod window;
#[cfg(feature = "x11")]
mod x11;

pub use api::{
    Actions, AskReply, DRAG_THRESHOLD, DragAction, DragItem, DragSource, DropData, DropOffer,
    DropPoint, DropTarget, Error, Hover, Status, TEXT_TYPES,
};
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use hub::TestRoute;
pub use icon::{DragIcon, DragImage};
pub use local::LOCAL_MIME;
pub use window::{Dnd, pass_through, top_target};

pub fn shutdown() -> Result<bool, Error> {
    hub::shutdown()
}

pub fn on_diagnostic(f: impl Fn(&str) + 'static) {
    hub::set_diagnostics(std::rc::Rc::new(f));
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn attached_windows() -> usize {
    hub::attached_count()
}
