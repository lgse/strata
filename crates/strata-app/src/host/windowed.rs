// SPDX-License-Identifier: MIT

//! Windowed Rune host with the default GLib context pumped on Rune's UI thread.
//!
//! GLib callbacks wake Rune via `AppHandle::update_if` because under a covered Wayland window
//! `Waker` only requests a withheld redraw and overdue `wake_after` timers run at Rune's
//! 250 ms `TimerFrame` stall interval, whereas `update_if` runs immediately during drain.
//!
//! Refused closes: `App::on_close_request` returns `CloseResponse::Defer` when
//! `shell::close_guard` refuses closing so the window stays open in place.

use std::{
    cell::{Cell, OnceCell},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use rune::{AppHandle, AppSpec, CloseResponse, Tx, WindowHandle, WindowSpec};
use strata_kit::fonts::{FAMILIES, FONTS};
use strata_platform::glib_loop::GlibLoop;

use crate::{
    App, application, commands, folder_views, launch, menus,
    settings::Saved,
    shell::{self, close_guard},
    startup::{APPLICATION_ID, UiThread},
};

#[cfg(test)]
mod tests;

const SIZE: (f32, f32) = (1200.0, 760.0);
/// The longest GLib waits for a frame to show a listing's new rows: a covered window draws none.
const PAINT_HOLD: Duration = Duration::from_millis(100);

/// A browser window's opening size: the last size the user gave one, when usable.
pub(crate) fn opening_size(saved: Option<(i32, i32)>) -> (f32, f32) {
    saved
        .filter(|(width, height)| *width > 0 && *height > 0)
        .map_or(SIZE, |(width, height)| {
            #[expect(clippy::cast_precision_loss, reason = "window dimensions fit f32")]
            (width as f32, height as f32)
        })
}

thread_local! {
    /// The interface thread's GLib context in Rune's loop, from before the first frame.
    static GLIB: OnceCell<GlibLoop> = const { OnceCell::new() };
    /// Until when GLib waits for the frame with a listing's latest rows (`hold_for_paint`); set
    /// until that frame is presented, even once the wait is over.
    static HELD_UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The interface thread, for the windows opened after the first.
    static UI: OnceCell<UiThread> = const { OnceCell::new() };
    /// Remaining readiness deadline for `--rune --plain`, whose navigation runs in first `poll`.
    #[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
    static PENDING_READY: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The open windows' handles by window id, in the order they opened.
static WINDOWS: Mutex<Vec<(u64, AppHandle<App>)>> = Mutex::new(Vec::new());
/// The window with the keyboard, or 0.
static ACTIVE: AtomicU64 = AtomicU64::new(0);

/// `AppSpec` needs a plain function; `App::init` supplies the state, so Rune never calls it.
fn unused() -> App {
    unreachable!("the window's state comes from App::init")
}

pub(super) fn pump(app: &mut App, tx: &mut Tx) -> bool {
    note_window_presented(tx);
    shell::publish(app);
    if !held_for_paint(tx) {
        let mut yielded = false;
        GLIB.with(|glib| {
            if let Some(glib) = glib.get() {
                glib.pump_until(super::DISPATCH_BUDGET, || {
                    yielded = app.take_yield_paint();
                    yielded
                });
            }
        });
        if yielded {
            hold_for_paint(tx);
        }
    }
    let settled = shell::settle(app, tx);
    super::queues::wake_pending();
    let _ = open_asked(app);
    settled
}

/// Keeps GLib from handing over more of a listing before its latest rows are on screen: the
/// frame that draws them polls first, and that poll pumps GLib too.
fn hold_for_paint(tx: &mut Tx) {
    if HELD_UNTIL.get().is_some() {
        // The last frame waited for never came, so the window is covered: just fill the listing.
        return;
    }
    HELD_UNTIL.set(Some(Instant::now() + PAINT_HOLD));
    tx.wake_after(PAINT_HOLD);
    tx.after_presented(|_: &mut App, _, _| {
        HELD_UNTIL.set(None);
        notify();
    });
}

fn held_for_paint(tx: &mut Tx) -> bool {
    let left = HELD_UNTIL
        .get()
        .map(|until| until.saturating_duration_since(Instant::now()))
        .filter(|left| !left.is_zero());
    if let Some(left) = left {
        tx.wake_after(left);
    }
    left.is_some()
}

static WINDOW_PRESENTED_ARMED: AtomicBool = AtomicBool::new(false);

fn note_window_presented(tx: &mut Tx) {
    if WINDOW_PRESENTED_ARMED.swap(true, Ordering::Relaxed) {
        return;
    }
    tx.after_presented(|_: &mut App, outcome, _| {
        if outcome.is_presented() {
            strata_core::metrics::mark_window_presented();
        } else {
            // A discarded frame was never shown: re-arm for the next one.
            WINDOW_PRESENTED_ARMED.store(false, Ordering::Relaxed);
        }
    });
}

fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let pumped = pump(app, tx);
    #[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
    let pumped = pumped | finish_pending_ready(app, tx);
    let polled = shell::poll(app, clock, tx) | pumped;
    super::floating::open_requested(app);
    polled
}

fn notify() {
    let windows = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let active = ACTIVE.load(Ordering::Relaxed);
    let handle = windows
        .iter()
        .find(|(id, _)| *id == active)
        .or_else(|| windows.first());
    if let Some((_, handle)) = handle {
        handle.update_if(pump);
    }
}

/// The browser window `id`'s handle, while it is open.
pub(super) fn handle_of(id: u64) -> Option<AppHandle<App>> {
    let windows = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let open = windows.iter().find(|(open, _)| *open == id);
    open.map(|(_, handle)| handle.clone())
}

/// Registers window `id`'s handle while it is open.
fn opened(id: u64, handle: AppHandle<App>) {
    let mut windows = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    windows.retain(|(open, _)| *open != id);
    windows.push((id, handle));
}

pub(crate) fn is_last_window(id: u64) -> bool {
    let windows = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    windows.iter().all(|(open, _)| *open == id)
}

/// Forgets the window; true when it was the last.
fn closed(id: u64) -> bool {
    let mut windows = WINDOWS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    windows.retain(|(open, _)| *open != id);
    let _ = ACTIVE.compare_exchange(id, 0, Ordering::Relaxed, Ordering::Relaxed);
    windows.is_empty()
}

fn focused(app: &mut App, focused: bool, _: &mut Tx) {
    crate::dnd::window_focus(app, focused);
    let id = shell::window_id(app);
    if focused {
        ACTIVE.store(id, Ordering::Relaxed);
    } else {
        let _ = ACTIVE.compare_exchange(id, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}

fn shut_down_subsystems() {
    crate::plugins::shutdown();
    crate::settings_dialog::shutdown_updates();
    crate::file_providers::shutdown();
    crate::dnd::shutdown();
    crate::clipboard::shutdown();
}

/// What the process holds for all its windows goes with the last.
fn shut_down() {
    shut_down_subsystems();
    let _ = application::release();
}

struct WindowLaunch {
    ui: UiThread,
    settings: Saved,
    initial: launch::Initial,
    activation_token: Option<String>,
    rune_args: Vec<String>,
    #[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
    wait_ready: Option<Duration>,
    #[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
    system_dark: Option<bool>,
}

impl WindowLaunch {
    fn browser(
        ui: UiThread,
        settings: Saved,
        initial: launch::Initial,
        activation_token: Option<String>,
    ) -> Self {
        Self {
            ui,
            settings,
            initial,
            activation_token,
            rune_args: Vec::new(),
            #[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
            wait_ready: None,
            #[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
            system_dark: None,
        }
    }
}

#[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
pub(crate) struct RuneToolLaunch {
    pub(crate) ui: UiThread,
    pub(crate) settings: Saved,
    pub(crate) initial: launch::Initial,
    pub(crate) rune_args: Vec<String>,
    pub(crate) wait_ready: Option<Duration>,
    pub(crate) system_dark: Option<bool>,
}

fn open_asked(app: &App) -> bool {
    let Some(ui) = UI.with(|ui| ui.get().copied()) else {
        return false;
    };
    let asked = application::take_asked();
    if asked.is_empty() {
        return false;
    }
    for application::Asked { opening, token } in asked {
        let settings = shell::share_settings(app);
        let initial = launch::initial_for(opening, &settings);
        let window = window(WindowLaunch::browser(ui, settings, initial, token));
        rune::open_window(WindowSpec::from_app(next_key(), window));
    }
    true
}

/// A key no window of the process has had, for `rune::open_window`.
fn next_key() -> String {
    static KEYS: AtomicU64 = AtomicU64::new(2);
    format!("window-{}", KEYS.fetch_add(1, Ordering::Relaxed))
}

pub(crate) fn run(
    ui: UiThread,
    settings: Saved,
    initial: launch::Initial,
    activation_token: Option<String>,
) -> Result<(), String> {
    run_initial(
        WindowLaunch::browser(ui, settings, initial, activation_token),
        |app| app,
    )
}

#[cfg_attr(
    not(feature = "qa"),
    expect(
        dead_code,
        reason = "only the QA mode's session host extends the window"
    )
)]
pub(crate) fn run_with(
    ui: UiThread,
    settings: Saved,
    initial: launch::Initial,
    extend: impl FnOnce(rune::App<App>) -> rune::App<App>,
) -> Result<(), String> {
    run_initial(WindowLaunch::browser(ui, settings, initial, None), extend)
}

/// Runs Strata through Rune's native headless/tooling CLI without single-instance or portal setup.
#[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
pub(crate) fn run_rune_tool(launch: RuneToolLaunch) -> Result<(), String> {
    let window_launch = WindowLaunch {
        ui: launch.ui,
        settings: launch.settings,
        initial: launch.initial,
        activation_token: None,
        rune_args: launch.rune_args,
        wait_ready: launch.wait_ready,
        system_dark: launch.system_dark,
    };
    let ran = run_initial(window_launch, |app| app);
    teardown_rune_tool();
    ran
}

fn on_rest(app: &mut App, _: &mut Tx) -> bool {
    crate::preview::clear_idle_caches(app);
    false
}

fn on_close_request(app: &mut App, _: &mut Tx) -> CloseResponse {
    let last = is_last_window(shell::window_id(app));
    let Some(refusal) = close_guard::refusal(app, last) else {
        return CloseResponse::Close;
    };
    close_guard::tell(app, refusal);
    tracing::debug!(
        ?refusal,
        window = shell::window_id(app),
        "the window manager's close was refused"
    );
    CloseResponse::Defer
}

fn drain_glib() {
    let context = glib::MainContext::default();
    while context.iteration(false) {}
}

fn rearm_glib() {
    GLIB.with(|glib| {
        if let Some(glib) = glib.get() {
            glib.pump(super::DISPATCH_BUDGET);
        }
    });
}

struct LastWindowCloseHooks<D, O, R, C, S, A> {
    drain: D,
    open: O,
    release: R,
    reclaim: C,
    shut_down_subsystems: S,
    rearm: A,
}

/// Drains pending GLib launch callbacks before tearing down so a forwarded activation or launch
/// accepted just as the last window closes opens its window instead of being dropped.
fn finish_last_window_close_with<D, O, R, C, S, A>(
    mut hooks: LastWindowCloseHooks<D, O, R, C, S, A>,
) -> bool
where
    D: Fn(),
    O: FnMut() -> bool,
    R: FnOnce() -> bool,
    C: FnOnce(),
    S: FnOnce(),
    A: FnOnce(),
{
    (hooks.drain)();
    if application::has_asked() && (hooks.open)() {
        (hooks.rearm)();
        return false;
    }
    let was_claimed = (hooks.release)();
    (hooks.drain)();
    if application::has_asked() && (hooks.open)() {
        if was_claimed {
            (hooks.reclaim)();
        }
        (hooks.rearm)();
        return false;
    }
    (hooks.shut_down_subsystems)();
    true
}

fn finish_last_window_close(app: &App) {
    let _ = finish_last_window_close_with(LastWindowCloseHooks {
        drain: drain_glib,
        open: || open_asked(app),
        release: application::release,
        reclaim: application::reclaim,
        shut_down_subsystems,
        rearm: rearm_glib,
    });
}

/// Saves the size a browser window was resized to, for the next window. A maximized, fullscreen
/// or tiled window's size is the compositor's, so it saves nothing.
fn remember_size(app: &mut App) {
    if let Some(size) = shell::resized_to(app) {
        shell::saved(app).change(|settings| settings.window_size = Some(size));
    }
}

fn detach_window(app: &mut App) -> bool {
    remember_size(app);
    let id = shell::window_id(app);
    super::queues::forget(id);
    super::floating::close_with_browser(id);
    folder_views::flush_at_exit(app);
    crate::dnd::detach(app);
    crate::clipboard::detach(app);
    closed(id)
}

fn close_window(app: &mut App, _: &mut Tx) {
    if detach_window(app) {
        if rune::quitting() {
            shut_down();
        } else {
            finish_last_window_close(app);
        }
    }
}

fn quit_window(app: &mut App, _: &mut Tx) {
    if detach_window(app) {
        shut_down();
    }
}

fn init_window(
    launch: WindowLaunch,
    clip: strata_platform::clipboard::Clipboard<App>,
    dnd: strata_platform::dnd::Dnd<App>,
    registered: AppHandle<App>,
) -> App {
    let mut app = App::new(&launch.ui, launch.settings);
    #[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
    if let Some(dark) = launch.system_dark {
        shell::set_system_dark(&mut app, Some(dark));
    }
    crate::clipboard::bind(&mut app, clip);
    crate::dnd::bind(&mut app, dnd);
    let wake = registered.clone();
    app.window
        .set_image_cache(std::sync::Arc::new(rune::ImageCache::new(
            std::sync::Arc::new(move || wake.wake()),
        )));
    super::queues::follow(&app, registered.clone());
    opened(shell::window_id(&app), registered);
    app.start(launch.initial);
    #[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
    if let Some(budget) = launch.wait_ready {
        wait_for_initial_listing(&mut app, budget);
    }
    app
}

fn window(mut launch: WindowLaunch) -> rune::App<App> {
    let size = opening_size(launch.settings.preferences().window_size);
    let rune_args = std::mem::take(&mut launch.rune_args);
    let activation_token = launch.activation_token.take();
    let clip =
        strata_platform::clipboard::Clipboard::<App>::new().on_change(crate::clipboard::changed);
    let clip_for_init = clip.clone();
    let dnd = strata_platform::dnd::Dnd::<App>::new();
    let dnd_for_init = dnd.clone();
    let app = rune::App::new(AppSpec {
        poll: Some(poll),
        on_key: Some(commands::on_key),
        fonts: FONTS,
        families: FAMILIES,
        ..AppSpec::new("Strata", size, unused, shell::view)
    })
    .compositor(crate::fx::FxCompositor::with_look(|app: &App| &app.look))
    .on_close_request(on_close_request)
    .on_close(close_window)
    .on_quit(quit_window)
    .on_field_menu(menus::open_field_menu)
    .on_modifiers(shell::modifiers)
    .on_focus(focused)
    .on_visibility(shell::window_shown)
    .on_rest(on_rest)
    // Empty for normal browser launches so Rune ignores Strata's CLI; populated by `strata --rune`.
    .args(rune_args)
    // Opaque windows can paint before GPU startup. Keep X11's alpha visual to avoid recreation.
    .window_options(
        super::window_options()
            .transparent(launch.settings.transparency().enabled || !super::wayland_session()),
    );
    let handle = app.handle();
    // A window whose app's handle has the token is created with it.
    if let Some(token) = activation_token.filter(|token| !token.is_empty()) {
        handle.activate(token);
    }
    let registered = handle.clone();
    app.init(move || init_window(launch, clip_for_init, dnd_for_init, registered))
        .on_window(move |window: &WindowHandle| {
            crate::clipboard::attach(&clip, window, &handle);
            crate::dnd::attach(&dnd, window, &handle);
            let bound = window.clone();
            handle.update(move |app, _| shell::bind_window_handle(app, bound));
        })
}

#[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
const READY_POLL_SLICE: Duration = Duration::from_millis(5);

#[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
fn active_column_loaded(app: &App) -> bool {
    app.browser
        .active_depth()
        .and_then(|depth| app.browser.column_snapshot(depth))
        .is_some_and(|snapshot| !snapshot.loading)
}

#[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
fn wait_glib_slice(context: &glib::MainContext, limit: Duration) {
    let timer = glib::timeout_source_new(limit, None, glib::Priority::DEFAULT, || {
        glib::ControlFlow::Break
    });
    timer.attach(Some(context));
    context.iteration(true);
    timer.destroy();
}

#[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
fn wait_for_initial_listing(app: &mut App, budget: Duration) {
    let Some(deadline) = Instant::now().checked_add(budget) else {
        return;
    };
    if app.browser.active_depth().is_none() {
        // `--plain` defers navigation to `start_plain` on frame 0's `settle`; finish in `poll`.
        PENDING_READY.with(|cell| cell.set(Some(deadline)));
        return;
    }
    let context = glib::MainContext::default();
    loop {
        shell::publish(app);
        while context.iteration(false) {
            if active_column_loaded(app) {
                return;
            }
        }
        if active_column_loaded(app) {
            return;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return;
        };
        wait_glib_slice(&context, remaining.min(READY_POLL_SLICE));
    }
}

#[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
fn finish_pending_ready(app: &mut App, tx: &mut Tx) -> bool {
    let Some(deadline) = PENDING_READY.with(|cell| cell.replace(None)) else {
        return false;
    };
    let context = glib::MainContext::default();
    let mut settled = false;
    loop {
        settled |= shell::settle(app, tx);
        if active_column_loaded(app) && !app.has_queued_changes() {
            break;
        }
        let mut dispatched = false;
        while context.iteration(false) {
            dispatched = true;
        }
        if dispatched {
            continue;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            break;
        };
        wait_glib_slice(&context, remaining.min(READY_POLL_SLICE));
    }
    settled | pump(app, tx)
}

#[cfg(any(feature = "rune-tooling", all(feature = "qa", debug_assertions)))]
fn teardown_rune_tool() {
    let ids: Vec<u64> = {
        let mut windows = WINDOWS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        windows.drain(..).map(|(id, _)| id).collect()
    };
    ACTIVE.store(0, Ordering::Relaxed);
    for id in ids {
        super::queues::forget(id);
    }
    PENDING_READY.with(|cell| cell.set(None));
    shut_down();
    strata_core::storage::writer::flush_at_exit();
}

fn run_initial(
    launch: WindowLaunch,
    extend: impl FnOnce(rune::App<App>) -> rune::App<App>,
) -> Result<(), String> {
    let ui = launch.ui;
    rune::set_app_id(APPLICATION_ID);
    UI.with(|cell| cell.set(ui))
        .map_err(|_| "the windows are already running on this thread".to_owned())?;
    super::floating::bind(ui);
    let app = extend(window(launch)).on_display_close(shut_down);
    let glib = GlibLoop::start(glib::MainContext::default(), notify)
        .map_err(|error| format!("unable to start the GLib loop: {error}"))?;
    GLIB.with(|cell| cell.set(glib))
        .map_err(|_| "the GLib loop is already running on this thread".to_owned())?;
    rune::fast_exit(strata_core::storage::writer::flush_at_exit);
    let ran = app.try_run();
    strata_core::storage::writer::flush_at_exit();
    ran
}
