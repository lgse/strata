// SPDX-License-Identifier: MIT

use std::{collections::HashSet, ffi::OsStr, fs};

use gio::prelude::*;
use glib::variant::ToVariant;
use strata_desktop::settings::{Preferences, TextSize, settings_path};
use strata_kit::theme::Library;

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

fn resolved_id(host: &Offscreen) -> String {
    let app = host.app();
    shell::themes(app)
        .resolved_theme(shell::preferences(app))
        .id
}

fn look_bg_of(host: &Offscreen, theme_id: &str) -> rune::Color {
    let app = host.app();
    shell::themes(app)
        .library()
        .resolve(Some(theme_id))
        .look()
        .kit
        .c
        .bg_base
}

#[test]
fn curated_system_theme_pairs_resolve_in_both_directions() {
    let library = Library::new(Vec::new());
    let ids: HashSet<&str> = library
        .themes()
        .iter()
        .map(|theme| theme.id.as_str())
        .collect();
    for &(dark, light) in SYSTEM_THEME_PAIRS {
        assert!(ids.contains(dark), "missing dark theme {dark}");
        assert!(ids.contains(light), "missing light theme {light}");
        assert_eq!(paired_theme_id(dark, true), dark);
        assert_eq!(paired_theme_id(light, true), dark);
        assert_eq!(paired_theme_id(dark, false), light);
        assert_eq!(paired_theme_id(light, false), light);
    }
    assert_eq!(paired_theme_id("tokyo-night", true), "tokyo-night");
    assert_eq!(paired_theme_id("tokyo-night", false), "tokyo-night");
    assert_eq!(paired_theme_id("custom-palette", true), "custom-palette");
    assert_eq!(paired_theme_id("custom-palette", false), "custom-palette");
}

#[test]
fn portal_variant_decoding_handles_read_one_legacy_read_and_signals() {
    let cases = [
        (0_u32, ColorScheme::NoPreference),
        (1_u32, ColorScheme::PreferDark),
        (2_u32, ColorScheme::PreferLight),
        (99_u32, ColorScheme::NoPreference),
    ];
    for (raw, expected) in cases {
        let read_one = (raw.to_variant(),).to_variant();
        assert_eq!(
            parse_read_reply(&read_one),
            Some(expected),
            "ReadOne({raw})"
        );

        let legacy_read = (raw.to_variant().to_variant(),).to_variant();
        assert_eq!(
            parse_read_reply(&legacy_read),
            Some(expected),
            "Read({raw})"
        );

        let signal = (
            "org.freedesktop.appearance",
            "color-scheme",
            raw.to_variant(),
        )
            .to_variant();
        assert_eq!(
            parse_setting_changed(&signal),
            Some(expected),
            "SettingChanged({raw})"
        );

        let double_signal = (
            "org.freedesktop.appearance",
            "color-scheme",
            raw.to_variant().to_variant(),
        )
            .to_variant();
        assert_eq!(
            parse_setting_changed(&double_signal),
            Some(expected),
            "SettingChanged double-boxed({raw})"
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
    assert_eq!(
        parse_setting_changed(
            &(
                "org.gnome.desktop.interface",
                "color-scheme",
                1_u32.to_variant()
            )
                .to_variant()
        ),
        None
    );
    assert_eq!(
        parse_setting_changed(
            &(
                "org.freedesktop.appearance",
                "color-scheme",
                "dark".to_variant()
            )
                .to_variant()
        ),
        None
    );
}

#[test]
fn portal_preference_precedence_and_gsettings_fallback_order() {
    // Without GSettings, probing keeps system mode available without forcing a polarity yet.
    let no_gnome = SystemAppearance::for_test(None, false, PortalAvailability::Probing, None);
    assert!(no_gnome.is_available());
    assert_eq!(no_gnome.prefers_dark(), None);

    no_gnome.set_portal_scheme(ColorScheme::PreferDark);
    assert!(no_gnome.is_available());
    assert_eq!(no_gnome.prefers_dark(), Some(true));

    no_gnome.set_portal_scheme(ColorScheme::PreferLight);
    assert_eq!(no_gnome.prefers_dark(), Some(false));

    // Portal NoPreference with no GSettings resolves to light (matching GNOME Default / XDG spec).
    no_gnome.set_portal_scheme(ColorScheme::NoPreference);
    assert_eq!(no_gnome.prefers_dark(), Some(false));

    // When both portal and GSettings are unavailable, no polarity is forced.
    no_gnome.set_portal_unavailable();
    assert!(!no_gnome.is_available());
    assert_eq!(no_gnome.prefers_dark(), None);

    // Portal NoPreference defers to live GSettings polarity.
    no_gnome.set_gnome_dark(true);
    no_gnome.set_portal_scheme(ColorScheme::NoPreference);
    assert_eq!(no_gnome.prefers_dark(), Some(true));
    no_gnome.set_gnome_dark(false);
    assert_eq!(no_gnome.prefers_dark(), Some(false));

    // Explicit portal PreferDark/PreferLight always overrides GSettings.
    no_gnome.set_gnome_dark(true);
    no_gnome.set_portal_scheme(ColorScheme::PreferLight);
    assert_eq!(no_gnome.prefers_dark(), Some(false));
    no_gnome.set_gnome_dark(false);
    no_gnome.set_portal_scheme(ColorScheme::PreferDark);
    assert_eq!(no_gnome.prefers_dark(), Some(true));

    // A slow async probe never overwrites a SettingChanged signal that already arrived.
    no_gnome.apply_probe_result(Some(ColorScheme::PreferLight));
    assert_eq!(no_gnome.prefers_dark(), Some(true));
    no_gnome.apply_probe_result(None);
    assert!(no_gnome.is_available());
    assert_eq!(no_gnome.prefers_dark(), Some(true));

    // While still probing, an async probe result applies normally.
    let probing = SystemAppearance::for_test(None, false, PortalAvailability::Probing, None);
    probing.apply_probe_result(Some(ColorScheme::PreferDark));
    assert_eq!(probing.prefers_dark(), Some(true));

    let failed_probe = SystemAppearance::for_test(None, false, PortalAvailability::Probing, None);
    failed_probe.apply_probe_result(None);
    assert!(!failed_probe.is_available());
    assert_eq!(failed_probe.prefers_dark(), None);
}

#[test]
fn missing_gnome_schema_preserves_saved_system_mode_and_follows_portal_live() {
    with_empty_gnome_schemas(
        "missing_gnome_schema_preserves_saved_system_mode_and_follows_portal_live",
        "mode = \"system\"\ntheme = \"onedark-dark\"\n",
        || {
            let path = settings_path();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());

            assert!(
                !shell::themes(host.app())
                    .system_appearance()
                    .has_gnome_settings(),
                "test environment must have no GNOME schema"
            );
            assert_eq!(shell::preferences(host.app()).mode, "system");
            assert_eq!(resolved_id(&host), "onedark-dark");

            let appearance = shell::themes(host.app()).system_appearance().clone();
            let light_bg = look_bg_of(&host, "one-light");
            let dark_bg = look_bg_of(&host, "onedark-dark");

            appearance.set_portal_scheme(ColorScheme::PreferLight);
            assert!(host.run_until(PATIENCE, |h| {
                resolved_id(h) == "one-light" && h.app().look.kit.c.bg_base == light_bg
            }));

            appearance.set_portal_scheme(ColorScheme::PreferDark);
            assert!(host.run_until(PATIENCE, |h| {
                resolved_id(h) == "onedark-dark" && h.app().look.kit.c.bg_base == dark_bg
            }));

            appearance.set_portal_scheme(ColorScheme::NoPreference);
            assert!(host.run_until(PATIENCE, |h| {
                resolved_id(h) == "one-light" && h.app().look.kit.c.bg_base == light_bg
            }));

            // Losing the portal hides the toggle and falls back to saved.theme,
            // without rewriting saved mode = "system".
            appearance.set_portal_unavailable();
            assert!(host.run_until(PATIENCE, |h| {
                !shell::themes(h.app()).system_available()
                    && resolved_id(h) == "onedark-dark"
                    && h.app().look.kit.c.bg_base == dark_bg
            }));
            assert_eq!(shell::preferences(host.app()).mode, "system");

            // Saving an unrelated setting must preserve mode = "system" in settings.toml.
            let toggled = !shell::preferences(host.app()).folder_peeking;
            host.runtime()
                .update(move |app, _| shell::saved(app).change(|s| s.folder_peeking = toggled));
            strata_core::storage::writer::flush_at_exit();
            let saved_text = fs::read_to_string(&path).expect("read settings.toml");
            let saved: Preferences = toml::from_str(&saved_text).expect("parse settings.toml");
            assert_eq!(saved.mode, "system");
            assert_eq!(saved.theme, "onedark-dark");
            assert_eq!(saved.folder_peeking, toggled);
        },
    );
}

#[test]
fn system_appearance_changes_propagate_across_open_windows_and_prune_closed_windows() {
    with_empty_gnome_schemas(
        "system_appearance_changes_propagate_across_open_windows_and_prune_closed_windows",
        "mode = \"system\"\ntheme = \"catppuccin-mocha\"\n",
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            let appearance = shell::themes(first.app()).system_appearance().clone();
            assert_eq!(appearance.listener_count(), 2);

            let light_bg = look_bg_of(&first, "catppuccin-latte");
            let dark_bg = look_bg_of(&first, "catppuccin-mocha");

            appearance.set_portal_scheme(ColorScheme::PreferLight);
            for host in [&mut first, &mut second] {
                assert!(host.run_until(PATIENCE, |h| {
                    resolved_id(h) == "catppuccin-latte" && h.app().look.kit.c.bg_base == light_bg
                }));
            }

            appearance.set_portal_scheme(ColorScheme::PreferDark);
            for host in [&mut first, &mut second] {
                assert!(host.run_until(PATIENCE, |h| {
                    resolved_id(h) == "catppuccin-mocha" && h.app().look.kit.c.bg_base == dark_bg
                }));
            }

            // Manual theme mode ignores system appearance transitions.
            first.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.mode = "theme".to_owned());
                shell::follow_look_tx(app, tx);
            });
            assert!(second.run_until(PATIENCE, |h| shell::preferences(h.app()).mode == "theme"));
            appearance.set_portal_scheme(ColorScheme::PreferLight);
            first.turn();
            second.turn();
            assert_eq!(first.app().look.kit.c.bg_base, dark_bg);
            assert_eq!(second.app().look.kit.c.bg_base, dark_bg);

            // Switch back to system mode (adopting current PreferLight), close second window,
            // then verify first still updates live to PreferDark.
            first.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.mode = "system".to_owned());
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(resolved_id(&first), "catppuccin-latte");
            assert_eq!(first.app().look.kit.c.bg_base, light_bg);
            drop(second);
            appearance.set_portal_scheme(ColorScheme::PreferDark);
            assert!(first.run_until(PATIENCE, |h| {
                resolved_id(h) == "catppuccin-mocha" && h.app().look.kit.c.bg_base == dark_bg
            }));
            assert_eq!(appearance.listener_count(), 1);
        },
    );
}

#[test]
fn gsettings_fallback_updates_open_windows_live_when_portal_defers_or_is_unavailable() {
    in_own_process(
        &format!(
            "{MODULE}::gsettings_fallback_updates_open_windows_live_when_portal_defers_or_is_unavailable"
        ),
        &[("GSETTINGS_BACKEND", OsStr::new("memory"))],
        || {
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            fs::write(&path, "mode = \"system\"\ntheme = \"onedark-dark\"\n")
                .expect("write system mode settings");

            let gnome = gio::SettingsSchemaSource::default()
                .and_then(|source| source.lookup("org.gnome.desktop.interface", true))
                .filter(|schema| schema.has_key("color-scheme"))
                .map(|schema| {
                    gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None)
                });
            if let Some(settings) = &gnome {
                settings
                    .set_string("color-scheme", "default")
                    .expect("set initial GNOME day scheme");
            }

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, settings);
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let appearance = shell::themes(first.app()).system_appearance().clone();
            let light_bg = look_bg_of(&first, "one-light");
            let dark_bg = look_bg_of(&first, "onedark-dark");

            if let Some(gnome) = gnome {
                assert!(shell::themes(first.app()).system_available());
                assert_eq!(resolved_id(&first), "one-light");
                assert_eq!(resolved_id(&second), "one-light");

                // Portal NoPreference keeps GSettings live across both windows.
                appearance.set_portal_scheme(ColorScheme::NoPreference);
                gnome
                    .set_string("color-scheme", "prefer-dark")
                    .expect("set GNOME night scheme");
                for host in [&mut first, &mut second] {
                    assert!(
                        host.run_until(PATIENCE, |h| {
                            resolved_id(h) == "onedark-dark"
                                && h.app().look.kit.c.bg_base == dark_bg
                        }),
                        "GSettings prefer-dark propagates while portal reports NoPreference"
                    );
                }

                // Portal PreferLight overrides GSettings prefer-dark.
                appearance.set_portal_scheme(ColorScheme::PreferLight);
                for host in [&mut first, &mut second] {
                    assert!(
                        host.run_until(PATIENCE, |h| {
                            resolved_id(h) == "one-light" && h.app().look.kit.c.bg_base == light_bg
                        }),
                        "portal PreferLight overrides GSettings prefer-dark"
                    );
                }

                // Unavailable portal falls back to GSettings without clearing system mode.
                appearance.set_portal_unavailable();
                assert!(shell::themes(first.app()).system_available());
                for host in [&mut first, &mut second] {
                    assert!(
                        host.run_until(PATIENCE, |h| {
                            resolved_id(h) == "onedark-dark"
                                && h.app().look.kit.c.bg_base == dark_bg
                        }),
                        "unavailable portal falls back to GSettings prefer-dark"
                    );
                }

                gnome
                    .set_string("color-scheme", "prefer-light")
                    .expect("set GNOME day scheme");
                for host in [&mut first, &mut second] {
                    assert!(
                        host.run_until(PATIENCE, |h| {
                            resolved_id(h) == "one-light" && h.app().look.kit.c.bg_base == light_bg
                        }),
                        "GSettings prefer-light propagates live after portal is unavailable"
                    );
                }
                assert_eq!(shell::preferences(first.app()).mode, "system");
            } else {
                // Minimal environment without GNOME schemas: exercise the fallback transition via
                // direct state updates so the test stays meaningful everywhere.
                appearance.set_portal_scheme(ColorScheme::NoPreference);
                appearance.set_gnome_dark(true);
                for host in [&mut first, &mut second] {
                    assert!(host.run_until(PATIENCE, |h| {
                        resolved_id(h) == "onedark-dark" && h.app().look.kit.c.bg_base == dark_bg
                    }));
                }
                appearance.set_gnome_dark(false);
                for host in [&mut first, &mut second] {
                    assert!(host.run_until(PATIENCE, |h| {
                        resolved_id(h) == "one-light" && h.app().look.kit.c.bg_base == light_bg
                    }));
                }
            }
        },
    );
}

fn with_empty_gnome_schemas(test_name: &str, settings_toml: &str, run: impl FnOnce()) {
    let empty_schemas = tempfile::tempdir().expect("empty schema dir");
    let empty = empty_schemas.path().as_os_str();
    in_own_process(
        &format!("{MODULE}::{test_name}"),
        &[
            ("GSETTINGS_SCHEMA_DIR", empty),
            ("XDG_DATA_DIRS", empty),
            ("GSETTINGS_BACKEND", OsStr::new("memory")),
        ],
        || {
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            fs::write(&path, settings_toml).expect("write settings");
            run();
        },
    );
}

#[test]
fn portal_read_classification_short_circuits_timeouts_and_unavailable_services() {
    let read_one_dark = Some((1_u32.to_variant(),).to_variant());
    assert_eq!(
        classify_read_one(Ok(read_one_dark)),
        ReadStep::Done(Ok(ColorScheme::PreferDark))
    );
    assert_eq!(
        classify_read_one(Ok(None)),
        ReadStep::Done(Err(PortalReadError::Unavailable))
    );

    let io_timeout = glib::Error::new(gio::IOErrorEnum::TimedOut, "timed out");
    assert_eq!(
        classify_read_one(Err(io_timeout)),
        ReadStep::Done(Err(PortalReadError::TimedOut))
    );

    let remote_no_reply =
        gio::DBusError::new_for_dbus_error("org.freedesktop.DBus.Error.NoReply", "no reply");
    assert_eq!(
        classify_read_one(Err(remote_no_reply)),
        ReadStep::Done(Err(PortalReadError::TimedOut))
    );

    let service_unknown = gio::DBusError::new_for_dbus_error(
        "org.freedesktop.DBus.Error.ServiceUnknown",
        "no portal",
    );
    assert_eq!(
        classify_read_one(Err(service_unknown)),
        ReadStep::Done(Err(PortalReadError::Unavailable))
    );

    let unknown_method = gio::DBusError::new_for_dbus_error(
        "org.freedesktop.DBus.Error.UnknownMethod",
        "legacy portal without ReadOne",
    );
    assert_eq!(
        classify_read_one(Err(unknown_method)),
        ReadStep::TryLegacyRead
    );

    let legacy_light = Some((2_u32.to_variant().to_variant(),).to_variant());
    assert_eq!(
        classify_legacy_read(Ok(legacy_light)),
        Ok(ColorScheme::PreferLight)
    );
    assert_eq!(
        classify_legacy_read(Err(glib::Error::new(gio::IOErrorEnum::TimedOut, "hung"))),
        Err(PortalReadError::TimedOut)
    );
    assert_eq!(
        classify_legacy_read(Err(gio::DBusError::new_for_dbus_error(
            "org.freedesktop.DBus.Error.Failed",
            "missing key",
        ))),
        Err(PortalReadError::Unavailable)
    );
}

fn portal_settings_call(method: &str, serial: u32) -> gio::DBusMessage {
    let call = gio::DBusMessage::new_method_call(
        Some("org.freedesktop.portal.Desktop"),
        "/org/freedesktop/portal/desktop",
        Some("org.freedesktop.portal.Settings"),
        method,
    );
    call.set_serial(serial);
    call
}

#[test]
fn decode_reply_message_decodes_method_returns_and_dbus_errors_without_panicking() {
    let read_one_call = portal_settings_call("ReadOne", 1);

    let read_one_reply = read_one_call.new_method_reply();
    read_one_reply.set_body(&(1_u32.to_variant(),).to_variant());
    assert_eq!(
        classify_read_one(decode_reply_message(Ok(read_one_reply))),
        ReadStep::Done(Ok(ColorScheme::PreferDark))
    );

    let service_unknown = read_one_call.new_method_error_literal(
        "org.freedesktop.DBus.Error.ServiceUnknown",
        "The name org.freedesktop.portal.Desktop was not provided by any .service files",
    );
    let err = decode_reply_message(Ok(service_unknown)).expect_err("ServiceUnknown is an error");
    assert_eq!(
        gio::DBusError::remote_error(&err).as_deref(),
        Some("org.freedesktop.DBus.Error.ServiceUnknown")
    );
    assert_eq!(
        classify_read_one(Err(err)),
        ReadStep::Done(Err(PortalReadError::Unavailable))
    );

    let unknown_method = read_one_call.new_method_error_literal(
        "org.freedesktop.DBus.Error.UnknownMethod",
        "No such method 'ReadOne'",
    );
    assert_eq!(
        classify_read_one(decode_reply_message(Ok(unknown_method))),
        ReadStep::TryLegacyRead
    );

    let legacy_reply = portal_settings_call("Read", 2).new_method_reply();
    legacy_reply.set_body(&(2_u32.to_variant().to_variant(),).to_variant());
    assert_eq!(
        classify_legacy_read(decode_reply_message(Ok(legacy_reply))),
        Ok(ColorScheme::PreferLight)
    );

    let no_reply = read_one_call.new_method_error_literal(
        "org.freedesktop.DBus.Error.NoReply",
        "Did not receive a reply",
    );
    assert_eq!(
        classify_read_one(decode_reply_message(Ok(no_reply))),
        ReadStep::Done(Err(PortalReadError::TimedOut))
    );

    let malformed_error = gio::DBusMessage::new();
    malformed_error.set_message_type(gio::DBusMessageType::Error);
    let malformed =
        decode_reply_message(Ok(malformed_error)).expect_err("unnamed error must decode as Err");
    assert_eq!(
        classify_legacy_read(Err(malformed)),
        Err(PortalReadError::Unavailable)
    );

    let io_timeout = glib::Error::new(gio::IOErrorEnum::TimedOut, "timed out");
    assert_eq!(
        classify_read_one(decode_reply_message(Err(io_timeout))),
        ReadStep::Done(Err(PortalReadError::TimedOut))
    );
}

#[test]
fn portal_recovers_live_when_setting_changed_arrives_after_unavailable() {
    with_empty_gnome_schemas(
        "portal_recovers_live_when_setting_changed_arrives_after_unavailable",
        "mode = \"system\"\ntheme = \"onedark-dark\"\n",
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            let appearance = shell::themes(host.app()).system_appearance().clone();
            assert_eq!(appearance.startup_mode(), StartupMode::WaitForInitial);

            let dark_bg = look_bg_of(&host, "onedark-dark");
            let light_bg = look_bg_of(&host, "one-light");

            // Initial probe fails (portal not started yet): falls back to saved.theme.
            appearance.apply_probe_result(None);
            assert!(host.run_until(PATIENCE, |h| {
                !shell::themes(h.app()).system_available()
                    && resolved_id(h) == "onedark-dark"
                    && h.app().look.kit.c.bg_base == dark_bg
            }));
            assert_eq!(appearance.prefers_dark(), None);

            // Portal starts later and emits SettingChanged: recovers live without restarting.
            appearance.set_portal_scheme(ColorScheme::PreferLight);
            assert!(host.run_until(PATIENCE, |h| {
                shell::themes(h.app()).system_available()
                    && resolved_id(h) == "one-light"
                    && h.app().look.kit.c.bg_base == light_bg
            }));
            assert_eq!(appearance.prefers_dark(), Some(false));
        },
    );
}

#[test]
fn non_system_startup_uses_async_only_and_shares_monitor_across_independent_stores() {
    with_empty_gnome_schemas(
        "non_system_startup_uses_async_only_and_shares_monitor_across_independent_stores",
        "mode = \"theme\"\ntheme = \"onedark-dark\"\n",
        || {
            // Standalone test fixtures stay isolated from the process-wide shared monitor.
            let isolated =
                SystemAppearance::for_test(None, false, PortalAvailability::Probing, None);
            assert!(SystemAppearance::current().is_none());

            let ui = UiThread::claim().expect("the UI thread");
            let first = Offscreen::new(ui, startup::load_settings());
            let first_appearance = shell::themes(first.app()).system_appearance().clone();
            assert_eq!(first_appearance.startup_mode(), StartupMode::AsyncOnly);
            assert!(!first_appearance.same_instance(&isolated));

            // A second independent Saved store (as opened by sibling portal choosers) reuses it.
            let second = Offscreen::new(ui, startup::load_settings());
            let second_appearance = shell::themes(second.app()).system_appearance().clone();
            assert!(first_appearance.same_instance(&second_appearance));
            assert_eq!(first_appearance.listener_count(), 2);

            // Dropping every strong holder releases the thread-local weak handle cleanly.
            drop(first_appearance);
            drop(second_appearance);
            drop(first);
            drop(second);
            assert!(SystemAppearance::current().is_none());
        },
    );
}

#[test]
fn chooser_under_system_mode_uses_async_only_and_follows_async_updates() {
    with_empty_gnome_schemas(
        "chooser_under_system_mode_uses_async_only_and_follows_async_updates",
        "mode = \"system\"\ntheme = \"onedark-dark\"\n",
        || {
            assert!(SystemAppearance::current().is_none());
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = chooser_host(ui, startup::load_settings());
            let appearance = shell::themes(first.app()).system_appearance().clone();
            assert_eq!(
                appearance.startup_mode(),
                StartupMode::AsyncOnly,
                "choosers must never block startup waiting synchronously on the portal"
            );

            let dark_bg = look_bg_of(&first, "onedark-dark");
            let light_bg = look_bg_of(&first, "one-light");
            assert_eq!(resolved_id(&first), "onedark-dark");
            assert_eq!(first.app().look.kit.c.bg_base, dark_bg);

            // Async initial probe resolves after the chooser opened: updates look live.
            appearance.apply_probe_result(Some(ColorScheme::PreferLight));
            assert!(first.run_until(PATIENCE, |h| {
                resolved_id(h) == "one-light" && h.app().look.kit.c.bg_base == light_bg
            }));

            // A sibling chooser with an independent Saved store (like `--portal`) reuses the
            // live AsyncOnly monitor and follows subsequent SettingChanged updates.
            let mut second = chooser_host(ui, startup::load_settings());
            let second_appearance = shell::themes(second.app()).system_appearance().clone();
            assert!(appearance.same_instance(&second_appearance));
            assert_eq!(second_appearance.startup_mode(), StartupMode::AsyncOnly);
            assert_eq!(resolved_id(&second), "one-light");
            assert_eq!(second.app().look.kit.c.bg_base, light_bg);

            appearance.set_portal_scheme(ColorScheme::PreferDark);
            assert!(first.run_until(PATIENCE, |h| {
                resolved_id(h) == "onedark-dark" && h.app().look.kit.c.bg_base == dark_bg
            }));
            assert!(second.run_until(PATIENCE, |h| {
                resolved_id(h) == "onedark-dark" && h.app().look.kit.c.bg_base == dark_bg
            }));
        },
    );
}

#[test]
fn service_launch_under_system_mode_uses_async_only_while_interactive_waits() {
    with_empty_gnome_schemas(
        "service_launch_under_system_mode_uses_async_only_while_interactive_waits",
        "mode = \"system\"\ntheme = \"onedark-dark\"\n",
        || {
            let ui = UiThread::claim().expect("the UI thread");

            // Interactive browser launch (`service = false`) waits for the initial portal value.
            let interactive_settings =
                launch::configure_open_settings(startup::load_settings(), false);
            let interactive = Offscreen::new(ui, interactive_settings);
            assert_eq!(
                shell::themes(interactive.app())
                    .system_appearance()
                    .startup_mode(),
                StartupMode::WaitForInitial
            );
            drop(interactive);
            assert!(SystemAppearance::current().is_none());

            // `--gapplication-service` launch (`service = true`) uses AsyncOnly for its first
            // window and every subsequent window opened from its shared Saved store.
            let service_settings = launch::configure_open_settings(startup::load_settings(), true);
            let mut first = Offscreen::new(ui, service_settings);
            let first_appearance = shell::themes(first.app()).system_appearance().clone();
            assert_eq!(first_appearance.startup_mode(), StartupMode::AsyncOnly);

            let dark_bg = look_bg_of(&first, "onedark-dark");
            let light_bg = look_bg_of(&first, "one-light");

            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let second_appearance = shell::themes(second.app()).system_appearance().clone();
            assert!(first_appearance.same_instance(&second_appearance));
            assert_eq!(second_appearance.startup_mode(), StartupMode::AsyncOnly);

            // Async initial probe and subsequent live SettingChanged reach both service windows.
            first_appearance.apply_probe_result(Some(ColorScheme::PreferLight));
            assert!(first.run_until(PATIENCE, |h| {
                resolved_id(h) == "one-light" && h.app().look.kit.c.bg_base == light_bg
            }));
            assert!(second.run_until(PATIENCE, |h| {
                resolved_id(h) == "one-light" && h.app().look.kit.c.bg_base == light_bg
            }));

            first_appearance.set_portal_scheme(ColorScheme::PreferDark);
            assert!(first.run_until(PATIENCE, |h| {
                resolved_id(h) == "onedark-dark" && h.app().look.kit.c.bg_base == dark_bg
            }));
            assert!(second.run_until(PATIENCE, |h| {
                resolved_id(h) == "onedark-dark" && h.app().look.kit.c.bg_base == dark_bg
            }));

            // Even if all earlier windows close before another opens on the shared store,
            // the service process's Saved store keeps AsyncOnly startup.
            let shared_after_close = shell::share_settings(first.app());
            drop(first_appearance);
            drop(second_appearance);
            drop(first);
            drop(second);
            assert!(SystemAppearance::current().is_none());

            let reopened = Offscreen::new(ui, shared_after_close);
            assert_eq!(
                shell::themes(reopened.app())
                    .system_appearance()
                    .startup_mode(),
                StartupMode::AsyncOnly
            );
        },
    );
}

#[test]
fn override_system_dark_switches_paired_and_unpaired_themes_live() {
    with_empty_gnome_schemas(
        "override_system_dark_switches_paired_and_unpaired_themes_live",
        "mode = \"theme\"\ntheme = \"catppuccin-mocha\"\n",
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            let dark_bg = look_bg_of(&host, "catppuccin-mocha");
            let light_bg = look_bg_of(&host, "catppuccin-latte");
            assert_eq!(resolved_id(&host), "catppuccin-mocha");
            assert_eq!(host.app().look.kit.c.bg_base, dark_bg);

            shell::set_system_dark(host.app_mut(), Some(false));
            assert_eq!(resolved_id(&host), "catppuccin-latte");
            assert_eq!(host.app().look.kit.c.bg_base, light_bg);

            shell::set_system_dark(host.app_mut(), Some(true));
            assert_eq!(resolved_id(&host), "catppuccin-mocha");
            assert_eq!(host.app().look.kit.c.bg_base, dark_bg);

            // An unpaired dark theme falls back to classic-light under a light override and
            // restores itself when switched back to dark or cleared.
            let unpaired = Preferences {
                mode: "theme".to_owned(),
                theme: "tokyo-night".to_owned(),
                ..Preferences::default()
            };
            shell::set_system_dark(host.app_mut(), Some(false));
            assert_eq!(
                shell::themes(host.app()).resolved_theme(&unpaired).id,
                "classic-light"
            );
            shell::set_system_dark(host.app_mut(), Some(true));
            assert_eq!(
                shell::themes(host.app()).resolved_theme(&unpaired).id,
                "tokyo-night"
            );
            shell::set_system_dark(host.app_mut(), None);
            assert_eq!(resolved_id(&host), "catppuccin-mocha");
        },
    );
}

#[test]
fn text_scale_sanitization_and_preset_parsing_reject_invalid_values() {
    for invalid in [
        0.0_f32,
        -0.0,
        -1.0,
        -0.25,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        assert_eq!(
            sanitize_text_scale(invalid),
            DEFAULT_TEXT_SCALE,
            "invalid scale {invalid:?} must fall back to 1.0"
        );
    }

    for valid in [0.5_f32, 0.75, 1.0, 1.25, 1.5, 2.0] {
        assert_eq!(sanitize_text_scale(valid), valid);
    }

    for (raw, expected) in [
        ("1.0", Some(1.0)),
        ("1.25", Some(1.25)),
        (" 1.5 ", Some(1.5)),
        ("0.1", Some(0.25)),
        ("8.0", Some(5.0)),
        ("", None),
        ("0", None),
        ("-1.25", None),
        ("NaN", None),
        ("inf", None),
        ("invalid", None),
    ] {
        assert_eq!(
            parse_text_scale_preset(raw),
            expected,
            "preset parse for {raw:?}"
        );
    }
}

#[test]
fn build_look_applies_text_scale_and_sanitizes_invalid_factors() {
    with_empty_gnome_schemas(
        "build_look_applies_text_scale_and_sanitizes_invalid_factors",
        "mode = \"theme\"\ntheme = \"onedark-dark\"\n",
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let host = Offscreen::new(ui, startup::load_settings());
            let themes = shell::themes(host.app());
            let prefs = Preferences::default();
            let ctx = |text_scale| LookContext {
                transparency: shell::transparency(host.app()),
                animations_allowed: true,
                system_reduced_motion: false,
                window_active: true,
                text_scale,
                preview: None,
            };

            let base = themes.build_look(&prefs, ctx(1.0));
            let scaled_125 = themes.build_look(&prefs, ctx(1.25));
            let scaled_150 = themes.build_look(&prefs, ctx(1.5));

            assert!(scaled_125.kit.ty.ui.size > base.kit.ty.ui.size);
            assert!(scaled_150.kit.ty.ui.size > scaled_125.kit.ty.ui.size);
            assert!(scaled_125.ty.title.size > base.ty.title.size);
            assert!(scaled_125.icon_size.md > base.icon_size.md);
            assert!(scaled_150.row.list > base.row.list);
            assert!(base.kit.metrics.button.is_none());
            let btn_125 = scaled_125
                .kit
                .metrics
                .button
                .expect("1.25x text scale scales button metrics");
            let btn_150 = scaled_150
                .kit
                .metrics
                .button
                .expect("1.5x text scale scales button metrics");
            assert!(btn_150.regular.height > btn_125.regular.height);

            // Invalid factors fall back cleanly to 1.0 instead of zeroing or corrupting Look.
            for invalid in [0.0_f32, -1.0, f32::NAN, f32::INFINITY] {
                let fallback = themes.build_look(&prefs, ctx(invalid));
                assert_eq!(fallback.kit.ty.ui.size, base.kit.ty.ui.size);
                assert_eq!(fallback.icon_size, base.icon_size);
                assert_eq!(fallback.row, base.row);
                assert_eq!(fallback.kit.metrics.button, base.kit.metrics.button);
            }

            // Desktop text scaling composes with Strata's own text_size preference.
            let larger_prefs = Preferences {
                text_size: TextSize::new(16),
                ..prefs
            };
            let larger_base = themes.build_look(&larger_prefs, ctx(1.0));
            let larger_scaled = themes.build_look(&larger_prefs, ctx(1.25));
            assert!(larger_scaled.kit.ty.ui.size > larger_base.kit.ty.ui.size);
        },
    );
}

fn chooser_host(ui: UiThread, settings: crate::settings::Saved) -> Offscreen {
    let request = ChooserRequest {
        token: "text-scale-test".into(),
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
    let app = App::new_chooser(
        &ui,
        settings,
        (
            request,
            ChooserFileSource::new(None),
            None,
            Box::new(|_| {}),
        ),
    );
    Offscreen::from_app(ui, app, (1200.0, 800.0))
}

#[test]
fn system_text_scale_updates_look_live_across_browser_and_chooser_windows() {
    with_empty_gnome_schemas(
        "system_text_scale_updates_look_live_across_browser_and_chooser_windows",
        "mode = \"theme\"\ntheme = \"onedark-dark\"\n",
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let mut browser = Offscreen::new(ui, startup::load_settings());
            let mut chooser = chooser_host(ui, shell::share_settings(browser.app()));
            let base_ui = browser.app().look.kit.ty.ui.size;
            let base_icon = browser.app().look.icon_size.md;

            for host in [&mut browser, &mut chooser] {
                host.turn();
                assert_eq!(shell::text_scale(host.app()), 1.0);

                host.runtime().set_system_text_scale(1.25);
                assert!(
                    host.run_until(PATIENCE, |h| {
                        shell::text_scale(h.app()) == 1.25
                            && h.app().look.kit.ty.ui.size > base_ui
                            && h.app().look.icon_size.md > base_icon
                            && h.app().look.kit.metrics.button.is_some()
                    }),
                    "1.25x system text scale propagates into Look live"
                );
            }

            let ui_at_125 = browser.app().look.kit.ty.ui.size;

            // Preference rebuilds preserve the active desktop text_scale and compose with text_size.
            browser.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.text_size = TextSize::new(16));
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(shell::text_scale(browser.app()), 1.25);
            assert!(browser.app().look.kit.ty.ui.size > ui_at_125);

            // Reset text_size and scale back down to 1.0 live.
            browser.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.text_size = TextSize::default());
                shell::follow_look_tx(app, tx);
            });
            browser.runtime().set_system_text_scale(1.0);
            assert!(browser.run_until(PATIENCE, |h| {
                shell::text_scale(h.app()) == 1.0
                    && h.app().look.kit.ty.ui.size == base_ui
                    && h.app().look.icon_size.md == base_icon
                    && h.app().look.kit.metrics.button.is_none()
            }));
        },
    );
}

#[test]
fn rune_text_scale_env_preset_applies_on_first_frame() {
    let empty_schemas = tempfile::tempdir().expect("empty schema dir");
    let empty = empty_schemas.path().as_os_str();
    in_own_process(
        &format!("{MODULE}::rune_text_scale_env_preset_applies_on_first_frame"),
        &[
            ("GSETTINGS_SCHEMA_DIR", empty),
            ("XDG_DATA_DIRS", empty),
            ("GSETTINGS_BACKEND", OsStr::new("memory")),
            ("RUNE_TEXT_SCALE", OsStr::new("1.25")),
        ],
        || {
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            fs::write(&path, "mode = \"theme\"\ntheme = \"onedark-dark\"\n")
                .expect("write settings");

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            let expected = shell::themes(host.app()).build_look(
                shell::preferences(host.app()),
                LookContext {
                    transparency: shell::transparency(host.app()),
                    animations_allowed: true,
                    system_reduced_motion: false,
                    window_active: true,
                    text_scale: 1.25,
                    preview: None,
                },
            );

            assert_eq!(shell::text_scale(host.app()), 1.25);
            assert_eq!(host.runtime().system_text_scale(), 1.25);
            assert_eq!(host.app().look.kit.ty.ui.size, expected.kit.ty.ui.size);
            assert_eq!(host.app().look.icon_size, expected.icon_size);
            assert!(host.app().look.kit.metrics.button.is_some());

            // Frame 0 stays at 1.25 with no redundant text-scale update queued.
            host.turn();
            assert_eq!(shell::text_scale(host.app()), 1.25);
            assert_eq!(host.app().look.kit.ty.ui.size, expected.kit.ty.ui.size);
        },
    );
}

#[test]
fn build_look_combines_desktop_motion_saved_reduce_motion_and_override() {
    with_empty_gnome_schemas(
        "build_look_combines_desktop_motion_saved_reduce_motion_and_override",
        "mode = \"theme\"\ntheme = \"onedark-dark\"\n",
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            let appearance = shell::themes(host.app()).system_appearance().clone();
            let transparency = shell::transparency(host.app());

            let cases = [
                // (host_allowed, portal_reduced, gnome_anim, saved_reduced, override_opt, expected)
                (true, false, true, false, None, true),
                (true, true, true, false, None, false),
                (true, false, false, false, None, false),
                (true, false, true, true, None, false),
                (false, false, true, false, None, false),
                (false, true, false, true, Some(true), true),
                (true, false, true, false, Some(false), false),
            ];

            for (allowed, reduced, gnome_anim, saved_reduced, override_opt, expected) in cases {
                appearance.set_gnome_animations(gnome_anim);
                host.app_mut()
                    .window
                    .themes_mut()
                    .override_animations(override_opt);
                let prefs = Preferences {
                    reduce_motion: saved_reduced,
                    ..Preferences::default()
                };
                let look = shell::themes(host.app()).build_look(
                    &prefs,
                    LookContext {
                        transparency,
                        animations_allowed: allowed,
                        system_reduced_motion: reduced,
                        window_active: true,
                        text_scale: 1.0,
                        preview: None,
                    },
                );
                assert_eq!(
                    look.animations, expected,
                    "allowed={allowed} reduced={reduced} gnome_anim={gnome_anim} saved_reduced={saved_reduced} override={override_opt:?}"
                );
            }
        },
    );
}

fn gnome_animation_settings() -> Option<gio::Settings> {
    gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup("org.gnome.desktop.interface", true))
        .filter(|schema| schema.has_key("enable-animations"))
        .map(|schema| gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None))
}

fn set_desktop_animations(
    gnome: Option<&gio::Settings>,
    appearance: &SystemAppearance,
    enabled: bool,
) {
    match gnome {
        Some(settings) => settings
            .set_boolean("enable-animations", enabled)
            .expect("set enable-animations"),
        None => appearance.set_gnome_animations(enabled),
    }
}

fn assert_hosts_animations(hosts: &mut [&mut Offscreen], expected_animations: bool, context: &str) {
    for host in hosts {
        assert!(
            host.run_until(PATIENCE, |h| {
                h.app().look.animations == expected_animations
                    && h.runtime_ref().reduced_motion == !expected_animations
            }),
            "{context}: look.animations={} reduced_motion={}",
            host.app().look.animations,
            host.runtime_ref().reduced_motion
        );
    }
}

#[test]
fn desktop_enable_animations_updates_look_live_across_browser_and_chooser_windows() {
    in_own_process(
        &format!(
            "{MODULE}::desktop_enable_animations_updates_look_live_across_browser_and_chooser_windows"
        ),
        &[("GSETTINGS_BACKEND", OsStr::new("memory"))],
        || {
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            fs::write(&path, "mode = \"theme\"\ntheme = \"onedark-dark\"\n")
                .expect("write settings");

            let gnome = gnome_animation_settings();
            if let Some(settings) = &gnome {
                settings
                    .set_boolean("enable-animations", false)
                    .expect("disable initial GNOME animations");
            }

            let ui = UiThread::claim().expect("the UI thread");
            let mut browser = Offscreen::new(ui, startup::load_settings());
            let mut chooser = chooser_host(ui, shell::share_settings(browser.app()));
            let appearance = shell::themes(browser.app()).system_appearance().clone();

            if gnome.is_some() {
                assert!(
                    !browser.app().look.animations && !chooser.app().look.animations,
                    "startup enable-animations = false disables Look.animations before frame 0"
                );
            } else {
                appearance.set_gnome_animations(false);
            }
            assert_hosts_animations(
                &mut [&mut browser, &mut chooser],
                false,
                "enable-animations = false disables animations live",
            );

            // Re-enabling desktop animations restores Look.animations while saved.reduce_motion is false.
            set_desktop_animations(gnome.as_ref(), &appearance, true);
            assert_hosts_animations(
                &mut [&mut browser, &mut chooser],
                true,
                "enable-animations = true restores animations live",
            );

            // Disabling desktop animations again turns Look.animations off live in non-system theme mode.
            set_desktop_animations(gnome.as_ref(), &appearance, false);
            assert_hosts_animations(
                &mut [&mut browser, &mut chooser],
                false,
                "toggling enable-animations back to false disables animations live",
            );

            // Strata's own saved.reduce_motion keeps Look.animations off even when desktop animations re-enable.
            browser.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.reduce_motion = true);
                shell::follow_look_tx(app, tx);
            });
            set_desktop_animations(gnome.as_ref(), &appearance, true);
            assert_hosts_animations(
                &mut [&mut browser, &mut chooser],
                false,
                "saved.reduce_motion = true keeps animations disabled",
            );

            // Explicit QA/test override takes precedence over both desktop and saved preferences.
            set_desktop_animations(gnome.as_ref(), &appearance, false);
            shell::set_animations_allowed(browser.app_mut(), true);
            assert!(browser.run_until(PATIENCE, |h| {
                h.app().look.animations && !h.runtime_ref().reduced_motion
            }));
        },
    );
}

#[test]
fn portal_reduced_motion_updates_look_live_across_browser_and_chooser_and_respects_overrides() {
    with_empty_gnome_schemas(
        "portal_reduced_motion_updates_look_live_across_browser_and_chooser_and_respects_overrides",
        "mode = \"theme\"\ntheme = \"onedark-dark\"\n",
        || {
            let ui = UiThread::claim().expect("the UI thread");
            let mut browser = Offscreen::new(ui, startup::load_settings());
            let mut chooser = chooser_host(ui, shell::share_settings(browser.app()));

            assert_hosts_animations(
                &mut [&mut browser, &mut chooser],
                true,
                "animations start enabled when desktop and saved preferences allow motion",
            );

            // XDG portal reduced-motion = 1 (via Rune Cx::system_reduced_motion) disables Look.animations live.
            for host in [&mut browser, &mut chooser] {
                host.runtime().set_system_reduced_motion(true);
            }
            assert_hosts_animations(
                &mut [&mut browser, &mut chooser],
                false,
                "portal reduced-motion = 1 disables Look.animations live",
            );

            // Unrelated preference rebuilds preserve reduced-motion Look.animations = false.
            browser.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.text_size = TextSize::new(16));
                shell::follow_look_tx(app, tx);
            });
            assert!(!browser.app().look.animations);

            // Resetting portal reduced-motion = 0 restores Look.animations live across both windows.
            for host in [&mut browser, &mut chooser] {
                host.runtime().set_system_reduced_motion(false);
            }
            assert_hosts_animations(
                &mut [&mut browser, &mut chooser],
                true,
                "portal reduced-motion = 0 restores Look.animations live",
            );

            // Strata's saved.reduce_motion = true stays disabled even after portal toggles back to 0.
            browser.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.reduce_motion = true);
                shell::follow_look_tx(app, tx);
            });
            browser.runtime().set_system_reduced_motion(true);
            browser.turn();
            browser.runtime().set_system_reduced_motion(false);
            assert_hosts_animations(
                &mut [&mut browser, &mut chooser],
                false,
                "saved.reduce_motion = true overrides portal reduced-motion = 0",
            );

            // Explicit animations_override takes precedence over portal reduced-motion and saved.reduce_motion.
            browser.runtime().set_system_reduced_motion(true);
            shell::set_animations_allowed(browser.app_mut(), true);
            assert!(browser.run_until(PATIENCE, |h| h.app().look.animations));

            // Clearing the override returns Look.animations to false under reduced motion.
            browser.runtime().update(|app, tx| {
                app.window.themes_mut().override_animations(None);
                shell::follow_look_tx(app, tx);
            });
            assert!(!browser.app().look.animations);

            // Host without_animations keeps Look.animations = false even with desktop motion enabled.
            #[cfg(feature = "qa")]
            {
                let mut quiet = Offscreen::new(ui, startup::load_settings()).without_animations();
                quiet.turn();
                assert!(!quiet.app().look.animations);
            }
        },
    );
}
