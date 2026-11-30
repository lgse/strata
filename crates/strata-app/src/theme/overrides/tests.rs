// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::symlink,
    path::Path,
    time::{Duration, Instant},
};

use strata_core::storage;
use strata_desktop::settings::settings_path;
use strata_kit::{slots, theme::Rgba8};
use strata_test_support::{capture_logs, captured_event};

use super::{
    legacy_stylesheet_path, migrate_legacy_stylesheet_in, overrides_path, resolve_link_targets,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process},
};

const MODULE: &str = "theme::overrides::tests";

fn rgb(r: u8, g: u8, b: u8) -> rune::Color {
    Rgba8::rgb(r, g, b).color()
}

fn with_isolated_overrides_env(test_name: &str, settings_toml: Option<&str>, run: impl FnOnce()) {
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
            if let Some(contents) = settings_toml {
                let path = settings_path();
                fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
                fs::write(&path, contents).expect("write settings");
            }
            run();
        },
    );
}

fn wait_for_watch_idle(host: &mut Offscreen) {
    assert!(
        host.run_until(PATIENCE, |h| {
            let themes = shell::themes(h.app());
            themes.is_overrides_folder_watch_live()
                && themes.all_overrides_linked_watches_live()
                && themes.overrides_reload_count() >= 1
        }),
        "overrides watcher must arm and complete its initial live refresh"
    );
    let mut last_count = shell::themes(host.app()).overrides_reload_count();
    let mut quiet_since = Instant::now();
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        host.turn();
        let themes = shell::themes(host.app());
        let count = themes.overrides_reload_count();
        let pending = themes.has_pending_overrides_refresh();
        if count != last_count || pending {
            last_count = count;
            quiet_since = Instant::now();
        } else if quiet_since.elapsed() >= Duration::from_millis(120) {
            return;
        }
        host.wait(Duration::from_millis(10));
    }
    panic!("overrides watcher did not settle idle");
}

fn settle_for(host: &mut Offscreen, duration: Duration) {
    let deadline = Instant::now() + duration;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if !host.turn() {
            host.wait(remaining.min(Duration::from_millis(10)));
        }
    }
}

fn write_atomic(path: &Path, contents: &[u8]) {
    let parent = path.parent().expect("parent dir");
    fs::create_dir_all(parent).expect("create parent dir");
    let tmp = parent.join(".atomic-test.tmp");
    fs::write(&tmp, contents).expect("write temp file");
    fs::rename(&tmp, path).expect("atomic rename");
}

#[test]
fn startup_loads_overrides_after_params_and_across_theme_modes() {
    with_isolated_overrides_env(
        "startup_loads_overrides_after_params_and_across_theme_modes",
        Some(
            "mode = \"theme\"\n\
             theme = \"catppuccin-mocha\"\n\
             corner_roundness = \"none\"\n\
             element_glow = true\n",
        ),
        || {
            // Also seed Omarchy state so we can verify overrides apply on top of Omarchy too.
            let omarchy_state =
                crate::launch::home_directory().join(".local/state/omarchy/current");
            let omarchy_theme = omarchy_state.join("theme");
            fs::create_dir_all(&omarchy_theme).expect("omarchy theme dir");
            fs::write(omarchy_state.join("theme.name"), "demo-omarchy\n").expect("theme.name");
            fs::write(
                omarchy_theme.join("colors.toml"),
                "background = \"#111111\"\nforeground = \"#eeeeee\"\naccent = \"#3399ff\"\n",
            )
            .expect("colors.toml");

            fs::write(
                overrides_path(),
                "radius.md = 13\n\
                 glow.on = false\n\
                 color.border_focus = \"#ff9e64\"\n\
                 \n\
                 [dark]\n\
                 color.bg_base = \"#101018\"\n\
                 \n\
                 [light]\n\
                 color.bg_base = \"#f5f5fa\"\n",
            )
            .expect("write overrides.toml");

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());

            // Unscoped overrides win over corner_roundness = "none" and element_glow = true,
            // and [dark] applies on a dark theme.
            assert_eq!(host.app().look.kit.radius.md, 13.0);
            assert!(!host.app().look.glow.on);
            assert_eq!(host.app().look.kit.c.border_focus, rgb(0xff, 0x9e, 0x64));
            assert_eq!(host.app().look.kit.c.bg_base, rgb(0x10, 0x10, 0x18));

            // Switching to a light theme applies [light] instead of [dark].
            host.runtime().update(|app: &mut App, tx| {
                shell::saved(app).change(|prefs| prefs.theme = "catppuccin-latte".to_owned());
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(host.app().look.kit.radius.md, 13.0);
            assert_eq!(host.app().look.kit.c.border_focus, rgb(0xff, 0x9e, 0x64));
            assert_eq!(host.app().look.kit.c.bg_base, rgb(0xf5, 0xf5, 0xfa));

            // Theme-editor live preview still receives user overrides on top.
            let mut preview = shell::themes(host.app())
                .library()
                .resolve(Some("tokyo-night"))
                .clone();
            preview.colors.accent = Rgba8::rgb(0xaa, 0xbb, 0xcc);
            host.runtime().update(move |app: &mut App, tx| {
                shell::saved(app).set_theme_preview(preview);
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0xaa, 0xbb, 0xcc));
            assert_eq!(host.app().look.kit.c.border_focus, rgb(0xff, 0x9e, 0x64));
            assert_eq!(host.app().look.kit.c.bg_base, rgb(0x10, 0x10, 0x18));

            // Omarchy mode also receives user overrides on top.
            host.runtime().update(|app: &mut App, tx| {
                shell::saved(app).clear_theme_preview();
                shell::saved(app).change(|prefs| prefs.mode = "omarchy".to_owned());
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x33, 0x99, 0xff));
            assert_eq!(host.app().look.kit.c.border_focus, rgb(0xff, 0x9e, 0x64));
            assert_eq!(host.app().look.kit.c.bg_base, rgb(0x10, 0x10, 0x18));
        },
    );
}

#[test]
fn startup_migrates_legacy_style_css_once_and_preserves_source() {
    with_isolated_overrides_env(
        "startup_migrates_legacy_style_css_once_and_preserves_source",
        Some("mode = \"theme\"\ntheme = \"tokyo-night\"\n"),
        || {
            let legacy_css = "\
.file-list row { border-radius: 3px; }
.sidebar-row.active { background-color: #112233; }
.sidebar-row.active image { color: #445566; }
";
            let style_file = legacy_stylesheet_path();
            let overrides_file = overrides_path();
            fs::write(&style_file, legacy_css).expect("write legacy style.css");
            assert!(!overrides_file.exists());

            let ui = UiThread::claim().expect("ui thread");
            let mut first = None;
            let logs = capture_logs(|| {
                first = Some(Offscreen::new(ui, startup::load_settings()));
            });
            let first = first.expect("first window");

            // Migration created overrides.toml, applied it immediately, and kept style.css intact.
            assert!(overrides_file.is_file(), "overrides.toml must be written");
            assert_eq!(
                fs::read_to_string(&style_file).expect("read style.css"),
                legacy_css,
                "migration must never modify or delete style.css"
            );
            assert_eq!(
                slots::sidebar::selected_fill(&first.app().look),
                rgb(0x11, 0x22, 0x33)
            );
            assert_eq!(
                slots::sidebar::selected_icon(&first.app().look),
                rgb(0x44, 0x55, 0x66)
            );
            let warning = captured_event(&logs, "could not migrate legacy style.css rule");
            assert!(
                warning.contains("WARN") && warning.contains(".file-list row"),
                "unconverted rule should log WARN naming selector, got:\n{warning}"
            );

            // Deleting overrides.toml and opening a sibling window must not re-run migration
            // or duplicate warnings in the same process.
            fs::remove_file(&overrides_file).expect("remove overrides.toml");
            let mut second = None;
            let second_logs = capture_logs(|| {
                second = Some(Offscreen::new(ui, shell::share_settings(first.app())));
            });
            let _second = second.expect("second window");
            assert!(
                !overrides_file.exists(),
                "sibling window must not re-migrate after overrides.toml was deleted"
            );
            assert!(
                !second_logs.contains("could not migrate legacy style.css rule"),
                "sibling window must not re-emit migration warnings, got:\n{second_logs}"
            );
        },
    );
}

#[test]
fn migration_never_overwrites_existing_file_or_dangling_symlink_and_skips_empty_conversion() {
    // 1. Existing regular overrides.toml is never overwritten.
    let dir_existing = tempfile::tempdir().expect("tempdir");
    let existing_toml = "radius.md = 9\n";
    fs::write(dir_existing.path().join("overrides.toml"), existing_toml).expect("existing");
    fs::write(
        dir_existing.path().join("style.css"),
        ".sidebar-row.active { background: #abcdef; }\n",
    )
    .expect("style.css");
    migrate_legacy_stylesheet_in(dir_existing.path());
    assert_eq!(
        fs::read_to_string(dir_existing.path().join("overrides.toml")).expect("read existing"),
        existing_toml
    );

    // 2. Existing dangling symlink at overrides.toml is never overwritten or replaced.
    let dir_dangling = tempfile::tempdir().expect("tempdir");
    let dangling_link = dir_dangling.path().join("overrides.toml");
    symlink(
        dir_dangling.path().join("missing-target.toml"),
        &dangling_link,
    )
    .expect("dangling symlink");
    fs::write(
        dir_dangling.path().join("style.css"),
        ".sidebar-row.active { background: #abcdef; }\n",
    )
    .expect("style.css");
    migrate_legacy_stylesheet_in(dir_dangling.path());
    assert!(
        fs::symlink_metadata(&dangling_link)
            .expect("symlink metadata")
            .file_type()
            .is_symlink(),
        "dangling symlink at overrides.toml must stay untouched"
    );
    assert!(
        !dir_dangling.path().join("missing-target.toml").exists(),
        "migration must not write through a dangling symlink"
    );

    // 3. A stylesheet with zero convertible rules writes no overrides.toml and warns.
    let dir_unconvertible = tempfile::tempdir().expect("tempdir");
    fs::write(
        dir_unconvertible.path().join("style.css"),
        "label { color: red; }\n",
    )
    .expect("style.css");
    let logs = capture_logs(|| {
        migrate_legacy_stylesheet_in(dir_unconvertible.path());
    });
    assert!(
        !dir_unconvertible.path().join("overrides.toml").exists(),
        "empty conversion must not create overrides.toml"
    );
    let warning = captured_event(&logs, "could not migrate legacy style.css rule");
    assert!(
        warning.contains("WARN") && warning.contains("label"),
        "unconvertible stylesheet should warn about skipped rules, got:\n{warning}"
    );
}

#[test]
fn live_reload_partial_apply_warnings_unreadable_and_deletion_reset() {
    with_isolated_overrides_env(
        "live_reload_partial_apply_warnings_unreadable_and_deletion_reset",
        Some("mode = \"theme\"\ntheme = \"tokyo-night\"\ncorner_roundness = \"none\"\n"),
        || {
            let path = overrides_path();
            fs::write(&path, "color.border_focus = \"#112233\"\nradius.md = 11\n")
                .expect("write initial overrides");

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            let base_look = shell::themes(host.app())
                .library()
                .resolve(Some("tokyo-night"))
                .look();
            assert_eq!(host.app().look.kit.c.border_focus, rgb(0x11, 0x22, 0x33));
            assert_eq!(host.app().look.kit.radius.md, 11.0);
            wait_for_watch_idle(&mut host);

            // Direct edit updates Look live.
            fs::write(&path, "color.border_focus = \"#445566\"\nradius.md = 14\n")
                .expect("direct edit");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.border_focus == rgb(0x44, 0x55, 0x66)
                        && h.app().look.kit.radius.md == 14.0
                }),
                "direct edit to overrides.toml must reload live"
            );

            // Atomic write-and-rename updates Look live.
            write_atomic(&path, b"color.border_focus = \"#22aa88\"\nradius.md = 12\n");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.border_focus == rgb(0x22, 0xaa, 0x88)
                        && h.app().look.kit.radius.md == 12.0
                }),
                "atomic rename of overrides.toml must reload live"
            );

            // Invalid rules log tracing::warn! while still partially applying valid rows.
            wait_for_watch_idle(&mut host);
            let reloads = shell::themes(host.app()).overrides_reload_count();
            let logs = capture_logs(|| {
                fs::write(
                    &path,
                    "color.border_focus = \"#778899\"\n\
                     not.a.real.token = 42\n\
                     broken = [\n",
                )
                .expect("write partial invalid overrides");
                assert!(
                    host.run_until(PATIENCE, |h| {
                        shell::themes(h.app()).overrides_reload_count() > reloads
                            && h.app().look.kit.c.border_focus == rgb(0x77, 0x88, 0x99)
                    }),
                    "partially invalid overrides must still apply valid rows live"
                );
            });
            let warning = captured_event(&logs, "invalid overrides.toml rule");
            assert!(
                warning.contains("WARN") && warning.contains("overrides.toml"),
                "invalid rule should emit WARN mentioning overrides.toml, got:\n{warning}"
            );
            assert_eq!(
                host.app().look.kit.radius.md,
                0.0,
                "omitted tokens revert to base theme look with saved params"
            );
            assert!(!shell::themes(host.app()).overrides().errors().is_empty());

            // Non-UTF-8 content logs a warning and resets overrides cleanly.
            wait_for_watch_idle(&mut host);
            let reloads = shell::themes(host.app()).overrides_reload_count();
            let logs = capture_logs(|| {
                fs::write(&path, [0xff, 0xfe, 0xfd]).expect("write invalid utf-8");
                assert!(
                    host.run_until(PATIENCE, |h| {
                        shell::themes(h.app()).overrides_reload_count() > reloads
                            && h.app().look.kit.c.border_focus == base_look.kit.c.border_focus
                    }),
                    "non-UTF-8 overrides must reset cleanly to base theme"
                );
            });
            let warning = captured_event(&logs, "invalid overrides.toml rule");
            assert!(warning.contains("WARN") && warning.contains("UTF-8"));

            // Unreadable path (e.g. a directory at overrides.toml) logs a warning and resets.
            fs::write(&path, "color.border_focus = \"#abcdef\"\n").expect("restore before dir");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().look.kit.c.border_focus == rgb(0xab, 0xcd, 0xef)
            }));
            wait_for_watch_idle(&mut host);
            let reloads = shell::themes(host.app()).overrides_reload_count();
            let logs = capture_logs(|| {
                fs::remove_file(&path).expect("remove file before dir");
                fs::create_dir(&path).expect("replace overrides.toml with dir");
                assert!(
                    host.run_until(PATIENCE, |h| {
                        shell::themes(h.app()).overrides_reload_count() > reloads
                            && h.app().look.kit.c.border_focus == base_look.kit.c.border_focus
                    }),
                    "unreadable overrides.toml must reset cleanly to base theme"
                );
            });
            let warning = captured_event(&logs, "cannot read overrides.toml");
            assert!(
                warning.contains("WARN") && warning.contains("overrides.toml"),
                "unreadable overrides.toml should emit WARN, got:\n{warning}"
            );
            fs::remove_dir(&path).expect("remove dir");

            // Restore valid overrides, then verify unrelated config dir files cause zero reloads.
            fs::write(&path, "color.border_focus = \"#abcdef\"\n").expect("restore valid");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().look.kit.c.border_focus == rgb(0xab, 0xcd, 0xef)
            }));
            wait_for_watch_idle(&mut host);
            let before = shell::themes(host.app()).overrides_reload_count();
            let config_dir = storage::config_directory();
            fs::write(config_dir.join("notes.txt"), "ignore").expect("unrelated file");
            fs::write(config_dir.join("overrides.toml.swp"), "swap").expect("swap file");
            settle_for(&mut host, Duration::from_millis(200));
            assert_eq!(
                shell::themes(host.app()).overrides_reload_count(),
                before,
                "unrelated files in config directory must not trigger overrides reloads"
            );

            // Deleting overrides.toml resets cleanly to the theme's base look without warnings.
            let reloads = shell::themes(host.app()).overrides_reload_count();
            let logs = capture_logs(|| {
                fs::remove_file(&path).expect("delete overrides.toml");
                assert!(
                    host.run_until(PATIENCE, |h| {
                        shell::themes(h.app()).overrides_reload_count() > reloads
                            && h.app().look.kit.c.border_focus == base_look.kit.c.border_focus
                    }),
                    "deleting overrides.toml must restore base theme look live"
                );
            });
            assert!(
                !logs.contains("cannot read overrides.toml")
                    && !logs.contains("invalid overrides.toml rule"),
                "deleting overrides.toml must not emit warnings, got:\n{logs}"
            );
            assert!(shell::themes(host.app()).overrides().is_empty());
        },
    );
}

#[test]
fn multi_hop_symlink_and_dangling_target_reload_live_and_rebind_watches() {
    with_isolated_overrides_env(
        "multi_hop_symlink_and_dangling_target_reload_live_and_rebind_watches",
        Some("mode = \"theme\"\ntheme = \"tokyo-night\"\n"),
        || {
            let config_dir = storage::config_directory();
            let root = config_dir.parent().expect("xdg config home");
            let dotfiles = root.join("dotfiles");
            let generated = root.join("generated");
            let staging = root.join("staging");
            for dir in [&dotfiles, &generated, &staging] {
                fs::create_dir_all(dir).expect("create target dir");
            }
            let canon_dotfiles = fs::canonicalize(&dotfiles).expect("canon dotfiles");
            let canon_generated = fs::canonicalize(&generated).expect("canon generated");
            let canon_staging = fs::canonicalize(&staging).expect("canon staging");

            // Two-hop symlink chain: overrides.toml -> ../dotfiles/link.toml -> ../generated/real.toml
            fs::write(
                generated.join("real.toml"),
                "color.border_focus = \"#114477\"\n",
            )
            .expect("write real.toml");
            symlink("../generated/real.toml", dotfiles.join("link.toml")).expect("hop 2");
            symlink("../dotfiles/link.toml", overrides_path()).expect("hop 1");

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            let base_focus = shell::themes(host.app())
                .library()
                .resolve(Some("tokyo-night"))
                .look()
                .kit
                .c
                .border_focus;
            assert_eq!(host.app().look.kit.c.border_focus, rgb(0x11, 0x44, 0x77));
            let watched = shell::themes(host.app()).watched_overrides_linked_directories();
            assert!(watched.contains(&canon_dotfiles));
            assert!(watched.contains(&canon_generated));
            wait_for_watch_idle(&mut host);

            // Editing the final symlink target reloads Look live.
            fs::write(
                generated.join("real.toml"),
                "color.border_focus = \"#2288cc\"\n",
            )
            .expect("edit real.toml");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.border_focus == rgb(0x22, 0x88, 0xcc)
                }),
                "editing final target of multi-hop symlink must reload live"
            );

            // Unrelated files in watched linked directories must not trigger reloads.
            wait_for_watch_idle(&mut host);
            let before = shell::themes(host.app()).overrides_reload_count();
            fs::write(dotfiles.join("unrelated.toml"), "radius.md = 4\n").expect("unrelated dot");
            fs::write(generated.join("other.toml"), "radius.md = 4\n").expect("unrelated gen");
            settle_for(&mut host, Duration::from_millis(200));
            assert_eq!(
                shell::themes(host.app()).overrides_reload_count(),
                before,
                "unrelated files in symlink target directories must not schedule reloads"
            );

            // Repoint intermediate hop to a dangling target in staging/ -> drops generated/,
            // binds staging/, and resets Look cleanly while dangling.
            let next_hop = dotfiles.join("next-link.toml");
            symlink("../staging/later.toml", &next_hop).expect("create dangling hop");
            fs::rename(&next_hop, dotfiles.join("link.toml")).expect("repoint intermediate hop");
            assert!(
                host.run_until(PATIENCE, |h| {
                    let themes = shell::themes(h.app());
                    let dirs = themes.watched_overrides_linked_directories();
                    dirs.contains(&canon_dotfiles)
                        && dirs.contains(&canon_staging)
                        && !dirs.contains(&canon_generated)
                        && themes.all_overrides_linked_watches_live()
                        && h.app().look.kit.c.border_focus == base_focus
                }),
                "repointing intermediate hop to dangling target must rebind watches and reset Look"
            );

            // Materializing the dangling target loads and applies overrides live.
            fs::write(
                staging.join("later.toml"),
                "color.border_focus = \"#ee5533\"\n",
            )
            .expect("materialize dangling target");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.border_focus == rgb(0xee, 0x55, 0x33)
                }),
                "creating the dangling symlink target must apply overrides live"
            );

            // Replacing the symlink with a regular file drops all linked directory monitors.
            fs::remove_file(overrides_path()).expect("remove symlink");
            fs::write(overrides_path(), "color.border_focus = \"#33cc66\"\n")
                .expect("write regular overrides.toml");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.border_focus == rgb(0x33, 0xcc, 0x66)
                        && shell::themes(h.app())
                            .watched_overrides_linked_directories()
                            .is_empty()
                }),
                "replacing symlink with regular file must drop linked directory monitors"
            );
        },
    );
}

#[test]
fn external_creation_of_missing_config_directory_and_overrides_reloads_live() {
    with_isolated_overrides_env(
        "external_creation_of_missing_config_directory_and_overrides_reloads_live",
        None,
        || {
            let config_dir = storage::config_directory();
            assert!(
                !config_dir.exists(),
                "config directory must be absent at start"
            );

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert!(!shell::themes(host.app()).has_overrides_folder_watch());
            assert!(shell::themes(host.app()).has_overrides_ancestor_watch());
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).is_overrides_ancestor_watch_live()
                }),
                "ancestor watch must arm while config directory does not exist"
            );

            // Externally creating the config directory and overrides.toml promotes the watch
            // and applies overrides live.
            fs::create_dir_all(&config_dir).expect("create config dir");
            fs::write(overrides_path(), "color.border_focus = \"#22bb99\"\n")
                .expect("write overrides.toml");
            assert!(
                host.run_until(PATIENCE, |h| {
                    let themes = shell::themes(h.app());
                    themes.has_overrides_folder_watch()
                        && !themes.has_overrides_ancestor_watch()
                        && h.app().look.kit.c.border_focus == rgb(0x22, 0xbb, 0x99)
                }),
                "creating config directory and overrides.toml must promote watch and reload live"
            );

            // Subsequent edits inside the promoted config directory continue reloading live.
            fs::write(overrides_path(), "color.border_focus = \"#dd44aa\"\n")
                .expect("edit overrides.toml");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.border_focus == rgb(0xdd, 0x44, 0xaa)
                }),
                "edits after config directory promotion must reload live"
            );
        },
    );
}

#[test]
fn burst_writes_debounce_into_one_reload_and_drop_cancels_pending_timer() {
    with_isolated_overrides_env(
        "burst_writes_debounce_into_one_reload_and_drop_cancels_pending_timer",
        Some("mode = \"theme\"\ntheme = \"tokyo-night\"\n"),
        || {
            let path = overrides_path();
            fs::write(&path, "color.border_focus = \"#112233\"\n").expect("initial overrides");

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            wait_for_watch_idle(&mut host);
            let before = shell::themes(host.app()).overrides_reload_count();

            // Pump only ready GLib sources during the burst so timer re-arming stays inside 75 ms.
            let context = glib::MainContext::default();
            let burst_start = Instant::now();
            for hex in ["#101010", "#202020", "#303030", "#404040", "#505050"] {
                fs::write(&path, format!("color.border_focus = \"{hex}\"\n")).expect("burst write");
                while context.iteration(false) {}
            }
            if burst_start.elapsed() < Duration::from_millis(50) {
                assert_eq!(
                    shell::themes(host.app()).overrides_reload_count(),
                    before,
                    "75 ms debounce must hold back immediate reload during a burst"
                );
            }
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.border_focus == rgb(0x50, 0x50, 0x50)
                }),
                "debounced reload must apply the final value from the burst"
            );
            settle_for(&mut host, Duration::from_millis(150));
            assert_eq!(
                shell::themes(host.app()).overrides_reload_count(),
                before + 1,
                "burst writes must coalesce into one reload"
            );

            // Arm the 75 ms debounce timer, then drop the host before it fires.
            fs::write(&path, "color.border_focus = \"#606060\"\n").expect("arm timer");
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app()).has_pending_overrides_refresh()
                }),
                "editing overrides.toml must arm the debounce timer"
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
fn stale_queued_overrides_snapshot_does_not_overwrite_newer_synchronous_reload() {
    with_isolated_overrides_env(
        "stale_queued_overrides_snapshot_does_not_overwrite_newer_synchronous_reload",
        Some("mode = \"theme\"\ntheme = \"tokyo-night\"\n"),
        || {
            let path = overrides_path();
            fs::write(&path, "color.border_focus = \"#112233\"\n").expect("initial overrides");

            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            assert_eq!(host.app().look.kit.c.border_focus, rgb(0x11, 0x22, 0x33));
            wait_for_watch_idle(&mut host);

            // Trigger an async watcher reload for #445566 and pump only GLib so `later.then`
            // queues into the window inbox without yet executing in Rune's poll.
            let before = shell::themes(host.app()).overrides_reload_count();
            fs::write(&path, "color.border_focus = \"#445566\"\n").expect("write stale");
            let context = glib::MainContext::default();
            let deadline = Instant::now() + PATIENCE;
            while shell::themes(host.app()).overrides_reload_count() == before {
                assert!(
                    Instant::now() < deadline,
                    "watcher reload for #445566 must queue its snapshot"
                );
                if !context.iteration(false) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }

            // Before draining the inbox, write #778899 and synchronously reload.
            fs::write(&path, "color.border_focus = \"#778899\"\n").expect("write newer");
            host.runtime().update(|app: &mut App, tx| {
                assert!(shell::reload_overrides(app));
                shell::follow_look_tx(app, tx);
            });
            assert_eq!(host.app().look.kit.c.border_focus, rgb(0x77, 0x88, 0x99));

            // Draining the inbox must discard the stale #445566 snapshot.
            host.turn();
            assert_eq!(
                host.app().look.kit.c.border_focus,
                rgb(0x77, 0x88, 0x99),
                "stale queued overrides snapshot must not overwrite newer synchronous reload"
            );
        },
    );
}

#[test]
fn resolve_link_targets_handles_multi_hop_dangling_and_rejects_cycles() {
    let temp = tempfile::tempdir().expect("temp dir");
    let config = temp.path().join("strata");
    let dotfiles = temp.path().join("dotfiles");
    let generated = temp.path().join("generated");
    for dir in [&config, &dotfiles, &generated] {
        fs::create_dir_all(dir).expect("create dir");
    }
    let overrides = config.join("overrides.toml");

    // Missing file and regular file return empty.
    assert!(resolve_link_targets(&overrides).is_empty());
    fs::write(&overrides, "radius.md = 4\n").expect("regular file");
    assert!(resolve_link_targets(&overrides).is_empty());
    fs::remove_file(&overrides).expect("remove regular");

    // Multi-hop dangling chain collects both intermediate hop and final target.
    symlink("../generated/final.toml", dotfiles.join("hop.toml")).expect("hop 2");
    symlink("../dotfiles/hop.toml", &overrides).expect("hop 1");
    let expected_hop = fs::canonicalize(&dotfiles)
        .expect("canon dotfiles")
        .join("hop.toml");
    let expected_final = fs::canonicalize(&generated)
        .expect("canon generated")
        .join("final.toml");
    assert_eq!(
        resolve_link_targets(&overrides),
        vec![expected_hop, expected_final],
        "multi-hop dangling chain resolves every hop to canonical parent + filename"
    );

    // Symlink loop terminates and returns empty.
    fs::remove_file(&overrides).expect("remove hop 1");
    symlink(dotfiles.join("loop-b.toml"), dotfiles.join("loop-a.toml")).expect("loop a");
    symlink(dotfiles.join("loop-a.toml"), dotfiles.join("loop-b.toml")).expect("loop b");
    symlink(dotfiles.join("loop-a.toml"), &overrides).expect("cycle link");
    assert!(
        resolve_link_targets(&overrides).is_empty(),
        "cyclic symlinks return empty without hanging"
    );
}
