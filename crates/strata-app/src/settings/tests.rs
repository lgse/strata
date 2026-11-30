// SPDX-License-Identifier: MIT

use strata_components::scroll::BarLook;
use strata_desktop::settings::{
    CornerRoundness, Preferences, ScrollbarHoverWidth, default_corner_roundness, settings_path,
};
use strata_kit::{shape, slots::scroll as scroll_tokens};

use crate::{
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process},
};

const MODULE: &str = "settings::tests";

fn change(host: &mut Offscreen, change: impl FnOnce(&mut Preferences) + 'static) {
    host.runtime()
        .update(move |app, _| shell::saved(app).change(change));
}

fn reads(host: &mut Offscreen, wanted: impl Fn(&Preferences) -> bool) -> bool {
    host.run_until(PATIENCE, |host| wanted(shell::preferences(host.app())))
}

#[test]
fn the_windows_of_a_process_share_their_settings_and_their_saves() {
    in_own_process(
        &format!("{MODULE}::the_windows_of_a_process_share_their_settings_and_their_saves"),
        &[],
        || {
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, settings);
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let peeking = !shell::preferences(first.app()).folder_peeking;
            let searching = !shell::preferences(first.app()).type_to_search;

            change(&mut first, move |saved| saved.folder_peeking = peeking);
            assert!(
                reads(&mut second, |saved| saved.folder_peeking == peeking),
                "the second window never read the first window's change"
            );
            change(&mut second, move |saved| saved.type_to_search = searching);
            assert!(
                reads(&mut first, |saved| saved.type_to_search == searching
                    && saved.folder_peeking == peeking),
                "the first window never read the second window's change"
            );

            strata_core::storage::writer::flush_at_exit();
            let text = std::fs::read_to_string(settings_path()).expect("the saved settings");
            let saved: Preferences = toml::from_str(&text).expect("settings the file holds");
            assert_eq!(
                (saved.folder_peeking, saved.type_to_search),
                (peeking, searching)
            );
        },
    );
}

/// The store holds no way into a window that has closed, and tells it nothing.
#[test]
fn a_closed_window_is_told_nothing() {
    in_own_process(
        &format!("{MODULE}::a_closed_window_is_told_nothing"),
        &[],
        || {
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, settings);
            let second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut told = 0;
            first
                .runtime()
                .update(|app, _| told = shell::saved(app).windows_told());
            assert_eq!(told, 2);
            drop(second);
            let peeking = !shell::preferences(first.app()).folder_peeking;

            change(&mut first, move |saved| saved.folder_peeking = peeking);

            assert!(reads(&mut first, |saved| saved.folder_peeking == peeking));
            first
                .runtime()
                .update(|app, _| told = shell::saved(app).windows_told());
            assert_eq!(told, 1);
        },
    );
}

#[test]
fn scrollbar_hover_width_applies_at_startup_and_propagates_across_windows() {
    in_own_process(
        &format!(
            "{MODULE}::scrollbar_hover_width_applies_at_startup_and_propagates_across_windows"
        ),
        &[],
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            std::fs::write(
                &path,
                "mode = \"theme\"\ntheme = \"tokyo-night\"\nscrollbar_expand_on_hover = true\nscrollbar_hover_width = 18\n",
            )
            .expect("write startup settings");

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, settings);
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            for host in [&first, &second] {
                assert_eq!(scroll_tokens::hover_width(&host.app().look), Some(18.0));
                assert_eq!(BarLook::app(&host.app().look).hover_thickness, Some(18.0));
                assert_eq!(
                    BarLook::listing(&host.app().look).hover_thickness,
                    Some(18.0)
                );
            }

            first.runtime().update(|app, tx| {
                shell::saved(app)
                    .change(|saved| saved.scrollbar_hover_width = ScrollbarHoverWidth::new(22));
                shell::follow_look_tx(app, tx);
            });
            assert!(
                second.run_until(PATIENCE, |host| {
                    scroll_tokens::hover_width(&host.app().look) == Some(22.0)
                }),
                "second window adopts live scrollbar hover width change"
            );

            second.runtime().update(|app, tx| {
                shell::saved(app).change(|saved| saved.scrollbar_expand_on_hover = false);
                shell::follow_look_tx(app, tx);
            });
            assert!(
                first.run_until(PATIENCE, |host| {
                    scroll_tokens::hover_width(&host.app().look).is_none()
                }),
                "first window clears scrollbar hover width when disabled in another window"
            );
        },
    );
}

#[test]
fn scrollbar_hover_defaults_apply_at_startup_before_settings_opens() {
    in_own_process(
        &format!("{MODULE}::scrollbar_hover_defaults_apply_at_startup_before_settings_opens"),
        &[],
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            std::fs::write(&path, "mode = \"theme\"\ntheme = \"tokyo-night\"\n")
                .expect("write startup settings omitting scrollbar keys");

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);

            assert!(shell::preferences(host.app()).scrollbar_expand_on_hover);
            assert_eq!(
                shell::preferences(host.app()).scrollbar_hover_width.get(),
                8
            );
            assert_eq!(scroll_tokens::hover_width(&host.app().look), Some(8.0));
            assert_eq!(BarLook::app(&host.app().look).hover_thickness, Some(8.0));
            assert_eq!(
                BarLook::listing(&host.app().look).hover_thickness,
                Some(8.0)
            );

            host.runtime().update(|app, tx| {
                shell::saved(app).change(|saved| saved.scrollbar_expand_on_hover = false);
                shell::follow_look_tx(app, tx);
            });
            assert!(scroll_tokens::hover_width(&host.app().look).is_none());

            strata_core::storage::writer::flush_at_exit();
            let text = std::fs::read_to_string(&path).expect("read persisted settings");
            let saved: Preferences = toml::from_str(&text).expect("parse persisted settings");
            assert!(!saved.scrollbar_expand_on_hover);
        },
    );
}

#[test]
fn scrollbar_hover_explicit_false_clears_look_at_startup() {
    in_own_process(
        &format!("{MODULE}::scrollbar_hover_explicit_false_clears_look_at_startup"),
        &[],
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            std::fs::write(
                &path,
                "mode = \"theme\"\ntheme = \"tokyo-night\"\nscrollbar_expand_on_hover = false\n",
            )
            .expect("write startup settings disabling scrollbar hover expansion");

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let host = Offscreen::new(ui, settings);

            assert!(!shell::preferences(host.app()).scrollbar_expand_on_hover);
            assert_eq!(scroll_tokens::hover_width(&host.app().look), None);
            assert_eq!(BarLook::app(&host.app().look).hover_thickness, None);
            assert_eq!(BarLook::listing(&host.app().look).hover_thickness, None);
        },
    );
}

#[test]
fn corner_roundness_defaults_propagate_and_persist_changes() {
    in_own_process(
        &format!("{MODULE}::corner_roundness_defaults_propagate_and_persist_changes"),
        &[],
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            std::fs::write(&path, "mode = \"theme\"\ntheme = \"tokyo-night\"\n")
                .expect("write startup settings");

            let expected_default = default_corner_roundness();
            let expected_factor = shape::factor(expected_default.percent() as u16);
            let target = if expected_default == CornerRoundness::SQUARE {
                CornerRoundness::DEFAULT
            } else {
                CornerRoundness::new(100)
            };
            let target_factor = shape::factor(target.percent() as u16);

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, settings);
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            for host in [&first, &second] {
                assert_eq!(
                    shell::preferences(host.app()).corner_roundness,
                    expected_default
                );
                assert_eq!(host.app().look.roundness, expected_factor);
            }

            first.runtime().update(move |app, tx| {
                shell::saved(app).change(move |saved| saved.corner_roundness = target);
                shell::follow_look_tx(app, tx);
            });
            assert!(
                second.run_until(PATIENCE, |host| {
                    (host.app().look.roundness - target_factor).abs() < f32::EPSILON
                }),
                "second window adopts live corner roundness change"
            );

            strata_core::storage::writer::flush_at_exit();
            let table: toml::Table = std::fs::read_to_string(&path)
                .expect("read saved settings")
                .parse()
                .expect("parse saved settings");
            assert_eq!(
                table
                    .get("corner_roundness")
                    .and_then(toml::Value::as_integer),
                Some(i64::from(target.percent())),
                "changing corner_roundness from default persists to settings.toml"
            );
        },
    );
}

#[test]
fn explicit_corner_roundness_overrides_default_at_startup() {
    in_own_process(
        &format!("{MODULE}::explicit_corner_roundness_overrides_default_at_startup"),
        &[],
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            std::fs::write(
                &path,
                "mode = \"theme\"\ntheme = \"tokyo-night\"\ncorner_roundness = 60\n",
            )
            .expect("write startup settings");

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let host = Offscreen::new(ui, settings);

            assert_eq!(
                shell::preferences(host.app()).corner_roundness,
                CornerRoundness::new(60)
            );
            assert_eq!(host.app().look.roundness, shape::factor(60));
        },
    );
}

#[test]
fn arrow_navigation_scoped_applies_at_startup_and_toggles_live_across_windows() {
    use rune::{Key, KeyEvent, Mods};
    use strata_core::model::Location;

    use crate::test_support::{fixture, send_key};

    in_own_process(
        &format!(
            "{MODULE}::arrow_navigation_scoped_applies_at_startup_and_toggles_live_across_windows"
        ),
        &[],
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            std::fs::write(
                &path,
                "mode = \"theme\"\ntheme = \"tokyo-night\"\narrow_navigation_scoped = true\n",
            )
            .expect("write startup settings");

            let folder = fixture();
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, settings);
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            for host in [&mut first, &mut second] {
                assert!(
                    shell::preferences(host.app()).arrow_navigation_scoped,
                    "saved arrow_navigation_scoped loads before Settings opens"
                );
                host.app().open(Location::local(folder.path()));
                assert!(host.run_until(PATIENCE, |h| {
                    h.app().browser().column_entry_counts(0).is_some()
                        && h.app().sidebar.is_started()
                }));
                host.runtime()
                    .update(|_, tx| tx.focus(crate::columns::VIEW, true));
                while host.turn() {}
            }

            let left = KeyEvent {
                key: Key::Left,
                mods: Mods::default(),
            };
            let focused_key = |host: &mut Offscreen| {
                let mut key = None;
                host.runtime()
                    .update(|_, tx| key = tx.focused().map(str::to_owned));
                key
            };

            // With arrow_navigation_scoped = true at startup, Left stays in the file list.
            for host in [&mut first, &mut second] {
                send_key(host, left.clone());
                while host.turn() {}
                assert_eq!(
                    focused_key(host).as_deref(),
                    Some(crate::columns::VIEW),
                    "Left stays in Columns when arrow_navigation_scoped is enabled at startup"
                );
            }

            // Ctrl+\ in window 1 toggles arrow_navigation_scoped off and propagates live to window 2.
            let ctrl_backslash = KeyEvent {
                key: Key::Text("\\".to_owned()),
                mods: Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            };
            send_key(&mut first, ctrl_backslash.clone());
            while first.turn() {}
            assert!(!shell::preferences(first.app()).arrow_navigation_scoped);
            assert!(
                reads(&mut second, |saved| !saved.arrow_navigation_scoped),
                "second window adopts live ARROW_SCOPE toggle"
            );

            // Now Left in window 2 enters the sidebar.
            send_key(&mut second, left.clone());
            while second.turn() {}
            assert!(
                focused_key(&mut second)
                    .as_deref()
                    .is_some_and(|key| key.starts_with("sidebar-")),
                "Left reaches the sidebar after ARROW_SCOPE disables scoping"
            );

            // Toggling back on in window 2 propagates to window 1 and persists.
            send_key(&mut second, ctrl_backslash);
            while second.turn() {}
            assert!(reads(&mut first, |saved| saved.arrow_navigation_scoped));
            send_key(&mut first, left);
            while first.turn() {}
            assert_eq!(
                focused_key(&mut first).as_deref(),
                Some(crate::columns::VIEW)
            );

            strata_core::storage::writer::flush_at_exit();
            let text = std::fs::read_to_string(&path).expect("read persisted settings");
            let saved: Preferences = toml::from_str(&text).expect("parse persisted settings");
            assert!(saved.arrow_navigation_scoped);
        },
    );
}

#[test]
fn view_mode_and_group_by_type_propagate_across_windows() {
    use crate::commands::{self, On};
    use strata_core::model::Location;

    in_own_process(
        &format!("{MODULE}::view_mode_and_group_by_type_propagate_across_windows"),
        &[],
        || {
            let folder = crate::test_support::fixture();
            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, settings);
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            for host in [&mut first, &mut second] {
                host.app().open(Location::local(folder.path()));
                assert!(
                    host.run_until(PATIENCE, |h| {
                        h.app().browser().column_entry_counts(0).is_some()
                    }),
                    "folder listed"
                );
            }

            first.runtime().update(|app, tx| {
                commands::run(app, "view-list", On::Focus, tx);
            });
            assert!(
                second.run_until(PATIENCE, |h| {
                    shell::shown_view(h.app()).is_some_and(|v| (v.shows)("list"))
                }),
                "second window switches live to List view"
            );
            assert!(!second.app().browser().shows_type_groups(0));

            first.runtime().update(|app, tx| {
                shell::saved(app).change(|saved| saved.group_by_type = true);
                crate::filter::close_for_regroup(app, tx);
                shell::regroup(app, tx);
            });
            assert!(
                second.run_until(PATIENCE, |h| h.app().browser().shows_type_groups(0)),
                "second window enables type grouping live"
            );

            first.runtime().update(|app, tx| {
                shell::saved(app).change(|saved| saved.group_by_type = false);
                crate::filter::close_for_regroup(app, tx);
                shell::regroup(app, tx);
            });
            assert!(
                second.run_until(PATIENCE, |h| !h.app().browser().shows_type_groups(0)),
                "second window disables type grouping live"
            );

            first.runtime().update(|app, tx| {
                commands::run(app, "view-icons", On::Focus, tx);
            });
            assert!(
                second.run_until(PATIENCE, |h| {
                    shell::shown_view(h.app()).is_some_and(|v| (v.shows)("icons"))
                }),
                "second window switches live to Icons view"
            );
        },
    );
}

#[test]
fn columns_show_sizes_propagates_live_fills_across_windows() {
    use strata_core::model::{Location, MetadataValue};

    in_own_process(
        &format!("{MODULE}::columns_show_sizes_propagates_live_fills_across_windows"),
        &[],
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("config dir")).expect("config dir");
            std::fs::write(
                &path,
                "mode = \"theme\"\ntheme = \"tokyo-night\"\ncolumns_show_sizes = false\n",
            )
            .expect("write startup settings");

            let folder = crate::test_support::fixture();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let entry_named = |host: &Offscreen, name: &str| {
                host.app()
                    .browser()
                    .with_column_entries(0, |entries| {
                        entries.iter().find(|e| e.display_name == name).cloned()
                    })
                    .flatten()
            };
            for host in [&mut first, &mut second] {
                host.app().open(Location::local(folder.path()));
                assert!(
                    host.run_until(PATIENCE, |h| {
                        entry_named(h, "documents").is_some_and(|e| {
                            e.modified_unix_seconds != MetadataValue::Unknown
                                && e.mode != MetadataValue::Unknown
                        })
                    }),
                    "column rows filled"
                );
            }
            assert_eq!(
                entry_named(&second, "documents")
                    .expect("documents")
                    .child_count,
                MetadataValue::Unknown,
                "folder counts are not fetched while columns_show_sizes is false"
            );

            first.runtime().update(|app, _| {
                shell::saved(app).change(|saved| saved.columns_show_sizes = true);
                app.columns.show_sizes(true);
            });
            assert!(
                second.run_until(PATIENCE, |h| {
                    shell::preferences(h.app()).columns_show_sizes
                        && entry_named(h, "documents")
                            .is_some_and(|e| e.child_count != MetadataValue::Unknown)
                }),
                "second window starts fetching folder counts live when columns_show_sizes turns on"
            );
        },
    );
}

#[test]
fn sidebar_state_propagates_across_browser_windows_while_chooser_keeps_its_width() {
    use crate::{
        App,
        chooser::source::ChooserFileSource,
        commands::{self, On},
        portal::{ChooserKind, ChooserRequest},
    };
    use strata_components::sidebar::Step;
    use strata_core::model::Location;

    in_own_process(
        &format!(
            "{MODULE}::sidebar_state_propagates_across_browser_windows_while_chooser_keeps_its_width"
        ),
        &[],
        || {
            let folder = crate::test_support::fixture();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let request = ChooserRequest {
                token: "sidebar-chooser-test".into(),
                kind: ChooserKind::Open {
                    directory: false,
                    multiple: false,
                },
                title: "Open".into(),
                accept_label: "Open".into(),
                modal: false,
                parent: None,
                initial_directory: folder.path().to_path_buf(),
                filters: Vec::new(),
                current_filter: None,
                choices: Vec::new(),
                parent_size_hint: None,
            };
            let chooser_app = App::new_chooser(
                &ui,
                shell::share_settings(first.app()),
                (
                    request,
                    ChooserFileSource::new(None),
                    None,
                    Box::new(|_| {}),
                ),
            );
            let mut chooser = Offscreen::from_app(ui, chooser_app, (1200.0, 800.0));
            chooser.app().open(Location::local(folder.path()));

            for host in [&mut first, &mut second, &mut chooser] {
                assert!(
                    host.run_until(PATIENCE, |h| h.app().sidebar.is_started()),
                    "sidebar started"
                );
                assert_eq!(host.app().sidebar.step(), Step::Full);
            }

            // Full -> Rail in first window updates second browser window, not chooser width.
            first.runtime().update(|app, tx| {
                commands::run(app, "toggle-sidebar", On::Focus, tx);
            });
            assert_eq!(first.app().sidebar.step(), Step::Rail);
            assert!(
                second.run_until(PATIENCE, |h| h.app().sidebar.step() == Step::Rail),
                "second browser window follows compact rail live"
            );
            assert!(
                chooser.run_until(PATIENCE, |h| shell::preferences(h.app()).sidebar_compact),
                "chooser follows settings notification"
            );
            assert_eq!(
                chooser.app().sidebar.step(),
                Step::Full,
                "chooser keeps its own unsaved sidebar width step"
            );

            // Rail -> Hidden updates second browser window, still leaving chooser width intact.
            first.runtime().update(|app, tx| {
                commands::run(app, "toggle-sidebar", On::Focus, tx);
            });
            assert!(
                second.run_until(PATIENCE, |h| h.app().sidebar.step() == Step::Hidden),
                "second browser window follows hidden sidebar live"
            );
            assert!(
                chooser.run_until(PATIENCE, |h| !shell::preferences(h.app()).sidebar_expanded),
                "chooser receives expanded=false notification"
            );
            assert_eq!(chooser.app().sidebar.step(), Step::Full);

            // Collapsed sections and place visibility propagate across windows.
            change(&mut first, |saved| {
                saved.sidebar_pinned_collapsed = true;
                saved.sidebar_devices_collapsed = true;
                saved.sidebar_show_home = false;
            });
            assert!(
                second.run_until(PATIENCE, |h| {
                    h.app().sidebar.collapsed_sections() == (true, true)
                        && !h.app().sidebar.places().iter().any(|p| p.id == "home")
                }),
                "second browser window follows collapsed sections and hidden Home live"
            );
            assert!(
                chooser.run_until(PATIENCE, |h| {
                    h.app().sidebar.collapsed_sections() == (true, true)
                }),
                "chooser follows shared collapsed sections live"
            );
        },
    );
}

fn open_chooser(
    ui: UiThread,
    shared: crate::settings::Saved,
    folder: &std::path::Path,
) -> Offscreen {
    use crate::{
        App,
        chooser::source::ChooserFileSource,
        portal::{ChooserKind, ChooserRequest},
    };
    let request = ChooserRequest {
        token: "save-notice-chooser-test".into(),
        kind: ChooserKind::Open {
            directory: false,
            multiple: false,
        },
        title: "Open".into(),
        accept_label: "Open".into(),
        modal: false,
        parent: None,
        initial_directory: folder.to_path_buf(),
        filters: Vec::new(),
        current_filter: None,
        choices: Vec::new(),
        parent_size_hint: None,
    };
    let chooser_app = App::new_chooser(
        &ui,
        shared,
        (
            request,
            ChooserFileSource::new(None),
            None,
            Box::new(|_| {}),
        ),
    );
    Offscreen::from_app(ui, chooser_app, (1200.0, 800.0))
}

fn has_dialog(host: &Offscreen, name: &str) -> bool {
    let tree = host.tree();
    !crate::test_support::view::all(&tree, &|node| {
        node["role"] == "dialog" && node["name"] == name
    })
    .is_empty()
}

fn settle_hosts(hosts: &mut [&mut Offscreen]) {
    strata_core::storage::writer::settle();
    for _ in 0..4 {
        let mut any = false;
        for host in hosts.iter_mut() {
            while host.turn() {
                any = true;
            }
        }
        if !any {
            break;
        }
    }
}

fn dismiss_dialog(host: &mut Offscreen) {
    use rune::{Key, KeyEvent, Mods};
    crate::test_support::send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    while host.turn() {}
}

#[test]
fn unreadable_settings_notice_shows_once_across_browser_windows_and_skips_chooser_and_inactive() {
    const TITLE: &str = "Settings file can't be read";
    in_own_process(
        &format!(
            "{MODULE}::unreadable_settings_notice_shows_once_across_browser_windows_and_skips_chooser_and_inactive"
        ),
        &[],
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            std::fs::write(&path, "show_hidden = [unclosed\n").expect("write unreadable settings");

            let folder = crate::test_support::fixture();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut chooser = open_chooser(ui, shell::share_settings(first.app()), folder.path());

            first.runtime().window_focus(false);
            second.runtime().window_focus(false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);

            // Failing commits in chooser and inactive browser windows log only and keep the streak armed.
            change(&mut chooser, |saved| saved.folder_peeking = true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            for host in [&first, &second, &chooser] {
                assert!(
                    !has_dialog(host, TITLE),
                    "chooser must not trigger a modal dialog"
                );
            }

            change(&mut first, |saved| saved.type_to_search = false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            for host in [&first, &second, &chooser] {
                assert!(
                    !has_dialog(host, TITLE),
                    "inactive browser window must not trigger a modal dialog"
                );
            }

            // Focusing a browser window later must not surface a stale notice from earlier background failures.
            first.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(
                !has_dialog(&first, TITLE),
                "focusing a browser window must not pop up a stale notice"
            );

            // A subsequent change in the active browser window warns once because the streak stayed armed.
            change(&mut first, |saved| saved.show_hidden = true);
            assert!(
                first.run_until(PATIENCE, |h| has_dialog(h, TITLE)),
                "active browser window shows the unreadable-settings notice"
            );
            assert!(!has_dialog(&second, TITLE));
            assert!(!has_dialog(&chooser, TITLE));

            // A later change in a sibling browser window does not open a duplicate notice.
            dismiss_dialog(&mut first);
            assert!(!has_dialog(&first, TITLE));
            first.runtime().window_focus(false);
            second.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);

            change(&mut second, |saved| saved.show_hidden = false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(
                !has_dialog(&second, TITLE),
                "sibling browser window must not show a duplicate notice in the same session"
            );
            assert!(!has_dialog(&first, TITLE));
        },
    );
}

#[test]
fn write_failure_notice_deduplicates_rearms_across_windows_and_routes_to_active_browser() {
    const TITLE: &str = "Settings can't be saved";
    in_own_process(
        &format!(
            "{MODULE}::write_failure_notice_deduplicates_rearms_across_windows_and_routes_to_active_browser"
        ),
        &[],
        || {
            let folder = crate::test_support::fixture();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut chooser = open_chooser(ui, shell::share_settings(first.app()), folder.path());

            let path = settings_path();
            std::fs::create_dir_all(&path).expect("block settings.toml with a directory");

            // With only a chooser or unfocused browser windows, failed saves show no dialog and keep the streak armed.
            first.runtime().window_focus(false);
            second.runtime().window_focus(false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);

            change(&mut chooser, |saved| saved.folder_peeking = true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            for host in [&first, &second, &chooser] {
                assert!(
                    !has_dialog(host, TITLE),
                    "chooser failure must not open a dialog"
                );
            }

            change(&mut first, |saved| saved.type_to_search = false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            for host in [&first, &second, &chooser] {
                assert!(
                    !has_dialog(host, TITLE),
                    "inactive failure must not open a dialog"
                );
            }

            // Focusing first does not pop a stale notice; a background failure in inactive second routes to active first.
            first.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(!has_dialog(&first, TITLE));

            change(&mut second, |saved| saved.folder_peeking = false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(
                has_dialog(&first, TITLE),
                "active browser window shows the write-failure notice"
            );
            assert!(!has_dialog(&second, TITLE));
            assert!(!has_dialog(&chooser, TITLE));

            // Dismissing in first and failing again in newly-active second stays suppressed within the streak.
            dismiss_dialog(&mut first);
            assert!(!has_dialog(&first, TITLE));
            first.runtime().window_focus(false);
            second.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);

            change(&mut second, |saved| saved.folder_peeking = true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(
                !has_dialog(&second, TITLE),
                "sibling window must not duplicate the active failure streak notice"
            );

            // Restoring writeability and saving in first re-arms the shared streak for second.
            std::fs::remove_dir(&path).expect("unblock settings.toml");
            change(&mut first, |saved| saved.folder_peeking = false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            let saved_text = std::fs::read_to_string(&path).expect("settings saved after recovery");
            let persisted: Preferences = toml::from_str(&saved_text).expect("valid saved settings");
            assert!(!persisted.folder_peeking);

            std::fs::remove_file(&path).expect("remove recovered settings file");
            std::fs::create_dir(&path).expect("block settings.toml again");
            change(&mut second, |saved| saved.folder_peeking = true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(
                has_dialog(&second, TITLE),
                "successful save in window 1 re-armed window 2 for a new failure streak"
            );
            assert!(!has_dialog(&first, TITLE));
        },
    );
}

#[test]
fn hidden_window_cancels_pending_save_notice_and_leaves_streak_armed() {
    const TITLE: &str = "Settings file can't be read";
    in_own_process(
        &format!("{MODULE}::hidden_window_cancels_pending_save_notice_and_leaves_streak_armed"),
        &[],
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            std::fs::write(&path, "show_hidden = [unclosed\n").expect("write unreadable settings");

            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            while host.turn() {}

            // Queue a notice while active, then hide the window before the queued delivery runs.
            host.runtime().update(|app, tx| {
                shell::saved(app).change(|saved| saved.folder_peeking = true);
                shell::window_shown(app, false, tx);
            });
            while host.turn() {}
            assert!(
                !has_dialog(&host, TITLE),
                "a window hidden before delivery must not show the notice"
            );

            // Showing the window again does not surface a stale notice, and the next change still warns.
            host.runtime()
                .update(|app, tx| shell::window_shown(app, true, tx));
            while host.turn() {}
            assert!(!has_dialog(&host, TITLE));

            change(&mut host, |saved| saved.folder_peeking = false);
            assert!(
                host.run_until(PATIENCE, |h| has_dialog(h, TITLE)),
                "cancelling delivery on a hidden window keeps the streak armed"
            );
        },
    );
}

#[test]
fn folder_views_notice_streaks_coordinate_across_windows_and_skip_chooser_and_inactive() {
    use strata_desktop::settings::{folder_views_path, save_notice::NoticeProblem};

    const TITLE: &str = "Folder settings can't be saved";
    in_own_process(
        &format!(
            "{MODULE}::folder_views_notice_streaks_coordinate_across_windows_and_skip_chooser_and_inactive"
        ),
        &[],
        || {
            let folder = crate::test_support::fixture();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut chooser = open_chooser(ui, shell::share_settings(first.app()), folder.path());

            let report = |host: &mut Offscreen| {
                host.runtime().update(|app, _| {
                    let error = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
                    shell::saved(app).report_folder_views_problem(
                        NoticeProblem::WriteFailed,
                        &folder_views_path(),
                        &error,
                    );
                });
            };

            first.runtime().window_focus(false);
            second.runtime().window_focus(false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);

            report(&mut chooser);
            report(&mut first);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            for host in [&first, &second, &chooser] {
                assert!(!has_dialog(host, TITLE));
            }

            first.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(!has_dialog(&first, TITLE));

            report(&mut first);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(has_dialog(&first, TITLE));
            assert!(!has_dialog(&second, TITLE));

            dismiss_dialog(&mut first);
            first.runtime().window_focus(false);
            second.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);

            report(&mut second);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(
                !has_dialog(&second, TITLE),
                "folder-views notice streak is shared across windows"
            );

            first
                .runtime()
                .update(|app, _| shell::saved(app).folder_views_saved());
            report(&mut second);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(
                has_dialog(&second, TITLE),
                "folder_views_saved in window 1 re-arms window 2"
            );
        },
    );
}
