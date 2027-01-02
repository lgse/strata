// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, WheelEvent};
use strata_components::sidebar::Step;
use strata_core::model::{Location, MetadataValue};
use strata_desktop::settings::{
    CornerRoundness, FileIconColors, FontWeight, Preferences, ScrollbarHoverWidth, SidebarSection,
    TouchpadScrollSpeed, default_corner_roundness, folder_views_path, save_notice::NoticeProblem,
    settings_path,
};
use strata_kit::{shape, slots::scroll as scroll_tokens};

use crate::{
    App,
    chooser::source::ChooserFileSource,
    commands::{self, On},
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest},
    settings_dialog::tests::click,
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, in_own_process, send_key},
};

const MODULE: &str = "settings::tests";

fn in_proc(name: &str, f: impl FnOnce()) {
    in_own_process(&format!("{MODULE}::{name}"), &[], f);
}

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn change(h: &mut Offscreen, f: impl FnOnce(&mut Preferences) + 'static) {
    h.runtime().update(move |a, _| shell::saved(a).change(f));
}

fn reads(h: &mut Offscreen, wanted: impl Fn(&Preferences) -> bool) -> bool {
    h.run_until(PATIENCE, |h| wanted(shell::preferences(h.app())))
}

fn write_settings(content: &str) {
    let p = settings_path();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, content).unwrap();
}

fn open_chooser(
    ui: UiThread,
    shared: crate::settings::Saved,
    folder: &std::path::Path,
) -> Offscreen {
    let req = ChooserRequest {
        token: "settings-chooser".into(),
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
    Offscreen::from_app(
        ui,
        App::new_chooser(
            &ui,
            shared,
            (req, ChooserFileSource::new(None), None, Box::new(|_| {})),
        ),
        (1200.0, 800.0),
    )
}

fn has_dialog(h: &Offscreen, name: &str) -> bool {
    let tree = h.tree();
    !crate::test_support::view::all(&tree, &|n| n["role"] == "dialog" && n["name"] == name)
        .is_empty()
}

fn settle_hosts(hosts: &mut [&mut Offscreen]) {
    strata_core::storage::writer::settle();
    for _ in 0..4 {
        let mut any = false;
        for h in hosts.iter_mut() {
            while h.turn() {
                any = true;
            }
        }
        if !any {
            break;
        }
    }
}

fn dismiss_dialog(h: &mut Offscreen) {
    send_key(
        h,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    while h.turn() {}
}

#[test]
fn shared_settings_look_propagation_drop_unregistration_and_startup_overrides() {
    in_proc(
        "shared_settings_look_propagation_drop_unregistration_and_startup_overrides",
        || {
            write_settings("mode = \"theme\"\ntheme = \"tokyo-night\"\n");
            let target = if default_corner_roundness() == CornerRoundness::SQUARE {
                CornerRoundness::DEFAULT
            } else {
                CornerRoundness::new(100)
            };
            let target_factor = shape::factor(target.percent() as u16);

            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut told = 0;
            first
                .runtime()
                .update(|a, _| told = shell::saved(a).windows_told());
            assert_eq!(told, 2);

            // Preferences & look (scrollbar hover width, corner roundness, plugins, font weight) propagate live across windows.
            let regular = second.app().look.kit.ty.ui.weight;
            let peeking = !shell::preferences(first.app()).folder_peeking;
            first.runtime().update(move |a, tx| {
                shell::saved(a).change(move |s| {
                    s.folder_peeking = peeking;
                    s.plugins_enabled = false;
                    s.scrollbar_hover_width = ScrollbarHoverWidth::new(22);
                    s.corner_roundness = target;
                    s.interface_font_weight = FontWeight::BOLD;
                    s.file_icon_colors = FileIconColors::Category;
                });
                shell::follow_look_tx(a, tx);
            });
            wait(&mut second, |h| {
                shell::preferences(h.app()).folder_peeking == peeking
                    && !shell::preferences(h.app()).plugins_enabled
                    && scroll_tokens::hover_width(&h.app().look) == Some(22.0)
                    && (h.app().look.roundness - target_factor).abs() < f32::EPSILON
                    && h.app().look.kit.ty.ui.weight == regular + 300.0
                    && h.app().look.category_icons
                    && h.app().look.icons.name == "lucide"
            });

            second.runtime().update(|a, tx| {
                shell::saved(a).change(|s| s.scrollbar_expand_on_hover = false);
                shell::follow_look_tx(a, tx);
            });
            wait(&mut first, |h| {
                scroll_tokens::hover_width(&h.app().look).is_none()
            });

            // Dropping second unregisters it; saves persist cleanly.
            drop(second);
            change(&mut first, move |s| s.folder_peeking = !peeking);
            assert!(reads(&mut first, |s| s.folder_peeking == !peeking));
            first
                .runtime()
                .update(|a, _| told = shell::saved(a).windows_told());
            assert_eq!(told, 1);

            strata_core::storage::writer::flush_at_exit();
            let saved: Preferences =
                toml::from_str(&std::fs::read_to_string(settings_path()).unwrap()).unwrap();
            assert_eq!(
                (
                    saved.folder_peeking,
                    saved.plugins_enabled,
                    saved.scrollbar_expand_on_hover,
                    saved.corner_roundness,
                    saved.interface_font_weight,
                    saved.file_icon_colors
                ),
                (
                    !peeking,
                    false,
                    false,
                    target,
                    FontWeight::BOLD,
                    FileIconColors::Category
                )
            );

            // Explicit startup overrides apply on first frame.
            write_settings(
                "mode = \"theme\"\ntheme = \"tokyo-night\"\nplugins_enabled = false\nscrollbar_expand_on_hover = true\nscrollbar_hover_width = 18\ncorner_roundness = 60\ninterface_font_weight = 300\nfile_icon_colors = \"category\"\n",
            );
            let fresh = Offscreen::new(ui, startup::load_settings());
            assert_eq!(
                (
                    shell::preferences(fresh.app()).plugins_enabled,
                    scroll_tokens::hover_width(&fresh.app().look),
                    fresh.app().look.roundness,
                    fresh.app().look.kit.ty.ui.weight,
                    fresh.app().look.category_icons,
                    fresh.app().look.icons.name
                ),
                (
                    false,
                    Some(18.0),
                    shape::factor(60),
                    regular - 100.0,
                    true,
                    "lucide"
                )
            );
        },
    );
}

fn list_scrolled(h: &mut Offscreen, touchpad: bool) -> f32 {
    let offset = |h: &Offscreen| h.app().list.single.pane.collection().scroll_offset();
    let before = offset(h);
    let mut wheel = WheelEvent::new(0.0, -20.0).at(720.0, 450.0);
    wheel.precise = touchpad;
    wheel.notch = !touchpad;
    h.runtime().wheel_event(wheel);
    while h.turn() {}
    assert!(h.run_until(PATIENCE, |h| offset(h) > before));
    crate::test_support::view::idle(h);
    offset(h) - before
}

#[test]
fn touchpad_scroll_speed_applies_at_startup_and_live_across_windows() {
    in_proc(
        "touchpad_scroll_speed_applies_at_startup_and_live_across_windows",
        || {
            write_settings(
                "mode = \"theme\"\ntheme = \"tokyo-night\"\nbrowser_mode = \"list\"\ntouchpad_scroll_speed = 200\n",
            );
            let folder = tempfile::tempdir().unwrap();
            for i in 0..200 {
                std::fs::write(folder.path().join(format!("entry-{i:03}.txt")), "x").unwrap();
            }
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            for h in [&mut first, &mut second] {
                h.app().open(Location::local(folder.path()));
                wait(h, |h| h.app().list.single.pane.source().len() == 200);
                crate::test_support::view::idle(h);
                assert!((list_scrolled(h, true) - 40.0).abs() < 1.0);
                assert!((list_scrolled(h, false) - 20.0).abs() < 1.0);
            }

            change(&mut first, |s| {
                s.touchpad_scroll_speed = TouchpadScrollSpeed::new(480);
            });
            assert!(reads(&mut second, |s| s.touchpad_scroll_speed.percent() == 480));
            let shared = shell::share_settings(first.app());
            let mut chooser = open_chooser(ui, shared, folder.path());
            while chooser.turn() {}
            for h in [&mut first, &mut second] {
                while h.turn() {}
                assert!((list_scrolled(h, true) - 96.0).abs() < 1.0);
                assert!((list_scrolled(h, false) - 20.0).abs() < 1.0);
            }
            let multiplier = chooser.runtime_ref().trackpad_scroll_multiplier();
            assert!((multiplier - 4.8).abs() < f32::EPSILON);
        },
    );
}

#[test]
fn column_width_ratio_applies_at_startup_and_live_across_windows() {
    in_proc(
        "column_width_ratio_applies_at_startup_and_live_across_windows",
        || {
            write_settings(
                "mode = \"theme\"\ntheme = \"tokyo-night\"\nbrowser_mode = \"columns\"\ncolumns_width_ratio = \"0.5, 1, 2\"\n",
            );
            let folder = tempfile::tempdir().unwrap();
            let sub = folder.path().join("alpha");
            let deep = sub.join("beta");
            std::fs::create_dir_all(&deep).unwrap();
            std::fs::write(deep.join("file.txt"), "x").unwrap();

            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let widths = |h: &Offscreen| -> Vec<f32> { h.app().columns.column_widths() };

            for h in [&mut first, &mut second] {
                h.app().open(Location::local(folder.path()));
                wait(h, |h| !h.app().columns.column_widths().is_empty());
                crate::test_support::view::idle(h);
                // Opening root with mirror enabled shows [root, alpha] -> [1x, 2x] = [300, 600],
                // or single root [2x] = [600].
                let w = widths(h);
                assert_eq!(*w.last().unwrap(), 600.0, "last pane starts at 2x: {w:?}");
            }

            // Descend into alpha/beta so 3 panes are open: [0.5x, 1x, 2x] = [150, 300, 600].
            first.app().browser.descend(0, Location::local(&sub));
            wait(&mut first, |h| h.app().columns.column_widths().len() >= 2);
            first.app().browser.descend(1, Location::local(&deep));
            wait(&mut first, |h| h.app().columns.column_widths().len() == 3);
            crate::test_support::view::idle(&mut first);
            assert_eq!(widths(&first), vec![150.0, 300.0, 600.0]);

            // Updating columns_width_ratio propagates live across open windows.
            change(&mut first, |s| {
                s.columns_width_ratio =
                    strata_desktop::settings::ColumnWidthRatios::parse("1, 2").unwrap();
            });
            assert!(reads(&mut second, |s| {
                s.columns_width_ratio.as_slice() == [1.0, 2.0]
            }));
            for h in [&mut first, &mut second] {
                while h.turn() {}
            }
            assert_eq!(widths(&first), vec![300.0, 300.0, 600.0]);
            assert_eq!(*widths(&second).last().unwrap(), 600.0);

            // Navigating back (closing deepest pane) resizes remaining panes to [1x, 2x] = [300, 600].
            first.app().browser.close_column(2);
            wait(&mut first, |h| h.app().columns.column_widths().len() == 2);
            crate::test_support::view::idle(&mut first);
            assert_eq!(widths(&first), vec![300.0, 600.0]);

            // Updating browser_column_width alongside custom ratios scales the panes proportionally.
            change(&mut first, |s| {
                s.browser_column_width = Some(420);
                s.columns_width_ratio =
                    strata_desktop::settings::ColumnWidthRatios::parse("1, 1.5, 1").unwrap();
            });
            assert!(reads(&mut second, |s| {
                s.browser_column_width == Some(420)
                    && s.columns_width_ratio.as_slice() == [1.0, 1.5, 1.0]
            }));
            first.runtime().update(|a, tx| {
                a.columns.apply_default_width(420.0, &a.look, tx);
            });
            for h in [&mut first, &mut second] {
                while h.turn() {}
            }
            assert_eq!(widths(&first), vec![630.0, 420.0]);
            first.app().browser.descend(1, Location::local(&deep));
            wait(&mut first, |h| h.app().columns.column_widths().len() == 3);
            crate::test_support::view::idle(&mut first);
            assert_eq!(widths(&first), vec![420.0, 630.0, 420.0]);
        },
    );
}

#[test]
fn arrow_navigation_scoped_applies_at_startup_and_toggles_live_across_windows() {
    in_proc(
        "arrow_navigation_scoped_applies_at_startup_and_toggles_live_across_windows",
        || {
            write_settings(
                "mode = \"theme\"\ntheme = \"tokyo-night\"\narrow_navigation_scoped = true\n",
            );
            let folder = fixture();
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            for h in [&mut first, &mut second] {
                h.app().open(Location::local(folder.path()));
                wait(h, |h| {
                    h.app().browser().column_entry_counts(0).is_some()
                        && h.app().sidebar.is_started()
                });
                h.runtime()
                    .update(|_, tx| tx.focus(crate::columns::VIEW, true));
                while h.turn() {}
            }

            let left = KeyEvent {
                key: Key::Left,
                mods: Mods::default(),
            };
            let focused = |h: &mut Offscreen| {
                let mut k = None;
                h.runtime()
                    .update(|_, tx| k = tx.focused().map(str::to_owned));
                k
            };
            for h in [&mut first, &mut second] {
                send_key(h, left.clone());
                while h.turn() {}
                assert_eq!(focused(h).as_deref(), Some(crate::columns::VIEW));
            }

            let toggle = KeyEvent {
                key: Key::Text("\\".into()),
                mods: Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            };
            send_key(&mut first, toggle.clone());
            while first.turn() {}
            assert!(reads(&mut second, |s| !s.arrow_navigation_scoped));
            send_key(&mut second, left.clone());
            while second.turn() {}
            assert!(
                focused(&mut second)
                    .as_deref()
                    .is_some_and(|k| k.starts_with("sidebar-"))
            );

            send_key(&mut second, toggle);
            while second.turn() {}
            assert!(reads(&mut first, |s| s.arrow_navigation_scoped));
            send_key(&mut first, left);
            while first.turn() {}
            assert_eq!(focused(&mut first).as_deref(), Some(crate::columns::VIEW));
        },
    );
}

#[test]
fn hidden_files_last_switch_resorts_every_window_and_the_chooser() {
    in_proc(
        "hidden_files_last_switch_resorts_every_window_and_the_chooser",
        || {
            write_settings("mode = \"theme\"\ntheme = \"tokyo-night\"\nshow_hidden = true\n");
            let folder = tempfile::tempdir().unwrap();
            for name in [".env", "notes.txt"] {
                std::fs::write(folder.path().join(name), name).unwrap();
            }
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut chooser = open_chooser(ui, shell::share_settings(first.app()), folder.path());
            let lists = |h: &Offscreen, expected: [&str; 2]| {
                h.app().browser().with_column_entries(0, |entries| {
                    entries.iter().map(|e| e.display_name.as_str()).eq(expected)
                }) == Some(true)
            };
            for h in [&mut first, &mut second, &mut chooser] {
                h.app().open(Location::local(folder.path()));
                wait(h, |h| lists(h, [".env", "notes.txt"]));
            }

            click(&mut first, "header-settings");
            for expected in [["notes.txt", ".env"], [".env", "notes.txt"]] {
                click(&mut first, "settings-switch-hidden-last");
                for h in [&mut first, &mut second, &mut chooser] {
                    wait(h, |h| lists(h, expected));
                }
            }
        },
    );
}

#[test]
fn view_grouping_column_sizes_and_sidebar_propagate_across_windows() {
    in_proc(
        "view_grouping_column_sizes_and_sidebar_propagate_across_windows",
        || {
            write_settings(
                "mode = \"theme\"\ntheme = \"tokyo-night\"\ncolumns_show_sizes = false\n",
            );
            let folder = fixture();
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut chooser = open_chooser(ui, shell::share_settings(first.app()), folder.path());
            chooser.app().open(Location::local(folder.path()));

            let entry = |h: &Offscreen, name: &str| {
                h.app()
                    .browser()
                    .with_column_entries(0, |es| {
                        es.iter().find(|e| e.display_name == name).cloned()
                    })
                    .flatten()
            };
            for h in [&mut first, &mut second] {
                h.app().open(Location::local(folder.path()));
                wait(h, |h| {
                    h.app().sidebar.is_started()
                        && entry(h, "documents")
                            .is_some_and(|e| e.modified_unix_seconds != MetadataValue::Unknown)
                });
            }
            wait(&mut chooser, |h| h.app().sidebar.is_started());
            assert_eq!(
                entry(&second, "documents").unwrap().child_count,
                MetadataValue::Unknown
            );

            first.runtime().update(|a, _| {
                shell::saved(a).change(|s| s.columns_show_sizes = true);
                a.columns.show_sizes(true);
            });
            wait(&mut second, |h| {
                shell::preferences(h.app()).columns_show_sizes
                    && entry(h, "documents")
                        .is_some_and(|e| e.child_count != MetadataValue::Unknown)
            });

            first
                .runtime()
                .update(|a, tx| _ = commands::run(a, "view-list", On::Focus, tx));
            wait(&mut second, |h| {
                shell::shown_view(h.app()).is_some_and(|v| (v.shows)("list"))
            });
            for grouped in [true, false] {
                first.runtime().update(move |a, tx| {
                    shell::saved(a).change(move |s| s.group_by_type = grouped);
                    crate::filter::close_for_regroup(a, tx);
                    shell::regroup(a, tx);
                });
                wait(&mut second, |h| {
                    h.app().browser().shows_type_groups(0) == grouped
                });
            }
            first
                .runtime()
                .update(|a, tx| _ = commands::run(a, "view-icons", On::Focus, tx));
            wait(&mut second, |h| {
                shell::shown_view(h.app()).is_some_and(|v| (v.shows)("icons"))
            });

            // Sidebar steps propagate across browsers while chooser keeps its own width; sections propagate to all.
            for step in [Step::Rail, Step::Hidden] {
                first
                    .runtime()
                    .update(|a, tx| _ = commands::run(a, "toggle-sidebar", On::Focus, tx));
                wait(&mut second, |h| h.app().sidebar.step() == step);
                assert_eq!(chooser.app().sidebar.step(), Step::Full);
            }
            change(&mut first, |s| {
                s.sidebar_pinned_collapsed = true;
                s.sidebar_devices_collapsed = true;
                s.sidebar_show_home = false;
                s.sidebar_show_system_mounts = true;
                s.sidebar_hidden_system_mounts = vec!["/boot".into()];
            });
            let hidden_drives = ["/boot".to_owned()];
            wait(&mut second, |h| {
                h.app().sidebar.collapsed_sections() == (true, true)
                    && !h.app().sidebar.places().iter().any(|p| p.id == "home")
                    && h.app().sidebar.system_drives_listed_with() == (true, &hidden_drives[..])
            });
            wait(&mut chooser, |h| {
                h.app().sidebar.collapsed_sections() == (true, true)
                    && h.app().sidebar.system_drives_listed_with() == (true, &hidden_drives[..])
            });
            change(&mut first, |s| {
                s.sidebar_sections = vec![SidebarSection {
                    id: 4,
                    name: "Work".into(),
                    collapsed: true,
                    pins: Vec::new(),
                }];
            });
            for other in [&mut second, &mut chooser] {
                wait(other, |h| {
                    h.app().sidebar.user_sections() == [("Work".to_owned(), true)]
                });
            }
        },
    );
}

#[test]
fn unreadable_settings_notice_deduplicates_skips_inactive_chooser_and_hidden_window() {
    const TITLE: &str = "Settings file can't be read";
    in_proc(
        "unreadable_settings_notice_deduplicates_skips_inactive_chooser_and_hidden_window",
        || {
            write_settings("show_hidden = [unclosed\n");
            let folder = fixture();
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut chooser = open_chooser(ui, shell::share_settings(first.app()), folder.path());

            // Hidden window cancels queued notice; chooser & inactive browser stay silent.
            second.runtime().window_focus(false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            first.runtime().update(|a, tx| {
                shell::saved(a).change(|s| s.folder_peeking = true);
                shell::window_shown(a, false, tx);
            });
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(!has_dialog(&first, TITLE));
            first
                .runtime()
                .update(|a, tx| shell::window_shown(a, true, tx));
            first.runtime().window_focus(false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            change(&mut chooser, |s| s.folder_peeking = false);
            change(&mut first, |s| s.type_to_search = false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            first.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(
                !has_dialog(&first, TITLE)
                    && !has_dialog(&second, TITLE)
                    && !has_dialog(&chooser, TITLE)
            );

            // Active browser warns once; sibling does not duplicate.
            change(&mut first, |s| s.show_hidden = true);
            wait(&mut first, |h| has_dialog(h, TITLE));
            assert!(!has_dialog(&second, TITLE) && !has_dialog(&chooser, TITLE));
            dismiss_dialog(&mut first);
            first.runtime().window_focus(false);
            second.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            change(&mut second, |s| s.show_hidden = false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(!has_dialog(&second, TITLE));
        },
    );
}

#[test]
fn write_failure_and_folder_views_notices_route_deduplicate_and_rearm_across_windows() {
    const SETTINGS_TITLE: &str = "Settings can't be saved";
    const FOLDER_TITLE: &str = "Folder settings can't be saved";
    in_proc(
        "write_failure_and_folder_views_notices_route_deduplicate_and_rearm_across_windows",
        || {
            let folder = fixture();
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut chooser = open_chooser(ui, shell::share_settings(first.app()), folder.path());

            let path = settings_path();
            std::fs::create_dir_all(&path).unwrap();
            first.runtime().window_focus(false);
            second.runtime().window_focus(false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);

            // Chooser & inactive browser stay silent; background failure routes to active window; recovery re-arms.
            change(&mut chooser, |s| s.folder_peeking = true);
            change(&mut first, |s| s.type_to_search = false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            first.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(!has_dialog(&first, SETTINGS_TITLE));

            change(&mut second, |s| s.folder_peeking = false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(
                has_dialog(&first, SETTINGS_TITLE)
                    && !has_dialog(&second, SETTINGS_TITLE)
                    && !has_dialog(&chooser, SETTINGS_TITLE)
            );

            dismiss_dialog(&mut first);
            first.runtime().window_focus(false);
            second.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            change(&mut second, |s| s.folder_peeking = true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(!has_dialog(&second, SETTINGS_TITLE));

            std::fs::remove_dir(&path).unwrap();
            change(&mut first, |s| s.folder_peeking = false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
            change(&mut second, |s| s.folder_peeking = true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(has_dialog(&second, SETTINGS_TITLE) && !has_dialog(&first, SETTINGS_TITLE));
            dismiss_dialog(&mut second);

            // Folder-views notices follow the same routing, dedup, and re-arm rules.
            let report = |h: &mut Offscreen| {
                h.runtime().update(|a, _| {
                    let err = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
                    shell::saved(a).report_folder_views_problem(
                        NoticeProblem::WriteFailed,
                        &folder_views_path(),
                        &err,
                    );
                });
            };
            second.runtime().window_focus(false);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            report(&mut chooser);
            report(&mut first);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(!has_dialog(&first, FOLDER_TITLE) && !has_dialog(&chooser, FOLDER_TITLE));
            first.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            report(&mut first);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(has_dialog(&first, FOLDER_TITLE) && !has_dialog(&second, FOLDER_TITLE));

            dismiss_dialog(&mut first);
            first.runtime().window_focus(false);
            second.runtime().window_focus(true);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            report(&mut second);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(!has_dialog(&second, FOLDER_TITLE));
            first
                .runtime()
                .update(|a, _| shell::saved(a).folder_views_saved());
            report(&mut second);
            settle_hosts(&mut [&mut first, &mut second, &mut chooser]);
            assert!(has_dialog(&second, FOLDER_TITLE));
        },
    );
}

#[test]
fn encrypted_volume_data_follows_the_saved_choice_and_live_changes() {
    in_proc(
        "encrypted_volume_data_follows_the_saved_choice_and_live_changes",
        || {
            use strata_fs::adapters::private_volumes;

            use crate::thumbnails::tests::{cache_thumbnail, pngs_in};

            write_settings("encrypted_volume_data_on_volume = false\n");
            let volume = tempfile::tempdir().unwrap();
            let _unlocked = private_volumes::declare_for_test(volume.path());
            let on_volume = volume
                .path()
                .join(format!(".strata-{}", rustix::process::geteuid().as_raw()))
                .join("thumbnails/large");
            let on_system_disk =
                std::path::PathBuf::from(std::env::var_os("XDG_CACHE_HOME").unwrap())
                    .join("thumbnails/large");
            let cache = |name: &str| {
                let photo = volume.path().join(name);
                std::fs::write(&photo, b"raw").unwrap();
                cache_thumbnail(&photo);
                (pngs_in(&on_volume), pngs_in(&on_system_disk))
            };

            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            assert_eq!(cache("saved-off.png"), (0, 1), "before Settings opens");

            change(&mut second, |p| p.encrypted_volume_data_on_volume = true);
            assert!(reads(&mut first, |p| p.encrypted_volume_data_on_volume));
            assert_eq!(cache("on.png"), (1, 1));

            change(&mut first, |p| p.encrypted_volume_data_on_volume = false);
            assert!(reads(&mut second, |p| !p.encrypted_volume_data_on_volume));
            assert_eq!(cache("off-again.png"), (1, 2));
        },
    );
}
