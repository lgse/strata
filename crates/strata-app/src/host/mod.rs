// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::WindowOptions;

// The tests run on it, and the `--qa` mode.
pub(crate) mod chooser_window;
pub(crate) mod floating;
mod monitor;
#[cfg(any(test, feature = "qa"))]
pub(crate) mod offscreen;
pub(crate) mod portal;
pub(crate) mod queues;
pub(crate) mod windowed;

pub(crate) const DISPATCH_BUDGET: Duration = Duration::from_millis(8);

fn wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var_os("WAYLAND_SOCKET").is_some_and(|v| !v.is_empty())
}

/// What every window this crate opens starts from.
///
/// Rune's own text drag-and-drop is off. With it on, a text field makes Rune bind a Wayland data
/// device beside the `strata-platform` drop shim's, and Rune's refuses a drag that offers text
/// with its files, as file managers do, after the shim accepted it (anomalyco/rune#10115).
pub(crate) fn window_options() -> WindowOptions {
    WindowOptions::default()
        .borderless(true)
        .transparent(true)
        .text_drag_and_drop(false)
}
