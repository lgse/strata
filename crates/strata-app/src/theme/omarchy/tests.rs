// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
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
    test_support::{PATIENCE, in_own_process},
};

const MODULE: &str = "theme::omarchy::tests";

fn rgb(r: u8, g: u8, b: u8) -> rune::Color {
    Rgba8::rgb(r, g, b).color()
}

fn palette_toml(accent: &str) -> String {
    format!("background = \"#112233\"\nforeground = \"#ddeeff\"\naccent = \"{accent}\"\n")
}

fn write_palette(folder: &Path, accent: &str, atomic: bool) {
    fs::create_dir_all(folder).expect("create palette dir");
    let destination = folder.join("colors.toml");
    let path = if atomic {
        folder.join("colors.new")
    } else {
        destination.clone()
    };
    fs::write(&path, palette_toml(accent)).expect("write palette");
    if atomic {
        fs::rename(path, destination).expect("atomic rename palette");
    }
}

fn atomic_switch_symlink(state_dir: &Path, target: &Path) {
    let pending = state_dir.join("next-theme");
    let _ = fs::remove_file(&pending);
    symlink(target, &pending).expect("create next-theme symlink");
    fs::rename(pending, state_dir.join("theme")).expect("atomically switch current/theme");
}

fn seed_omarchy_symlink(slug: &str, palette_dir: &Path, accent: &str) -> PathBuf {
    let state = omarchy_state_dir();
    fs::create_dir_all(&state).expect("create omarchy state dir");
    fs::write(state.join("theme.name"), format!("{slug}\n")).expect("write theme.name");
    write_palette(palette_dir, accent, false);
    atomic_switch_symlink(&state, palette_dir);
    state
}

fn with_isolated_omarchy_env(test_name: &str, settings_toml: &str, run: impl FnOnce()) {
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

fn wait_for_watches_idle(host: &mut Offscreen) {
    assert!(
        host.run_until(PATIENCE, |h| {
            shell::themes(h.app()).all_omarchy_watches_live()
                && shell::themes(h.app()).omarchy_reload_count() >= 1
        }),
        "omarchy watches must arm and finish initial live refresh"
    );
    let mut last_count = shell::themes(host.app()).omarchy_reload_count();
    let mut quiet_since = Instant::now();
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        host.turn();
        let count = shell::themes(host.app()).omarchy_reload_count();
        let pending = shell::themes(host.app()).has_pending_omarchy_refresh();
        if count != last_count || pending {
            last_count = count;
            quiet_since = Instant::now();
        } else if quiet_since.elapsed() >= Duration::from_millis(120) {
            return;
        }
        host.wait(Duration::from_millis(10));
    }
    panic!("omarchy watcher did not settle idle");
}

fn settle_for(host: &mut Offscreen, duration: Duration) {
    let deadline = Instant::now() + duration;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if !host.turn() {
            host.wait(remaining.min(Duration::from_millis(10)));
        }
    }
}

fn has_element(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| el.key.as_deref() == Some(key))
}

#[test]
fn read_omarchy_state_classifies_present_transient_invalid_and_removed() {
    let temp = tempfile::tempdir().expect("temp dir");
    let state = temp.path().join(".local/state/omarchy/current");
    let theme_dir = state.join("theme");
    fs::create_dir_all(&theme_dir).expect("create state");

    // Missing theme.name => Removed.
    assert_eq!(read_omarchy_state(&state), OmarchyRead::Removed);

    // Valid theme.name + valid colors.toml => Present with trimmed slug.
    fs::write(state.join("theme.name"), "  tokyo-night \n").expect("theme.name");
    write_palette(&theme_dir, "#112233", false);
    match read_omarchy_state(&state) {
        OmarchyRead::Present(loaded) => {
            assert_eq!(loaded.slug, "tokyo-night");
            assert!(loaded.colors.contains("#112233"));
        }
        other => panic!("expected Present, got {other:?}"),
    }

    // Truncated colors.toml while theme.name exists => TransientInvalid.
    fs::write(theme_dir.join("colors.toml"), "").expect("truncate colors");
    assert_eq!(read_omarchy_state(&state), OmarchyRead::TransientInvalid);

    // Invalid Quattro color while theme.name exists => TransientInvalid.
    fs::write(
        theme_dir.join("colors.toml"),
        "background = '#112233'\nforeground = '#ddeeff'\naccent = '0x7aa2f7'\n",
    )
    .expect("invalid accent");
    assert_eq!(read_omarchy_state(&state), OmarchyRead::TransientInvalid);

    // Unlinked theme directory while theme.name exists => TransientInvalid.
    fs::remove_dir_all(&theme_dir).expect("remove theme dir");
    assert_eq!(read_omarchy_state(&state), OmarchyRead::TransientInvalid);

    // Empty theme.name (mid-write) => TransientInvalid.
    write_palette(&theme_dir, "#445566", false);
    fs::write(state.join("theme.name"), "   \n").expect("empty theme.name");
    assert_eq!(read_omarchy_state(&state), OmarchyRead::TransientInvalid);

    // Deleted theme.name => Removed.
    fs::remove_file(state.join("theme.name")).expect("remove theme.name");
    assert_eq!(read_omarchy_state(&state), OmarchyRead::Removed);

    // Entire omarchy state tree removed => Removed.
    fs::remove_dir_all(temp.path().join(".local/state/omarchy")).expect("remove omarchy");
    assert_eq!(read_omarchy_state(&state), OmarchyRead::Removed);
}

#[test]
fn omarchy_event_filter_accepts_state_ancestors_and_theme_files_and_ignores_unrelated() {
    let home = PathBuf::from("/tmp/strata-omarchy-filter-home");
    let state = home.join(".local/state/omarchy/current");
    for relevant in [
        home.clone(),
        home.join(".local"),
        home.join(".local/state"),
        home.join(".local/state/omarchy"),
        state.clone(),
        state.join("theme"),
        state.join("theme.name"),
        state.join("theme/colors.toml"),
    ] {
        assert!(
            is_omarchy_theme_event(&state, &gio::File::for_path(&relevant)),
            "expected relevant: {}",
            relevant.display()
        );
    }
    for unrelated in [
        state.join("next-theme"),
        state.join("background"),
        home.join("theme"),
        home.join(".local/share"),
        home.join(".local/state/other"),
    ] {
        assert!(
            !is_omarchy_theme_event(&state, &gio::File::for_path(&unrelated)),
            "expected unrelated: {}",
            unrelated.display()
        );
    }
}

#[test]
fn switching_omarchy_symlinks_rebinds_watches_and_keeps_direct_and_atomic_edits_live() {
    with_isolated_omarchy_env(
        "switching_omarchy_symlinks_rebinds_watches_and_keeps_direct_and_atomic_edits_live",
        "mode = \"omarchy\"\ntheme = \"azure-glow\"\n",
        || {
            let palettes = crate::launch::home_directory().join("palettes");
            let dir_a = palettes.join("a");
            let dir_b = palettes.join("b");
            let state = seed_omarchy_symlink("theme-a", &dir_a, "#112244");
            write_palette(&dir_b, "#445566", false);
            let canonical_a = fs::canonicalize(&dir_a).expect("canonical a");
            let canonical_b = fs::canonicalize(&dir_b).expect("canonical b");

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x11, 0x22, 0x44));
            assert_eq!(
                shell::themes(host.app()).watched_omarchy_theme_directory(),
                Some(canonical_a.clone())
            );
            wait_for_watches_idle(&mut host);

            // Switch A -> B, verify watch rebinds from A to B, then test direct & atomic edits.
            for (
                target,
                canonical,
                other,
                initial,
                direct_hex,
                direct_rgb,
                atomic_hex,
                atomic_rgb,
            ) in [
                (
                    &dir_b,
                    &canonical_b,
                    &canonical_a,
                    rgb(0x44, 0x55, 0x66),
                    "#778899",
                    rgb(0x77, 0x88, 0x99),
                    "#abcdef",
                    rgb(0xab, 0xcd, 0xef),
                ),
                (
                    &dir_a,
                    &canonical_a,
                    &canonical_b,
                    rgb(0x11, 0x22, 0x44),
                    "#aabbcc",
                    rgb(0xaa, 0xbb, 0xcc),
                    "#123456",
                    rgb(0x12, 0x34, 0x56),
                ),
            ] {
                atomic_switch_symlink(&state, target);
                assert!(
                    host.run_until(PATIENCE, |h| {
                        h.app().look.kit.c.bg_accent == initial
                            && shell::themes(h.app())
                                .watched_omarchy_theme_directory()
                                .as_ref()
                                == Some(canonical)
                            && !shell::themes(h.app())
                                .watched_omarchy_directories()
                                .contains(other)
                            && shell::themes(h.app()).all_omarchy_watches_live()
                    }),
                    "symlink switch must rebind watch to {} and drop {}",
                    canonical.display(),
                    other.display()
                );

                write_palette(target, direct_hex, false);
                assert!(
                    host.run_until(PATIENCE, |h| h.app().look.kit.c.bg_accent == direct_rgb),
                    "direct edit to rebound colors.toml must live-reload"
                );

                write_palette(target, atomic_hex, true);
                assert!(
                    host.run_until(PATIENCE, |h| h.app().look.kit.c.bg_accent == atomic_rgb),
                    "atomic replacement of rebound colors.toml must live-reload"
                );
            }

            // Unrelated files in current/ and the active theme target must not trigger reloads.
            wait_for_watches_idle(&mut host);
            let before = shell::themes(host.app()).omarchy_reload_count();
            fs::write(state.join("background"), "wallpaper").expect("write background");
            fs::write(dir_a.join("wallpaper.png"), "png").expect("write wallpaper");
            settle_for(&mut host, Duration::from_millis(200));
            assert_eq!(
                shell::themes(host.app()).omarchy_reload_count(),
                before,
                "unrelated files must not schedule Omarchy reloads"
            );
        },
    );
}

#[test]
fn staged_switch_unlink_truncation_and_invalid_toml_retain_palette_without_flashing() {
    with_isolated_omarchy_env(
        "staged_switch_unlink_truncation_and_invalid_toml_retain_palette_without_flashing",
        "mode = \"omarchy\"\ntheme = \"azure-glow\"\n",
        || {
            let palettes = crate::launch::home_directory().join("palettes");
            let dir_a = palettes.join("a");
            let dir_b = palettes.join("b");
            let state = seed_omarchy_symlink("theme-a", &dir_a, "#445566");
            write_palette(&dir_b, "#556677", false);
            let settings_before = fs::read_to_string(settings_path()).expect("read settings");

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x44, 0x55, 0x66));
            wait_for_watches_idle(&mut host);

            // 1. Briefly unlinking current/theme retains the last valid Omarchy palette.
            let reloads = shell::themes(host.app()).omarchy_reload_count();
            fs::remove_file(state.join("theme")).expect("unlink current/theme");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).omarchy_reload_count() > reloads
                }),
                "unlinking current/theme triggers a debounced read"
            );
            host.turn();
            assert_eq!(
                host.app().look.kit.c.bg_accent,
                rgb(0x44, 0x55, 0x66),
                "unlinked current/theme during staged switch must not flash to built-in"
            );
            assert!(shell::themes(host.app()).omarchy_available());
            assert_eq!(shell::preferences(host.app()).mode, "omarchy");

            // Restoring current/theme to B resumes live updates.
            symlink(&dir_b, state.join("theme")).expect("relink current/theme to B");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == rgb(0x55, 0x66, 0x77)
                        && shell::themes(h.app()).all_omarchy_watches_live()
                }),
                "relinking current/theme to B applies B live"
            );

            // 2. Truncating colors.toml mid-write retains #556677.
            let reloads = shell::themes(host.app()).omarchy_reload_count();
            fs::write(dir_b.join("colors.toml"), "").expect("truncate colors.toml");
            assert!(host.run_until(PATIENCE, |h| {
                shell::themes(h.app()).omarchy_reload_count() > reloads
            }));
            host.turn();
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x55, 0x66, 0x77));
            assert!(shell::themes(host.app()).omarchy_available());

            // 3. Invalid Quattro colors retain #556677.
            let reloads = shell::themes(host.app()).omarchy_reload_count();
            fs::write(
                dir_b.join("colors.toml"),
                "background = '#112233'\nforeground = '#ddeeff'\naccent = '0x7aa2f7'\n",
            )
            .expect("write invalid colors.toml");
            assert!(host.run_until(PATIENCE, |h| {
                shell::themes(h.app()).omarchy_reload_count() > reloads
            }));
            host.turn();
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x55, 0x66, 0x77));
            assert!(shell::themes(host.app()).omarchy_available());
            assert_eq!(shell::preferences(host.app()).mode, "omarchy");

            // Settings file was never rewritten during any transient state.
            strata_core::storage::writer::flush_at_exit();
            assert_eq!(
                fs::read_to_string(settings_path()).expect("settings after staged switch"),
                settings_before
            );

            // Writing valid colors.toml again applies the new palette live.
            write_palette(&dir_b, "#8899aa", false);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == rgb(0x88, 0x99, 0xaa)
                }),
                "valid colors.toml after invalid write resumes live reload"
            );
        },
    );
}

#[test]
fn permanent_omarchy_removal_persists_theme_mode_clears_preview_restores_builtin_and_hides_switch()
{
    with_isolated_omarchy_env(
        "permanent_omarchy_removal_persists_theme_mode_clears_preview_restores_builtin_and_hides_switch",
        "mode = \"omarchy\"\ntheme = \"catppuccin-mocha\"\n",
        || {
            let palettes = crate::launch::home_directory().join("palettes");
            let dir_a = palettes.join("a");
            seed_omarchy_symlink("theme-a", &dir_a, "#44dd88");

            let ui = UiThread::claim().expect("ui thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let builtin_accent = shell::themes(first.app())
                .library()
                .resolve(Some("catppuccin-mocha"))
                .look()
                .kit
                .c
                .bg_accent;
            assert_eq!(first.app().look.kit.c.bg_accent, rgb(0x44, 0xdd, 0x88));
            assert_eq!(second.app().look.kit.c.bg_accent, rgb(0x44, 0xdd, 0x88));

            // Open Appearance settings in Window 1 and verify the Omarchy switch is shown.
            first.runtime().update(|app: &mut App, tx| {
                app.settings_dialog.set_page(PageId::Appearance);
                open_settings_tx(app, tx);
            });
            first.turn();
            assert!(
                has_element(&first, "settings-switch-omarchy"),
                "Follow Omarchy switch must be visible while Omarchy is available"
            );

            // Install an active theme preview (as from another window's theme editor).
            let mut preview = shell::themes(first.app())
                .library()
                .resolve(Some("azure-glow"))
                .clone();
            preview.colors.accent = Rgba8::rgb(0xde, 0x11, 0x99);
            first.runtime().update(move |app: &mut App, _| {
                shell::saved(app).set_theme_preview(preview);
            });
            assert!(shell::saved_previewing(first.app()));
            wait_for_watches_idle(&mut first);
            wait_for_watches_idle(&mut second);

            // Permanently delete ~/.local/state/omarchy while both windows are running.
            fs::remove_dir_all(crate::launch::home_directory().join(".local/state/omarchy"))
                .expect("remove omarchy state tree");

            for host in [&mut first, &mut second] {
                assert!(
                    host.run_until(PATIENCE, |h| {
                        !shell::themes(h.app()).omarchy_available()
                            && shell::preferences(h.app()).mode == "theme"
                            && !shell::saved_previewing(h.app())
                            && h.app().look.kit.c.bg_accent == builtin_accent
                    }),
                    "permanent Omarchy removal must clear preview, set mode=theme, and restore built-in theme across windows"
                );
            }
            first.turn();
            assert!(
                !has_element(&first, "settings-switch-omarchy"),
                "Follow Omarchy switch must hide once Omarchy is removed"
            );

            // Verify mode = "theme" was persisted to settings.toml on disk.
            strata_core::storage::writer::flush_at_exit();
            let saved_text = fs::read_to_string(settings_path()).expect("read settings.toml");
            let saved: Preferences = toml::from_str(&saved_text).expect("parse settings.toml");
            assert_eq!(saved.mode, "theme");
            assert_eq!(saved.theme, "catppuccin-mocha");

            // Recreating ~/.local/state/omarchy later restores availability via ancestor watches
            // without forcing mode back from "theme".
            seed_omarchy_symlink("theme-a", &dir_a, "#33bb77");
            assert!(
                first.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).omarchy_available()
                        && has_element(h, "settings-switch-omarchy")
                }),
                "recreating Omarchy state tree must restore availability live"
            );
            assert_eq!(shell::preferences(first.app()).mode, "theme");
            assert_eq!(first.app().look.kit.c.bg_accent, builtin_accent);
        },
    );
}

#[test]
fn removing_omarchy_while_not_following_hides_switch_without_clobbering_mode_or_preview() {
    with_isolated_omarchy_env(
        "removing_omarchy_while_not_following_hides_switch_without_clobbering_mode_or_preview",
        "mode = \"system\"\ntheme = \"catppuccin-mocha\"\n",
        || {
            let palettes = crate::launch::home_directory().join("palettes");
            let dir_a = palettes.join("a");
            seed_omarchy_symlink("theme-a", &dir_a, "#44dd88");

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert!(shell::themes(host.app()).omarchy_available());
            assert_eq!(shell::preferences(host.app()).mode, "system");

            let mut preview = shell::themes(host.app())
                .library()
                .resolve(Some("azure-glow"))
                .clone();
            preview.colors.accent = Rgba8::rgb(0xde, 0x11, 0x99);
            host.runtime().update(move |app: &mut App, tx| {
                shell::saved(app).set_theme_preview(preview);
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0xde, 0x11, 0x99));
            wait_for_watches_idle(&mut host);

            fs::remove_dir_all(crate::launch::home_directory().join(".local/state/omarchy"))
                .expect("remove omarchy");
            assert!(
                host.run_until(PATIENCE, |h| !shell::themes(h.app()).omarchy_available()),
                "omarchy becomes unavailable when deleted"
            );
            assert_eq!(shell::preferences(host.app()).mode, "system");
            assert!(shell::saved_previewing(host.app()));
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0xde, 0x11, 0x99));
        },
    );
}

#[test]
fn burst_omarchy_writes_debounce_into_one_reload_and_drop_cancels_pending_timer() {
    with_isolated_omarchy_env(
        "burst_omarchy_writes_debounce_into_one_reload_and_drop_cancels_pending_timer",
        "mode = \"omarchy\"\ntheme = \"azure-glow\"\n",
        || {
            let palettes = crate::launch::home_directory().join("palettes");
            let dir_a = palettes.join("a");
            seed_omarchy_symlink("theme-a", &dir_a, "#112233");

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            wait_for_watches_idle(&mut host);
            let before = shell::themes(host.app()).omarchy_reload_count();

            // Pump only ready GLib sources during the burst so timer re-arming stays inside 75 ms.
            let context = glib::MainContext::default();
            let burst_start = Instant::now();
            for accent in ["#101010", "#202020", "#303030", "#404040", "#505050"] {
                write_palette(&dir_a, accent, false);
                while context.iteration(false) {}
            }
            if burst_start.elapsed() < Duration::from_millis(50) {
                assert_eq!(
                    shell::themes(host.app()).omarchy_reload_count(),
                    before,
                    "75 ms debounce must hold back immediate reload during a burst"
                );
            }
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == rgb(0x50, 0x50, 0x50)
                }),
                "debounced reload applies the final palette from the burst"
            );
            settle_for(&mut host, Duration::from_millis(150));
            assert_eq!(
                shell::themes(host.app()).omarchy_reload_count(),
                before + 1,
                "burst writes must coalesce into one reload"
            );

            // Arm the 75 ms debounce timer, then drop the host before it fires.
            write_palette(&dir_a, "#606060", false);
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).has_pending_omarchy_refresh()
                }),
                "editing colors.toml arms the debounce timer"
            );
            drop(host);

            let deadline = Instant::now() + Duration::from_millis(150);
            while Instant::now() < deadline {
                if !context.iteration(false) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        },
    );
}

#[test]
fn stale_queued_omarchy_snapshot_does_not_overwrite_newer_synchronous_reload() {
    with_isolated_omarchy_env(
        "stale_queued_omarchy_snapshot_does_not_overwrite_newer_synchronous_reload",
        "mode = \"omarchy\"\ntheme = \"azure-glow\"\n",
        || {
            let palettes = crate::launch::home_directory().join("palettes");
            let dir_a = palettes.join("a");
            seed_omarchy_symlink("theme-a", &dir_a, "#112233");

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x11, 0x22, 0x33));
            wait_for_watches_idle(&mut host);

            // Queue an async watcher snapshot for #445566 by pumping only GLib (not Rune poll).
            let before = shell::themes(host.app()).omarchy_reload_count();
            write_palette(&dir_a, "#445566", false);
            let context = glib::MainContext::default();
            let deadline = Instant::now() + PATIENCE;
            while shell::themes(host.app()).omarchy_reload_count() == before {
                assert!(
                    Instant::now() < deadline,
                    "watcher reload for #445566 must queue its snapshot"
                );
                if !context.iteration(false) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }

            // Before draining the inbox, write #778899 and synchronously reload.
            write_palette(&dir_a, "#778899", false);
            host.runtime().update(|app: &mut App, tx| {
                assert!(shell::reload_omarchy(app));
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x77, 0x88, 0x99));

            // Draining the inbox must discard the stale #445566 snapshot.
            host.turn();
            assert_eq!(
                host.app().look.kit.c.bg_accent,
                rgb(0x77, 0x88, 0x99),
                "stale queued Omarchy snapshot must not overwrite newer synchronous reload"
            );
        },
    );
}
