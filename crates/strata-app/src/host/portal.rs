// SPDX-License-Identifier: MIT

use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use rune::{AppHandle, AppSpec, Cx, El, Tx, WindowHandle, WindowSpec, col};
use strata_core::model::Location;
use strata_kit::fonts::{FAMILIES, FONTS};
use strata_platform::{
    dnd::Dnd,
    foreign_parent::{self, Options, Parent},
    glib_loop::GlibLoop,
};

use super::chooser_window::{self, ChooserWindow};
use crate::{
    App,
    chooser::{
        geometry::{SizeHints, chooser_initial_dimensions, remember_size},
        source::ChooserFileSource,
    },
    folder_views,
    portal::{
        CHOOSER_APPLICATION_ID, ChooserRequest, Completion, PortalError, PortalPresent,
        dbus::PortalService,
        inbox::{PortalEvent, PortalInbox},
    },
    settings::Saved,
    shell,
    startup::UiThread,
};

const IDLE_CHECK_INTERVAL: Duration = Duration::from_secs(10);

thread_local! {
    static GLIB: OnceCell<GlibLoop> = const { OnceCell::new() };
    static WINDOWS: RefCell<HashMap<String, (WindowHandle, AppHandle<App>)>> =
        RefCell::new(HashMap::new());
    static HOOKS: OnceCell<Hooks> = const { OnceCell::new() };
}

/// Ends the daemon, and so the process, from any thread.
pub(crate) type Quit = Box<dyn Fn() + Send>;
/// Runs once before the daemon's loop, with what ends it.
pub(crate) type Started = Box<dyn FnOnce(Quit)>;
/// Each chooser window's app before it opens, with its request's token.
pub(crate) type Opening = Box<dyn Fn(rune::App<App>, &str) -> rune::App<App>>;
/// The token of a chooser window that closed.
pub(crate) type Closed = Box<dyn Fn(&str)>;

#[derive(Default)]
pub(crate) struct Hooks {
    pub(crate) started: Option<Started>,
    pub(crate) chooser: Option<Opening>,
    pub(crate) closed: Option<Closed>,
    /// The daemon runs on while no request is active.
    pub(crate) stays: bool,
}

fn hooks<T>(read: impl FnOnce(&Hooks) -> T) -> Option<T> {
    HOOKS.with(|hooks| hooks.get().map(read))
}

struct Daemon {
    ui: UiThread,
    settings: Saved,
    inbox: PortalInbox,
    service: PortalService,
    system_appearance: Option<crate::theme::SystemAppearance>,
}

impl Daemon {
    fn new(ui: UiThread, settings: Saved, inbox: PortalInbox, service: PortalService) -> Self {
        Self {
            ui,
            settings,
            inbox,
            service,
            system_appearance: None,
        }
    }
}

fn daemon_view(_: &Daemon, _: &mut Cx<Daemon>) -> El {
    col()
}

fn pump_glib() {
    GLIB.with(|glib| {
        if let Some(glib) = glib.get() {
            glib.pump(super::DISPATCH_BUDGET);
        } else {
            let context = glib::MainContext::default();
            let started = Instant::now();
            while context.iteration(false) {
                if started.elapsed() >= super::DISPATCH_BUDGET {
                    break;
                }
            }
        }
    });
}

/// Runs what the service queued: windows to open or cancel, or the end of the daemon.
fn drain(daemon: &mut Daemon, tx: &mut Tx) {
    for event in daemon.inbox.take() {
        match event {
            PortalEvent::Present {
                request,
                monitor_size_hint,
                cancelled,
                completion,
            } => {
                open_chooser_window(
                    daemon,
                    PortalPresent {
                        request: *request,
                        monitor_size_hint,
                        cancelled,
                        completion,
                    },
                );
                if daemon.system_appearance.is_none() {
                    daemon.system_appearance = crate::theme::SystemAppearance::current();
                }
            }
            PortalEvent::Cancel(token) => cancel_chooser_window(&token),
            PortalEvent::Quit => tx.quit(),
        }
    }
}

fn ends_idle(daemon: &Daemon) -> bool {
    let idle = WINDOWS.with(|windows| windows.borrow().is_empty());
    let stays = hooks(|hooks| hooks.stays).unwrap_or(false);
    if !idle || stays {
        return false;
    }
    daemon
        .service
        .requests
        .begin_shutdown_if_idle(Instant::now())
}

fn daemon_poll(daemon: &mut Daemon, _clock: f64, tx: &mut Tx) -> bool {
    pump_glib();
    drain(daemon, tx);
    super::queues::wake_pending();
    if ends_idle(daemon) {
        tx.quit();
        return false;
    }
    tx.wake_after(IDLE_CHECK_INTERVAL);
    false
}

fn chooser_poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    shell::publish(app);
    pump_glib();
    let settled = shell::settle(app, tx);
    let polled = shell::poll(app, clock, tx) | settled;
    super::queues::wake_pending();
    polled
}

fn configure_daemon_settings(settings: Saved) -> Saved {
    settings.set_async_system_appearance();
    settings
}

pub(crate) fn run(ui: UiThread, initial_settings: Saved) -> Result<(), String> {
    run_with(ui, initial_settings, Hooks::default())
}

/// [`run`], with what `hooks` add.
pub(crate) fn run_with(
    ui: UiThread,
    initial_settings: Saved,
    mut hooks: Hooks,
) -> Result<(), String> {
    let initial_settings = configure_daemon_settings(initial_settings);
    std::thread::spawn(strata_fs::services::prune_stale_downloads);
    rune::set_app_id(CHOOSER_APPLICATION_ID);

    let daemon_spec = AppSpec {
        poll: Some(daemon_poll),
        fonts: FONTS,
        families: FAMILIES,
        ..AppSpec::new(
            "Strata File Chooser",
            (1.0, 1.0),
            || unreachable!(),
            daemon_view,
        )
    };
    let daemon_app = rune::App::new(daemon_spec)
        .windowless()
        .keep_running()
        .args(Vec::new())
        // Keeps Rune's display cache live across hotplug/scale changes while no chooser is open.
        .on_displays(|_, _| {})
        .on_quit(|_: &mut Daemon, _: &mut Tx| {
            crate::plugins::shutdown();
            crate::file_providers::shutdown();
            crate::dnd::shutdown();
        })
        .on_display_close(|| {
            crate::plugins::shutdown();
            crate::file_providers::shutdown();
            crate::dnd::shutdown();
        });
    let daemon_handle = daemon_app.handle();
    if let Some(started) = hooks.started.take() {
        let quitting = daemon_handle.clone();
        started(Box::new(move || quitting.quit()));
    }
    HOOKS
        .with(|cell| cell.set(hooks))
        .map_err(|_| "the portal daemon is already running on this thread".to_owned())?;

    let inbox = PortalInbox::default();
    let wake = daemon_handle.clone();
    let callbacks = inbox.callbacks(Rc::new(move || {
        wake.update_if(|daemon, tx| {
            drain(daemon, tx);
            super::queues::wake_pending();
            false
        });
    }));
    let service = PortalService::start(callbacks)?;

    let glib_wake = daemon_handle;
    let glib = GlibLoop::start(glib::MainContext::default(), move || {
        glib_wake.update_if(|daemon, tx| {
            pump_glib();
            drain(daemon, tx);
            super::queues::wake_pending();
            false
        });
    })
    .map_err(|error| format!("unable to start the GLib loop: {error}"))?;
    GLIB.with(|cell| cell.set(glib))
        .map_err(|_| "the GLib loop is already running on this thread".to_owned())?;

    rune::fast_exit(strata_core::storage::writer::flush_at_exit);
    let ran = daemon_app
        .init(move || Daemon::new(ui, initial_settings, inbox, service))
        .try_run();
    crate::dnd::shutdown();
    strata_core::storage::writer::flush_at_exit();
    ran
}

fn cancel_chooser_window(token: &str) {
    let entry = WINDOWS.with(|windows| windows.borrow().get(token).cloned());
    if let Some((_, handle)) = entry {
        handle.update_if(crate::chooser::cancel);
    }
}

/// A chooser window closing, by its close button or after its request finished.
fn close_chooser(app: &mut App, tx: &mut Tx) {
    super::queues::forget(shell::window_id(app));
    remember_size(app);
    crate::chooser::cancel(app, tx);
    folder_views::flush_at_exit(app);
    crate::dnd::detach(app);
    let Some(token) = app.chooser.token() else {
        return;
    };
    WINDOWS.with(|windows| {
        windows.borrow_mut().remove(&token);
    });
    hooks(|hooks| hooks.closed.as_ref().map(|closed| closed(&token)));
}

/// Wayland has no hidden toplevel: Rune (`#2839`) defers `visible: false` creation until `show()`,
/// which would never run `on_window`. X11 still starts hidden so `WM_TRANSIENT_FOR` lands pre-map.
fn starts_visible() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var_os("WAYLAND_SOCKET").is_some_and(|v| !v.is_empty())
}

/// The chooser's own app over `state`, which shows its window once it is parented.
fn chooser_app(request: &ChooserRequest, state_size: (f32, f32), dnd: Dnd<App>) -> rune::App<App> {
    let parent = request
        .parent
        .as_deref()
        .and_then(|raw| Parent::parse(raw).ok())
        .unwrap_or(Parent::None);
    let modal = request.modal;
    let visible = starts_visible();
    let app = super::chooser_window::chooser_app(ChooserWindow {
        size: state_size,
        visible,
        poll: chooser_poll,
        on_close: close_chooser,
    });
    let app = match &parent {
        Parent::Wayland(export) if visible => {
            // Bind loss to this chooser, not a token that a later request can reuse.
            let child = app.handle();
            app.transient_for(rune::TransientParent::wayland_xdg_foreign(export.as_str()))
                .modal(modal)
                .on_transient_parent_lost(move || child.update_if(crate::chooser::cancel))
        }
        _ => app,
    };
    let handle = app.handle();
    app.on_window(move |window: &WindowHandle| {
        chooser_window::attach_window(window, &handle);
        crate::dnd::attach(&dnd, window, &handle);
        if !visible {
            // X11 also needs the dialog type, fallback placement and XWayland modal repair.
            let _ = foreign_parent::apply(window, &handle, &parent, Options::new().modal(modal));
            window.show();
        }
    })
}

fn build_chooser_state(
    ui: &UiThread,
    settings: &mut Saved,
    request: ChooserRequest,
    completion: Completion,
) -> App {
    settings.refresh_from_disk();
    crate::plugins::reload_from_disk(settings.preferences().plugins_enabled);
    App::new_chooser(
        ui,
        settings.share(),
        (request, ChooserFileSource::new(None), None, completion),
    )
}

fn resolved_chooser_size(
    monitor_size_hint: Option<(i32, i32)>,
    displays: impl FnOnce() -> Vec<rune::Display>,
    hints: SizeHints,
) -> (f32, f32) {
    let monitor = super::monitor::resolve_portal_monitor(monitor_size_hint, displays);
    let (width, height) = chooser_initial_dimensions(monitor, hints);
    #[expect(clippy::cast_precision_loss, reason = "window dimensions fit f32")]
    (width as f32, height as f32)
}

fn open_chooser_window(daemon: &mut Daemon, present: PortalPresent) {
    let PortalPresent {
        request,
        monitor_size_hint,
        cancelled,
        completion,
    } = present;
    if cancelled.load(Ordering::SeqCst) {
        completion(Err(PortalError::Cancelled(
            "file chooser request was cancelled".into(),
        )));
        return;
    }
    let token = request.token.clone();
    let previous = WINDOWS.with(|windows| windows.borrow_mut().remove(&token));
    if let Some((old_window, _)) = previous {
        old_window.close();
    }
    // A browser window's floating chooser may have saved another size since the last request.
    daemon.settings.refresh_from_disk();
    let hints = SizeHints {
        saved: daemon.settings.preferences().chooser_size,
        parent: request.parent_size_hint,
    };
    let size = resolved_chooser_size(monitor_size_hint, rune::displays, hints);
    let initial = Location::local(request.initial_directory.clone());
    let dnd = Dnd::<App>::new();
    let app = chooser_app(&request, size, dnd.clone());
    let app = HOOKS.with(
        |cell| match cell.get().and_then(|hooks| hooks.chooser.as_ref()) {
            Some(chooser) => chooser(app, &token),
            None => app,
        },
    );
    let mut state = build_chooser_state(&daemon.ui, &mut daemon.settings, request, completion);
    crate::dnd::bind(&mut state, dnd);
    state.open(initial);
    let handle = app.handle();
    let window_id = shell::window_id(&state);
    super::queues::follow(&state, handle.clone());
    let wake = handle.clone();
    state
        .window
        .set_image_cache(Arc::new(rune::ImageCache::new(Arc::new(move || {
            wake.wake();
        }))));
    let window = rune::open_window(WindowSpec::from_app(&token, app).state(state));
    if cancelled.load(Ordering::SeqCst) {
        super::queues::forget(window_id);
        handle.update_if(crate::chooser::cancel);
        window.close();
        return;
    }
    WINDOWS.with(|windows| {
        windows.borrow_mut().insert(token, (window, handle));
    });
}

#[cfg(test)]
mod tests;
