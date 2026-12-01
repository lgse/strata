// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use strata_desktop::settings::{Preferences, settings_path};
use strata_kit::theme::Rgba8;

use super::{OmarchyRead, is_omarchy_theme_event, omarchy_state_dir, read_omarchy_state};
use crate::{
    App,
    host::offscreen::Offscreen,
    settings_dialog::{PageId, open_settings_tx},
    shell,
    startup::{self, UiThread},
    test_support::PATIENCE,
    theme::tests::{
        pump_glib_for, pump_glib_until, rgb, settle_for, wait_watch_idle, with_isolated_env,
    },
};

const MODULE: &str = "theme::omarchy::tests";

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn write_palette(folder: &Path, accent: &str, atomic: bool) {
    fs::create_dir_all(folder).unwrap();
    let dest = folder.join("colors.toml");
    let path = if atomic {
        folder.join("colors.new")
    } else {
        dest.clone()
    };
    fs::write(
        &path,
        format!("background = \"#112233\"\nforeground = \"#ddeeff\"\naccent = \"{accent}\"\n"),
    )
    .unwrap();
    if atomic {
        fs::rename(path, dest).unwrap();
    }
}

fn switch_symlink(state_dir: &Path, target: &Path) {
    let pending = state_dir.join("next-theme");
    let _ = fs::remove_file(&pending);
    symlink(target, &pending).unwrap();
    fs::rename(pending, state_dir.join("theme")).unwrap();
}

fn seed_omarchy(slug: &str, palette_dir: &Path, accent: &str) -> PathBuf {
    let state = omarchy_state_dir();
    fs::create_dir_all(&state).unwrap();
    fs::write(state.join("theme.name"), format!("{slug}\n")).unwrap();
    write_palette(palette_dir, accent, false);
    switch_symlink(&state, palette_dir);
    state
}

fn wait_idle(h: &mut Offscreen) {
    wait(h, |h| {
        shell::themes(h.app()).all_omarchy_watches_live()
            && shell::themes(h.app()).omarchy_reload_count() >= 1
    });
    wait_watch_idle(
        h,
        |h| shell::themes(h.app()).omarchy_reload_count(),
        |h| shell::themes(h.app()).has_pending_omarchy_refresh(),
    );
}

fn has_el(h: &Offscreen, key: &str) -> bool {
    h.elements().iter().any(|e| e.key.as_deref() == Some(key))
}

#[test]
fn read_omarchy_state_and_event_filter() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join(".local/state/omarchy/current");
    let theme_dir = state.join("theme");
    fs::create_dir_all(&theme_dir).unwrap();

    assert_eq!(read_omarchy_state(&state), OmarchyRead::Removed);
    fs::write(state.join("theme.name"), "  tokyo-night \n").unwrap();
    write_palette(&theme_dir, "#112233", false);
    assert!(
        matches!(read_omarchy_state(&state), OmarchyRead::Present(l) if l.slug == "tokyo-night" && l.colors.contains("#112233"))
    );

    for bad in [
        "",
        "background = '#112233'\nforeground = '#ddeeff'\naccent = '0x7aa2f7'\n",
    ] {
        fs::write(theme_dir.join("colors.toml"), bad).unwrap();
        assert_eq!(read_omarchy_state(&state), OmarchyRead::TransientInvalid);
    }
    fs::remove_dir_all(&theme_dir).unwrap();
    assert_eq!(read_omarchy_state(&state), OmarchyRead::TransientInvalid);
    write_palette(&theme_dir, "#445566", false);
    fs::write(state.join("theme.name"), "   \n").unwrap();
    assert_eq!(read_omarchy_state(&state), OmarchyRead::TransientInvalid);
    fs::remove_file(state.join("theme.name")).unwrap();
    assert_eq!(read_omarchy_state(&state), OmarchyRead::Removed);

    let home = PathBuf::from("/tmp/strata-omarchy-filter");
    let st = home.join(".local/state/omarchy/current");
    for rel in [
        home.clone(),
        st.clone(),
        st.join("theme"),
        st.join("theme.name"),
        st.join("theme/colors.toml"),
    ] {
        assert!(is_omarchy_theme_event(&st, &gio::File::for_path(&rel)));
    }
    for un in [
        st.join("next-theme"),
        st.join("background"),
        home.join(".local/state/other"),
    ] {
        assert!(!is_omarchy_theme_event(&st, &gio::File::for_path(&un)));
    }
}

#[test]
fn symlink_rebind_transient_retention_debounce_stale_guard_and_drop() {
    with_isolated_env(
        &format!("{MODULE}::symlink_rebind_transient_retention_debounce_stale_guard_and_drop"),
        Some("mode = \"omarchy\"\ntheme = \"azure-glow\"\n"),
        &[],
        || {
            let palettes = crate::launch::home_directory().join("palettes");
            let (dir_a, dir_b) = (palettes.join("a"), palettes.join("b"));
            let state = seed_omarchy("theme-a", &dir_a, "#112244");
            write_palette(&dir_b, "#445566", false);
            let (canon_a, canon_b) = (
                fs::canonicalize(&dir_a).unwrap(),
                fs::canonicalize(&dir_b).unwrap(),
            );
            let settings_before = fs::read_to_string(settings_path()).unwrap();

            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x11, 0x22, 0x44));
            wait_idle(&mut host);

            // Switch A -> B rebinds watches; direct & atomic writes reload live.
            switch_symlink(&state, &dir_b);
            wait(&mut host, |h| {
                let t = shell::themes(h.app());
                h.app().look.kit.c.bg_accent == rgb(0x44, 0x55, 0x66)
                    && t.watched_omarchy_theme_directory().as_ref() == Some(&canon_b)
                    && !t.watched_omarchy_directories().contains(&canon_a)
                    && t.all_omarchy_watches_live()
            });
            write_palette(&dir_b, "#778899", false);
            wait(&mut host, |h| {
                h.app().look.kit.c.bg_accent == rgb(0x77, 0x88, 0x99)
            });
            write_palette(&dir_b, "#abcdef", true);
            wait(&mut host, |h| {
                h.app().look.kit.c.bg_accent == rgb(0xab, 0xcd, 0xef)
            });

            // Staged unlink, truncation, and invalid TOML retain last valid palette without rewriting settings.toml.
            let n = shell::themes(host.app()).omarchy_reload_count();
            fs::remove_file(state.join("theme")).unwrap();
            wait(&mut host, |h| {
                shell::themes(h.app()).omarchy_reload_count() > n
            });
            host.turn();
            assert!(
                host.app().look.kit.c.bg_accent == rgb(0xab, 0xcd, 0xef)
                    && shell::themes(host.app()).omarchy_available()
            );

            symlink(&dir_a, state.join("theme")).unwrap();
            wait(&mut host, |h| {
                h.app().look.kit.c.bg_accent == rgb(0x11, 0x22, 0x44)
                    && shell::themes(h.app()).all_omarchy_watches_live()
            });
            for bad in [
                "",
                "background = '#112233'\nforeground = '#ddeeff'\naccent = '0x7aa2f7'\n",
            ] {
                let n = shell::themes(host.app()).omarchy_reload_count();
                fs::write(dir_a.join("colors.toml"), bad).unwrap();
                wait(&mut host, |h| {
                    shell::themes(h.app()).omarchy_reload_count() > n
                });
                host.turn();
                assert!(
                    host.app().look.kit.c.bg_accent == rgb(0x11, 0x22, 0x44)
                        && shell::themes(host.app()).omarchy_available()
                );
            }
            strata_core::storage::writer::flush_at_exit();
            assert_eq!(
                fs::read_to_string(settings_path()).unwrap(),
                settings_before
            );

            // Unrelated files cause zero reloads; rapid burst coalesces into one debounced reload.
            wait_idle(&mut host);
            let before = shell::themes(host.app()).omarchy_reload_count();
            fs::write(state.join("background"), "wallpaper").unwrap();
            settle_for(&mut host, Duration::from_millis(160));
            assert_eq!(shell::themes(host.app()).omarchy_reload_count(), before);

            let ctx = glib::MainContext::default();
            let t0 = Instant::now();
            for acc in ["#101010", "#202020", "#303030", "#404040", "#505050"] {
                write_palette(&dir_a, acc, false);
                while ctx.iteration(false) {}
            }
            if t0.elapsed() < Duration::from_millis(50) {
                assert_eq!(shell::themes(host.app()).omarchy_reload_count(), before);
            }
            wait(&mut host, |h| {
                h.app().look.kit.c.bg_accent == rgb(0x50, 0x50, 0x50)
            });
            settle_for(&mut host, Duration::from_millis(140));
            assert_eq!(shell::themes(host.app()).omarchy_reload_count(), before + 1);

            // Stale async snapshot never overwrites sync reload; drop cancels pending debounce cleanly.
            let bs = shell::themes(host.app()).omarchy_reload_count();
            write_palette(&dir_a, "#445566", false);
            pump_glib_until(|| shell::themes(host.app()).omarchy_reload_count() > bs);
            write_palette(&dir_a, "#778899", false);
            host.runtime().update(|a: &mut App, tx| {
                assert!(shell::reload_omarchy(a));
                shell::follow_look_tx(a, tx);
            });
            host.turn();
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x77, 0x88, 0x99));

            write_palette(&dir_a, "#606060", false);
            wait(&mut host, |h| {
                shell::themes(h.app()).has_pending_omarchy_refresh()
            });
            drop(host);
            pump_glib_for(Duration::from_millis(120));
        },
    );
}

#[test]
fn omarchy_removal_and_recreation_handles_following_and_non_following_modes() {
    with_isolated_env(
        &format!(
            "{MODULE}::omarchy_removal_and_recreation_handles_following_and_non_following_modes"
        ),
        Some("mode = \"omarchy\"\ntheme = \"catppuccin-mocha\"\n"),
        &[],
        || {
            let dir_a = crate::launch::home_directory().join("palettes/a");
            seed_omarchy("theme-a", &dir_a, "#44dd88");

            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let builtin = shell::themes(first.app())
                .library()
                .resolve(Some("catppuccin-mocha"))
                .look()
                .kit
                .c
                .bg_accent;
            first.runtime().update(|a: &mut App, tx| {
                a.settings_dialog.set_page(PageId::Appearance);
                open_settings_tx(a, tx);
            });
            first.turn();
            assert!(has_el(&first, "settings-switch-omarchy"));

            let mut prev = shell::themes(first.app())
                .library()
                .resolve(Some("azure-glow"))
                .clone();
            prev.colors.accent = Rgba8::rgb(0xde, 0x11, 0x99);
            let prev2 = prev.clone();
            first.runtime().update(move |a: &mut App, _| {
                shell::saved(a).set_theme_preview(prev);
            });
            wait_idle(&mut first);
            wait_idle(&mut second);

            // Permanent removal while following clears preview, persists mode="theme", hides switch across windows.
            fs::remove_dir_all(crate::launch::home_directory().join(".local/state/omarchy"))
                .unwrap();
            for h in [&mut first, &mut second] {
                wait(h, |h| {
                    !shell::themes(h.app()).omarchy_available()
                        && shell::preferences(h.app()).mode == "theme"
                        && !shell::saved_previewing(h.app())
                        && h.app().look.kit.c.bg_accent == builtin
                });
            }
            first.turn();
            assert!(!has_el(&first, "settings-switch-omarchy"));
            strata_core::storage::writer::flush_at_exit();
            let saved: Preferences =
                toml::from_str(&fs::read_to_string(settings_path()).unwrap()).unwrap();
            assert_eq!(
                (saved.mode.as_str(), saved.theme.as_str()),
                ("theme", "catppuccin-mocha")
            );

            // Recreating restores switch without forcing mode back; removing while mode="system" preserves mode & preview.
            seed_omarchy("theme-a", &dir_a, "#33bb77");
            wait(&mut first, |h| {
                shell::themes(h.app()).omarchy_available() && has_el(h, "settings-switch-omarchy")
            });
            assert_eq!(shell::preferences(first.app()).mode, "theme");

            first.runtime().update(move |a: &mut App, tx| {
                shell::saved(a).change(|s| s.mode = "system".into());
                shell::saved(a).set_theme_preview(prev2);
                shell::follow_look_tx(a, tx);
            });
            wait_idle(&mut first);
            fs::remove_dir_all(crate::launch::home_directory().join(".local/state/omarchy"))
                .unwrap();
            wait(&mut first, |h| !shell::themes(h.app()).omarchy_available());
            assert!(
                shell::preferences(first.app()).mode == "system"
                    && shell::saved_previewing(first.app())
                    && first.app().look.kit.c.bg_accent == rgb(0xde, 0x11, 0x99)
            );
        },
    );
}
