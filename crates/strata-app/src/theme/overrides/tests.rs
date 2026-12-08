// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::symlink,
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use strata_core::storage;
use strata_kit::theme::Rgba8;
use strata_test_support::{capture_logs, captured_event};

use super::{overrides_path, resolve_link_targets, show_legacy_stylesheet_notice};
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::PATIENCE,
    theme::tests::{
        pump_glib_for, pump_glib_until, rgb, settle_for, wait_watch_idle, with_isolated_env,
    },
};

const MODULE: &str = "theme::overrides::tests";

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn wait_idle(h: &mut Offscreen) {
    wait(h, |h| {
        let t = shell::themes(h.app());
        t.is_overrides_folder_watch_live()
            && t.all_overrides_linked_watches_live()
            && t.overrides_reload_count() >= 1
    });
    wait_watch_idle(
        h,
        |h| shell::themes(h.app()).overrides_reload_count(),
        |h| shell::themes(h.app()).has_pending_overrides_refresh(),
    );
}

fn write_atomic(path: &Path, contents: &[u8]) {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).unwrap();
    let tmp = parent.join(".atomic-test.tmp");
    fs::write(&tmp, contents).unwrap();
    fs::rename(&tmp, path).unwrap();
}

#[test]
fn resolve_link_targets_unit() {
    // resolve_link_targets handles missing, regular, multi-hop dangling, and symlink cycles.
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, dot, out) = (
        tmp.path().join("strata"),
        tmp.path().join("dotfiles"),
        tmp.path().join("generated"),
    );
    for d in [&cfg, &dot, &out] {
        fs::create_dir_all(d).unwrap();
    }
    let ov = cfg.join("overrides.toml");
    assert!(resolve_link_targets(&ov).is_empty());
    fs::write(&ov, "radius.md = 4\n").unwrap();
    assert!(resolve_link_targets(&ov).is_empty());
    fs::remove_file(&ov).unwrap();

    symlink("../generated/final.toml", dot.join("hop.toml")).unwrap();
    symlink("../dotfiles/hop.toml", &ov).unwrap();
    assert_eq!(
        resolve_link_targets(&ov),
        vec![
            fs::canonicalize(&dot).unwrap().join("hop.toml"),
            fs::canonicalize(&out).unwrap().join("final.toml")
        ]
    );

    fs::remove_file(&ov).unwrap();
    symlink(dot.join("loop-b.toml"), dot.join("loop-a.toml")).unwrap();
    symlink(dot.join("loop-a.toml"), dot.join("loop-b.toml")).unwrap();
    symlink(dot.join("loop-a.toml"), &ov).unwrap();
    assert!(resolve_link_targets(&ov).is_empty());
}

#[test]
fn overrides_apply_across_theme_modes() {
    with_isolated_env(
        &format!("{MODULE}::overrides_apply_across_theme_modes"),
        Some(
            "mode = \"theme\"\ntheme = \"catppuccin-mocha\"\ncorner_roundness = 0\nelement_glow = true\n",
        ),
        &[],
        || {
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());

            // Overrides layer on dark, light, preview, and Omarchy modes.
            let omarchy = crate::launch::home_directory().join(".local/state/omarchy/current");
            fs::create_dir_all(omarchy.join("theme")).unwrap();
            fs::write(omarchy.join("theme.name"), "demo\n").unwrap();
            fs::write(
                omarchy.join("theme/colors.toml"),
                "background = \"#111111\"\nforeground = \"#eeeeee\"\naccent = \"#3399ff\"\n",
            )
            .unwrap();
            fs::write(
                overrides_path(),
                "radius.md = 13\nglow.on = false\ncolor.border_focus = \"#ff9e64\"\n[dark]\ncolor.bg_base = \"#101018\"\n[light]\ncolor.bg_base = \"#f5f5fa\"\n",
            ).unwrap();
            first.runtime().update(|a: &mut App, tx| {
                assert!(shell::reload_overrides(a));
                assert!(shell::reload_omarchy(a));
                shell::follow_look_tx(a, tx);
            });
            assert_eq!(
                (
                    first.app().look.kit.radius.md,
                    first.app().look.glow.on,
                    first.app().look.kit.c.bg_base
                ),
                (13.0, false, rgb(0x10, 0x10, 0x18))
            );

            first.runtime().update(|a: &mut App, tx| {
                shell::saved(a).change(|p| p.theme = "catppuccin-latte".into());
                shell::follow_look_tx(a, tx);
            });
            assert_eq!(first.app().look.kit.c.bg_base, rgb(0xf5, 0xf5, 0xfa));

            let mut prev = shell::themes(first.app())
                .library()
                .resolve(Some("tokyo-night"))
                .clone();
            prev.colors.accent = Rgba8::rgb(0xaa, 0xbb, 0xcc);
            first.runtime().update(move |a: &mut App, tx| {
                shell::saved(a).set_theme_preview(prev);
                shell::follow_look_tx(a, tx);
            });
            assert_eq!(
                (
                    first.app().look.kit.c.bg_accent,
                    first.app().look.kit.c.border_focus
                ),
                (rgb(0xaa, 0xbb, 0xcc), rgb(0xff, 0x9e, 0x64))
            );

            first.runtime().update(|a: &mut App, tx| {
                shell::saved(a).clear_theme_preview();
                shell::saved(a).change(|p| p.mode = "omarchy".into());
                shell::follow_look_tx(a, tx);
            });
            assert_eq!(
                (
                    first.app().look.kit.c.bg_accent,
                    first.app().look.kit.c.border_focus
                ),
                (rgb(0x33, 0x99, 0xff), rgb(0xff, 0x9e, 0x64))
            );
        },
    );
}

#[test]
fn live_reload_errors_debounce_stale_guard_deletion_and_drop() {
    with_isolated_env(
        &format!("{MODULE}::live_reload_errors_debounce_stale_guard_deletion_and_drop"),
        Some("mode = \"theme\"\ntheme = \"tokyo-night\"\ncorner_roundness = 0\n"),
        &[],
        || {
            let path = overrides_path();
            fs::write(&path, "color.border_focus = \"#112233\"\nradius.md = 11\n").unwrap();
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            let base = shell::themes(host.app())
                .library()
                .resolve(Some("tokyo-night"))
                .look()
                .kit
                .c
                .border_focus;
            wait_idle(&mut host);

            // Direct & atomic edits reload live; partial errors warn while applying valid rules.
            write_atomic(&path, b"color.border_focus = \"#22aa88\"\nradius.md = 12\n");
            wait(&mut host, |h| {
                h.app().look.kit.c.border_focus == rgb(0x22, 0xaa, 0x88)
            });

            wait_idle(&mut host);
            let n = shell::themes(host.app()).overrides_reload_count();
            let logs = capture_logs(|| {
                fs::write(
                    &path,
                    "color.border_focus = \"#778899\"\nnot.real = 42\nbroken = [\n",
                )
                .unwrap();
                wait(&mut host, |h| {
                    shell::themes(h.app()).overrides_reload_count() > n
                        && h.app().look.kit.c.border_focus == rgb(0x77, 0x88, 0x99)
                });
            });
            assert!(
                captured_event(&logs, "invalid overrides.toml rule").contains("WARN")
                    && host.app().look.kit.radius.md == 0.0
            );

            // Non-UTF-8 & directory-at-path warn and reset to base; unrelated files ignored; burst coalesces.
            wait_idle(&mut host);
            let n = shell::themes(host.app()).overrides_reload_count();
            let logs = capture_logs(|| {
                fs::write(&path, [0xff, 0xfe, 0xfd]).unwrap();
                wait(&mut host, |h| {
                    shell::themes(h.app()).overrides_reload_count() > n
                        && h.app().look.kit.c.border_focus == base
                });
            });
            assert!(captured_event(&logs, "invalid overrides.toml rule").contains("UTF-8"));

            fs::write(&path, "color.border_focus = \"#abcdef\"\n").unwrap();
            wait(&mut host, |h| {
                h.app().look.kit.c.border_focus == rgb(0xab, 0xcd, 0xef)
            });
            wait_idle(&mut host);
            let n = shell::themes(host.app()).overrides_reload_count();
            let logs = capture_logs(|| {
                fs::remove_file(&path).unwrap();
                fs::create_dir(&path).unwrap();
                wait(&mut host, |h| {
                    shell::themes(h.app()).overrides_reload_count() > n
                        && h.app().look.kit.c.border_focus == base
                });
            });
            assert!(captured_event(&logs, "cannot read overrides.toml").contains("WARN"));
            fs::remove_dir(&path).unwrap();

            fs::write(&path, "color.border_focus = \"#abcdef\"\n").unwrap();
            wait(&mut host, |h| {
                h.app().look.kit.c.border_focus == rgb(0xab, 0xcd, 0xef)
            });
            wait_idle(&mut host);
            let before = shell::themes(host.app()).overrides_reload_count();
            fs::write(storage::config_directory().join("notes.txt"), "ignore").unwrap();
            settle_for(&mut host, Duration::from_millis(160));
            assert_eq!(shell::themes(host.app()).overrides_reload_count(), before);

            let ctx = glib::MainContext::default();
            let t0 = Instant::now();
            for hex in ["#101010", "#202020", "#303030", "#404040", "#505050"] {
                fs::write(&path, format!("color.border_focus = \"{hex}\"\n")).unwrap();
                while ctx.iteration(false) {}
            }
            if t0.elapsed() < Duration::from_millis(50) {
                assert_eq!(shell::themes(host.app()).overrides_reload_count(), before);
            }
            wait(&mut host, |h| {
                h.app().look.kit.c.border_focus == rgb(0x50, 0x50, 0x50)
            });
            settle_for(&mut host, Duration::from_millis(140));
            assert_eq!(
                shell::themes(host.app()).overrides_reload_count(),
                before + 1
            );

            // Stale async snapshot never overwrites sync reload; delete resets cleanly; pending drop cancels cleanly.
            let bs = shell::themes(host.app()).overrides_reload_count();
            fs::write(&path, "color.border_focus = \"#445566\"\n").unwrap();
            pump_glib_until(|| shell::themes(host.app()).overrides_reload_count() > bs);
            fs::write(&path, "color.border_focus = \"#778899\"\n").unwrap();
            host.runtime().update(|a: &mut App, tx| {
                assert!(shell::reload_overrides(a));
                shell::follow_look_tx(a, tx);
            });
            host.turn();
            assert_eq!(host.app().look.kit.c.border_focus, rgb(0x77, 0x88, 0x99));

            let n = shell::themes(host.app()).overrides_reload_count();
            fs::remove_file(&path).unwrap();
            wait(&mut host, |h| {
                shell::themes(h.app()).overrides_reload_count() > n
                    && h.app().look.kit.c.border_focus == base
            });
            assert!(shell::themes(host.app()).overrides().is_empty());

            fs::write(&path, "color.border_focus = \"#606060\"\n").unwrap();
            wait(&mut host, |h| {
                shell::themes(h.app()).has_pending_overrides_refresh()
            });
            drop(host);
            pump_glib_for(Duration::from_millis(120));
        },
    );
}

#[test]
fn multi_hop_symlink_rebind_and_missing_config_dir_creation_reload_live() {
    with_isolated_env(
        &format!("{MODULE}::multi_hop_symlink_rebind_and_missing_config_dir_creation_reload_live"),
        None,
        &[],
        || {
            let cfg = storage::config_directory();
            assert!(!cfg.exists());
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            wait(&mut host, |h| {
                shell::themes(h.app()).is_overrides_ancestor_watch_live()
            });

            // Creating missing config dir & multi-hop symlink upgrades ancestor watch -> folder + linked watches.
            let root = cfg.parent().unwrap().to_path_buf();
            let (dot, out, stage) = (
                root.join("dotfiles"),
                root.join("generated"),
                root.join("staging"),
            );
            for d in [&cfg, &dot, &out, &stage] {
                fs::create_dir_all(d).unwrap();
            }
            let (c_dot, c_out, c_stage) = (
                fs::canonicalize(&dot).unwrap(),
                fs::canonicalize(&out).unwrap(),
                fs::canonicalize(&stage).unwrap(),
            );
            fs::write(out.join("real.toml"), "color.border_focus = \"#114477\"\n").unwrap();
            symlink("../generated/real.toml", dot.join("link.toml")).unwrap();
            symlink("../dotfiles/link.toml", overrides_path()).unwrap();

            wait(&mut host, |h| {
                let t = shell::themes(h.app());
                let dirs = t.watched_overrides_linked_directories();
                t.has_overrides_folder_watch()
                    && !t.has_overrides_ancestor_watch()
                    && dirs.contains(&c_dot)
                    && dirs.contains(&c_out)
                    && h.app().look.kit.c.border_focus == rgb(0x11, 0x44, 0x77)
            });

            // Editing target reloads; repointing hop to dangling target rebinds watches & reloads when materialized.
            fs::write(out.join("real.toml"), "color.border_focus = \"#2288cc\"\n").unwrap();
            wait(&mut host, |h| {
                h.app().look.kit.c.border_focus == rgb(0x22, 0x88, 0xcc)
            });

            let next = dot.join("next-link.toml");
            symlink("../staging/later.toml", &next).unwrap();
            fs::rename(&next, dot.join("link.toml")).unwrap();
            wait(&mut host, |h| {
                let t = shell::themes(h.app());
                let dirs = t.watched_overrides_linked_directories();
                dirs.contains(&c_dot)
                    && dirs.contains(&c_stage)
                    && !dirs.contains(&c_out)
                    && t.all_overrides_linked_watches_live()
            });
            fs::write(
                stage.join("later.toml"),
                "color.border_focus = \"#ee5533\"\n",
            )
            .unwrap();
            wait(&mut host, |h| {
                h.app().look.kit.c.border_focus == rgb(0xee, 0x55, 0x33)
            });

            // Replacing symlink with regular file drops linked monitors.
            fs::remove_file(overrides_path()).unwrap();
            fs::write(overrides_path(), "color.border_focus = \"#33cc66\"\n").unwrap();
            wait(&mut host, |h| {
                h.app().look.kit.c.border_focus == rgb(0x33, 0xcc, 0x66)
                    && shell::themes(h.app())
                        .watched_overrides_linked_directories()
                        .is_empty()
            });
        },
    );
}

#[test]
fn legacy_stylesheet_notice_shows_once_per_guard_and_only_when_present() {
    with_isolated_env(
        &format!("{MODULE}::legacy_stylesheet_notice_shows_once_per_guard_and_only_when_present"),
        None,
        &[],
        || {
            let config = tempfile::tempdir().unwrap();
            let stylesheet = config.path().join("style.css");
            let shown = AtomicBool::new(false);
            let ui = UiThread::claim().unwrap();
            let mut host = Offscreen::new(ui, startup::load_settings());

            // Without style.css nothing is shown, and the guard is not consumed.
            host.runtime().update(|app, tx| {
                assert!(!show_legacy_stylesheet_notice(
                    app,
                    tx,
                    config.path(),
                    &shown
                ));
            });
            assert!(crate::transfer::dock_notices(host.app()).is_empty());

            fs::write(&stylesheet, "/* mine */\n").unwrap();
            host.runtime().update(|app, tx| {
                assert!(show_legacy_stylesheet_notice(
                    app,
                    tx,
                    config.path(),
                    &shown
                ));
            });
            let notices = crate::transfer::dock_notices(host.app());
            assert_eq!(notices.len(), 1);
            assert_eq!(
                notices[0].heading.as_deref(),
                Some("Custom stylesheet no longer used")
            );
            assert_eq!(
                notices[0].text,
                "Strata no longer reads style.css. Move your changes to overrides.toml, then delete style.css."
            );
            assert!((notices[0].shown_for - 10.0).abs() < 1e-6);
            assert!(notices[0].warning, "a warning sign, not a success check");
            // The stylesheet is left alone.
            assert_eq!(fs::read_to_string(&stylesheet).unwrap(), "/* mine */\n");

            // Same host again, then a second window sharing the guard: neither shows it again.
            host.runtime().update(|app, tx| {
                assert!(!show_legacy_stylesheet_notice(
                    app,
                    tx,
                    config.path(),
                    &shown
                ));
            });
            assert_eq!(crate::transfer::dock_notices(host.app()).len(), 1);

            let mut second = Offscreen::new(ui, shell::share_settings(host.app()));
            second.runtime().update(|app, tx| {
                assert!(!show_legacy_stylesheet_notice(
                    app,
                    tx,
                    config.path(),
                    &shown
                ));
            });
            assert!(crate::transfer::dock_notices(second.app()).is_empty());
        },
    );
}

#[test]
fn legacy_stylesheet_notice_shows_once_at_startup() {
    with_isolated_env(
        &format!("{MODULE}::legacy_stylesheet_notice_shows_once_at_startup"),
        None,
        &[],
        || {
            let config = storage::config_directory();
            fs::create_dir_all(&config).unwrap();
            let stylesheet = config.join("style.css");
            fs::write(&stylesheet, "/* mine */\n").unwrap();

            let ui = UiThread::claim().unwrap();
            let mut host = Offscreen::new(ui, startup::load_settings());
            host.start(crate::launch::Initial::Plain(None));
            wait(&mut host, |h| {
                !crate::transfer::dock_notices(h.app()).is_empty()
            });
            let notices = crate::transfer::dock_notices(host.app());
            assert_eq!(notices.len(), 1);
            assert_eq!(
                notices[0].heading.as_deref(),
                Some("Custom stylesheet no longer used")
            );
            assert_eq!(
                notices[0].text,
                "Strata no longer reads style.css. Move your changes to overrides.toml, then delete style.css."
            );
            assert!((notices[0].shown_for - 10.0).abs() < 1e-6);
            assert!(notices[0].warning, "a warning sign, not a success check");
            assert_eq!(fs::read_to_string(&stylesheet).unwrap(), "/* mine */\n");

            // A second window starting in the same process does not show it again.
            let mut second = Offscreen::new(ui, shell::share_settings(host.app()));
            second.start(crate::launch::Initial::Plain(None));
            settle_for(&mut second, Duration::from_millis(300));
            assert!(crate::transfer::dock_notices(second.app()).is_empty());
        },
    );
}
