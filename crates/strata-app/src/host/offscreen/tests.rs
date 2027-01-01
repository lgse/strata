// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use strata_core::model::{Location, NameComparison, SortDirection, SortKey, ViewPreferences};

use crate::{
    launch,
    test_support::{PATIENCE, folder_of, hosted, hosted_after},
};

const MODULE: &str = "host::offscreen::tests";

#[test]
fn offscreen_host_glib_listing_launch_wait_and_modifiers() {
    hosted(
        MODULE,
        "offscreen_host_glib_listing_launch_wait_and_modifiers",
        |mut host| {
            // 1. GLib idle callback reaches UI state in one frame; listing stays off UI thread.
            let folder = folder_of(&["one", "two", "three"]);
            let loc = Location::local(folder.path());
            let (browser, asked) = (host.app().browser().clone(), loc.clone());
            glib::idle_add_local_once(move || browser.navigate(asked));
            assert_eq!(host.app().location(), None);
            host.turn();
            assert_eq!(host.app().location(), Some(&loc));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().with_column_entries(0, <[_]>::len) == Some(3)
            }));

            // 2. Launch arguments resolve paths, URIs, and default home with expected titles.
            let nested = folder.path().join("Reports");
            std::fs::create_dir(&nested).unwrap();
            let home = std::env::var_os("HOME").unwrap();
            std::env::set_current_dir(folder.path()).unwrap();
            let uri = format!("file://{}", nested.display());
            for (arg, dir, title) in [
                (Some(nested.as_os_str()), nested.clone(), "Reports — Strata"),
                (Some("Reports".as_ref()), nested.clone(), "Reports — Strata"),
                (Some(uri.as_ref()), nested.clone(), "Reports — Strata"),
                (None, home.into(), "~ — Strata"),
            ] {
                host.app().open(loc.clone());
                let want = Location::local(dir);
                host.app().open(launch::location(arg).unwrap());
                assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(&want)));
                assert_eq!(
                    (host.app().browser().active_location(), host.app().title()),
                    (Some(want), title)
                );
            }

            // 3. Wait wakes promptly on GLib cross-thread invoke and on Rune wake timers.
            while host.turn() {}
            let limit = Duration::from_secs(20);
            let ctx = glib::MainContext::default();
            let sender = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                ctx.invoke(|| {});
            });
            let started = Instant::now();
            host.wait(limit);
            assert!(started.elapsed() < limit);
            sender.join().unwrap();

            host.runtime
                .update(|_, tx| tx.wake_after(Duration::from_millis(50)));
            host.turn();
            let started = Instant::now();
            host.wait(limit);
            assert!(started.elapsed() < limit);

            // 4. Physical modifiers reach the shell through the headless runtime hook.
            let held = rune::Mods {
                ctrl: true,
                shift: true,
                ..rune::Mods::default()
            };
            for mods in [held, rune::Mods::default()] {
                host.runtime()
                    .physical_input(rune::PhysicalInput::Modifiers(mods));
                host.turn();
                assert_eq!(crate::shell::held_modifiers(host.app()), mods);
            }

            // 5. A no-op periodic GLib timer does not keep `turn` or `turn_virtual_zero` spinning.
            while host.turn() {}
            let ticks = Rc::new(Cell::new(0_u32));
            let count = ticks.clone();
            let timer = glib::timeout_add_local(Duration::from_millis(50), move || {
                count.set(count.get() + 1);
                glib::ControlFlow::Continue
            });
            std::thread::sleep(Duration::from_millis(60));
            let worked = host.turn();
            let after_turn = ticks.get();
            std::thread::sleep(Duration::from_millis(60));
            let worked_virtual = host.turn_virtual_zero();
            let after_virtual = ticks.get();
            timer.remove();
            assert!(after_turn >= 1 && !worked);
            assert!(after_virtual > after_turn && !worked_virtual);
        },
    );
}

#[test]
fn saved_settings_reach_the_browser_and_the_language() {
    hosted_after(
        MODULE,
        "saved_settings_reach_the_browser_and_the_language",
        || {
            let dir = strata_core::storage::config_directory();
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("settings.toml"),
                "mode = \"theme\"\ntheme = \"tokyo-night\"\nlanguage = \"fr\"\nshow_hidden = true\nfolders_first = false\nhidden_last = true\nsort_key = \"size\"\nsort_direction = \"descending\"\nnatural_sort = false\ncase_sensitive_sort = true\nunit_system = 7\n",
            ).unwrap();
        },
        |host| {
            assert_eq!(
                host.app().browser().preferences(),
                ViewPreferences {
                    show_hidden: true,
                    folders_first: false,
                    hidden_last: true,
                    sort_key: SortKey::Size,
                    sort_direction: SortDirection::Descending,
                    name_comparison: NameComparison {
                        natural: false,
                        case_sensitive: true
                    },
                }
            );
            assert_eq!(&*rust_i18n::locale(), "fr");
        },
    );
}
