// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::Mods;

use super::*;
use crate::collection::selection::{AnchorRule, Changed, Extend, Selection, SyncRule};
use crate::contract::{EntryId, EntryKind, EntrySource, ListEntry, ListSource, Point};

mod element;

const ROW: f32 = 20.0;
const INTERVAL: f64 = 0.4;
const PLAIN: Mods = Mods {
    shift: false,
    cmd: false,
    alt: false,
    ctrl: false,
    logo: false,
};
const CTRL: Mods = Mods {
    ctrl: true,
    cmd: true,
    ..PLAIN
};
const SHIFT: Mods = Mods {
    shift: true,
    ..PLAIN
};
const ALT: Mods = Mods { alt: true, ..PLAIN };
const ALT_CTRL: Mods = Mods { alt: true, ..CTRL };
const ALT_SHIFT: Mods = Mods { alt: true, ..SHIFT };
const CTRL_SHIFT: Mods = Mods {
    shift: true,
    ..CTRL
};

struct Fake {
    settings: PointerSettings,
    src: ListSource,
    sel: Selection,
    out: Vec<Outcome>,
}

impl Surface for Fake {
    fn settings(&self) -> PointerSettings {
        self.settings
    }
    fn source(&self) -> &dyn EntrySource {
        &self.src
    }
    fn selection(&self) -> &Selection {
        &self.sel
    }
    fn apply(
        &mut self,
        op: &mut dyn FnMut(&mut Selection, &dyn EntrySource) -> Changed,
    ) -> Changed {
        op(&mut self.sel, &self.src)
    }
    fn emit(&mut self, outcome: Outcome) {
        self.out.push(outcome);
    }
}

struct Rig {
    m: PointerMachine,
    f: Fake,
    now: f64,
}

fn id(raw: u64) -> EntryId {
    EntryId::new(raw)
}
fn modes(files: ClickCount, folders: ClickCount) -> PointerSettings {
    PointerSettings::default().modes(ClickModes::new(files, folders))
}

impl Rig {
    fn new(settings: PointerSettings) -> Self {
        let entries = (0..10u64)
            .map(|i| {
                let kind = if i < 3 {
                    EntryKind::Folder
                } else {
                    EntryKind::File
                };
                ListEntry::new(id(i), format!("e{i}"), kind, "")
            })
            .collect();
        Self {
            m: PointerMachine::new(),
            f: Fake {
                settings,
                src: ListSource::new(entries),
                sel: Selection::new(),
                out: Vec::new(),
            },
            now: 0.0,
        }
    }
    fn double() -> Self {
        Self::new(PointerSettings::default())
    }
    fn columns() -> Self {
        Self::new(modes(ClickCount::Two, ClickCount::One))
    }
    fn wait(&mut self, secs: f64) -> &mut Self {
        self.now += secs;
        self
    }
    fn down_with(&mut self, button: Button, index: Option<usize>, spot: Spot, mods: Mods) {
        let at = Point::new(40.0, index.map_or(500.0, |i| i as f32 * ROW + ROW / 2.0));
        let press = Press {
            button,
            at,
            window: at,
            index,
            spot,
            mods,
            now: self.now,
        };
        self.m.press(&press, &mut self.f);
    }
    fn down(&mut self, i: usize, spot: Spot, mods: Mods) {
        self.down_with(Button::Primary, Some(i), spot, mods);
    }
    fn to(&mut self, dx: f32, dy: f32) {
        self.m.moved(Point::new(dx, dy), &mut self.f);
    }
    fn up_at(&mut self, travel: Point, mods: Mods, cancelled: bool) {
        self.m.release(
            &Release {
                travel,
                mods,
                now: self.now,
                cancelled,
            },
            &mut self.f,
        );
    }
    fn up(&mut self) {
        self.up_at(Point::default(), PLAIN, false);
    }
    fn up_with(&mut self, mods: Mods) {
        self.up_at(Point::default(), mods, false);
    }
    fn click(&mut self, i: usize, spot: Spot, mods: Mods) {
        self.down(i, spot, mods);
        self.wait(0.05);
        self.up();
    }
    fn middle(&mut self, i: usize, release: Mods) {
        self.down_with(Button::Middle, Some(i), Spot::Content, PLAIN);
        self.wait(0.05);
        self.up_with(release);
    }
    fn tick(&mut self) -> bool {
        self.m.tick(self.now, &mut self.f)
    }
    fn take(&mut self) -> Vec<Outcome> {
        std::mem::take(&mut self.f.out)
    }
    fn selected(&self) -> Vec<u64> {
        self.f
            .sel
            .selected_ids(&self.f.src)
            .into_iter()
            .map(EntryId::get)
            .collect()
    }
    fn select(&mut self, indices: &[usize]) {
        self.f.sel.clear();
        for &i in indices {
            self.f.sel.toggle(&self.f.src, i);
        }
    }
    fn arm(&mut self, index: usize) {
        self.select(&[index]);
        self.wait(1.0);
        self.click(index, Spot::Name, PLAIN);
        assert!(self.m.rename_pending());
        assert_eq!(
            self.take(),
            [Outcome::WakeAfter(Duration::from_secs_f64(INTERVAL))]
        );
    }
    fn settle(&mut self) {
        self.wait(INTERVAL + 0.01);
        self.tick();
    }
}

fn drag(ids: &[u64]) -> impl Fn(&Outcome) -> bool + '_ {
    move |o| matches!(o, Outcome::BeginDrag { ids: g, .. } if g.iter().map(|i| i.get()).eq(ids.iter().copied()))
}
fn is_marquee(o: &Outcome) -> bool {
    matches!(o, Outcome::BeginMarquee { .. })
}
fn act(i: u64, how: ActivateBy) -> Outcome {
    Outcome::Activate { id: id(i), how }
}

#[test]
fn drag_routing_and_selection_by_region_and_modifiers() {
    for spot in [Spot::Content, Spot::Name] {
        let mut r = Rig::double();
        r.select(&[5, 6]);
        r.down(3, spot, PLAIN);
        assert_eq!(r.selected(), [3]);
        r.to(0.0, 30.0);
        assert!(r.take().iter().any(drag(&[3])));
    }
    let mut r = Rig::double();
    r.down(4, Spot::Gutter, PLAIN);
    r.to(30.0, 30.0);
    assert!(r.take().iter().any(is_marquee));

    // Selected gutter & multi-selection drag group; plain click collapses group.
    let mut r = Rig::double();
    r.select(&[2, 4]);
    r.down(4, Spot::Gutter, PLAIN);
    r.to(0.0, -30.0);
    let out = r.take();
    assert!(out.iter().any(drag(&[2, 4])) && !out.iter().any(is_marquee));

    let mut r = Rig::double();
    r.select(&[3, 5, 7]);
    r.down(5, Spot::Name, PLAIN);
    assert_eq!(r.selected(), [3, 5, 7]);
    assert_eq!(r.f.sel.cursor(), Some(id(5)));
    r.to(20.0, 0.0);
    r.up_at(Point::new(20.0, 0.0), PLAIN, false);
    assert!(r.take().iter().any(drag(&[3, 5, 7])) && r.selected() == [3, 5, 7]);

    let mut r = Rig::columns();
    r.select(&[1, 2, 4]);
    r.click(1, Spot::Content, PLAIN);
    assert!(r.selected() == [1] && r.take() == [act(1, ActivateBy::Click)]);
    r.select(&[1, 4, 5]);
    r.wait(1.0).click(4, Spot::Content, PLAIN);
    assert!(r.selected() == [4] && r.take() == [Outcome::Clicked { id: id(4) }]);

    // Ctrl/Shift on gutter, content, name.
    let mut r = Rig::double();
    r.select(&[3]);
    r.down(6, Spot::Gutter, CTRL);
    assert_eq!(r.selected(), [3]);
    r.up();
    assert_eq!(r.selected(), [3, 6]);
    r.wait(1.0).click(8, Spot::Gutter, SHIFT);
    assert_eq!(r.selected(), [6, 7, 8]);

    let mut r = Rig::double();
    r.select(&[3]);
    r.down(5, Spot::Content, CTRL);
    assert_eq!(r.selected(), [3, 5]);
    r.to(0.0, 30.0);
    r.up_at(Point::new(0.0, 30.0), CTRL, false);
    assert!(r.take().iter().any(drag(&[3, 5])) && r.selected() == [3, 5]);
    r.wait(1.0).click(5, Spot::Content, CTRL);
    assert_eq!(r.selected(), [3]);
    r.select(&[3]);
    r.wait(1.0).down(5, Spot::Name, SHIFT);
    r.to(-30.0, 0.0);
    assert!(r.take().iter().any(drag(&[3, 4, 5])));

    // Alt forces marquee on drag, and toggles/ranges on release.
    for (mods, on_down) in [(ALT, &[5][..]), (ALT_CTRL, &[3]), (ALT_SHIFT, &[3])] {
        let mut r = Rig::double();
        r.click(3, Spot::Content, PLAIN);
        r.take();
        r.wait(1.0).down(5, Spot::Name, mods);
        assert_eq!(r.selected(), on_down);
        r.to(0.0, 30.0);
        let out = r.take();
        assert!(out.iter().any(is_marquee) && !out.iter().any(drag(&[5])));
    }
    let mut r = Rig::double();
    r.click(3, Spot::Content, PLAIN);
    r.wait(1.0).down(5, Spot::Name, ALT_CTRL);
    r.up();
    assert_eq!(r.selected(), [3, 5]);
    r.wait(1.0).down(7, Spot::Content, ALT_SHIFT);
    r.up();
    assert_eq!(r.selected(), [5, 6, 7]);
}

#[test]
fn threshold_cancel_recycle_lost_release_and_click_modes() {
    // Within 8pt stays click; crossing threshold drags without opening; cancel & recycle ignore release; lost release recovers.
    let mut r = Rig::double();
    r.down(4, Spot::Content, PLAIN);
    r.wait(2.0);
    assert!(r.take().is_empty());
    r.to(8.0, 0.0);
    r.up_at(Point::new(7.0, 7.0), PLAIN, false);
    assert_eq!(r.take(), [Outcome::Clicked { id: id(4) }]);

    let mut r = Rig::new(modes(ClickCount::One, ClickCount::One));
    r.down(4, Spot::Content, PLAIN);
    r.to(0.0, 12.0);
    r.to(0.0, 0.0);
    r.up();
    let out = r.take();
    assert!(
        out.iter().any(drag(&[4])) && !out.iter().any(|o| matches!(o, Outcome::Activate { .. }))
    );
    r.wait(0.1).click(4, Spot::Content, PLAIN);
    assert_eq!(r.take(), [act(4, ActivateBy::Click)]);

    r.wait(1.0).down(4, Spot::Content, PLAIN);
    r.up_at(Point::default(), PLAIN, true);
    assert!(r.take().is_empty());

    r.wait(1.0).down(1, Spot::Content, PLAIN);
    r.f.src.sort_by(|a, b| b.id.cmp(&a.id));
    r.f.sel.sync(&r.f.src, SyncRule::default());
    r.up();
    assert!(r.take().is_empty());

    let mut r = Rig::new(modes(ClickCount::One, ClickCount::One));
    r.down(4, Spot::Content, PLAIN);
    r.to(0.0, 30.0);
    r.take();
    r.wait(1.0).click(6, Spot::Content, PLAIN);
    assert!(r.selected() == [6] && r.take() == [act(6, ActivateBy::Click)]);

    // Single/double/triple click modes, live mode change, and Ctrl/Shift double-click rules.
    let mut r = Rig::columns();
    r.down(1, Spot::Content, PLAIN);
    assert!(r.take().is_empty());
    r.up();
    assert_eq!(r.take(), [act(1, ActivateBy::Click)]);
    r.wait(0.1).click(1, Spot::Content, PLAIN);
    r.wait(0.1).click(1, Spot::Name, PLAIN);
    r.settle();
    assert!(r.take().is_empty());
    r.wait(1.0).click(1, Spot::Content, ALT);
    assert_eq!(r.take(), [act(1, ActivateBy::Click)]);

    let mut r = Rig::double();
    for _ in 0..3 {
        r.click(4, Spot::Name, PLAIN);
        r.wait(0.1);
    }
    r.settle();
    assert_eq!(
        r.take(),
        [
            Outcome::Clicked { id: id(4) },
            act(4, ActivateBy::DoubleClick)
        ]
    );

    r.wait(1.0).click(1, Spot::Content, PLAIN);
    r.wait(0.4).click(1, Spot::Content, PLAIN);
    assert!(
        !r.take()
            .iter()
            .any(|o| matches!(o, Outcome::Activate { .. }))
    );
    r.f.settings.modes.folders = ClickCount::One;
    r.wait(1.0).click(2, Spot::Content, PLAIN);
    assert_eq!(r.take(), [act(2, ActivateBy::Click)]);

    for (count, mods) in [(ClickCount::Two, CTRL), (ClickCount::One, SHIFT)] {
        let mut r = Rig::new(modes(count, count));
        r.click(6, Spot::Content, PLAIN);
        r.take();
        r.wait(1.0).click(1, Spot::Name, mods);
        assert!(!r.m.rename_pending() && r.take().is_empty());
        r.wait(0.1).click(1, Spot::Name, mods);
        assert_eq!(r.take(), [act(1, ActivateBy::DoubleClick)]);
        r.wait(0.1).click(1, Spot::Name, mods);
        r.settle();
        assert!(r.take().is_empty());

        r.wait(1.0).click(4, Spot::Content, mods);
        r.take();
        r.wait(0.1).down(4, Spot::Content, mods);
        r.to(0.0, 20.0);
        r.up_at(Point::new(0.0, 20.0), mods, false);
        let out = r.take();
        assert!(out.iter().any(|o| matches!(o, Outcome::BeginDrag { .. })));
        assert!(!out.iter().any(|o| matches!(o, Outcome::Activate { .. })));
    }
}

#[test]
fn slow_click_rename_lifecycle_guards_and_cancellation() {
    let mut r = Rig::double();
    r.arm(4);
    r.wait(0.1);
    assert!(!r.tick());
    assert!(
        matches!(r.take()[..], [Outcome::WakeAfter(d)] if (d.as_secs_f64() - (INTERVAL - 0.1)).abs() < 1e-9)
    );
    r.settle();
    assert_eq!(r.take().last(), Some(&Outcome::BeginRename { id: id(4) }));

    // Provisional auto_select allows slow-click rename; quick double-click opens without renaming.
    let mut r = Rig::double();
    r.f.sel.auto_select(&r.f.src, 0);
    r.wait(1.0).click(0, Spot::Name, PLAIN);
    r.settle();
    assert_eq!(r.take().last(), Some(&Outcome::BeginRename { id: id(0) }));

    let mut r = Rig::double();
    r.arm(4);
    r.wait(0.1).click(4, Spot::Name, PLAIN);
    r.settle();
    assert_eq!(r.take(), [act(4, ActivateBy::DoubleClick)]);

    // All 6 cancellation paths cancel pending rename.
    type Cancel = (&'static str, fn(&mut Rig));
    let cancels: [Cancel; 6] = [
        ("click", |r| r.click(7, Spot::Gutter, PLAIN)),
        ("drag", |r| {
            r.down(4, Spot::Content, PLAIN);
            r.to(0.0, 30.0);
        }),
        ("key", |r| r.m.interrupt()),
        ("reset", |r| r.m.reset()),
        ("cursor", |r| {
            r.f.sel.move_cursor(&r.f.src, 5, AnchorRule::Keep);
        }),
        ("roundtrip", |r| {
            r.f.sel.select_all(&r.f.src);
            r.f.sel.select_only(&r.f.src, 4);
        }),
    ];
    for (what, cancel) in cancels {
        let mut r = Rig::double();
        r.arm(4);
        r.wait(0.1);
        cancel(&mut r);
        r.settle();
        assert!(
            !r.take().contains(&Outcome::BeginRename { id: id(4) }),
            "{what}"
        );
    }

    // Guards: off-name, rename=false, multi-selection, modifiers; already_open folder renames on slow click.
    for (sel, spot, mods, allow_rename) in [
        (&[4][..], Spot::Content, PLAIN, true),
        (&[4], Spot::Gutter, PLAIN, true),
        (&[4], Spot::Name, PLAIN, false),
        (&[4, 5], Spot::Name, PLAIN, true),
        (&[4], Spot::Name, ALT, true),
        (&[4], Spot::Name, SHIFT, true),
        (
            &[4],
            Spot::Name,
            Mods {
                logo: true,
                ..PLAIN
            },
            true,
        ),
    ] {
        let mut r = Rig::new(PointerSettings::default().rename(allow_rename));
        r.select(sel);
        r.wait(1.0).click(4, spot, mods);
        assert!(!r.m.rename_pending());
    }

    let mut r = Rig::columns();
    r.select(&[1]);
    r.wait(1.0).click(1, Spot::Name, PLAIN);
    assert!(r.take().contains(&act(1, ActivateBy::Click)));
    r.f.settings.already_open = Some(id(1));
    r.wait(1.0).click(1, Spot::Name, PLAIN);
    r.settle();
    assert_eq!(r.take().last(), Some(&Outcome::BeginRename { id: id(1) }));
    r.wait(1.0).click(1, Spot::Name, PLAIN);
    r.wait(0.1).click(1, Spot::Name, PLAIN);
    r.settle();
    assert_eq!(r.take().last(), Some(&act(1, ActivateBy::DoubleClick)));
}

#[test]
fn modifier_release_empty_space_middle_secondary_and_settings() {
    let mut r = Rig::double();
    r.click(3, Spot::Content, PLAIN);
    r.wait(1.0).down(6, Spot::Gutter, SHIFT);
    r.up_with(PLAIN);
    assert_eq!(r.selected(), [3, 4, 5, 6]);
    r.select(&[3]);
    r.down(6, Spot::Gutter, CTRL);
    r.up_with(PLAIN);
    assert_eq!(r.selected(), [3, 6]);

    r.down_with(Button::Primary, None, Spot::Gutter, PLAIN);
    assert!(r.selected().is_empty());
    r.to(0.0, -40.0);
    assert!(r.take().iter().any(is_marquee));
    for mods in [CTRL, SHIFT] {
        r.select(&[3, 4]);
        r.down_with(Button::Primary, None, Spot::Gutter, mods);
        r.up_with(mods);
        assert!(r.selected() == [3, 4] && r.take().is_empty());
    }

    // Middle clicks: folder tab/window, dedup, drag suppression, file reveal.
    let mut r = Rig::double();
    r.select(&[5]);
    for _ in 0..3 {
        r.middle(1, PLAIN);
        r.wait(0.1);
    }
    assert!(
        r.selected() == [5]
            && r.take()
                == [Outcome::OpenInNew {
                    id: id(1),
                    window: false
                }]
    );
    for mods in [CTRL, SHIFT] {
        r.wait(1.0).middle(2, mods);
        assert_eq!(
            r.take(),
            [Outcome::OpenInNew {
                id: id(2),
                window: true
            }]
        );
    }
    r.wait(1.0)
        .down_with(Button::Middle, Some(1), Spot::Content, PLAIN);
    r.to(30.0, 0.0);
    r.up_at(Point::new(30.0, 0.0), PLAIN, false);
    assert!(r.take().is_empty());
    r.wait(1.0).middle(6, PLAIN);
    assert!(r.selected() == [6] && r.take() == [Outcome::Reveal { id: id(6) }]);
    r.wait(0.1).middle(6, PLAIN);
    assert!(r.take().is_empty());

    // Secondary presses & missing_anchor_stays.
    let mut r = Rig::double();
    r.select(&[3, 4]);
    let anchor = r.f.sel.anchor();
    r.down_with(Button::Secondary, Some(6), Spot::Content, PLAIN);
    assert!(r.selected() == [6] && r.f.sel.cursor() == Some(id(6)) && r.f.sel.anchor() == anchor);
    assert!(matches!(r.take()[..], [Outcome::ContextMenu { target: Some(t), .. }] if t == id(6)));
    r.select(&[3, 4]);
    r.down_with(Button::Secondary, Some(3), Spot::Gutter, PLAIN);
    r.down_with(Button::Secondary, None, Spot::Gutter, PLAIN);
    assert!(
        r.selected() == [3, 4]
            && matches!(r.take()[..], [_, Outcome::ContextMenu { target: None, .. }])
    );

    let mut r = Rig::new(PointerSettings::default().missing_anchor_stays(true));
    r.down_with(Button::Secondary, Some(1), Spot::Content, PLAIN);
    assert!(r.selected() == [1] && r.f.sel.anchor().is_none());
    r.wait(1.0).click(3, Spot::Content, SHIFT);
    assert!(r.selected() == [3] && r.f.sel.anchor().is_none());
    r.wait(1.0).click(2, Spot::Content, PLAIN);
    r.wait(1.0).click(4, Spot::Content, SHIFT);
    assert_eq!(r.selected(), [2, 3, 4]);

    // ctrl_shift Replace vs Add, multiple(false), and drag_selected_rows(false).
    for (mode, expected) in [
        (Extend::Replace, vec![3, 4, 5]),
        (Extend::Add, vec![3, 4, 5, 8]),
    ] {
        let mut r = Rig::new(PointerSettings {
            ctrl_shift: mode,
            ..PointerSettings::default()
        });
        r.select(&[8]);
        r.click(3, Spot::Content, CTRL);
        r.wait(1.0).click(5, Spot::Content, CTRL_SHIFT);
        assert_eq!(r.selected(), expected);
    }

    let mut r = Rig::new(PointerSettings::default().multiple(false));
    r.click(3, Spot::Name, PLAIN);
    for (idx, spot, mods) in [(5, Spot::Name, CTRL), (8, Spot::Gutter, SHIFT)] {
        r.wait(1.0).down(idx, spot, mods);
        r.wait(0.05).up_with(mods);
        assert_eq!(r.selected(), [idx as u64]);
    }
    for (idx, mods) in [(Some(4), PLAIN), (Some(4), ALT), (None, PLAIN)] {
        r.wait(1.0)
            .down_with(Button::Primary, idx, Spot::Gutter, mods);
        r.to(30.0, 30.0);
        r.up_at(Point::new(30.0, 30.0), mods, false);
        assert!(!r.take().iter().any(is_marquee));
    }
    r.wait(1.0).select(&[2]);
    r.down(7, Spot::Name, CTRL);
    r.to(0.0, 30.0);
    assert!(r.take().iter().any(drag(&[7])));

    let mut r = Rig::new(PointerSettings::default().drag_selected_rows(false));
    r.select(&[2, 4]);
    r.down(4, Spot::Gutter, PLAIN);
    r.to(0.0, -30.0);
    r.up_at(Point::new(0.0, -30.0), PLAIN, false);
    assert!(r.take().iter().any(is_marquee));
    r.wait(1.0).select(&[2, 4]);
    r.down(4, Spot::Content, PLAIN);
    r.to(0.0, -30.0);
    r.up_at(Point::new(0.0, -30.0), PLAIN, false);
    assert!(r.take().iter().any(drag(&[2, 4])));
}
