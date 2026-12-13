// SPDX-License-Identifier: MIT

use std::cell::{Cell, RefCell};

use rune::{El, Key, KeyEvent, Modifier, Mods, Tx, col, el};
use strata_components::key_preview::attach_modal_key_preview;
use strata_desktop::keys::{Binding, Key as DesktopKey, KeyPress, Map, bindings::ENTER};

use super::{
    MODULE, act, focus_listing, mods, press,
    routing::{at, note, noted, part},
};
use crate::{
    App,
    commands::{Action, Call, Holds, Outcome, Stage},
    host::offscreen::Offscreen,
    shell,
    slots::{Entry, Frame, Place},
    tenxer::{ChordKind, arm_default_chord},
    test_support::{PATIENCE, folder_of, hosted, hosted_over, idle_view},
};

thread_local! {
    static HOLDS: Cell<Option<Holds>> = const { Cell::new(None) };
    static MODAL_OPEN: Cell<bool> = const { Cell::new(false) };
    static ACTIVATED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn take_activated() -> Vec<String> {
    ACTIVATED.with_borrow_mut(std::mem::take)
}

fn reset_locals() {
    HOLDS.set(None);
    MODAL_OPEN.set(false);
    let _ = noted();
    let _ = take_activated();
}

struct ResetLocals;

impl ResetLocals {
    fn new() -> Self {
        reset_locals();
        Self
    }
}

impl Drop for ResetLocals {
    fn drop(&mut self) {
        reset_locals();
    }
}

fn focus_el(key: &'static str) -> El {
    el().key(key)
        .w(24.0)
        .h(20.0)
        .focusable(true)
        .on_key(move |_: &mut App, event: &KeyEvent, _| {
            if event.key == Key::Enter {
                ACTIVATED.with_borrow_mut(|log| log.push(key.to_owned()));
                return true;
            }
            false
        })
}

fn build_view(_: &App, _: &mut Frame<'_, App>) -> Option<El> {
    Some(focus_el("made-view"))
}

fn build_surfaces(_: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    if MODAL_OPEN.get() {
        let modal = attach_modal_key_preview(
            col()
                .key("test-modal")
                .w(120.0)
                .h(80.0)
                .modal(true, |_: &mut App| MODAL_OPEN.set(false))
                .child(focus_el("modal-btn")),
        );
        frame.layer.push(modal);
    }
    Some(
        col()
            .key("test-surfaces")
            .child(focus_el("preview-code"))
            .child(focus_el("preview-wrap"))
            .child(focus_el("sidebar-place-home"))
            .child(focus_el("header-action"))
            .child(
                el().key("widget-sink")
                    .w(24.0)
                    .h(20.0)
                    .focusable(true)
                    .on_key(|_: &mut App, event: &KeyEvent, _| {
                        note(format!("sink:{:?}", event.key));
                        if event.key == Key::Enter {
                            ACTIVATED.with_borrow_mut(|log| log.push("widget-sink".to_owned()));
                        }
                        true
                    }),
            ),
    )
}

fn pre_stage_run(_: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    note("pre-stage");
    Outcome::Ran
}

fn is_f7(press: &KeyPress) -> bool {
    press.is(Binding::plain(DesktopKey::F7))
}

const PRE_STAGE: &[Action<App>] =
    &[Action::new("test-pre-stage", pre_stage_run).keys(&[at(Stage::InputOwner, is_f7)])];

fn matrix_parts() -> Vec<Entry<App>> {
    struct Files;
    struct Surfaces;
    struct Owner;
    vec![
        Entry {
            place: Place::View(idle_view("made-view", build_view, |_| true)),
            ..part::<Files>("made-view", &[], |_| None)
        },
        Entry {
            place: Place::Overlays(build_surfaces),
            ..part::<Surfaces>("surfaces", PRE_STAGE, |_| None)
        },
        part::<Owner>("owner", &[], |_| HOLDS.get()),
    ]
}

fn enable_tenxer_with_f8_enter(h: &mut Offscreen) {
    act(h, |app, _| {
        shell::saved(app).change(|settings| {
            settings.tenxer_mode = true;
            settings.single_click_previews = false;
            let mut enter = ENTER.defaults(Map::Tenxer).to_vec();
            enter.push(Binding::plain(DesktopKey::F8));
            settings.keymap.set_bindings(Map::Tenxer, ENTER, enter);
        });
        shell::live_keys(app).follow(shell::preferences(app));
    });
}

fn arm_go(h: &mut Offscreen) {
    act(h, |app, _| arm_default_chord(app, ChordKind::Go));
    assert_eq!(h.app().tenxer.armed, Some(ChordKind::Go));
}

fn set_focus(h: &mut Offscreen, key: Option<&'static str>) {
    act(h, |_, tx| match key {
        Some(target) => tx.focus(target, true),
        None => tx.blur(),
    });
}

fn focus_and_wait(h: &mut Offscreen, target: &'static str) {
    set_focus(h, Some(target));
    assert!(
        h.run_until(PATIENCE, |h| {
            h.runtime_ref().presented_focus_key() == Some(target)
        }),
        "focus {target}"
    );
    while h.turn() {}
}

fn has_mounted(h: &Offscreen, key: &str) -> bool {
    h.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn key_by_label(h: &Offscreen, label: &str) -> String {
    h.elements()
        .into_iter()
        .find(|el| !el.exiting && el.label.as_deref() == Some(label))
        .and_then(|el| el.key)
        .expect("labelled element")
}

fn assert_owner_focus_matrix(h: &mut Offscreen) {
    let cases = [
        (None, None, true),
        (None, Some("made-view"), true),
        (None, Some("preview-code"), true),
        (None, Some("preview-wrap"), false),
        (None, Some("sidebar-place-home"), false),
        (None, Some("header-action"), false),
        (Some(Holds::Field), Some("made-view"), false),
        (Some(Holds::Filter), Some("made-view"), false),
        (Some(Holds::Location), Some("made-view"), false),
        (Some(Holds::Edit), Some("made-view"), false),
        (Some(Holds::Prompt), Some("made-view"), false),
        (Some(Holds::Menu), None, false),
        (Some(Holds::Modal { field: false }), None, false),
        (Some(Holds::Modal { field: true }), None, false),
        (Some(Holds::Popover), None, false),
    ];
    for (holds, focus, survives) in cases {
        HOLDS.set(holds);
        set_focus(h, focus);
        arm_go(h);
        press(h, Key::Function(6), Mods::default());
        assert_eq!(
            h.app().tenxer.armed.is_some(),
            survives,
            "holds={holds:?} focus={focus:?}"
        );
    }

    HOLDS.set(Some(Holds::Prompt));
    set_focus(h, Some("made-view"));
    act(h, |app, _| app.tenxer.bookmark_pending = true);
    press(h, Key::Function(6), Mods::default());
    assert!(!h.app().tenxer.bookmark_pending);
    HOLDS.set(None);
}

#[test]
fn owner_focus_matrix_modal_boundary_and_widget_consumed_aliases_cancel_stale_chords() {
    let _reset = ResetLocals::new();
    hosted_over(
        MODULE,
        "chord_cancellation::owner_focus_matrix_modal_boundary_and_widget_consumed_aliases_cancel_stale_chords",
        matrix_parts,
        |mut h: Offscreen| {
            enable_tenxer_with_f8_enter(&mut h);

            assert_owner_focus_matrix(&mut h);

            // A pre-TenxerKeys stage (Stage::InputOwner) claiming a key in the listing
            // cancels any armed chord centrally in walk() even without Tenxer::poll.
            set_focus(&mut h, Some("made-view"));
            arm_go(&mut h);
            let _ = noted();
            press(&mut h, Key::Function(7), Mods::default());
            assert_eq!(noted(), ["pre-stage"]);
            assert_eq!(h.app().tenxer.armed, None);

            // Listing keeps armed chord and suppresses non-Escape structural Enter alias.
            set_focus(&mut h, Some("made-view"));
            arm_go(&mut h);
            press(&mut h, Key::Function(8), Mods::default());
            assert_eq!(h.app().tenxer.armed, Some(ChordKind::Go));
            assert!(take_activated().is_empty());

            // Non-listing widget consuming keys directly still gets stale chord cancelled
            // in key_preview and receives the F8 -> Enter structural alias.
            set_focus(&mut h, Some("widget-sink"));
            arm_go(&mut h);
            let _ = noted();
            press(&mut h, Key::Function(8), Mods::default());
            assert_eq!(h.app().tenxer.armed, None);
            assert_eq!(take_activated(), ["widget-sink"]);
            assert_eq!(noted(), ["sink:Enter"]);

            // Real Rune modal boundary: root on_key_preview stops at the modal, so
            // attach_modal_key_preview must cancel the stale chord and allow F8 -> Enter.
            HOLDS.set(Some(Holds::Modal { field: false }));
            MODAL_OPEN.set(true);
            act(&mut h, |_, _| {});
            focus_and_wait(&mut h, "modal-btn");
            arm_go(&mut h);
            press(&mut h, Key::Function(8), Mods::default());
            assert_eq!(h.app().tenxer.armed, None);
            assert_eq!(take_activated(), ["modal-btn"]);
        },
    );
}

fn assert_listing_and_pre_stages(h: &mut Offscreen) {
    focus_listing(h);
    h.app().browser().select(0, 2);
    while h.turn() {}

    // Modifier and void keys preserve armed chord in the listing, then `gg` completes.
    press(h, Key::Text("g".into()), Mods::default());
    for ignored in [
        Key::Modifier {
            modifier: Modifier::ShiftLeft,
            pressed: true,
        },
        Key::Function(25),
    ] {
        press(h, ignored, Mods::default());
        assert_eq!(h.app().tenxer.armed, Some(ChordKind::Go));
    }
    press(h, Key::Text("g".into()), Mods::default());
    assert_eq!(h.app().tenxer.armed, None);
    assert_eq!(h.app().browser().focused_item().map(|(_, p, _)| p), Some(0));

    // Stage::InputOwner (`F1`) cancels armed chord and opens shortcut reference.
    press(h, Key::Text("g".into()), Mods::default());
    press(h, Key::Function(1), Mods::default());
    assert_eq!(h.app().tenxer.armed, None);
    assert!(h.app().shortcuts.reference.is_open());
    press(h, Key::Escape, Mods::default());
    assert!(!h.app().shortcuts.reference.is_open());

    // Stage::ZoomShortcut (`Ctrl++`) cancels armed chord.
    focus_listing(h);
    let size0 = shell::preferences(h.app()).text_size;
    press(h, Key::Text("g".into()), Mods::default());
    press(h, Key::Text("+".into()), mods(true, false, false));
    assert_eq!(h.app().tenxer.armed, None);
    assert_ne!(shell::preferences(h.app()).text_size, size0);

    // Stage::TabStrip (`Ctrl+Shift+1` on the only tab: no tab switch / no tab_hidden) cancels chord.
    press(h, Key::Text("g".into()), Mods::default());
    press(h, Key::Command('1'), mods(true, true, false));
    assert_eq!(h.app().tenxer.armed, None);
    assert!(!has_mounted(h, "footer-flash"));
}

fn assert_sidebar_header_and_prompt(h: &mut Offscreen) {
    // Sidebar context menu cancels stale chord cleanly and opens without Unknown chord flash.
    focus_listing(h);
    press(h, Key::Text("g".into()), Mods::default());
    focus_and_wait(h, "sidebar-place-home");
    press(h, Key::Function(10), mods(false, true, false));
    assert!(h.run_until(PATIENCE, |h| has_mounted(h, "sidebar-menu-menu")));
    assert_eq!(h.app().tenxer.armed, None);
    assert!(!has_mounted(h, "footer-flash"));

    // Open menu (`Holds::Menu`) cancels stale chord and activates item via F8 -> Enter alias.
    arm_go(h);
    let open_tab = key_by_label(h, "Open in New Tab");
    act(h, move |_, tx| tx.focus(open_tab, true));
    let tabs0 = shell::tabs::tabs(h.app()).len();
    press(h, Key::Function(8), Mods::default());
    assert_eq!(h.app().tenxer.armed, None);
    assert!(h.run_until(PATIENCE, |h| shell::tabs::tabs(h.app()).len() == tabs0 + 1));
    press(h, Key::Command('w'), mods(true, false, false));
    assert!(h.run_until(PATIENCE, |h| shell::tabs::tabs(h.app()).len() == tabs0));

    // Sidebar row cancels stale chord and activates via F8 -> Enter alias.
    focus_listing(h);
    let orig_loc = h.app().browser().active_location().expect("folder");
    press(h, Key::Text("g".into()), Mods::default());
    focus_and_wait(h, "sidebar-place-home");
    press(h, Key::Function(8), Mods::default());
    assert_eq!(h.app().tenxer.armed, None);
    let home = strata_core::model::Location::local(crate::launch::home_directory());
    assert!(
        h.run_until(PATIENCE, |h| h.app().browser().active_location()
            == Some(home.clone()))
    );
    h.app().browser().navigate(orig_loc.clone());
    assert!(
        h.run_until(PATIENCE, |h| h.app().browser().active_location()
            == Some(orig_loc.clone()))
    );
    while h.turn() {}

    // Header button cancels stale chord and activates via F8 -> Enter alias.
    focus_listing(h);
    press(h, Key::Text("g".into()), Mods::default());
    let step0 = h.app().sidebar.step();
    focus_and_wait(h, "header-sidebar-toggle");
    press(h, Key::Function(8), Mods::default());
    assert_eq!(h.app().tenxer.armed, None);
    assert_ne!(h.app().sidebar.step(), step0);
    // Cycle back to Full so sidebar rows remain mounted if needed.
    press(h, Key::Function(8), Mods::default());
    press(h, Key::Function(8), Mods::default());
    assert_eq!(h.app().sidebar.step(), step0);

    // Footer prompt (`Holds::Prompt`) cancels stale chord and accepts typed input.
    focus_listing(h);
    press(h, Key::Text("/".into()), Mods::default());
    assert!(h.app().tenxer.prompt.focused());
    arm_go(h);
    press(h, Key::Text("a".into()), Mods::default());
    assert_eq!(h.app().tenxer.armed, None);
    assert_eq!(h.app().tenxer.prompt.text(), "a");
    press(h, Key::Escape, Mods::default());
}

fn assert_modal_and_location_menu(h: &mut Offscreen) {
    // Delete confirmation modal (`Holds::Modal { field: false }`) cancels stale chord
    // and activates Cancel via F8 -> Enter alias.
    focus_listing(h);
    press(h, Key::Text("D".into()), mods(false, true, false));
    assert!(h.run_until(PATIENCE, |h| has_mounted(h, "delete-confirm-1-dialog")));
    let cancel = key_by_label(h, "Cancel");
    act(h, move |_, tx| tx.focus(cancel, true));
    arm_go(h);
    press(h, Key::Function(8), Mods::default());
    assert_eq!(h.app().tenxer.armed, None);
    assert!(h.run_until(PATIENCE, |h| !has_mounted(h, "delete-confirm-1-dialog")));

    // Location bar ancestor menu (`Holds::Menu`, modal `rune_kit::Menu`) attaches modal
    // key_preview: a naturally armed `g` chord followed by right-clicking breadcrumbs cancels on
    // Escape, and a stale chord cancels and lets the F8 -> Enter alias activate & close the menu.
    focus_listing(h);
    press(h, Key::Text("g".into()), Mods::default());
    assert_eq!(h.app().tenxer.armed, Some(ChordKind::Go));
    assert!(h.app().sidebar.keycaps_shown());
    let crumbs = h
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some("location-crumbs"))
        .expect("location-crumbs");
    let (cx, cy) = (
        crumbs.rect[0] + crumbs.rect[2] * 0.5,
        crumbs.rect[1] + crumbs.rect[3] * 0.5,
    );
    let open_location_menu = |h: &mut Offscreen| {
        h.runtime().pointer_move(cx, cy);
        let _ = h.turn();
        h.runtime().secondary_down(cx, cy);
        let _ = h.turn();
        h.runtime().secondary_up(cx, cy);
        while h.turn() {}
        assert!(h.run_until(PATIENCE, |h| has_mounted(h, "location-menu-item0")));
    };
    open_location_menu(h);
    press(h, Key::Escape, Mods::default());
    assert_eq!(h.app().tenxer.armed, None);
    assert!(!h.app().sidebar.keycaps_shown());
    assert!(!has_mounted(h, "location-menu-item0"));

    open_location_menu(h);
    press(h, Key::Down, Mods::default());
    arm_go(h);
    press(h, Key::Function(8), Mods::default());
    assert_eq!(h.app().tenxer.armed, None);
    assert!(!h.app().sidebar.keycaps_shown());
    assert!(h.run_until(PATIENCE, |h| !has_mounted(h, "location-menu-item0")));
}

fn assert_preview_body_vs_control(h: &mut Offscreen) {
    focus_listing(h);
    assert!(
        h.app()
            .browser()
            .select_entries_by_name_at(0, &["alpha.txt".to_owned()])
    );
    while h.turn() {}
    press(h, Key::Text("l".into()), Mods::default());
    assert!(h.run_until(PATIENCE, |h| {
        h.runtime_ref().presented_focus_key() == Some("preview-code")
    }));
    while h.turn() {}

    // Preview body keeps `g` across modifier keys and completes `gg`.
    press(h, Key::Text("g".into()), Mods::default());
    assert_eq!(h.app().tenxer.armed, Some(ChordKind::PreviewTop));
    press(
        h,
        Key::Modifier {
            modifier: Modifier::ShiftLeft,
            pressed: true,
        },
        Mods::default(),
    );
    assert_eq!(h.app().tenxer.armed, Some(ChordKind::PreviewTop));
    press(h, Key::Text("g".into()), Mods::default());
    assert_eq!(h.app().tenxer.armed, None);

    // Preview control (`preview-wrap`) cancels stale chord and activates via F8 -> Enter alias.
    press(h, Key::Text("g".into()), Mods::default());
    assert_eq!(h.app().tenxer.armed, Some(ChordKind::PreviewTop));
    let wrap0 = shell::preferences(h.app()).preview_text_wrap;
    focus_and_wait(h, "preview-wrap");
    press(h, Key::Function(8), Mods::default());
    assert_eq!(h.app().tenxer.armed, None);
    assert_eq!(shell::preferences(h.app()).preview_text_wrap, !wrap0);
}

#[test]
fn tenxer_chords_preserve_listing_and_preview_body_and_cancel_elsewhere() {
    hosted(
        MODULE,
        "chord_cancellation::tenxer_chords_preserve_listing_and_preview_body_and_cancel_elsewhere",
        |mut h| {
            let folder = folder_of(&["alpha.txt", "beta.txt", "gamma.txt"]);
            h.app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(h.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|counts| counts.total == 3)
            }));
            while h.turn() {}
            assert!(h.run_until(PATIENCE, |h| h.app().sidebar.is_started()));
            enable_tenxer_with_f8_enter(&mut h);

            assert_listing_and_pre_stages(&mut h);
            assert_sidebar_header_and_prompt(&mut h);
            assert_modal_and_location_menu(&mut h);
            assert_preview_body_vs_control(&mut h);
        },
    );
}
