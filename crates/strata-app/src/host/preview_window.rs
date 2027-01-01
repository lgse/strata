// SPDX-License-Identifier: MIT

use std::{
    cell::{OnceCell, RefCell},
    sync::atomic::{AtomicU64, Ordering},
};

use rune::{AppSpec, Tx, WindowHandle, WindowSpec};
use strata_kit::fonts::{FAMILIES, FONTS};

use crate::{
    App, commands, menus,
    preview::window::{
        self, PendingOpen, PreviewWindowHost, RuntimeBinding, WINDOW_MIN_SIZE, WINDOW_SIZE,
    },
    shell,
    startup::UiThread,
};

struct Open {
    browser: u64,
    preview: u64,
    window: WindowHandle,
}

thread_local! {
    static UI: OnceCell<UiThread> = const { OnceCell::new() };
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn bind(ui: UiThread) {
    UI.with(|cell| {
        let _ = cell.set(ui);
    });
}

fn next_key() -> String {
    static KEYS: AtomicU64 = AtomicU64::new(1);
    format!("preview-{}", KEYS.fetch_add(1, Ordering::Relaxed))
}

/// Opens, focuses, or closes the preview window requested by browser `app`.
pub(crate) fn sync(app: &mut App) {
    let browser_id = shell::window_id(app);
    if window::take_close_request(browser_id) {
        close_open_entries(browser_id);
    }
    if let Some(pending) = window::take_pending_open(browser_id)
        && let Some(ui) = UI.with(|cell| cell.get().copied())
    {
        open(ui, pending);
    }
    if window::take_focus_request(browser_id) {
        raise_open(browser_id);
    }
}

fn raise_open(browser: u64) {
    OPEN.with(|open| {
        for entry in open
            .borrow()
            .iter()
            .filter(|entry| entry.browser == browser)
        {
            entry.window.show();
            entry.window.focus();
        }
    });
}

fn close_open_entries(browser: u64) {
    let closing: Vec<Open> = OPEN.with(|open| {
        let (closing, kept) = open
            .borrow_mut()
            .drain(..)
            .partition(|entry| entry.browser == browser);
        *open.borrow_mut() = kept;
        closing
    });
    for entry in closing {
        entry.window.close();
    }
}

pub(super) fn close_with_browser(browser: u64) {
    window::forget_browser(browser);
    close_open_entries(browser);
}

fn preview_poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    super::windowed::pump(app, tx) | shell::poll(app, clock, tx)
}

fn on_rest(app: &mut App, _: &mut Tx) -> bool {
    crate::preview::clear_idle_caches(app);
    false
}

fn on_close(app: &mut App, _: &mut Tx) {
    window::on_closed(app);
    let preview_id = shell::window_id(app);
    super::queues::forget(preview_id);
    OPEN.with(|open| {
        open.borrow_mut()
            .retain(|entry| entry.preview != preview_id)
    });
}

const OPENING_TITLE: &str = "Strata";

fn build_rune_app(focus_on_open: bool) -> rune::App<App> {
    let app = rune::App::new(AppSpec {
        poll: Some(preview_poll),
        on_key: Some(commands::on_key),
        fonts: FONTS,
        families: FAMILIES,
        ..AppSpec::new(OPENING_TITLE, WINDOW_SIZE, || unreachable!(), shell::view)
    })
    .compositor(crate::fx::FxCompositor::with_look(|app: &App| &app.look))
    .window_options(
        super::window_options()
            .resizable(true)
            .min_size(WINDOW_MIN_SIZE),
    )
    .on_field_menu(menus::open_field_menu)
    .on_modifiers(shell::modifiers)
    .on_visibility(shell::window_shown)
    .on_rest(on_rest)
    .on_close(on_close)
    .on_quit(on_close);
    if focus_on_open {
        app
    } else {
        app.open_inactive()
    }
}

fn open(ui: UiThread, pending: PendingOpen) {
    let PendingOpen {
        generation,
        browser_id,
        browser_key,
        browser_later,
        browser_window,
        settings,
        focus_on_open,
        initial,
        link,
    } = pending;
    let host = PreviewWindowHost {
        generation,
        browser_id,
        browser_key,
        browser_later,
        browser_window,
        link: link.clone(),
        source_depth: None,
        source_listing: None,
        source_cursor: None,
    };
    let mut state = App::new_preview_window(&ui, settings, host, focus_on_open);
    window::init_app(&mut state, initial);
    let preview_id = shell::window_id(&state);
    let preview_later = shell::window_later(&state);
    let key = next_key();

    let rune_app = build_rune_app(focus_on_open);
    let handle = rune_app.handle();
    let wake = handle.clone();
    state
        .window
        .set_image_cache(std::sync::Arc::new(rune::ImageCache::new(
            std::sync::Arc::new(move || wake.wake()),
        )));
    super::queues::follow(&state, handle.clone());

    let attach_handle = handle.clone();
    let attach_link = link.clone();
    let attach_key = key.clone();
    let rune_app = rune_app.on_window(move |win: &WindowHandle| {
        let bound = win.clone();
        attach_handle.update(move |app, _| shell::bind_window_handle(app, bound));
        window::bind_window_handle(&attach_link, generation, win.clone(), attach_key.clone());
    });

    let win = rune::open_window(WindowSpec::from_app(&key, rune_app).state(state));
    close_open_entries(browser_id);
    window::attach_runtime(
        &link,
        RuntimeBinding {
            generation,
            later: preview_later,
            handle: Some(handle),
            window: Some(win.clone()),
            key: Some(key),
        },
    );
    OPEN.with(|open| {
        open.borrow_mut().push(Open {
            browser: browser_id,
            preview: preview_id,
            window: win,
        });
    });
}
