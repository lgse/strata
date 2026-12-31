// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::symlink,
    path::Path,
    time::{Duration, Instant},
};

use strata_kit::theme::{Source, UNKNOWN_ID_FALLBACK};
use strata_test_support::{capture_logs, captured_event};

use super::resolve_theme_link;
use crate::{
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::PATIENCE,
    theme::{
        tests::{
            pump_glib_for, pump_glib_until, rgb, settle_for, wait_watch_idle, with_isolated_env,
        },
        themes_directory,
    },
};

const MODULE: &str = "theme::watch::tests";

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn write_theme_at(path: &Path, name: &str, accent: &str) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(
        path,
        format!("name = \"{name}\"\nbackground = \"#101820\"\nsurface = \"#182430\"\ntext = \"#e0ebf5\"\naccent = \"{accent}\"\ndanger = \"#e5484d\"\nmuted = \"#223344\"\nhighlight = \"#2a4055\"\nborder = \"#354d66\"\ndim_text = \"#8899aa\"\n"),
    )
    .unwrap();
}

fn wait_idle(h: &mut Offscreen) {
    wait(h, |h| shell::themes(h.app()).custom_reload_count() >= 1);
    wait_watch_idle(
        h,
        |h| shell::themes(h.app()).custom_reload_count(),
        |h| shell::themes(h.app()).has_pending_custom_refresh(),
    );
}

#[test]
fn custom_theme_reload_errors_debounce_stale_guard_and_bundled_override() {
    with_isolated_env(
        &format!("{MODULE}::custom_theme_reload_errors_debounce_stale_guard_and_bundled_override"),
        Some("mode = \"theme\"\ntheme = \"live-reload\"\n"),
        &[],
        || {
            let dir = themes_directory();
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("broken.toml"), "not valid = [").unwrap();
            let (path, drac) = (dir.join("live-reload.toml"), dir.join("dracula.toml"));
            write_theme_at(&path, "Live Reload", "#112233");
            let source = fs::read_to_string(&path).unwrap();
            fs::write(
                &path,
                format!("{source}[tokens]\nlayout = \"floating\"\nunknown = 42\n"),
            )
            .unwrap();
            write_theme_at(&drac, "Custom Dracula", "#123456");

            // Startup warns on broken.toml while loading valid siblings.
            let mut host = None;
            let logs = capture_logs(|| {
                host = Some(Offscreen::new(
                    UiThread::claim().unwrap(),
                    startup::load_settings(),
                ))
            });
            let mut host = host.unwrap();
            assert!(captured_event(&logs, "invalid custom theme").contains("broken.toml"));
            assert!(
                captured_event(&logs, "invalid token in custom theme").contains("live-reload.toml")
            );
            assert!(host.app().look.slots.pane.card.floats());
            assert!(
                shell::themes(host.app()).custom_theme("broken").is_none()
                    && host.app().look.kit.c.bg_accent == rgb(0x11, 0x22, 0x33)
            );
            wait_idle(&mut host);

            // Non-.toml files trigger zero reloads; burst .toml writes coalesce into one debounced reload.
            let before = shell::themes(host.app()).custom_reload_count();
            fs::write(dir.join("README.md"), "docs").unwrap();
            fs::write(dir.join("live-reload.toml.swp"), "swap").unwrap();
            settle_for(&mut host, Duration::from_millis(160));
            assert_eq!(shell::themes(host.app()).custom_reload_count(), before);

            let ctx = glib::MainContext::default();
            let t0 = Instant::now();
            for acc in ["#101010", "#202020", "#303030", "#404040", "#505050"] {
                write_theme_at(&path, "Live Reload", acc);
                while ctx.iteration(false) {}
            }
            if t0.elapsed() < Duration::from_millis(50) {
                assert_eq!(shell::themes(host.app()).custom_reload_count(), before);
            }
            wait(&mut host, |h| {
                h.app().look.kit.c.bg_accent == rgb(0x50, 0x50, 0x50)
            });
            settle_for(&mut host, Duration::from_millis(140));
            assert_eq!(shell::themes(host.app()).custom_reload_count(), before + 1);

            assert!(!host.app().look.slots.pane.card.floats());

            // Truncation & invalid TOML retain last valid palette; deleting falls back cleanly.
            for bad in ["", "not valid = ["] {
                let n = shell::themes(host.app()).custom_reload_count();
                fs::write(&path, bad).unwrap();
                wait(&mut host, |h| {
                    shell::themes(h.app()).custom_reload_count() > n
                });
                host.turn();
                assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x50, 0x50, 0x50));
            }
            let fallback = shell::themes(host.app())
                .library()
                .resolve(Some(UNKNOWN_ID_FALLBACK))
                .look()
                .kit
                .c
                .bg_accent;
            fs::remove_file(&path).unwrap();
            wait(&mut host, |h| {
                shell::themes(h.app()).custom_theme("live-reload").is_none()
                    && h.app().look.kit.c.bg_accent == fallback
            });

            // Stale async snapshot never overwrites sync reload; bundled override truncates cleanly & restores on delete.
            host.runtime().update(|a, tx| {
                shell::saved(a).change(|s| s.theme = "dracula".into());
                shell::follow_look_tx(a, tx);
            });
            assert_eq!(
                shell::themes(host.app())
                    .resolved_theme(shell::preferences(host.app()))
                    .source,
                Source::Custom
            );
            let bs = shell::themes(host.app()).custom_reload_count();
            write_theme_at(&drac, "Custom Dracula", "#445566");
            pump_glib_until(|| shell::themes(host.app()).custom_reload_count() > bs);
            write_theme_at(&drac, "Custom Dracula", "#778899");
            host.runtime().update(|a, tx| {
                assert!(shell::reload_custom_themes(a));
                shell::follow_look_tx(a, tx);
            });
            host.turn();
            assert_eq!(host.app().look.kit.c.bg_accent, rgb(0x77, 0x88, 0x99));

            fs::remove_file(&drac).unwrap();
            wait(&mut host, |h| {
                shell::themes(h.app())
                    .resolved_theme(shell::preferences(h.app()))
                    .source
                    == Source::Bundled
            });

            // Dropping host with pending debounce cancels cleanly.
            write_theme_at(&path, "Pending", "#606060");
            wait(&mut host, |h| {
                shell::themes(h.app()).has_pending_custom_refresh()
            });
            drop(host);
            pump_glib_for(Duration::from_millis(120));
        },
    );
}

#[test]
fn symlink_chains_watch_rebind_and_external_themes_dir_creation() {
    // Unit check: multi-hop dangling chain resolves, symlink cycle returns None.
    let tmp = tempfile::tempdir().unwrap();
    let (themes, dot, out) = (
        tmp.path().join("themes"),
        tmp.path().join("dotfiles"),
        tmp.path().join("generated"),
    );
    for d in [&themes, &dot, &out] {
        fs::create_dir_all(d).unwrap();
    }
    symlink("../generated/theme.toml", dot.join("current.toml")).unwrap();
    symlink(dot.join("current.toml"), themes.join("live.toml")).unwrap();
    assert_eq!(
        resolve_theme_link(&themes.join("live.toml")),
        Some(fs::canonicalize(&out).unwrap().join("theme.toml"))
    );
    symlink(dot.join("b.toml"), dot.join("a.toml")).unwrap();
    symlink(dot.join("a.toml"), dot.join("b.toml")).unwrap();
    symlink(dot.join("a.toml"), themes.join("cycle.toml")).unwrap();
    assert_eq!(resolve_theme_link(&themes.join("cycle.toml")), None);

    // Ancestor watch promotes when themes/ is created externally, then binds & unbinds multi-hop symlink watches.
    with_isolated_env(
        &format!("{MODULE}::symlink_chains_watch_rebind_and_external_themes_dir_creation"),
        Some("mode = \"theme\"\ntheme = \"azure-glow\"\n"),
        &[],
        || {
            let dir = themes_directory();
            assert!(!dir.exists());
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            wait(&mut host, |h| {
                shell::themes(h.app()).is_custom_ancestor_watch_live()
            });

            let cfg = dir.parent().unwrap();
            let (dot, out) = (cfg.join("dotfiles"), cfg.join("generated"));
            for d in [&dir, &dot, &out] {
                fs::create_dir_all(d).unwrap();
            }
            let c_out = fs::canonicalize(&out).unwrap();
            symlink("../generated/chain-target.toml", dot.join("chain.toml")).unwrap();
            symlink("../dotfiles/chain.toml", dir.join("chained.toml")).unwrap();

            wait(&mut host, |h| {
                let t = shell::themes(h.app());
                t.has_custom_folder_watch()
                    && !t.has_custom_ancestor_watch()
                    && t.watched_linked_directories().contains(&c_out)
            });
            write_theme_at(&out.join("chain-target.toml"), "Chained", "#224466");
            wait(&mut host, |h| {
                shell::themes(h.app()).custom_theme("chained").is_some()
            });
            host.runtime().update(|a, tx| {
                shell::saved(a).change(|s| s.theme = "chained".into());
                shell::follow_look_tx(a, tx);
            });
            write_theme_at(&out.join("chain-target.toml"), "Chained", "#88aa22");
            wait(&mut host, |h| {
                h.app().look.kit.c.bg_accent == rgb(0x88, 0xaa, 0x22)
            });

            fs::remove_file(dir.join("chained.toml")).unwrap();
            wait(&mut host, |h| {
                shell::themes(h.app()).custom_theme("chained").is_none()
                    && !shell::themes(h.app())
                        .watched_linked_directories()
                        .contains(&c_out)
            });
        },
    );
}
