// SPDX-License-Identifier: MIT

use std::cell::{Cell, RefCell};

use rune::{El, Key, KeyEvent, Mods, Tx, el};
use strata_fs::app::BrowserEvent;

use crate::{
    App,
    commands::Holds,
    events::Change,
    host::offscreen::Offscreen,
    shell,
    slots::{Entry, Frame, Listener, Place, Setup, Sidebar, Strip, View},
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, idle_view, in_own_process, send_key},
};

const MODULE: &str = "shell::tests";

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static TYPING: Cell<bool> = const { Cell::new(false) };
    static ASKING: Cell<bool> = const { Cell::new(false) };
    static STRIP_SHOWS: Cell<bool> = const { Cell::new(false) };
}

fn note(line: impl Into<String>) {
    LOG.with_borrow_mut(|l| l.push(line.into()));
}
fn noted() -> Vec<String> {
    LOG.with_borrow_mut(std::mem::take)
}

struct Tag<const ID: u8>;
fn tag_name<const ID: u8>() -> &'static str {
    match ID {
        0 => "tabs",
        1 => "sidebar",
        2 => "files",
        3 => "menu",
        _ => "other",
    }
}
fn placed<const ID: u8>(_: &App, _: &mut Frame<'_, App>) -> Option<El> {
    Some(
        el().key(format!("made-{}", tag_name::<ID>()))
            .w(40.0)
            .h(20.0)
            .focusable(true),
    )
}
fn listen<const ID: u8>(_: &Setup<'_>) -> Option<Listener<App>> {
    Some(Box::new(|ev, _, heard| {
        if matches!(ev, BrowserEvent::HiddenToggled { .. }) {
            heard.then(|_: &mut App, _: &mut Tx| {
                note(format!("{} applies", tag_name::<ID>()));
                true
            });
        }
    }))
}
fn part<const ID: u8>(place: Place<App>) -> Entry<App> {
    Entry {
        name: tag_name::<ID>(),
        kind: std::any::TypeId::of::<Tag<ID>>,
        place,
        listen: listen::<ID>,
        publish: |_| note(format!("{} publishes", tag_name::<ID>())),
        caught_up: |_| note(format!("{} has caught up", tag_name::<ID>())),
        customized: |_| {},
        poll: |app, _, _| {
            note(format!("{} polls", tag_name::<ID>()));
            if ASKING.take() {
                app.later().then(|_: &mut App, _: &mut Tx| {
                    note("answered");
                    true
                });
            }
            false
        },
        switched: |_, _| note(format!("{} switched", tag_name::<ID>())),
        tab_hidden: |_, _| {},
        tab_shown: |_, _| {},
        commands: &[],
        keyboard: |_| TYPING.get().then_some(Holds::Edit),
    }
}

fn strip_entry() -> Entry<App> {
    part::<0>(Place::Tabs(Strip {
        build: |_, close, _| Some(rune::row().key("made-tabs").children(close)),
        new_tab: None,
        shows: |_| STRIP_SHOWS.get(),
    }))
}
fn view_and_strip() -> Vec<Entry<App>> {
    vec![
        part::<2>(Place::View(idle_view("made-files", placed::<2>, |_| true))),
        strip_entry(),
    ]
}
fn full_mock_parts() -> Vec<Entry<App>> {
    let other = View {
        apply: |_, ch, _| {
            let lbl = match ch {
                Change::Reset => "reset",
                Change::Added(_) => "added",
                Change::Rows { .. } => "rows",
                Change::Loaded { .. } => "loaded",
                Change::Selection { .. } => "selection",
                _ => "other",
            };
            note(format!("other {lbl}"));
            true
        },
        ..idle_view("made-other", placed::<4>, |m| m == "other")
    };
    vec![
        part::<3>(Place::Overlays(placed::<3>)),
        part::<2>(Place::View(idle_view("made-files", placed::<2>, |m| {
            m != "other"
        }))),
        part::<4>(Place::View(other)),
        part::<1>(Place::Sidebar(Sidebar {
            build: placed::<1>,
            focus: |_| Some("made-sidebar".into()),
            held_back: |_| 0.0,
        })),
        strip_entry(),
    ]
}

fn has_key_in(host: &Offscreen, within: &str, key: &str) -> bool {
    let seg = format!("/{within}/");
    host.elements().iter().any(|e| {
        !e.exiting
            && e.key.as_deref() == Some(key)
            && (e.path.contains(&seg) || e.path.starts_with(&format!("{within}/")))
    })
}
fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut f = None;
    host.runtime()
        .update(|_, tx| f = tx.focused().map(str::to_owned));
    f
}
fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}
fn act<T>(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut out = None;
    host.runtime().update(|a, tx| out = Some(f(a, tx)));
    while host.turn() {}
    out.expect("update")
}
fn buttons(host: &Offscreen) -> ([bool; 3], [bool; 3]) {
    (
        [
            has_key_in(host, "header", "header-minimize"),
            has_key_in(host, "header", "header-maximize"),
            has_key_in(host, "header", "header-close"),
        ],
        [
            has_key_in(host, "made-tabs", "window-minimize"),
            has_key_in(host, "made-tabs", "window-maximize"),
            has_key_in(host, "made-tabs", "window-close"),
        ],
    )
}
fn write_settings(contents: &str) {
    let f = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(f.parent().expect("dir")).expect("mkdir");
    std::fs::write(f, contents).expect("settings");
}
fn host_parts(ui: UiThread, parts: fn() -> Vec<Entry<App>>) -> Offscreen {
    Offscreen::with_parts(parts().leak(), ui, startup::load_settings())
}

#[test]
fn shell_focus_strip_callbacks_view_switch_and_live_keymap_sync() {
    use strata_desktop::keys::{
        Active, Binding, Key as DK, Map, Modifiers, bindings::HIDDEN_FILES,
    };
    in_own_process(
        &format!("{MODULE}::shell_focus_strip_callbacks_view_switch_and_live_keymap_sync"),
        &[],
        || {
            let ui = UiThread::claim().expect("ui");
            let focus_view =
                |app: &mut App, tx: &mut Tx| tx.focus(shell::view_focus(app).expect("view"), false);

            // 1) Sidebar handoff, tab strip header ownership, keyboard hold, callback order, immediate poll, view switch.
            STRIP_SHOWS.set(false);
            let mut host = host_parts(ui, full_mock_parts);
            while host.turn() {}
            act(&mut host, focus_view);
            assert!(
                act(&mut host, shell::leave_view_at_start)
                    && focused_key(&mut host).as_deref() == Some("made-sidebar")
            );
            act(&mut host, focus_view);
            assert_eq!(focused_key(&mut host).as_deref(), Some("made-files"));

            assert!(
                has_key_in(&host, "header", "header-new-tab")
                    && has_key_in(&host, "header", "header-close")
            );
            STRIP_SHOWS.set(true);
            act(&mut host, |_, _| ());
            assert!(
                !has_key_in(&host, "header", "header-new-tab")
                    && !has_key_in(&host, "header", "header-close")
                    && has_key_in(&host, "made-tabs", "window-close")
            );
            STRIP_SHOWS.set(false);

            let before = host.app().browser().preferences().show_hidden;
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            TYPING.set(true);
            press(&mut host, Key::Text("h".into()), ctrl);
            assert_eq!(host.app().browser().preferences().show_hidden, before);
            TYPING.set(false);
            press(&mut host, Key::Text("h".into()), ctrl);
            assert_eq!(host.app().browser().preferences().show_hidden, !before);

            while host.turn() {}
            noted();
            host.app().browser().toggle_hidden();
            host.turn();
            let log = noted();
            let pos = |s: &str| log.iter().position(|l| l == s).unwrap();
            assert!(
                pos("menu applies") < pos("files applies")
                    && pos("files applies") < pos("menu has caught up")
                    && pos("menu has caught up") < pos("menu polls")
            );

            while host.turn() {}
            noted();
            ASKING.set(true);
            host.turn();
            assert!(noted().contains(&"answered".to_owned()) && !host.app().has_queued_changes());

            let folder = fixture();
            host.app()
                .open(strata_core::model::Location::local(folder.path()));
            let b = host.app().browser().clone();
            assert!(host.run_until(PATIENCE, |_| {
                b.column_snapshot(0).is_some_and(|c| !c.loading)
            }));
            while host.turn() {}
            noted();
            assert!(!act(&mut host, |a, tx| shell::show_view(a, "files", tx)));
            assert!(act(&mut host, |a, tx| shell::show_view(a, "other", tx)));
            let rebuilt: Vec<_> = noted()
                .into_iter()
                .filter(|l| {
                    l == "menu switched"
                        || (l.starts_with("other ")
                            && !matches!(
                                l.as_str(),
                                "other has caught up" | "other publishes" | "other polls"
                            ))
                })
                .collect();
            assert_eq!(
                rebuilt,
                [
                    "other reset",
                    "other added",
                    "other rows",
                    "other loaded",
                    "other selection",
                    "menu switched",
                    "other switched"
                ]
            );
            host.app().browser().toggle_hidden();
            while host.turn() {}
            let heard: Vec<_> = noted()
                .into_iter()
                .filter(|l| l == "menu applies" || l == "other applies")
                .collect();
            assert_eq!(heard, ["menu applies", "other applies"]);
            drop(host);

            // 2) follow_another_window syncs live keymap across sibling browser and chooser windows.
            write_settings("tenxer_mode = false\ntype_to_search = true\n");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let req = crate::portal::ChooserRequest {
                token: "live-keys".into(),
                kind: crate::portal::ChooserKind::Open {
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
            let mut chooser = Offscreen::from_app(
                ui,
                App::new_chooser(
                    &ui,
                    shell::share_settings(first.app()),
                    (
                        req,
                        crate::chooser::source::ChooserFileSource::new(None),
                        None,
                        Box::new(|_| {}),
                    ),
                ),
                (1200.0, 800.0),
            );
            let snap = |h: &mut Offscreen| {
                act(h, |a, tx| {
                    assert!(shell::follow_another_window(a, tx));
                    let k = &a.window.keys;
                    (
                        k.tenxer_mode(),
                        k.type_to_search_active(),
                        Map::active(),
                        k.keymap().bindings(Map::Default, HIDDEN_FILES).to_vec(),
                    )
                })
            };
            let toggle = Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            };
            press(&mut first, Key::Command('m'), toggle);
            for s in [&mut second, &mut chooser] {
                let (tenxer, typing, map, _) = snap(s);
                assert!(tenxer && !typing && map == Map::Tenxer);
            }
            let remapped = Binding::new(DK::from_char('j'), Modifiers::CONTROL_MASK);
            press(&mut first, Key::Command('m'), toggle);
            act(&mut first, move |a, _| {
                shell::saved(a).change(move |s| {
                    s.type_to_search = false;
                    s.keymap
                        .set_bindings(Map::Default, HIDDEN_FILES, vec![remapped]);
                });
            });
            for s in [&mut second, &mut chooser] {
                assert_eq!(snap(s), (false, false, Map::Default, vec![remapped]));
            }
        },
    );
}

#[test]
fn window_buttons_follow_tiling_desktop_defaults_and_live_overrides() {
    let tiling = [(
        "XDG_CURRENT_DESKTOP",
        std::ffi::OsStr::new("KDE: hYpRlAnD "),
    )];
    crate::test_support::hosted_over_with(
        (
            MODULE,
            "window_buttons_follow_tiling_desktop_defaults_and_live_overrides",
            &tiling,
        ),
        || {},
        view_and_strip,
        |mut host| {
            while host.turn() {}
            assert_eq!(
                (buttons(&host), shell::header_last(host.app()).as_str()),
                (([false; 3], [false; 3]), "header-settings")
            );
            STRIP_SHOWS.set(true);
            act(&mut host, |a, _| {
                shell::saved(a).change(|s| {
                    s.window_show_minimize = true;
                    s.window_show_maximize = true;
                    s.window_show_close = true;
                })
            });
            assert_eq!(
                (buttons(&host), shell::header_last(host.app()).as_str()),
                (([false; 3], [true; 3]), "header-settings")
            );
            act(&mut host, |a, _| {
                shell::saved(a).change(|s| s.window_show_close = false)
            });
            assert_eq!(buttons(&host), ([false; 3], [true, true, false]));
            STRIP_SHOWS.set(false);
            act(&mut host, |_, _| ());
            assert_eq!(
                (buttons(&host), shell::header_last(host.app()).as_str()),
                (([true, true, false], [false; 3]), "header-maximize")
            );
        },
    );
}

#[test]
fn window_buttons_follow_stacking_desktop_defaults_and_saved_overrides() {
    let env = [("XDG_CURRENT_DESKTOP", std::ffi::OsStr::new("GNOME"))];
    in_own_process(
        &format!("{MODULE}::window_buttons_follow_stacking_desktop_defaults_and_saved_overrides"),
        &env,
        || {
            let ui = UiThread::claim().expect("ui");
            STRIP_SHOWS.set(false);
            let mut host = host_parts(ui, view_and_strip);
            while host.turn() {}
            assert_eq!(buttons(&host), ([true; 3], [false; 3]));
            drop(host);

            write_settings(
                "window_show_minimize = false\nwindow_show_maximize = false\nwindow_show_close = false\n",
            );
            let mut host = host_parts(ui, view_and_strip);
            while host.turn() {}
            assert_eq!(buttons(&host), ([false; 3], [false; 3]));
        },
    );
}
