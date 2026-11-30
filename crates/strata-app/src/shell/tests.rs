// SPDX-License-Identifier: MIT

use std::cell::{Cell, RefCell};

use rune::{El, Key, KeyEvent, Mods, Tx, el};
use serde_json::Value;
use strata_fs::app::BrowserEvent;

use crate::{
    App,
    commands::Holds,
    events::Change,
    host::offscreen::Offscreen,
    shell,
    slots::{Entry, Frame, Listener, Place, Setup, Sidebar, Strip, View},
    test_support::{PATIENCE, fixture, idle_view, send_key},
};

const MODULE: &str = "shell::tests";

thread_local! {
    /// What the made-up parts were asked, in order.
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Whether the made-up field has the keyboard.
    static TYPING: Cell<bool> = const { Cell::new(false) };
    /// A made-up part's next poll asks a service that answers at once.
    static ASKING: Cell<bool> = const { Cell::new(false) };
    /// Whether the made-up tab strip shows.
    static STRIP_SHOWS: Cell<bool> = const { Cell::new(false) };
}

fn note(line: impl Into<String>) {
    LOG.with_borrow_mut(|log| log.push(line.into()));
}

fn noted() -> Vec<String> {
    LOG.with_borrow_mut(std::mem::take)
}

/// A made-up part: its type tells two of them apart, as a real part's state does.
trait Made: 'static {
    const NAME: &'static str;
}

macro_rules! made {
    ($($part:ident = $name:literal,)*) => {
        $(
            struct $part;

            impl Made for $part {
                const NAME: &'static str = $name;
            }
        )*
    };
}

made! {
    Tabs = "tabs",
    Location = "location",
    Rail = "sidebar",
    Files = "files",
    Drawer = "drawer",
    Status = "status",
    Hints = "hints",
    Menu = "menu",
    Dialog = "dialog",
    Other = "other",
}

fn placed<P: Made>(_: &App, _: &mut Frame<'_, App>) -> Option<El> {
    let key = format!("made-{}", P::NAME);
    Some(el().key(key).w(40.0).h(20.0).focusable(true))
}

/// As [`placed`], with a surface in the layer.
fn floated<P: Made>(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    frame
        .layer
        .push(el().key(format!("made-{}-surface", P::NAME)));
    placed::<P>(app, frame)
}

fn wrapped<P: Made>(_: &App, files: El, _: &mut Frame<'_, App>) -> El {
    el().key(format!("made-{}", P::NAME)).child(files)
}

/// Queues a line for each change of the hidden-files choice.
fn listen<P: Made>(_: &Setup<'_>) -> Option<Listener<App>> {
    Some(Box::new(|event, _, heard| {
        if matches!(event, BrowserEvent::HiddenToggled { .. }) {
            heard.then(|_: &mut App, _: &mut Tx| {
                note(format!("{} applies", P::NAME));
                true
            });
        }
    }))
}

/// Part `P` at `place`, with hooks that say they were called.
fn part<P: Made>(place: Place<App>) -> Entry<App> {
    Entry {
        name: P::NAME,
        kind: std::any::TypeId::of::<P>,
        place,
        listen: listen::<P>,
        publish: |_| note(format!("{} publishes", P::NAME)),
        caught_up: |_| note(format!("{} has caught up", P::NAME)),
        customized: |_| {},
        poll: |app, _, _| {
            note(format!("{} polls", P::NAME));
            if ASKING.take() {
                app.later().then(|_: &mut App, _: &mut Tx| {
                    note("the answer was applied");
                    true
                });
            }
            false
        },
        switched: |_, _| note(format!("{} follows the view shown", P::NAME)),
        tab_hidden: |_, _| note(format!("{} leaves its tab", P::NAME)),
        tab_shown: |_, _| note(format!("{} shows its tab", P::NAME)),
        commands: &[],
        keyboard: |_| TYPING.get().then_some(Holds::Edit),
    }
}

fn files() -> Entry<App> {
    let view = idle_view("made-files", placed::<Files>, |_| true);
    part::<Files>(Place::View(view))
}

fn sidebar() -> Entry<App> {
    part::<Rail>(Place::Sidebar(Sidebar {
        build: placed::<Rail>,
        focus: |_| Some("made-sidebar".to_owned()),
        held_back: |_| 0.0,
    }))
}

fn every_slot() -> Vec<Entry<App>> {
    vec![
        part::<Dialog>(Place::Dialogs(floated::<Dialog>)),
        part::<Menu>(Place::Overlays(floated::<Menu>)),
        part::<Status>(Place::Footer(placed::<Status>)),
        part::<Hints>(Place::Footer(placed::<Hints>)),
        part::<Drawer>(Place::Drawer(wrapped::<Drawer>)),
        files(),
        sidebar(),
        part::<Location>(Place::Location(placed::<Location>)),
        part::<Tabs>(Place::Tabs(Strip {
            build: |app, _, frame| placed::<Tabs>(app, frame),
            new_tab: None,
            shows: |_| false,
        })),
    ]
}

fn two_views() -> Vec<Entry<App>> {
    let other = View {
        apply: |_, change, _| {
            note(format!("other applies {}", change_name(&change)));
            true
        },
        ..idle_view("made-other", placed::<Other>, |mode| mode == "other")
    };
    let files = idle_view("made-files", placed::<Files>, |mode| mode != "other");
    vec![
        part::<Menu>(Place::Overlays(placed::<Menu>)),
        part::<Files>(Place::View(files)),
        part::<Other>(Place::View(other)),
    ]
}

fn change_name(change: &Change) -> &'static str {
    match change {
        Change::Reset => "a reset",
        Change::Added(_) => "a column",
        Change::Rows { .. } => "its rows",
        Change::Loaded { .. } => "its load",
        Change::Selection { .. } => "the selection",
        _ => "something else",
    }
}

fn a_view_and_a_strip() -> Vec<Entry<App>> {
    let strip = Strip {
        build: |_, close, _| Some(rune::row().key("made-tabs").children(close)),
        new_tab: None,
        shows: |_| STRIP_SHOWS.get(),
    };
    vec![files(), part::<Tabs>(Place::Tabs(strip))]
}

fn two_parts() -> Vec<Entry<App>> {
    vec![part::<Menu>(Place::Overlays(placed::<Menu>)), files()]
}

fn a_view_and_a_sidebar() -> Vec<Entry<App>> {
    vec![files(), sidebar()]
}

fn hosted(name: &str, parts: fn() -> Vec<Entry<App>>, run: impl FnOnce(Offscreen)) {
    crate::test_support::hosted_over(MODULE, name, parts, run);
}

/// The shell's own two regions, as it keys them.
const REGIONS: [&str; 2] = ["header", "body"];

fn made(node: &Value, inside: &[String], found: &mut Vec<String>) {
    let ours = |key: &&str| key.starts_with("made-") || REGIONS.contains(key);
    let key = node["key"].as_str().filter(ours);
    let mut inside = inside.to_vec();
    if let Some(key) = key {
        inside.push(key.to_owned());
        found.push(inside.join(" > "));
    }
    for child in node["children"].as_array().into_iter().flatten() {
        made(child, &inside, found);
    }
}

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

/// The key of the element that has the keyboard, as the accessibility tree says.
fn focused(node: &Value) -> Option<String> {
    let has = |state: &Value| state == "focused";
    if node["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(has))
    {
        return node["key"].as_str().map(str::to_owned);
    }
    let children = node["children"].as_array().into_iter().flatten();
    children.filter_map(focused).next()
}

/// Runs `act` on the state as a handler would, and lets the window settle.
fn act<T>(host: &mut Offscreen, act: impl FnOnce(&mut App, &mut Tx) -> T) -> T {
    let mut said = None;
    host.runtime().update(|app, tx| said = Some(act(app, tx)));
    while host.turn() {}
    said.expect("the update ran")
}

#[test]
fn every_slots_part_is_in_the_tree_where_the_slots_table_puts_it() {
    hosted(
        "every_slots_part_is_in_the_tree_where_the_slots_table_puts_it",
        every_slot,
        |mut host| {
            while host.turn() {}

            let mut found = Vec::new();
            made(&host.tree(), &[], &mut found);
            assert_eq!(
                found,
                [
                    "made-tabs",
                    "header",
                    "header > made-location",
                    "body",
                    "body > made-sidebar",
                    // The drawer was handed the view's element, and put it in its own.
                    "body > made-drawer",
                    "body > made-drawer > made-files",
                    "made-status",
                    "made-hints",
                    "made-menu",
                    "made-dialog",
                    // The layer, over the window: the overlay's surface under the dialog's.
                    "made-menu-surface",
                    "made-dialog-surface",
                ]
            );
        },
    );
}

/// The keys of the elements in the tree under the one keyed `within`.
fn keys_in(node: &Value, within: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut walk = vec![(node, false)];
    while let Some((node, inside)) = walk.pop() {
        let key = node["key"].as_str();
        let inside = inside || key == Some(within);
        if inside && let Some(key) = key {
            keys.push(key.to_owned());
        }
        let children = node["children"].as_array().into_iter().flatten();
        walk.extend(children.map(|child| (child, inside)));
    }
    keys
}

#[test]
fn a_strip_that_shows_takes_new_tab_and_close_from_the_header() {
    hosted(
        "a_strip_that_shows_takes_new_tab_and_close_from_the_header",
        a_view_and_a_strip,
        |mut host| {
            while host.turn() {}
            let header = keys_in(&host.tree(), "header");
            for key in ["header-new-tab", "header-close"] {
                assert!(
                    header.iter().any(|shown| shown == key),
                    "{key} in {header:?}"
                );
            }
            assert_eq!(keys_in(&host.tree(), "made-tabs"), ["made-tabs"]);

            STRIP_SHOWS.set(true);
            act(&mut host, |_, _| ());
            let header = keys_in(&host.tree(), "header");
            for key in ["header-new-tab", "header-close"] {
                assert!(
                    !header.iter().any(|shown| shown == key),
                    "{key} in {header:?}"
                );
            }
            let strip = keys_in(&host.tree(), "made-tabs");
            assert!(strip.iter().any(|key| key == "window-close"), "{strip:?}");
        },
    );
}

fn mounted_window_buttons(host: &Offscreen) -> ([bool; 3], bool) {
    let tree = host.tree();
    let header = keys_in(&tree, "header");
    let strip = keys_in(&tree, "made-tabs");
    let has = |keys: &[String], wanted: &str| keys.iter().any(|key| key == wanted);
    (
        [
            has(&header, "header-minimize"),
            has(&header, "header-maximize"),
            has(&header, "header-close"),
        ],
        has(&strip, "window-close"),
    )
}

fn write_settings(contents: &str) {
    let file = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(file.parent().expect("settings dir")).expect("create settings dir");
    std::fs::write(file, contents).expect("write settings");
}

#[test]
fn window_buttons_default_hidden_on_tiling_desktop_and_follow_live_overrides() {
    let env = [(
        "XDG_CURRENT_DESKTOP",
        std::ffi::OsStr::new("KDE: hYpRlAnD "),
    )];
    crate::test_support::hosted_over_with(
        (
            MODULE,
            "window_buttons_default_hidden_on_tiling_desktop_and_follow_live_overrides",
            &env,
        ),
        || {},
        a_view_and_a_strip,
        |mut host| {
            while host.turn() {}
            assert_eq!(
                mounted_window_buttons(&host),
                ([false, false, false], false)
            );
            assert_eq!(shell::header_last(host.app()), "header-settings");

            STRIP_SHOWS.set(true);
            act(&mut host, |_, _| ());
            assert_eq!(
                mounted_window_buttons(&host),
                ([false, false, false], false)
            );

            act(&mut host, |app, _| {
                shell::saved(app).change(|saved| {
                    saved.window_show_minimize = true;
                    saved.window_show_maximize = true;
                    saved.window_show_close = true;
                });
            });
            assert_eq!(mounted_window_buttons(&host), ([true, true, false], true));
            assert_eq!(shell::header_last(host.app()), "header-maximize");

            STRIP_SHOWS.set(false);
            act(&mut host, |_, _| ());
            assert_eq!(mounted_window_buttons(&host), ([true, true, true], false));
            assert_eq!(shell::header_last(host.app()), "header-close");

            act(&mut host, |app, _| {
                shell::saved(app).change(|saved| saved.window_show_close = false);
            });
            assert_eq!(mounted_window_buttons(&host), ([true, true, false], false));
            assert_eq!(shell::header_last(host.app()), "header-maximize");

            STRIP_SHOWS.set(true);
            act(&mut host, |_, _| ());
            assert_eq!(mounted_window_buttons(&host), ([true, true, false], false));
        },
    );
}

#[test]
fn window_buttons_default_visible_on_stacking_desktop() {
    let env = [("XDG_CURRENT_DESKTOP", std::ffi::OsStr::new("GNOME"))];
    crate::test_support::hosted_over_with(
        (
            MODULE,
            "window_buttons_default_visible_on_stacking_desktop",
            &env,
        ),
        || {},
        a_view_and_a_strip,
        |mut host| {
            while host.turn() {}
            assert_eq!(mounted_window_buttons(&host), ([true, true, true], false));
            assert_eq!(shell::header_last(host.app()), "header-close");

            STRIP_SHOWS.set(true);
            act(&mut host, |_, _| ());
            assert_eq!(mounted_window_buttons(&host), ([true, true, false], true));
            assert_eq!(shell::header_last(host.app()), "header-maximize");
        },
    );
}

#[test]
fn saved_window_button_preferences_override_stacking_desktop_defaults() {
    let env = [("XDG_CURRENT_DESKTOP", std::ffi::OsStr::new("GNOME"))];
    crate::test_support::hosted_over_with(
        (
            MODULE,
            "saved_window_button_preferences_override_stacking_desktop_defaults",
            &env,
        ),
        || {
            write_settings(
                "window_show_minimize = false\nwindow_show_maximize = false\nwindow_show_close = false\n",
            );
        },
        a_view_and_a_strip,
        |mut host| {
            while host.turn() {}
            assert_eq!(
                mounted_window_buttons(&host),
                ([false, false, false], false)
            );
            assert_eq!(shell::header_last(host.app()), "header-settings");

            STRIP_SHOWS.set(true);
            act(&mut host, |_, _| ());
            assert_eq!(
                mounted_window_buttons(&host),
                ([false, false, false], false)
            );
        },
    );
}

#[test]
fn the_keyboard_leaves_the_view_for_the_sidebar_and_comes_back_to_the_view() {
    hosted(
        "the_keyboard_leaves_the_view_for_the_sidebar_and_comes_back_to_the_view",
        a_view_and_a_sidebar,
        |mut host| {
            let back = |app: &mut App, tx: &mut Tx| {
                let view = shell::view_focus(app).expect("a view is shown");
                tx.focus(view, false);
            };
            act(&mut host, back);
            assert_eq!(focused(&host.tree()).as_deref(), Some("made-files"));

            let taken = act(&mut host, shell::leave_view_at_start);

            assert!(taken, "the sidebar takes the keyboard");
            assert_eq!(focused(&host.tree()).as_deref(), Some("made-sidebar"));

            act(&mut host, back);
            assert_eq!(focused(&host.tree()).as_deref(), Some("made-files"));
        },
    );
}

#[test]
fn the_keyboard_stays_in_the_view_when_no_sidebar_is_registered() {
    hosted(
        "the_keyboard_stays_in_the_view_when_no_sidebar_is_registered",
        two_parts,
        |mut host| {
            act(&mut host, |app, tx| {
                let view = shell::view_focus(app).expect("a view is shown");
                tx.focus(view, false);
            });

            let taken = act(&mut host, shell::leave_view_at_start);

            assert!(!taken);
            assert_eq!(focused(&host.tree()).as_deref(), Some("made-files"));
        },
    );
}

#[test]
fn the_windows_keys_wait_for_a_part_that_holds_the_keyboard() {
    hosted(
        "the_windows_keys_wait_for_a_part_that_holds_the_keyboard",
        two_parts,
        |mut host| {
            let hidden_shown = |host: &Offscreen| host.app().browser().preferences().show_hidden;
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            let before = hidden_shown(&host);

            TYPING.set(true);
            press(&mut host, Key::Text("h".to_owned()), ctrl);
            assert_eq!(hidden_shown(&host), before, "the key waited");

            TYPING.set(false);
            press(&mut host, Key::Text("h".to_owned()), ctrl);
            assert_eq!(hidden_shown(&host), !before, "the key was the window's");
        },
    );
}

#[test]
fn the_shell_calls_the_parts_in_the_order_they_are_registered() {
    hosted(
        "the_shell_calls_the_parts_in_the_order_they_are_registered",
        two_parts,
        |mut host| {
            while host.turn() {}
            noted();

            host.app().browser().toggle_hidden();
            host.turn();

            let log = noted();
            let first_poll = log.iter().position(|line| line == "files polls");
            let one_poll = &log[..=first_poll.expect("a poll")];
            assert_eq!(
                one_poll,
                [
                    // Before GLib dispatches.
                    "menu publishes",
                    "files publishes",
                    // The poll: what the parts changed, the queue, what that left to say.
                    "menu publishes",
                    "files publishes",
                    "menu applies",
                    "files applies",
                    "menu has caught up",
                    "files has caught up",
                    "menu publishes",
                    "files publishes",
                    "menu polls",
                    "files polls",
                ]
            );
        },
    );
}

#[test]
fn what_a_services_callback_queues_reaches_the_window_within_one_turn() {
    hosted(
        "what_a_services_callback_queues_reaches_the_window_within_one_turn",
        two_parts,
        |mut host| {
            while host.turn() {}
            noted();
            let later = host.app().later();
            glib::idle_add_local_once(move || {
                later.then(|_: &mut App, tx: &mut Tx| {
                    note("the service's update ran");
                    tx.set_title("a volume arrived");
                    true
                });
            });
            assert!(!host.app().has_queued_changes());

            host.turn();

            let log = noted();
            let ran = log.iter().position(|line| line.starts_with("the service"));
            let caught_up = log.iter().position(|line| line == "menu has caught up");
            assert!(ran.is_some(), "{log:?}");
            // Its turn was in the poll's queue, before the parts were told they had caught up.
            assert!(ran < caught_up, "{log:?}");
            assert!(!host.app().has_queued_changes());
        },
    );
}

#[test]
fn what_a_service_answers_at_once_from_a_parts_poll_is_applied_in_that_poll() {
    hosted(
        "what_a_service_answers_at_once_from_a_parts_poll_is_applied_in_that_poll",
        two_parts,
        |mut host| {
            while host.turn() {}
            noted();

            ASKING.set(true);
            host.turn();

            let log = noted();
            assert!(
                log.contains(&"the answer was applied".to_owned()),
                "{log:?}"
            );
            assert!(!host.app().has_queued_changes());
        },
    );
}

#[test]
fn only_the_first_window_logs_the_saved_keymap() {
    let test = "shell::tests::only_the_first_window_logs_the_saved_keymap";
    crate::test_support::in_own_process(test, &[], || {
        assert_eq!(
            super::first_window_reports(),
            Some(strata_desktop::settings::settings_path())
        );
        assert_eq!(super::first_window_reports(), None);
    });
}

#[test]
fn a_view_shown_later_is_rebuilt_from_the_browser_and_hears_it_from_then_on() {
    hosted(
        "a_view_shown_later_is_rebuilt_from_the_browser_and_hears_it_from_then_on",
        two_views,
        |mut host| {
            let folder = fixture();
            host.app()
                .open(strata_core::model::Location::local(folder.path()));
            let browser = host.app().browser().clone();
            let listed = host.run_until(PATIENCE, |_| {
                browser
                    .column_snapshot(0)
                    .is_some_and(|column| !column.loading)
            });
            assert!(listed, "the folder to be listed");
            while host.turn() {}
            noted();

            let unchanged = act(&mut host, |app, tx| {
                [
                    shell::show_view(app, "files", tx),
                    shell::show_view(app, "list", tx),
                ]
            });
            assert_eq!(unchanged, [false, false]);
            assert!(act(&mut host, |app, tx| shell::show_view(app, "other", tx)));
            let log = noted();
            let rebuilt: Vec<&str> = log
                .iter()
                .map(String::as_str)
                .filter(|line| line.starts_with("other applies") || line.ends_with("view shown"))
                .collect();
            assert_eq!(
                rebuilt,
                [
                    "other applies a reset",
                    "other applies a column",
                    "other applies its rows",
                    "other applies its load",
                    "other applies the selection",
                    "menu follows the view shown",
                    "other follows the view shown",
                ]
            );
            let tree = host.tree();
            let mut found = Vec::new();
            made(&tree, &[], &mut found);
            assert!(
                found.iter().any(|key| key.ends_with("made-other")),
                "{found:?}"
            );
            assert!(
                !found.iter().any(|key| key.ends_with("made-files")),
                "{found:?}"
            );

            host.app().browser().toggle_hidden();
            while host.turn() {}
            let heard: Vec<String> = noted()
                .into_iter()
                .filter(|line| line.ends_with(" applies"))
                .collect();
            assert_eq!(heard, ["menu applies", "other applies"]);
        },
    );
}

fn open_chooser_sibling(
    ui: crate::startup::UiThread,
    first: &Offscreen,
    folder: &std::path::Path,
) -> Offscreen {
    use crate::{
        chooser::source::ChooserFileSource,
        portal::{ChooserKind, ChooserRequest},
    };
    let request = ChooserRequest {
        token: "live-keys-chooser-test".into(),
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
        shell::share_settings(first.app()),
        (
            request,
            ChooserFileSource::new(None),
            None,
            Box::new(|_| {}),
        ),
    );
    Offscreen::from_app(ui, chooser_app, (1200.0, 800.0))
}

fn follow_and_snapshot_live_keys(
    host: &mut Offscreen,
) -> (
    bool,
    bool,
    strata_desktop::keys::Map,
    Vec<strata_desktop::keys::Binding>,
) {
    use strata_desktop::keys::{Active, Map, bindings::HIDDEN_FILES};
    let mut snapshot = None;
    host.runtime().update(|app, tx| {
        assert!(
            shell::follow_another_window(app, tx),
            "sibling follows shared settings change"
        );
        // Inspect `app.window.keys` directly (without `shell::live_keys`) so the check
        // fails if `follow_another_window` omits syncing `Live`.
        let live = &app.window.keys;
        snapshot = Some((
            live.tenxer_mode(),
            live.type_to_search_active(),
            Map::active(),
            live.keymap().bindings(Map::Default, HIDDEN_FILES).to_vec(),
        ));
    });
    snapshot.expect("follow snapshot")
}

#[test]
fn follow_another_window_syncs_live_keymap_across_browser_and_chooser_windows() {
    use strata_desktop::keys::{
        Binding, Key as DesktopKey, Map, Modifiers, bindings::HIDDEN_FILES,
    };

    crate::test_support::in_own_process(
        &format!(
            "{MODULE}::follow_another_window_syncs_live_keymap_across_browser_and_chooser_windows"
        ),
        &[],
        || {
            write_settings("tenxer_mode = false\ntype_to_search = true\n");
            let folder = fixture();
            let ui = crate::startup::UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, crate::startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let mut chooser = open_chooser_sibling(ui, &first, folder.path());
            let toggle = Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            };

            // Ctrl+Shift+M in Window A immediately syncs Live keymap in Window B and Chooser.
            press(&mut first, Key::Command('m'), toggle);
            assert!(shell::preferences(first.app()).tenxer_mode);
            for sibling in [&mut second, &mut chooser] {
                let (tenxer, typing, active_map, _) = follow_and_snapshot_live_keys(sibling);
                assert!(tenxer, "sibling Live.tenxer_mode follows 10xer toggle");
                assert!(
                    !typing,
                    "sibling Live.type_to_search_active clears in 10xer"
                );
                assert_eq!(active_map, Map::Tenxer);
            }

            // Leaving 10xer, toggling type_to_search, and remapping a key sync before view().
            let remapped = Binding::new(DesktopKey::from_char('j'), Modifiers::CONTROL_MASK);
            press(&mut first, Key::Command('m'), toggle);
            act(&mut first, move |app, _| {
                shell::saved(app).change(move |saved| {
                    saved.type_to_search = false;
                    saved
                        .keymap
                        .set_bindings(Map::Default, HIDDEN_FILES, vec![remapped]);
                });
            });
            for sibling in [&mut second, &mut chooser] {
                let (tenxer, typing, active_map, bindings) = follow_and_snapshot_live_keys(sibling);
                assert!(!tenxer, "sibling Live.tenxer_mode clears on exit");
                assert!(!typing, "sibling Live.type_to_search_active follows off");
                assert_eq!(active_map, Map::Default);
                assert_eq!(bindings, vec![remapped]);
            }

            // Re-enabling type_to_search in Window A immediately syncs to sibling Live instances.
            act(&mut first, |app, _| {
                shell::saved(app).change(|saved| saved.type_to_search = true);
            });
            for sibling in [&mut second, &mut chooser] {
                let (tenxer, typing, active_map, _) = follow_and_snapshot_live_keys(sibling);
                assert!(!tenxer);
                assert!(typing, "sibling Live.type_to_search_active follows on");
                assert_eq!(active_map, Map::Default);
            }
        },
    );
}
