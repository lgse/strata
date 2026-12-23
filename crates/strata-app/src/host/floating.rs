// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, OnceCell, RefCell},
    future::Future,
    rc::Rc,
};

use rune::{AppHandle, Tx, WindowHandle, WindowSpec};
use strata_core::model::Location;

use super::chooser_window::{self, ChooserWindow, chooser_app};
use crate::{
    App,
    chooser::{
        floating::FloatingRequest,
        geometry::{SizeHints, chooser_initial_dimensions, remember_size},
    },
    folder_views,
    portal::{Completion, PortalError, window_geometry},
    settings::Saved,
    shell,
    startup::UiThread,
};

/// A chooser open over a browser window.
struct Open {
    /// The browser window that asked for it, and the chooser's own (`shell::window_id`).
    browser: u64,
    chooser: u64,
    /// The window to bring forward or close.
    window: WindowHandle,
}

/// An in-flight chooser request waiting for compositor placement preparation off the UI thread.
struct Preparing {
    browser: u64,
    id: u64,
    pending: Rc<RefCell<Option<PendingOpen>>>,
    task: glib::JoinHandle<()>,
}

struct Preparation {
    browser: u64,
    id: u64,
    slot: Rc<RefCell<Option<PendingOpen>>>,
}

thread_local! {
    /// The interface thread, from before the first browser window's first frame.
    static UI: OnceCell<UiThread> = const { OnceCell::new() };
    /// The choosers open, one at most for each browser window.
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
    /// Floating chooser opens currently awaiting Hyprland placement preparation.
    static PREPARING: RefCell<Vec<Preparing>> = const { RefCell::new(Vec::new()) };
    /// Monotonic identifier distinguishing superseded preparations for the same browser.
    static NEXT_PREPARING_ID: Cell<u64> = const { Cell::new(1) };
}

fn next_preparing_id() -> u64 {
    NEXT_PREPARING_ID.with(|next| {
        let id = next.get();
        next.set(id.wrapping_add(1));
        id
    })
}

/// Lets the browser windows open floating choosers.
pub(crate) fn bind(ui: UiThread) {
    UI.with(|cell| {
        let _ = cell.set(ui);
    });
}

struct BrowserHost {
    id: u64,
    handle: AppHandle<App>,
    size: (f32, f32),
}

struct PendingOpen {
    ui: UiThread,
    browser: BrowserHost,
    settings: Saved,
    request: FloatingRequest,
}

pub(crate) fn open_requested(app: &mut App) {
    let id = shell::window_id(app);
    if crate::chooser::floating::take_raise(app) {
        raise_open(id);
    }
    let Some(request) = crate::chooser::floating::take(app) else {
        return;
    };
    let ui = UI.with(|cell| cell.get().copied());
    match ui.zip(super::windowed::handle_of(id)) {
        Some((ui, handle)) => {
            let window = shell::window_handle(app);
            let placement = window.and_then(WindowHandle::placement);
            let display = window.and_then(WindowHandle::display);
            let size = resolved_chooser_size(
                placement.as_ref(),
                display.as_ref(),
                rune::displays,
                SizeHints {
                    saved: shell::preferences(app).chooser_size,
                    parent: request.request.parent_size_hint,
                },
            );
            schedule_open(PendingOpen {
                ui,
                browser: BrowserHost { id, handle, size },
                settings: shell::share_settings(app),
                request,
            });
        }
        None => (request.completion)(Err(PortalError::Cancelled(
            "no window to open the chooser over".into(),
        ))),
    }
}

/// Brings the chooser open over browser window `browser` forward and gives it the keyboard.
fn raise_open(browser: u64) {
    OPEN.with(|open| {
        for open in open.borrow().iter().filter(|open| open.browser == browser) {
            tracing::debug!("the open floating chooser was asked for again: brought forward");
            open.window.show();
            open.window.focus();
        }
    });
}

pub(super) fn close_with_browser(browser: u64) {
    cancel_preparing(
        browser,
        "the browser window closed before the chooser opened",
    );
    let closing: Vec<Open> = OPEN.with(|open| {
        let (closing, kept) = open
            .borrow_mut()
            .drain(..)
            .partition(|open| open.browser == browser);
        *open.borrow_mut() = kept;
        closing
    });
    for open in closing {
        tracing::debug!("the browser window closed: its floating chooser closes with it");
        open.window.close();
    }
}

fn cancel_pending(pending: PendingOpen, reason: &str) {
    let PendingOpen {
        browser, request, ..
    } = pending;
    waking(request.completion, browser.handle)(Err(PortalError::Cancelled(reason.into())));
}

fn cancel_preparing(browser: u64, reason: &str) {
    let cancelled: Vec<Preparing> = PREPARING.with(|preparing| {
        let (cancelled, kept) = preparing
            .borrow_mut()
            .drain(..)
            .partition(|entry| entry.browser == browser);
        *preparing.borrow_mut() = kept;
        cancelled
    });
    for entry in cancelled {
        entry.task.abort();
        if let Some(pending) = entry.pending.borrow_mut().take() {
            tracing::debug!(
                browser,
                "cancelling in-flight floating chooser placement preparation"
            );
            cancel_pending(pending, reason);
        }
    }
}

fn schedule_open(pending: PendingOpen) {
    schedule_open_into(
        pending,
        |browser_id| super::windowed::handle_of(browser_id).is_some(),
        open,
    );
}

fn schedule_open_into(
    pending: PendingOpen,
    is_browser_alive: impl FnOnce(u64) -> bool + 'static,
    present: impl FnOnce(PendingOpen) + 'static,
) {
    schedule_open_with(
        pending,
        window_geometry::prepare_chooser_placement(),
        is_browser_alive,
        present,
    );
}

fn schedule_open_with<F>(
    pending: PendingOpen,
    prepare: F,
    is_browser_alive: impl FnOnce(u64) -> bool + 'static,
    present: impl FnOnce(PendingOpen) + 'static,
) where
    F: Future<Output = ()> + 'static,
{
    let browser = pending.browser.id;
    cancel_preparing(browser, "replaced by a newer floating chooser request");
    let id = next_preparing_id();
    let slot = Rc::new(RefCell::new(Some(pending)));
    let prep = Preparation {
        browser,
        id,
        slot: Rc::clone(&slot),
    };
    let context = glib::MainContext::default();
    let task = context.spawn_local(async move {
        prepare.await;
        finish_preparing(prep, is_browser_alive, present);
    });
    if slot.borrow().is_some() {
        PREPARING.with(|preparing| {
            preparing.borrow_mut().push(Preparing {
                browser,
                id,
                pending: slot,
                task,
            });
        });
    }
    // `open_requested` runs after `windowed::pump` queried the GLib context; wake it so
    // `GlibLoop` re-queries immediately for this newly attached local task.
    context.wakeup();
}

fn finish_preparing(
    prep: Preparation,
    is_browser_alive: impl FnOnce(u64) -> bool,
    present: impl FnOnce(PendingOpen),
) {
    PREPARING.with(|preparing| {
        preparing
            .borrow_mut()
            .retain(|entry| !(entry.browser == prep.browser && entry.id == prep.id));
    });
    let Some(pending) = prep.slot.borrow_mut().take() else {
        return;
    };
    if !is_browser_alive(prep.browser) {
        tracing::debug!(
            browser = prep.browser,
            "the browser window closed while preparing its floating chooser"
        );
        cancel_pending(
            pending,
            "the browser window closed before the chooser opened",
        );
        return;
    }
    present(pending);
}

fn chooser_poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    super::windowed::pump(app, tx) | shell::poll(app, clock, tx)
}

fn close_chooser(app: &mut App, tx: &mut Tx) {
    remember_size(app);
    crate::chooser::cancel(app, tx);
    folder_views::flush_at_exit(app);
    let chooser = shell::window_id(app);
    super::queues::forget(chooser);
    OPEN.with(|open| open.borrow_mut().retain(|open| open.chooser != chooser));
}

/// The chooser's answer, then a wake-up for the browser, whose inbox holds it.
fn waking(completion: Completion, browser: AppHandle<App>) -> Completion {
    Box::new(move |result| {
        completion(result);
        browser.update_if(shell::settle);
    })
}

fn resolved_chooser_size(
    placement: Option<&rune::WindowPlacement>,
    display: Option<&rune::Display>,
    displays: impl FnOnce() -> Vec<rune::Display>,
    hints: SizeHints,
) -> (f32, f32) {
    let monitor = super::monitor::resolve_floating_monitor(placement, display, displays);
    let (width, height) = chooser_initial_dimensions(monitor, hints);
    #[expect(clippy::cast_precision_loss, reason = "window dimensions fit f32")]
    (width as f32, height as f32)
}

fn build_chooser_window(pending: PendingOpen) -> (u64, u64, WindowSpec<App>) {
    let PendingOpen {
        ui,
        browser,
        settings,
        request,
    } = pending;
    let FloatingRequest {
        request,
        source,
        destination,
        completion,
    } = request;
    let size = browser.size;
    let token = request.token.clone();
    let initial = Location::local(request.initial_directory.clone());
    let mut state = App::new_chooser(
        &ui,
        settings,
        (
            request,
            source,
            Some(destination),
            waking(completion, browser.handle),
        ),
    );
    state.open(initial);
    let chooser = shell::window_id(&state);
    let app = chooser_app(ChooserWindow {
        size,
        visible: true,
        poll: chooser_poll,
        on_close: close_chooser,
    });
    let handle = app.handle();
    let wake = handle.clone();
    state
        .window
        .set_image_cache(std::sync::Arc::new(rune::ImageCache::new(
            std::sync::Arc::new(move || wake.wake()),
        )));
    super::queues::follow(&state, handle.clone());
    let attach = handle.clone();
    let app = app.on_window(move |window: &WindowHandle| {
        chooser_window::attach_window(window, &attach);
    });
    let spec = WindowSpec::from_app(&token, app).state(state);
    (browser.id, chooser, spec)
}

fn open(pending: PendingOpen) {
    let (browser, chooser, spec) = build_chooser_window(pending);
    let window = rune::open_window(spec);
    tracing::debug!("a floating chooser opened");
    OPEN.with(|open| {
        open.borrow_mut().push(Open {
            browser,
            chooser,
            window,
        });
    });
}

#[cfg(test)]
mod tests;
