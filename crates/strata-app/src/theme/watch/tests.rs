// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::symlink,
    path::Path,
    time::{Duration, Instant},
};

use strata_desktop::settings::settings_path;
use strata_kit::theme::{Rgba8, Source, UNKNOWN_ID_FALLBACK};
use strata_test_support::{capture_logs, captured_event};

use crate::{
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process},
    theme::themes_directory,
};

const MODULE: &str = "theme::watch::tests";

fn theme_toml(name: &str, accent: &str) -> String {
    format!(
        "name = \"{name}\"\n\
         background = \"#101820\"\n\
         surface = \"#182430\"\n\
         text = \"#e0ebf5\"\n\
         accent = \"{accent}\"\n\
         danger = \"#e5484d\"\n\
         muted = \"#223344\"\n\
         highlight = \"#2a4055\"\n\
         border = \"#354d66\"\n\
         dim_text = \"#8899aa\"\n"
    )
}

fn write_theme_at(path: &Path, name: &str, accent: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create theme parent dir");
    }
    fs::write(path, theme_toml(name, accent)).expect("write theme file");
}

fn with_isolated_theme_env(test_name: &str, settings_toml: &str, run: impl FnOnce()) {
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

fn wait_for_watch_live(host: &mut Offscreen) {
    assert!(
        host.run_until(PATIENCE, |h| {
            shell::themes(h.app()).custom_reload_count() >= 1
        }),
        "custom theme watcher must arm and complete its initial live refresh"
    );
}

fn settle_for(host: &mut Offscreen, duration: Duration) {
    let deadline = Instant::now() + duration;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if !host.turn() {
            host.wait(remaining.min(Duration::from_millis(10)));
        }
    }
}

fn rgb(r: u8, g: u8, b: u8) -> rune::Color {
    Rgba8::rgb(r, g, b).color()
}

#[test]
fn rewriting_selected_custom_theme_reloads_live_preserves_mid_write_palette_and_drops_on_delete() {
    with_isolated_theme_env(
        "rewriting_selected_custom_theme_reloads_live_preserves_mid_write_palette_and_drops_on_delete",
        "mode = \"theme\"\ntheme = \"live-reload\"\n",
        || {
            let path = themes_directory().join("live-reload.toml");
            write_theme_at(&path, "Live Reload", "#112233");

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x11, 0x22, 0x33));
            wait_for_watch_live(&mut host);

            // Live rewrite updates the active palette without restart.
            write_theme_at(&path, "Live Reload", "#445566");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == rgb(0x44, 0x55, 0x66)
                }),
                "rewriting active custom theme updates Look live"
            );

            // Mid-write truncation retains the last valid palette instead of falling back.
            let reloads = shell::themes(host.app()).custom_reload_count();
            fs::write(&path, "").expect("truncate theme file");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).custom_reload_count() > reloads
                }),
                "truncated write triggers debounced reload"
            );
            host.turn();
            assert_eq!(
                host.app().look.kit.c.bg_accent,
                rgb(0x44, 0x55, 0x66),
                "mid-write truncation keeps the last valid palette"
            );
            assert!(
                shell::themes(host.app())
                    .custom_theme("live-reload")
                    .is_some(),
                "mid-write truncation keeps the active custom theme in Library"
            );

            // Invalid TOML also preserves the palette and logs a warning naming the file.
            let reloads = shell::themes(host.app()).custom_reload_count();
            let logs = capture_logs(|| {
                fs::write(&path, "not valid toml = [").expect("corrupt theme file");
                assert!(
                    host.run_until(PATIENCE, |h| {
                        shell::themes(h.app()).custom_reload_count() > reloads
                    }),
                    "invalid TOML triggers debounced reload"
                );
                host.turn();
            });
            let warning = captured_event(&logs, "invalid custom theme");
            assert!(
                warning.contains("WARN") && warning.contains("live-reload.toml"),
                "warning should mention WARN and filename, got:\n{warning}"
            );
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x44, 0x55, 0x66));
            assert!(
                shell::themes(host.app())
                    .custom_theme("live-reload")
                    .is_some()
            );

            // Writing valid TOML again resumes live updates.
            write_theme_at(&path, "Live Reload", "#778899");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == rgb(0x77, 0x88, 0x99)
                }),
                "valid rewrite after error applies new colors"
            );

            // Actually deleting the file drops the theme from Library and falls back.
            let fallback_accent = shell::themes(host.app())
                .library()
                .resolve(Some(UNKNOWN_ID_FALLBACK))
                .look()
                .kit
                .c
                .bg_accent;
            fs::remove_file(&path).expect("delete custom theme");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).custom_theme("live-reload").is_none()
                        && h.app().look.kit.c.bg_accent == fallback_accent
                }),
                "removing the theme file drops it from Library and falls back cleanly"
            );
        },
    );
}

#[test]
fn rewriting_symlinked_theme_targets_and_dangling_links_reloads_live_and_rebinds_watches() {
    with_isolated_theme_env(
        "rewriting_symlinked_theme_targets_and_dangling_links_reloads_live_and_rebinds_watches",
        "mode = \"theme\"\ntheme = \"linked\"\n",
        || {
            let directory = themes_directory();
            let config = directory.parent().expect("config directory");
            let dotfiles = config.join("dotfiles");
            let generated = config.join("generated");
            for dir in [&directory, &dotfiles, &generated] {
                fs::create_dir_all(dir).expect("create theme dir");
            }
            let canonical_dotfiles = fs::canonicalize(&dotfiles).expect("canonical dotfiles");
            let canonical_generated = fs::canonicalize(&generated).expect("canonical generated");

            write_theme_at(&dotfiles.join("linked.toml"), "Linked", "#112233");
            symlink(dotfiles.join("linked.toml"), directory.join("linked.toml"))
                .expect("symlink linked theme");

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x11, 0x22, 0x33));
            assert_eq!(
                shell::themes(host.app()).watched_linked_directories(),
                vec![canonical_dotfiles.clone()]
            );
            wait_for_watch_live(&mut host);

            // Dangling relative link in a directory not yet watched must bind its canonical parent.
            symlink("../generated/later.toml", directory.join("later.toml"))
                .expect("dangling symlink");
            write_theme_at(&dotfiles.join("linked.toml"), "Linked", "#445566");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == rgb(0x44, 0x55, 0x66)
                        && shell::themes(h.app())
                            .watched_linked_directories()
                            .contains(&canonical_generated)
                }),
                "linked target edit reloads live and dangling link binds canonical parent watch"
            );

            // Once the generator creates the dangling target, Strata loads it live.
            write_theme_at(&generated.join("later.toml"), "Later", "#778899");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).custom_theme("later").is_some()
                }),
                "creating the dangling symlink target loads the theme live"
            );

            host.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.theme = "later".to_owned());
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x77, 0x88, 0x99));

            // Rewriting the generated target updates Look live.
            write_theme_at(&generated.join("later.toml"), "Later", "#aabbcc");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == rgb(0xaa, 0xbb, 0xcc)
                }),
                "rewriting generated symlink target updates Look live"
            );

            // Unrelated files in a watched symlink target folder must not trigger reloads.
            let reloads = shell::themes(host.app()).custom_reload_count();
            fs::write(dotfiles.join("unrelated.toml"), "name = \"Ignored\"\n")
                .expect("unrelated toml in dotfiles");
            fs::write(dotfiles.join("notes.txt"), "ignore me").expect("unrelated file in dotfiles");
            settle_for(&mut host, Duration::from_millis(200));
            assert_eq!(
                shell::themes(host.app()).custom_reload_count(),
                reloads,
                "unrelated files in linked target directories must not schedule reloads"
            );
            assert!(!shell::themes(host.app()).has_pending_custom_refresh());

            // Removing the symlink drops its target directory watch on reload.
            fs::remove_file(directory.join("later.toml")).expect("remove later symlink");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).custom_theme("later").is_none()
                        && !shell::themes(h.app())
                            .watched_linked_directories()
                            .contains(&canonical_generated)
                }),
                "removing a symlink drops its target directory monitor"
            );
            assert_eq!(
                shell::themes(host.app()).watched_linked_directories(),
                vec![canonical_dotfiles]
            );
        },
    );
}

#[test]
fn non_toml_files_are_ignored_and_burst_writes_debounce_into_one_reload() {
    with_isolated_theme_env(
        "non_toml_files_are_ignored_and_burst_writes_debounce_into_one_reload",
        "mode = \"theme\"\ntheme = \"burst\"\n",
        || {
            let directory = themes_directory();
            let theme_path = directory.join("burst.toml");
            write_theme_at(&theme_path, "Burst", "#112233");

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert!(shell::themes(host.app()).has_custom_folder_watch());
            wait_for_watch_live(&mut host);

            // Non-.toml churn in themes/ must not trigger any reload.
            let before = shell::themes(host.app()).custom_reload_count();
            fs::write(directory.join("README.md"), "docs").expect("write readme");
            fs::write(directory.join("burst.toml.swp"), "swap").expect("write swap");
            fs::rename(directory.join("README.md"), directory.join("notes.txt"))
                .expect("rename non-toml");
            fs::remove_file(directory.join("notes.txt")).expect("remove non-toml");
            settle_for(&mut host, Duration::from_millis(200));
            assert_eq!(
                shell::themes(host.app()).custom_reload_count(),
                before,
                "non-.toml events in themes/ must be filtered out"
            );
            assert!(!shell::themes(host.app()).has_pending_custom_refresh());

            // A rapid burst of .toml writes coalesces into a single debounced reload.
            let burst_start = Instant::now();
            for accent in ["#101010", "#202020", "#303030", "#404040", "#505050"] {
                write_theme_at(&theme_path, "Burst", accent);
                host.turn();
            }
            if burst_start.elapsed() < Duration::from_millis(50) {
                assert_eq!(
                    shell::themes(host.app()).custom_reload_count(),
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
                shell::themes(host.app()).custom_reload_count(),
                before + 1,
                "burst writes must coalesce into one reload"
            );
        },
    );
}

#[test]
fn startup_logs_warning_for_invalid_custom_theme_while_loading_valid_siblings() {
    with_isolated_theme_env(
        "startup_logs_warning_for_invalid_custom_theme_while_loading_valid_siblings",
        "mode = \"theme\"\ntheme = \"valid\"\n",
        || {
            let directory = themes_directory();
            fs::create_dir_all(&directory).expect("themes dir");
            fs::write(directory.join("broken.toml"), "not valid toml = [")
                .expect("write broken theme");
            write_theme_at(&directory.join("valid.toml"), "Valid", "#33aa77");

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = None;
            let logs = capture_logs(|| {
                host = Some(Offscreen::new(ui, startup::load_settings()));
            });
            let host = host.expect("host started");

            let warning = captured_event(&logs, "invalid custom theme");
            assert!(
                warning.contains("WARN") && warning.contains("broken.toml"),
                "startup should warn about broken.toml, got:\n{warning}"
            );
            assert!(shell::themes(host.app()).custom_theme("broken").is_none());
            assert!(shell::themes(host.app()).custom_theme("valid").is_some());
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x33, 0xaa, 0x77));
        },
    );
}

#[test]
fn bundled_override_mid_write_keeps_custom_colors_and_deletion_restores_bundled() {
    with_isolated_theme_env(
        "bundled_override_mid_write_keeps_custom_colors_and_deletion_restores_bundled",
        "mode = \"theme\"\ntheme = \"dracula\"\n",
        || {
            let path = themes_directory().join("dracula.toml");
            write_theme_at(&path, "Custom Dracula", "#123456");

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert_eq!(
                shell::themes(host.app())
                    .resolved_theme(shell::preferences(host.app()))
                    .source,
                Source::Custom
            );
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x12, 0x34, 0x56));
            wait_for_watch_live(&mut host);

            // Truncating a bundled override mid-write retains the custom colors without flashing.
            let reloads = shell::themes(host.app()).custom_reload_count();
            fs::write(&path, "").expect("truncate dracula override");
            assert!(host.run_until(PATIENCE, |h| {
                shell::themes(h.app()).custom_reload_count() > reloads
            }));
            host.turn();
            assert_eq!(
                shell::themes(host.app())
                    .resolved_theme(shell::preferences(host.app()))
                    .source,
                Source::Custom
            );
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x12, 0x34, 0x56));

            // Deleting the override restores bundled Dracula.
            fs::remove_file(&path).expect("delete dracula override");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app())
                        .resolved_theme(shell::preferences(h.app()))
                        .source
                        == Source::Bundled
                }),
                "deleting bundled override restores bundled theme"
            );
        },
    );
}

#[test]
fn dropping_watcher_with_pending_debounce_cancels_timer_cleanly() {
    with_isolated_theme_env(
        "dropping_watcher_with_pending_debounce_cancels_timer_cleanly",
        "mode = \"theme\"\ntheme = \"drop-test\"\n",
        || {
            let path = themes_directory().join("drop-test.toml");
            write_theme_at(&path, "Drop Test", "#112233");

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            wait_for_watch_live(&mut host);

            // Arm the 75 ms debounce timer, then drop the host before it fires.
            write_theme_at(&path, "Drop Test", "#445566");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).has_pending_custom_refresh()
                }),
                "writing a custom theme arms the debounce timer"
            );
            drop(host);

            let context = glib::MainContext::default();
            let deadline = Instant::now() + Duration::from_millis(150);
            while Instant::now() < deadline {
                if !context.iteration(false) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        },
    );
}
