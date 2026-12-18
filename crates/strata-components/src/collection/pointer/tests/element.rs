// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Cx, Env, Key, KeyEvent, Mods, PhysicalInput, PointerButton, Runtime, col};
use strata_kit::look::Look;

use super::super::{ClickCount, ClickModes, PointerIntent, PointerSettings};
use crate::collection::element::{Collection, CollectionState, Ctx, Intent, MarqueeController};
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource, Point, Rect};

const W: f32 = 500.0;
const H: f32 = 400.0;
const DT: f64 = 1.0 / 60.0;
const INTERVAL: f64 = 0.4;
const CTRL: Mods = Mods {
    ctrl: true,
    cmd: true,
    shift: false,
    alt: false,
    logo: false,
};
const SHIFT: Mods = Mods {
    shift: true,
    cmd: false,
    ctrl: false,
    alt: false,
    logo: false,
};
const ALT: Mods = Mods {
    alt: true,
    cmd: false,
    ctrl: false,
    shift: false,
    logo: false,
};

struct Host {
    src: ListSource,
    coll: CollectionState,
    look: Look,
    settings: PointerSettings,
    read_only: bool,
    intents: Vec<Intent>,
    bands: Rc<RefCell<Vec<(Point, Mods)>>>,
}

struct Band(Rc<RefCell<Vec<(Point, Mods)>>>, bool);
impl MarqueeController for Band {
    fn begin(&mut self, at: Point, mods: Mods, _: &mut Ctx<'_>) {
        self.0.borrow_mut().push((at, mods));
        self.1 = true;
    }
    fn moved(&mut self, _: Point, _: &mut Ctx<'_>) {}
    fn end(&mut self, _: &mut Ctx<'_>) {
        self.1 = false;
    }
    fn cancel(&mut self, _: &mut Ctx<'_>) -> bool {
        std::mem::replace(&mut self.1, false)
    }
    fn active(&self) -> bool {
        self.1
    }
    fn band(&self) -> Option<Rect> {
        None
    }
}

fn collection(s: &Host) -> Collection<Host> {
    let c = Collection::new(
        "list",
        |s: &Host| (&s.src, &s.coll),
        |s: &mut Host| (&s.src, &mut s.coll),
        |s: &Host| &s.look,
        |_: &Host| 1,
    )
    .on_intent(|s: &mut Host, i, _| s.intents.push(i))
    .settings(s.settings);
    if s.read_only { c.read_only() } else { c }
}

fn runtime(settings: PointerSettings) -> Runtime<Host> {
    let entries = (1..=10u64)
        .map(|i| {
            let kind = if i <= 3 {
                EntryKind::Folder
            } else {
                EntryKind::File
            };
            ListEntry::new(EntryId::new(i), format!("entry {i}"), kind, "")
        })
        .collect();
    let bands = Rc::new(RefCell::new(Vec::new()));
    let mut coll = CollectionState::new();
    coll.controllers.pointer = Some(Box::new(PointerIntent::new()));
    coll.controllers.marquee = Some(Box::new(Band(bands.clone(), false)));
    let host = Host {
        src: ListSource::new(entries),
        coll,
        look: Look::fallback(false),
        settings,
        read_only: false,
        intents: Vec::new(),
        bands,
    };
    let mut rt = Runtime::new(
        host,
        |s: &Host, _: &mut Cx<Host>| col().size(W, H).child(collection(s).build(s)),
        (W, H),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(DT);
    rt
}

fn at(rt: &Runtime<Host>, i: u64, part: &str) -> (f32, f32) {
    let row = format!("row-{i}");
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && if part.is_empty() {
                    e.key.as_deref() == Some(row.as_str())
                } else {
                    e.key.as_deref() == Some(part) && e.path.contains(&row)
                }
        })
        .unwrap()
        .visible;
    if part.is_empty() {
        (x + w - 20.0, y + h / 2.0)
    } else {
        (x + w / 2.0, y + h / 2.0)
    }
}

fn click(rt: &mut Runtime<Host>, i: u64, part: &str) {
    let (x, y) = at(rt, i, part);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_up(x, y);
    rt.frame(DT);
}

fn tick(rt: &mut Runtime<Host>) {
    rt.update(|s, tx| {
        collection(s).tick(s, tx);
    });
    rt.frame(DT);
}

fn selected(rt: &Runtime<Host>) -> Vec<u64> {
    rt.state
        .coll
        .selection
        .selected_ids(&rt.state.src)
        .into_iter()
        .map(EntryId::get)
        .collect()
}

fn heard(rt: &mut Runtime<Host>) -> Vec<String> {
    std::mem::take(&mut rt.state.intents)
        .into_iter()
        .map(|i| match i {
            Intent::Activate { id, how } => format!("activate {} {how:?}", id.get()),
            Intent::Clicked { id } => format!("clicked {}", id.get()),
            Intent::Reclicked { id } => format!("reclicked {}", id.get()),
            Intent::OpenInNew { id, window } => format!("new {} window={window}", id.get()),
            Intent::Reveal { id } => format!("reveal {}", id.get()),
            Intent::BeginDrag { ids, .. } => format!("drag {}", ids.len()),
            Intent::BeginRename { id } => format!("rename {}", id.get()),
            Intent::ContextMenu { target, .. } => format!("menu {:?}", target.map(EntryId::get)),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn pointer_intent_element_integration() {
    // Columns single-click folder vs file, Ctrl/Shift release before up, middle-click open/reveal.
    let mut rt = runtime(
        PointerSettings::default().modes(ClickModes::new(ClickCount::Two, ClickCount::One)),
    );
    click(&mut rt, 1, "");
    assert_eq!(heard(&mut rt), ["activate 1 Click"]);
    rt.frame(1.0);
    click(&mut rt, 4, "");
    assert_eq!(heard(&mut rt), ["clicked 4"]);

    let (x, y) = at(&rt, 7, "");
    rt.physical_input(PhysicalInput::Modifiers(SHIFT));
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.pointer_up(x, y);
    rt.frame(DT);
    assert_eq!(selected(&rt), [4, 5, 6, 7]);

    let (x, y) = at(&rt, 1, "");
    rt.button_down(x, y, PointerButton::Middle);
    rt.frame(DT);
    rt.physical_input(PhysicalInput::Modifiers(CTRL));
    rt.button_up(x, y, PointerButton::Middle);
    rt.frame(DT);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    assert_eq!(heard(&mut rt), ["new 1 window=true"]);
    let (x, y) = at(&rt, 6, "");
    rt.button_down(x, y, PointerButton::Middle);
    rt.frame(DT);
    rt.button_up(x, y, PointerButton::Middle);
    rt.frame(DT);
    assert_eq!(heard(&mut rt), ["reveal 6"]);

    // Alt-drag marquee, icon drag window point, secondary menu anchor, slow-click rename + cancel, read_only.
    let mut rt = runtime(PointerSettings::default());
    let (x, y) = at(&rt, 5, "label");
    rt.physical_input(PhysicalInput::Modifiers(ALT));
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    rt.pointer_move(x, y + 30.0);
    rt.frame(DT);
    rt.pointer_up(x, y + 30.0);
    rt.frame(DT);
    assert!(rt.state.bands.borrow().len() == 1 && rt.state.bands.borrow()[0].1.alt);

    let (x, y) = at(&rt, 6, "icon");
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_move(x + 4.0, y + 20.0);
    rt.frame(DT);
    let drag = rt.state.intents.iter().find_map(|i| match i {
        Intent::BeginDrag { ids, window } => Some((ids.clone(), *window)),
        _ => None,
    });
    assert_eq!(
        drag,
        Some((vec![EntryId::new(6)], Point::new(x + 4.0, y + 20.0)))
    );
    rt.pointer_up(x + 4.0, y + 20.0);
    rt.frame(DT);

    let (x, y) = at(&rt, 7, "");
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(DT);
    assert!(matches!(
        rt.state.intents.last(),
        Some(Intent::ContextMenu { target: Some(t), anchor }) if *t == EntryId::new(7) && *anchor == Rect::new(x, y, 0.0, 0.0)
    ));
    heard(&mut rt);

    rt.frame(1.0);
    click(&mut rt, 4, "label");
    rt.frame(1.0);
    click(&mut rt, 4, "label");
    rt.frame(INTERVAL + 0.01);
    tick(&mut rt);
    assert_eq!(heard(&mut rt), ["clicked 4", "reclicked 4", "rename 4"]);

    rt.frame(1.0);
    click(&mut rt, 4, "label");
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.frame(INTERVAL + 0.01);
    tick(&mut rt);
    assert_eq!(heard(&mut rt), ["reclicked 4"]);

    rt.update(|s, _| s.read_only = true);
    rt.frame(DT);
    let (x, y) = at(&rt, 4, "label");
    rt.frame(1.0);
    click(&mut rt, 4, "label");
    rt.frame(INTERVAL + 0.01);
    tick(&mut rt);
    rt.pointer_down(x, y);
    rt.frame(DT);
    rt.pointer_move(x, y + 30.0);
    rt.frame(DT);
    rt.pointer_up(x, y + 30.0);
    rt.frame(DT);
    assert_eq!(heard(&mut rt), ["reclicked 4", "clicked 4"]);
}

#[test]
fn ctrl_toggle_off_and_modified_double_click_through_element() {
    for count in [ClickCount::Two, ClickCount::One] {
        let mut rt = runtime(PointerSettings::default().modes(ClickModes::new(count, count)));
        click(&mut rt, 6, "label");
        heard(&mut rt);

        // Rapid Ctrl+click ON then OFF with Ctrl continuously held never activates.
        rt.frame(1.0);
        rt.physical_input(PhysicalInput::Modifiers(CTRL));
        click(&mut rt, 4, "label");
        assert_eq!(selected(&rt), [4, 6]);
        assert!(heard(&mut rt).is_empty());
        rt.frame(0.1);
        click(&mut rt, 4, "label");
        rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
        assert_eq!(selected(&rt), [6]);
        assert!(heard(&mut rt).is_empty());

        // Intentional Shift+double-click extends from Ctrl's anchor (4) to 2 and activates.
        rt.frame(1.0);
        rt.physical_input(PhysicalInput::Modifiers(SHIFT));
        click(&mut rt, 2, "label");
        assert!(heard(&mut rt).is_empty());
        rt.frame(0.1);
        click(&mut rt, 2, "label");
        rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
        assert_eq!(selected(&rt), [2, 3, 4]);
        assert_eq!(heard(&mut rt), ["activate 2 DoubleClick"]);

        // Intentional Ctrl+double-click on an already-selected entry (OFF -> ON) still activates.
        rt.frame(1.0);
        rt.physical_input(PhysicalInput::Modifiers(CTRL));
        click(&mut rt, 4, "label");
        assert_eq!(selected(&rt), [2, 3]);
        assert!(heard(&mut rt).is_empty());
        rt.frame(0.1);
        click(&mut rt, 4, "label");
        rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
        assert_eq!(selected(&rt), [2, 3, 4]);
        assert_eq!(heard(&mut rt), ["activate 4 DoubleClick"]);
    }

    // Plain click followed rapidly by Ctrl+click deselects without activating.
    let mut rt = runtime(PointerSettings::default());
    click(&mut rt, 4, "label");
    assert_eq!(heard(&mut rt), ["clicked 4"]);
    rt.frame(0.1);
    rt.physical_input(PhysicalInput::Modifiers(CTRL));
    click(&mut rt, 4, "label");
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    assert!(selected(&rt).is_empty());
    assert!(heard(&mut rt).is_empty());
}

#[test]
fn focus_click_keeps_the_cursor_visible_with_pointer_hover() {
    use super::PointerSelection;

    let mut rt = runtime(PointerSettings::default().selection(PointerSelection::Focus));
    click(&mut rt, 4, "");
    let coll = &rt.state.coll;
    assert_eq!(coll.selection.cursor(), Some(EntryId::new(4)));
    assert!(coll.cursor_shown() && coll.row_hover() && !coll.keyboard_mode());
    rt.update(|s, _| s.settings.selection = PointerSelection::Select);
    rt.frame(DT);
    assert!(!rt.state.coll.cursor_shown());
}
