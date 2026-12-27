// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    fs,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use rune::Env;
use strata_core::model::Location;
use strata_platform::glib_loop::GlibLoop;

use super::{
    GLIB, LastWindowCloseHooks, SIZE, WindowLaunch, drain_glib, finish_last_window_close_with,
    opening_size, pump, remember_size, window,
};
use crate::{
    App, application, filter,
    host::offscreen::Offscreen,
    launch, shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process, view},
};

#[test]
fn fresh_normal_launch_does_not_open_portal_offer_popup() {
    in_own_process(
        "host::windowed::tests::fresh_normal_launch_does_not_open_portal_offer_popup",
        &[],
        || {
            let dir = PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap()).join("strata");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("settings.toml"), "check_for_updates = false\n").unwrap();
            let marker = dir.join("portal-opt-in-v1");
            assert!(!marker.exists());

            let ui = UiThread::claim().unwrap();
            let mut rt = window(WindowLaunch::browser(
                ui,
                startup::load_settings(),
                launch::Initial::Plain(None),
                None,
            ))
            .headless_runtime(SIZE, Env::new(true, 1.0));
            assert!(shell::window_active(&rt.state) && !rt.state.browser().is_chooser_mode());

            let _ = rt.frame(0.1);
            let _ = rt.frame(2.5);
            let (ctx, until) = (
                glib::MainContext::default(),
                Instant::now() + Duration::from_millis(200),
            );
            while Instant::now() < until {
                while ctx.iteration(false) {}
                let _ = rt.frame(0.05);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                !shell::modal_open(&rt.state)
                    && view::all(
                        &crate::host::offscreen::snapshot_json(rt.accessibility_json()),
                        &|n| n["role"] == "dialog"
                    )
                    .is_empty()
                    && !marker.exists()
            );
        },
    );
}

#[test]
fn browser_window_remembers_only_an_unarranged_resized_size() {
    in_own_process(
        "host::windowed::tests::browser_window_remembers_only_an_unarranged_resized_size",
        &[],
        || {
            assert_eq!(opening_size(None), SIZE);
            assert_eq!(opening_size(Some((900, 620))), (900.0, 620.0));
            assert_eq!(opening_size(Some((0, 620))), SIZE);

            let ui = UiThread::claim().unwrap();
            let mut host = Offscreen::new(ui, startup::load_settings());
            host.turn();
            for (resized, maximized, kept) in [
                (None, false, None),
                (Some((900.0, 620.0)), true, None),
                (Some((900.0, 620.0)), false, Some((900, 620))),
                (None, false, Some((900, 620))),
            ] {
                if let Some(size) = resized {
                    host.runtime().set_viewport(size, 1.0);
                    host.runtime().set_maximized(maximized);
                }
                strata_core::storage::writer::settle();
                for _ in 0..4 {
                    let mut moved = false;
                    while host.turn() {
                        moved = true;
                    }
                    if !moved {
                        break;
                    }
                }
                host.runtime().update(|app, _| remember_size(app));
                assert_eq!(
                    shell::preferences(host.app()).window_size,
                    kept,
                    "resized={resized:?} maximized={maximized}"
                );
            }
        },
    );
}

#[test]
fn last_window_close_drains_glib_and_opens_queued_launches_before_shutdown() {
    in_own_process(
        "host::windowed::tests::last_window_close_drains_glib_and_opens_queued_launches_before_shutdown",
        &[],
        || {
            let _ui = UiThread::claim().unwrap();
            let _ = application::take_asked();

            // 1. No pending launch: releases bus name and shuts down subsystems.
            let released = Rc::new(Cell::new(false));
            let reclaimed = Rc::new(Cell::new(false));
            let shut = Rc::new(Cell::new(false));
            let rearmed = Rc::new(Cell::new(false));
            let (r, c, s, a) = (
                Rc::clone(&released),
                Rc::clone(&reclaimed),
                Rc::clone(&shut),
                Rc::clone(&rearmed),
            );
            let ended = finish_last_window_close_with(LastWindowCloseHooks {
                drain: drain_glib,
                open: || panic!("unexpected open"),
                release: move || {
                    r.set(true);
                    true
                },
                reclaim: move || c.set(true),
                shut_down_subsystems: move || s.set(true),
                rearm: move || a.set(true),
            });
            assert!(ended && released.get() && !reclaimed.get() && shut.get() && !rearmed.get());

            // 2. Forwarded launch queued via GLib invoke before close opens without releasing or shutting down.
            glib::MainContext::default().invoke(|| {
                application::queue_event(strata_platform::single_instance::Event::Activate(
                    strata_platform::single_instance::Activation::default(),
                ));
            });
            let opened = Rc::new(RefCell::new(Vec::new()));
            let released = Rc::new(Cell::new(false));
            let reclaimed = Rc::new(Cell::new(false));
            let shut = Rc::new(Cell::new(false));
            let rearmed = Rc::new(Cell::new(false));
            let (o, r, c, s, a) = (
                Rc::clone(&opened),
                Rc::clone(&released),
                Rc::clone(&reclaimed),
                Rc::clone(&shut),
                Rc::clone(&rearmed),
            );
            let ended = finish_last_window_close_with(LastWindowCloseHooks {
                drain: drain_glib,
                open: move || {
                    let asked = application::take_asked();
                    let any = !asked.is_empty();
                    o.borrow_mut().extend(asked);
                    any
                },
                release: move || {
                    r.set(true);
                    true
                },
                reclaim: move || c.set(true),
                shut_down_subsystems: move || s.set(true),
                rearm: move || a.set(true),
            });
            assert!(
                !ended
                    && !released.get()
                    && !reclaimed.get()
                    && !shut.get()
                    && rearmed.get()
                    && opened.borrow().len() == 1
                    && opened.borrow()[0].opening == application::Opening::Present
            );

            // 3. Activation arriving on GLib while `release()` runs re-claims when primary was claimed,
            // and skips re-claim when standalone/unclaimed.
            for was_claimed in [true, false] {
                let opened = Rc::new(RefCell::new(Vec::new()));
                let reclaimed = Rc::new(Cell::new(false));
                let shut = Rc::new(Cell::new(false));
                let rearmed = Rc::new(Cell::new(false));
                let (o, c, s, a) = (
                    Rc::clone(&opened),
                    Rc::clone(&reclaimed),
                    Rc::clone(&shut),
                    Rc::clone(&rearmed),
                );
                let ended = finish_last_window_close_with(LastWindowCloseHooks {
                    drain: drain_glib,
                    open: move || {
                        let asked = application::take_asked();
                        let any = !asked.is_empty();
                        o.borrow_mut().extend(asked);
                        any
                    },
                    release: move || {
                        glib::MainContext::default().invoke(|| {
                            application::queue_event(
                                strata_platform::single_instance::Event::Activate(
                                    strata_platform::single_instance::Activation::default(),
                                ),
                            );
                        });
                        was_claimed
                    },
                    reclaim: move || c.set(true),
                    shut_down_subsystems: move || s.set(true),
                    rearm: move || a.set(true),
                });
                assert!(
                    !ended
                        && reclaimed.get() == was_claimed
                        && !shut.get()
                        && rearmed.get()
                        && opened.borrow().len() == 1
                        && opened.borrow()[0].opening == application::Opening::Present
                );
            }
        },
    );
}

#[test]
fn a_large_folders_first_rows_are_drawn_before_the_rest_arrive() {
    in_own_process(
        "host::windowed::tests::a_large_folders_first_rows_are_drawn_before_the_rest_arrive",
        &[],
        || {
            const FILES: usize = 600;
            let folder = tempfile::tempdir().unwrap();
            for i in 0..FILES {
                fs::write(folder.path().join(format!("f{i:04}.txt")), "").unwrap();
            }
            let ui = UiThread::claim().unwrap();
            let mut rt = window(WindowLaunch::browser(
                ui,
                startup::load_settings(),
                launch::Initial::Explicit(Location::local(folder.path())),
                None,
            ))
            .headless_runtime(SIZE, Env::new(true, 1.0));
            let glib = GlibLoop::start(glib::MainContext::default(), || {}).unwrap();
            assert!(GLIB.with(|cell| cell.set(glib)).is_ok());
            let rows = |app: &App| {
                filter::Where::shown(app)
                    .zip(app.browser().active_depth())
                    .map_or(0, |(view, depth)| view.listing_len(app, depth))
            };

            // GLib's own wake applies the first rows, outside a frame.
            let until = Instant::now() + PATIENCE;
            while rows(&rt.state) == 0 {
                assert!(Instant::now() < until, "the folder was never listed");
                rt.update_if(pump);
                std::thread::sleep(Duration::from_millis(1));
            }
            let first = rows(&rt.state);
            assert!(first < FILES, "the listing arrived whole: {first}");

            // The frame that draws them polls first, which must not bring in the rest.
            let _ = rt.frame(0.016);
            assert_eq!(rows(&rt.state), first);

            while rows(&rt.state) < FILES {
                assert!(Instant::now() < until, "the rest never arrived");
                let _ = rt.frame(0.016);
                std::thread::sleep(Duration::from_millis(1));
            }
        },
    );
}
