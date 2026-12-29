// SPDX-License-Identifier: MIT

use std::{sync::OnceLock, time::Duration};

use rune::{CpuFirst, WindowOptions};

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

/// `app` with `options`, on a renderer its display can show.
///
/// Rune keeps a transparent X11 window on software Vulkan where no GPU can present, and that
/// window can stay black. An opaque one opens on the CPU renderer, and `Only` keeps it there.
pub(crate) fn on_display<S: 'static>(app: rune::App<S>, options: WindowOptions) -> rune::App<S> {
    static NEEDS_CPU_RENDERER: OnceLock<bool> = OnceLock::new();
    if *NEEDS_CPU_RENDERER.get_or_init(strata_platform::x11_present::needs_cpu_renderer) {
        app.window_options(options.transparent(false))
            .cpu_first(CpuFirst::Only)
    } else {
        app.window_options(options)
    }
}
