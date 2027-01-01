// SPDX-License-Identifier: MIT

use std::{
    collections::HashSet,
    ffi::OsStr,
    fs,
    time::{Duration, Instant},
};

use gio::prelude::*;
use glib::variant::ToVariant;
use strata_desktop::settings::{Preferences, TextSize, settings_path};
use strata_kit::theme::{Library, Rgba8};

use super::{
    DEFAULT_TEXT_SCALE, LookContext, SYSTEM_THEME_PAIRS, SystemAppearance, paired_theme_id,
    parse_text_scale_preset, sanitize_text_scale,
    system_appearance::{
        ColorScheme, PortalAvailability, PortalReadError, ReadStep, StartupMode,
        classify_legacy_read, classify_read_one, decode_reply_message, parse_read_reply,
        parse_setting_changed,
    },
};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    host::offscreen::Offscreen,
    launch,
    portal::{ChooserKind, ChooserRequest},
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process},
};

const MODULE: &str = "theme::tests";

pub(super) fn rgb(r: u8, g: u8, b: u8) -> rune::Color {
    Rgba8::rgb(r, g, b).color()
}

pub(super) fn with_isolated_env(
    test_path: &str,
    settings_toml: Option<&str>,
    extra_env: &[(&str, &OsStr)],
    run: impl FnOnce(),
) {
    let empty_schemas = tempfile::tempdir().unwrap();
    let empty = empty_schemas.path().as_os_str();
    let mut env = vec![
        ("GSETTINGS_SCHEMA_DIR", empty),
        ("XDG_DATA_DIRS", empty),
        ("GSETTINGS_BACKEND", OsStr::new("memory")),
    ];
    env.extend_from_slice(extra_env);
    in_own_process(test_path, &env, || {
        if let Some(contents) = settings_toml {
            let p = settings_path();
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, contents).unwrap();
        }
        run();
    });
}

pub(super) fn settle_for(host: &mut Offscreen, duration: Duration) {
    let deadline = Instant::now() + duration;
    while let Some(rem) = deadline.checked_duration_since(Instant::now()) {
        if !host.turn() {
            host.wait(rem.min(Duration::from_millis(10)));
        }
    }
}

pub(super) fn wait_watch_idle(
    host: &mut Offscreen,
    count_of: impl Fn(&Offscreen) -> usize,
    pending_of: impl Fn(&Offscreen) -> bool,
) {
    let mut last = count_of(host);
    let mut quiet = Instant::now();
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        host.turn();
        let count = count_of(host);
        if count != last || pending_of(host) {
            last = count;
            quiet = Instant::now();
        } else if quiet.elapsed() >= Duration::from_millis(120) {
            return;
        }
        host.wait(Duration::from_millis(10));
    }
    panic!("watcher did not settle idle");
}

pub(super) fn pump_glib_until(mut cond: impl FnMut() -> bool) {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + PATIENCE;
    while !cond() {
        assert!(Instant::now() < deadline, "timed out pumping GLib");
        if !ctx.iteration(false) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

pub(super) fn pump_glib_for(duration: Duration) {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        if !ctx.iteration(false) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[track_caller]
fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn resolved_id(h: &Offscreen) -> String {
    shell::themes(h.app())
        .resolved_theme(shell::preferences(h.app()))
        .id
}

fn look_bg(h: &Offscreen, id: &str) -> rune::Color {
    shell::themes(h.app())
        .library()
        .resolve(Some(id))
        .look()
        .kit
        .c
        .bg_base
}

fn chooser_host(ui: UiThread, settings: crate::settings::Saved) -> Offscreen {
    let req = ChooserRequest {
        token: "theme-test".into(),
        title: "Choose".into(),
        accept_label: "Open".into(),
        modal: true,
        parent: None,
        parent_size_hint: None,
        initial_directory: std::env::temp_dir(),
        kind: ChooserKind::Open {
            multiple: false,
            directory: false,
        },
        filters: Vec::new(),
        current_filter: None,
        choices: Vec::new(),
    };
    Offscreen::from_app(
        ui,
        App::new_chooser(
            &ui,
            settings,
            (req, ChooserFileSource::new(None), None, Box::new(|_| {})),
        ),
        (1200.0, 800.0),
    )
}

fn assert_anim(hosts: &mut [&mut Offscreen], want: bool) {
    for h in hosts {
        wait(h, |h| {
            h.app().look.animations == want && h.runtime_ref().reduced_motion == !want
        });
    }
}

#[test]
fn curated_pairs_text_scale_portal_decoding_and_precedence() {
    let ids: HashSet<String> = Library::new(Vec::new())
        .themes()
        .iter()
        .map(|t| t.id.clone())
        .collect();
    for &(dark, light) in SYSTEM_THEME_PAIRS {
        assert!(ids.contains(dark) && ids.contains(light));
        assert_eq!(
            (paired_theme_id(light, true), paired_theme_id(dark, false)),
            (dark, light)
        );
    }
    assert_eq!(paired_theme_id("tokyo-night", false), "tokyo-night");

    for bad in [0.0_f32, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(sanitize_text_scale(bad), DEFAULT_TEXT_SCALE);
    }
    assert_eq!(sanitize_text_scale(1.25), 1.25);
    for (raw, want) in [
        (" 1.5 ", Some(1.5)),
        ("0.1", Some(0.25)),
        ("8.0", Some(5.0)),
        ("0", None),
        ("NaN", None),
        ("bad", None),
    ] {
        assert_eq!(parse_text_scale_preset(raw), want, "{raw:?}");
    }

    // Portal variant decoding (single & nested) + SettingChanged filtering.
    for (raw, want) in [
        (0_u32, ColorScheme::NoPreference),
        (1, ColorScheme::PreferDark),
        (2, ColorScheme::PreferLight),
        (99, ColorScheme::NoPreference),
    ] {
        assert_eq!(
            parse_read_reply(&(raw.to_variant(),).to_variant()),
            Some(want)
        );
        assert_eq!(
            parse_read_reply(&(raw.to_variant().to_variant(),).to_variant()),
            Some(want)
        );
        assert_eq!(
            parse_setting_changed(
                &(
                    "org.freedesktop.appearance",
                    "color-scheme",
                    raw.to_variant()
                )
                    .to_variant()
            ),
            Some(want)
        );
    }
    assert_eq!(
        parse_read_reply(&("prefer-dark".to_variant(),).to_variant()),
        None
    );
    assert_eq!(
        parse_setting_changed(
            &(
                "org.freedesktop.appearance",
                "accent-color",
                1_u32.to_variant()
            )
                .to_variant()
        ),
        None
    );

    // DBus reply classification (ReadOne -> TryLegacyRead -> Read, errors, timeouts).
    let call = |method: &str, serial: u32| {
        let c = gio::DBusMessage::new_method_call(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            method,
        );
        c.set_serial(serial);
        c
    };
    let ro = call("ReadOne", 1);
    let reply = ro.new_method_reply();
    reply.set_body(&(1_u32.to_variant(),).to_variant());
    assert_eq!(
        classify_read_one(decode_reply_message(Ok(reply))),
        ReadStep::Done(Ok(ColorScheme::PreferDark))
    );
    assert_eq!(
        classify_read_one(decode_reply_message(Ok(ro.new_method_error_literal(
            "org.freedesktop.DBus.Error.UnknownMethod",
            ""
        )))),
        ReadStep::TryLegacyRead
    );
    assert_eq!(
        classify_read_one(decode_reply_message(Ok(
            ro.new_method_error_literal("org.freedesktop.DBus.Error.NoReply", "")
        ))),
        ReadStep::Done(Err(PortalReadError::TimedOut))
    );
    assert_eq!(
        classify_read_one(decode_reply_message(Err(glib::Error::new(
            gio::IOErrorEnum::TimedOut,
            ""
        )))),
        ReadStep::Done(Err(PortalReadError::TimedOut))
    );
    let leg = call("Read", 2).new_method_reply();
    leg.set_body(&(2_u32.to_variant().to_variant(),).to_variant());
    assert_eq!(
        classify_legacy_read(decode_reply_message(Ok(leg))),
        Ok(ColorScheme::PreferLight)
    );

    // Precedence: explicit portal > GSettings > portal NoPreference; slow probe never clobbers live signal.
    let st = SystemAppearance::for_test(None, false, PortalAvailability::Probing, None);
    st.set_gnome_dark(true);
    st.set_portal_scheme(ColorScheme::NoPreference);
    assert_eq!(st.prefers_dark(), Some(true));
    st.set_portal_scheme(ColorScheme::PreferLight);
    assert_eq!(st.prefers_dark(), Some(false));
    st.set_gnome_dark(false);
    st.set_portal_scheme(ColorScheme::PreferDark);
    st.apply_probe_result(Some(ColorScheme::PreferLight));
    st.apply_probe_result(None);
    assert!(st.is_available() && st.prefers_dark() == Some(true));
}

#[test]
fn system_mode_portal_live_updates_recovery_fallback_and_startup_modes() {
    with_isolated_env(
        &format!("{MODULE}::system_mode_portal_live_updates_recovery_fallback_and_startup_modes"),
        Some("mode = \"system\"\ntheme = \"onedark-dark\"\n"),
        &[],
        || {
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(
                ui,
                launch::configure_open_settings(startup::load_settings(), false),
            );
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let app_mon = shell::themes(first.app()).system_appearance().clone();
            assert_eq!(
                (app_mon.startup_mode(), app_mon.listener_count()),
                (StartupMode::WaitForInitial, 2)
            );

            let (light_bg, dark_bg) = (
                look_bg(&first, "one-light"),
                look_bg(&first, "onedark-dark"),
            );

            // Probe failure falls back to saved.theme while preserving mode="system" across saves.
            app_mon.apply_probe_result(None);
            for h in [&mut first, &mut second] {
                wait(h, |h| {
                    !shell::themes(h.app()).system_available()
                        && resolved_id(h) == "onedark-dark"
                        && h.app().look.kit.c.bg_base == dark_bg
                });
            }
            let toggled = !shell::preferences(first.app()).folder_peeking;
            first
                .runtime()
                .update(move |a, _| shell::saved(a).change(|s| s.folder_peeking = toggled));
            strata_core::storage::writer::flush_at_exit();
            let saved: Preferences =
                toml::from_str(&fs::read_to_string(settings_path()).unwrap()).unwrap();
            assert_eq!(
                (saved.mode.as_str(), saved.theme.as_str()),
                ("system", "onedark-dark")
            );

            // Late portal SettingChanged recovers live across windows; manual mode ignores it; drop prunes listener.
            for (scheme, want_id, want_bg) in [
                (ColorScheme::PreferLight, "one-light", light_bg),
                (ColorScheme::PreferDark, "onedark-dark", dark_bg),
                (ColorScheme::NoPreference, "one-light", light_bg),
            ] {
                app_mon.set_portal_scheme(scheme);
                for h in [&mut first, &mut second] {
                    wait(h, |h| {
                        shell::themes(h.app()).system_available()
                            && resolved_id(h) == want_id
                            && h.app().look.kit.c.bg_base == want_bg
                    });
                }
            }
            first.runtime().update(|a, tx| {
                shell::saved(a).change(|s| s.mode = "theme".into());
                shell::follow_look_tx(a, tx);
            });
            wait(&mut second, |h| shell::preferences(h.app()).mode == "theme");
            drop(second);
            first.runtime().update(|a, tx| {
                shell::saved(a).change(|s| s.mode = "system".into());
                shell::follow_look_tx(a, tx);
            });
            app_mon.set_portal_scheme(ColorScheme::PreferLight);
            wait(&mut first, |h| resolved_id(h) == "one-light");
            assert_eq!(app_mon.listener_count(), 1);
            drop(app_mon);
            drop(first);
            assert!(SystemAppearance::current().is_none());

            // Chooser and service launches use AsyncOnly and share the process monitor across independent stores.
            let mut c1 = chooser_host(ui, startup::load_settings());
            let mon = shell::themes(c1.app()).system_appearance().clone();
            assert_eq!(mon.startup_mode(), StartupMode::AsyncOnly);
            let mut c2 = chooser_host(ui, startup::load_settings());
            assert!(mon.same_instance(shell::themes(c2.app()).system_appearance()));
            mon.apply_probe_result(Some(ColorScheme::PreferLight));
            for h in [&mut c1, &mut c2] {
                wait(h, |h| resolved_id(h) == "one-light");
            }
            drop(mon);
            drop(c1);
            drop(c2);

            let svc = Offscreen::new(
                ui,
                launch::configure_open_settings(startup::load_settings(), true),
            );
            assert_eq!(
                shell::themes(svc.app()).system_appearance().startup_mode(),
                StartupMode::AsyncOnly
            );
        },
    );
}

#[test]
fn gsettings_fallback_and_desktop_animations_update_open_windows_live() {
    in_own_process(
        &format!("{MODULE}::gsettings_fallback_and_desktop_animations_update_open_windows_live"),
        &[("GSETTINGS_BACKEND", OsStr::new("memory"))],
        || {
            let p = settings_path();
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, "mode = \"system\"\ntheme = \"onedark-dark\"\n").unwrap();

            let gnome = gio::SettingsSchemaSource::default()
                .and_then(|s| s.lookup("org.gnome.desktop.interface", true))
                .map(|schema| {
                    let (hs, ha) = (
                        schema.has_key("color-scheme"),
                        schema.has_key("enable-animations"),
                    );
                    let s = gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None);
                    if hs {
                        s.set_string("color-scheme", "default").unwrap();
                    }
                    if ha {
                        s.set_boolean("enable-animations", false).unwrap();
                    }
                    (s, hs, ha)
                });

            let ui = UiThread::claim().unwrap();
            let mut browser = Offscreen::new(ui, startup::load_settings());
            let mut chooser = chooser_host(ui, shell::share_settings(browser.app()));
            let mon = shell::themes(browser.app()).system_appearance().clone();
            let (light_bg, dark_bg) = (
                look_bg(&browser, "one-light"),
                look_bg(&browser, "onedark-dark"),
            );

            let set_anim = |on: bool| match &gnome {
                Some((s, _, true)) => s.set_boolean("enable-animations", on).unwrap(),
                _ => mon.set_gnome_animations(on),
            };
            if !gnome.as_ref().is_some_and(|g| g.2) {
                mon.set_gnome_animations(false);
            }
            assert_anim(&mut [&mut browser, &mut chooser], false);
            set_anim(true);
            assert_anim(&mut [&mut browser, &mut chooser], true);

            let set_scheme = |dark: bool| match &gnome {
                Some((s, true, _)) => s
                    .set_string(
                        "color-scheme",
                        if dark { "prefer-dark" } else { "prefer-light" },
                    )
                    .unwrap(),
                _ => mon.set_gnome_dark(dark),
            };
            mon.set_portal_scheme(ColorScheme::NoPreference);
            set_scheme(true);
            for h in [&mut browser, &mut chooser] {
                wait(h, |h| {
                    resolved_id(h) == "onedark-dark" && h.app().look.kit.c.bg_base == dark_bg
                });
            }
            mon.set_portal_scheme(ColorScheme::PreferLight);
            for h in [&mut browser, &mut chooser] {
                wait(h, |h| {
                    resolved_id(h) == "one-light" && h.app().look.kit.c.bg_base == light_bg
                });
            }
            mon.set_portal_unavailable();
            for h in [&mut browser, &mut chooser] {
                wait(h, |h| resolved_id(h) == "onedark-dark");
            }
            set_scheme(false);
            for h in [&mut browser, &mut chooser] {
                wait(h, |h| resolved_id(h) == "one-light");
            }

            // saved.reduce_motion beats desktop animations; explicit override beats both.
            browser.runtime().update(|a, tx| {
                shell::saved(a).change(|s| s.reduce_motion = true);
                shell::follow_look_tx(a, tx);
            });
            assert_anim(&mut [&mut browser, &mut chooser], false);
            set_anim(false);
            browser.runtime().update(|a, tx| {
                shell::set_animations_allowed(a, true);
                shell::follow_look_tx(a, tx);
            });
            wait(&mut browser, |h| {
                h.app().look.animations && !h.runtime_ref().reduced_motion
            });
        },
    );
}

#[test]
fn text_scale_env_preset_dark_override_and_reduced_motion_update_live() {
    with_isolated_env(
        &format!("{MODULE}::text_scale_env_preset_dark_override_and_reduced_motion_update_live"),
        Some("mode = \"theme\"\ntheme = \"catppuccin-mocha\"\n"),
        &[("RUNE_TEXT_SCALE", OsStr::new("1.25"))],
        || {
            let ui = UiThread::claim().unwrap();
            let mut browser = Offscreen::new(ui, startup::load_settings());
            let mut chooser = chooser_host(ui, shell::share_settings(browser.app()));

            // RUNE_TEXT_SCALE=1.25 applies on first frame and composes with text_size; returning to 1.0 resets.
            assert_eq!(
                (
                    shell::text_scale(browser.app()),
                    browser.runtime().system_text_scale()
                ),
                (1.25, 1.25)
            );
            let ui_125 = browser.app().look.kit.ty.ui.size;
            assert!(browser.app().look.kit.metrics.button.is_some());
            browser.runtime().set_system_text_scale(1.0);
            wait(&mut browser, |h| {
                shell::text_scale(h.app()) == 1.0 && h.app().look.kit.ty.ui.size < ui_125
            });
            let base_ui = browser.app().look.kit.ty.ui.size;

            chooser.runtime().set_system_text_scale(1.5);
            wait(&mut chooser, |h| {
                shell::text_scale(h.app()) == 1.5 && h.app().look.kit.ty.ui.size > ui_125
            });
            browser.runtime().update(|a, tx| {
                shell::saved(a).change(|s| s.text_size = TextSize::new(16));
                shell::follow_look_tx(a, tx);
            });
            assert!(browser.app().look.kit.ty.ui.size > base_ui);

            // override_system_dark switches paired and unpaired themes live.
            shell::set_system_dark(browser.app_mut(), Some(false));
            assert_eq!(resolved_id(&browser), "catppuccin-latte");
            let unpaired = Preferences {
                mode: "theme".into(),
                theme: "tokyo-night".into(),
                ..Preferences::default()
            };
            assert_eq!(
                shell::themes(browser.app()).resolved_theme(&unpaired).id,
                "classic-light"
            );
            shell::set_system_dark(browser.app_mut(), Some(true));
            assert_eq!(
                (
                    resolved_id(&browser).as_str(),
                    shell::themes(browser.app())
                        .resolved_theme(&unpaired)
                        .id
                        .as_str()
                ),
                ("catppuccin-mocha", "tokyo-night")
            );
            shell::set_system_dark(browser.app_mut(), None);

            // Motion precedence matrix + live portal reduced-motion across windows.
            let mon = shell::themes(browser.app()).system_appearance().clone();
            let tr = shell::transparency(browser.app());
            for (allowed, reduced, gnome_anim, saved_red, ov, want) in [
                (true, false, true, false, None, true),
                (true, true, true, false, None, false),
                (true, false, false, false, None, false),
                (true, false, true, true, None, false),
                (false, true, false, true, Some(true), true),
                (true, false, true, false, Some(false), false),
            ] {
                mon.set_gnome_animations(gnome_anim);
                browser
                    .app_mut()
                    .window
                    .themes_mut()
                    .override_animations(ov);
                let p = Preferences {
                    reduce_motion: saved_red,
                    ..Preferences::default()
                };
                let l = shell::themes(browser.app()).build_look(
                    &p,
                    LookContext {
                        transparency: tr,
                        animations_allowed: allowed,
                        system_reduced_motion: reduced,
                        window_active: true,
                        text_scale: 1.0,
                        preview: None,
                    },
                );
                assert_eq!(l.animations, want);
            }
            mon.set_gnome_animations(true);
            browser
                .app_mut()
                .window
                .themes_mut()
                .override_animations(None);

            for h in [&mut browser, &mut chooser] {
                h.runtime().set_system_reduced_motion(true);
            }
            assert_anim(&mut [&mut browser, &mut chooser], false);
            for h in [&mut browser, &mut chooser] {
                h.runtime().set_system_reduced_motion(false);
            }
            assert_anim(&mut [&mut browser, &mut chooser], true);
        },
    );
}

#[test]
fn theme_tokens_change_with_the_palette_and_yield_to_user_overrides() {
    with_isolated_env(
        &format!("{MODULE}::theme_tokens_change_with_the_palette_and_yield_to_user_overrides"),
        Some("mode = \"theme\"\ntheme = \"tidal\"\n"),
        &[],
        || {
            let ui = UiThread::claim().unwrap();
            let mut host = Offscreen::new(ui, startup::load_settings());
            let look = &host.app().look;
            assert!(
                look.slots.header.card.floats()
                    && look.slots.tabs.card.floats()
                    && look.slots.sidebar.card.floats()
                    && look.slots.pane.card.floats()
                    && look.slots.footer.card.floats()
            );
            assert!(look.slots.sidebar.selected_fill.is_some());

            for id in ["letterpress-light", "noctalia-light", "noctalia"] {
                host.runtime().update(|a, tx| {
                    shell::saved(a).change(|s| s.theme = id.into());
                    shell::follow_look_tx(a, tx);
                });
                let look = &host.app().look;
                assert!(
                    !look.slots.header.card.floats()
                        && !look.slots.tabs.card.floats()
                        && !look.slots.sidebar.card.floats()
                        && look.slots.pane.card.floats()
                        && !look.slots.footer.card.floats(),
                    "{id}"
                );
                assert_eq!(look.slots.tabs.strip_fill, Some(look.kit.c.bg_base));
                assert_eq!(look.slots.pane.card.fill, Some(look.kit.c.bg_deep));
                assert!(look.slots.sidebar.selected_fill.is_none());
                assert!(look.slots.list.heading_fill.is_some_and(|c| c.a > 0.0));
            }

            // User overrides can opt out of the theme layout and still set individual slots.
            let ov_path = super::overrides::overrides_path();
            fs::write(
                &ov_path,
                "layout = \"default\"\nradius.md = 4\ntabs.card.radius = 2\n",
            )
            .unwrap();
            host.runtime().update(|a, tx| {
                assert!(shell::reload_overrides(a));
                shell::follow_look_tx(a, tx);
            });
            assert_eq!(host.app().look.kit.radius.md, 4.0);
            assert_eq!(host.app().look.slots.tabs.card.radius, Some(2.0));
            assert!(!host.app().look.slots.pane.card.floats());
        },
    );
}
