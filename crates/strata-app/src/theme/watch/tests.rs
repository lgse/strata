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

use super::resolve_theme_link;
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

fn wait_for_watch_idle(host: &mut Offscreen) {
    let mut last_count = shell::themes(host.app()).custom_reload_count();
    let mut quiet_since = Instant::now();
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        host.turn();
        let count = shell::themes(host.app()).custom_reload_count();
        let pending = shell::themes(host.app()).has_pending_custom_refresh();
        if count != last_count || pending {
            last_count = count;
            quiet_since = Instant::now();
        } else if quiet_since.elapsed() >= Duration::from_millis(120) {
            return;
        }
        host.wait(Duration::from_millis(10));
    }
    panic!("custom theme watcher did not settle idle");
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
            wait_for_watch_idle(&mut host);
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
                vec![canonical_dotfiles.clone()]
            );

            // Multi-hop dangling symlink chain resolves through every hop to the target folder.
            symlink(
                "../generated/chain-target.toml",
                dotfiles.join("chain.toml"),
            )
            .expect("second hop dangling symlink");
            symlink("../dotfiles/chain.toml", directory.join("chained.toml"))
                .expect("first hop symlink");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app())
                        .watched_linked_directories()
                        .contains(&canonical_generated)
                }),
                "multi-hop dangling symlink chain binds the final target directory"
            );

            write_theme_at(&generated.join("chain-target.toml"), "Chained", "#224466");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).custom_theme("chained").is_some()
                }),
                "creating the final target of a multi-hop dangling chain loads the theme live"
            );
            host.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.theme = "chained".to_owned());
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x22, 0x44, 0x66));

            write_theme_at(&generated.join("chain-target.toml"), "Chained", "#88aa22");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == rgb(0x88, 0xaa, 0x22)
                }),
                "rewriting the final target of a multi-hop chain reloads Look live"
            );
            assert!(
                shell::themes(host.app())
                    .watched_linked_directories()
                    .contains(&canonical_dotfiles)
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
            wait_for_watch_idle(&mut host);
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
            // Pump ready GLib sources directly (not full Rune frames) so timer re-arming stays
            // well inside the 75 ms debounce window even under debug CI load.
            let context = glib::MainContext::default();
            let burst_start = Instant::now();
            for accent in ["#101010", "#202020", "#303030", "#404040", "#505050"] {
                write_theme_at(&theme_path, "Burst", accent);
                while context.iteration(false) {}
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

#[test]
fn external_creation_of_themes_directory_after_startup_loads_and_watches_themes() {
    with_isolated_theme_env(
        "external_creation_of_themes_directory_after_startup_loads_and_watches_themes",
        "mode = \"theme\"\ntheme = \"azure-glow\"\n",
        || {
            let directory = themes_directory();
            assert!(
                !directory.exists(),
                "themes directory must be absent at start"
            );

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert!(!shell::themes(host.app()).has_custom_folder_watch());
            assert!(shell::themes(host.app()).has_custom_ancestor_watch());
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).is_custom_ancestor_watch_live()
                }),
                "ancestor watch must arm while themes/ does not exist"
            );

            // Externally creating themes/ and dropping a .toml theme promotes the watch and loads it.
            let external = directory.join("external.toml");
            write_theme_at(&external, "External", "#22aa44");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).has_custom_folder_watch()
                        && !shell::themes(h.app()).has_custom_ancestor_watch()
                        && shell::themes(h.app()).custom_theme("external").is_some()
                }),
                "external creation of themes/ promotes ancestor watch and loads new theme"
            );

            host.runtime().update(|app, tx| {
                shell::saved(app).change(|s| s.theme = "external".to_owned());
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x22, 0xaa, 0x44));

            // Subsequent edits inside the newly promoted themes/ directory reload live.
            write_theme_at(&external, "External", "#cc4488");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == rgb(0xcc, 0x44, 0x88)
                }),
                "editing a theme inside an externally created themes/ directory reloads live"
            );
        },
    );
}

#[test]
fn resolve_theme_link_follows_multi_hop_dangling_chains_and_rejects_loops() {
    let temp = tempfile::tempdir().expect("temp dir");
    let themes = temp.path().join("themes");
    let dotfiles = temp.path().join("dotfiles");
    let generated = temp.path().join("generated");
    for dir in [&themes, &dotfiles, &generated] {
        fs::create_dir_all(dir).expect("create dir");
    }

    // Two-hop dangling chain: themes/live.toml -> dotfiles/current.toml -> ../generated/theme.toml
    symlink("../generated/theme.toml", dotfiles.join("current.toml")).expect("hop 2");
    symlink(dotfiles.join("current.toml"), themes.join("live.toml")).expect("hop 1");
    let expected = fs::canonicalize(&generated)
        .expect("canonical generated")
        .join("theme.toml");
    assert_eq!(
        resolve_theme_link(&themes.join("live.toml")),
        Some(expected),
        "multi-hop dangling chain resolves to canonical parent + final target name"
    );

    // Symlink loop: loop-a.toml <-> loop-b.toml must terminate and return None.
    symlink(dotfiles.join("loop-b.toml"), dotfiles.join("loop-a.toml")).expect("loop a");
    symlink(dotfiles.join("loop-a.toml"), dotfiles.join("loop-b.toml")).expect("loop b");
    symlink(dotfiles.join("loop-a.toml"), themes.join("cycle.toml")).expect("cycle link");
    assert_eq!(
        resolve_theme_link(&themes.join("cycle.toml")),
        None,
        "cyclic symlinks return None without hanging"
    );
}

#[test]
fn stale_queued_watcher_snapshot_does_not_overwrite_newer_synchronous_reload() {
    with_isolated_theme_env(
        "stale_queued_watcher_snapshot_does_not_overwrite_newer_synchronous_reload",
        "mode = \"theme\"\ntheme = \"stale\"\n",
        || {
            let path = themes_directory().join("stale.toml");
            write_theme_at(&path, "Stale", "#112233");

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x11, 0x22, 0x33));
            wait_for_watch_idle(&mut host);

            // Trigger an async watcher reload for #445566 and pump only GLib so the `later.then`
            // closure is queued in the window inbox without yet executing in Rune's poll.
            let before = shell::themes(host.app()).custom_reload_count();
            write_theme_at(&path, "Stale", "#445566");
            let context = glib::MainContext::default();
            let deadline = Instant::now() + PATIENCE;
            while shell::themes(host.app()).custom_reload_count() == before {
                assert!(
                    Instant::now() < deadline,
                    "watcher reload for #445566 must queue its snapshot"
                );
                if !context.iteration(false) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }

            // Before the queued closure runs, write #778899 and synchronously reload.
            write_theme_at(&path, "Stale", "#778899");
            host.runtime().update(|app, tx| {
                assert!(shell::reload_custom_themes(app));
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x77, 0x88, 0x99));

            // Draining the inbox must discard the stale #445566 snapshot instead of reverting Look.
            host.turn();
            assert_eq!(
                host.app().look.kit.c.bg_accent,
                rgb(0x77, 0x88, 0x99),
                "stale queued watcher snapshot must not overwrite newer synchronous reload"
            );
            assert_eq!(
                shell::themes(host.app())
                    .custom_theme("stale")
                    .expect("stale theme")
                    .colors
                    .accent,
                Rgba8::rgb(0x77, 0x88, 0x99)
            );
        },
    );
}
