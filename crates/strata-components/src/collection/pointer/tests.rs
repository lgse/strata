// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::Mods;

use super::*;
use crate::collection::selection::{AnchorRule, Changed, Extend, Selection, SyncRule};
use crate::contract::{EntryId, EntryKind, EntrySource, ListEntry, ListSource, Point};

mod element;

const ROW: f32 = 20.0;
const IV: f64 = 0.4;
fn m(ctrl: bool, shift: bool, alt: bool) -> Mods {
    Mods {
        ctrl,
        cmd: ctrl,
        shift,
        alt,
        logo: false,
    }
}
const PLAIN: Mods = Mods {
    shift: false,
    cmd: false,
    alt: false,
    ctrl: false,
    logo: false,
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
    fn emit(&mut self, o: Outcome) {
        self.out.push(o);
    }
}

struct Rig {
    m: PointerMachine,
    f: Fake,
    now: f64,
}

fn id(r: u64) -> EntryId {
    EntryId::new(r)
}
fn modes(files: ClickCount, folders: ClickCount) -> PointerSettings {
    PointerSettings::default().modes(ClickModes::new(files, folders))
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

impl Rig {
    fn new(settings: PointerSettings) -> Self {
        let entries = (0..10u64)
            .map(|i| {
                ListEntry::new(
                    id(i),
                    format!("e{i}"),
                    if i < 3 {
                        EntryKind::Folder
                    } else {
                        EntryKind::File
                    },
                    "",
                )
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
    fn dbl() -> Self {
        Self::new(PointerSettings::default())
    }
    fn wait(&mut self, s: f64) -> &mut Self {
        self.now += s;
        self
    }
    fn down_w(&mut self, button: Button, index: Option<usize>, spot: Spot, mods: Mods) {
        let at = Point::new(40.0, index.map_or(500.0, |i| i as f32 * ROW + ROW / 2.0));
        self.m.press(
            &Press {
                button,
                at,
                window: at,
                index,
                spot,
                mods,
                now: self.now,
            },
            &mut self.f,
        );
    }
    fn down(&mut self, i: usize, spot: Spot, mods: Mods) {
        self.down_w(Button::Primary, Some(i), spot, mods);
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
    fn click(&mut self, i: usize, spot: Spot, mods: Mods) {
        self.down(i, spot, mods);
        self.wait(0.05);
        self.up();
    }
    fn mid(&mut self, i: usize, rel: Mods) {
        self.down_w(Button::Middle, Some(i), Spot::Content, PLAIN);
        self.wait(0.05);
        self.up_at(Point::default(), rel, false);
    }
    fn out(&mut self) -> Vec<Outcome> {
        std::mem::take(&mut self.f.out)
    }
    fn sel(&self) -> Vec<u64> {
        self.f
            .sel
            .selected_ids(&self.f.src)
            .into_iter()
            .map(EntryId::get)
            .collect()
    }
    fn select(&mut self, idxs: &[usize]) {
        self.f.sel.clear();
        for &i in idxs {
            self.f.sel.toggle(&self.f.src, i);
        }
    }
    fn arm(&mut self, i: usize) {
        self.select(&[i]);
        self.wait(1.0).click(i, Spot::Name, PLAIN);
        assert!(
            self.m.rename_pending()
                && self.out()
                    == [
                        Outcome::Reclicked { id: id(i as u64) },
                        Outcome::WakeAfter(Duration::from_secs_f64(IV))
                    ]
        );
    }
    fn settle(&mut self) {
        self.wait(IV + 0.01);
        self.m.tick(self.now, &mut self.f);
    }
}

#[test]
fn drag_routing_threshold_click_modes_and_slow_click_rename() {
    let (ctrl, shift, alt, alt_ctrl) = (
        m(true, false, false),
        m(false, true, false),
        m(false, false, true),
        m(true, false, true),
    );
    let mut r = Rig::dbl();
    r.select(&[5, 6]);
    r.down(3, Spot::Name, PLAIN);
    r.to(0.0, 30.0);
    assert!(r.sel() == [3] && r.out().iter().any(drag(&[3])));
    r.up();
    r.down(4, Spot::Gutter, PLAIN);
    r.to(30.0, 30.0);
    assert!(r.out().iter().any(is_marquee));
    r.up();
    r.select(&[2, 4]);
    r.down(4, Spot::Gutter, PLAIN);
    r.to(0.0, -30.0);
    let o = r.out();
    assert!(o.iter().any(drag(&[2, 4])) && !o.iter().any(is_marquee));
    r.up();

    // Ctrl/Shift gutter & content, Alt forces marquee on drag & toggles on release.
    r.select(&[3]);
    r.down(6, Spot::Gutter, ctrl);
    assert_eq!(r.sel(), [3]);
    r.up();
    assert_eq!(r.sel(), [3, 6]);
    r.wait(1.0).click(8, Spot::Gutter, shift);
    assert_eq!(r.sel(), [6, 7, 8]);
    r.select(&[3]);
    r.down(5, Spot::Content, ctrl);
    r.to(0.0, 30.0);
    r.up_at(Point::new(0.0, 30.0), ctrl, false);
    assert!(r.out().iter().any(drag(&[3, 5])) && r.sel() == [3, 5]);
    for (md, on_down) in [(alt, &[5][..]), (alt_ctrl, &[3])] {
        let mut r = Rig::dbl();
        r.click(3, Spot::Content, PLAIN);
        r.out();
        r.wait(1.0).down(5, Spot::Name, md);
        assert_eq!(r.sel(), on_down);
        r.to(0.0, 30.0);
        assert!(r.out().iter().any(is_marquee));
    }

    // Threshold, cancel, recycle, click modes (single/double/triple/live).
    let mut r = Rig::new(modes(ClickCount::One, ClickCount::One));
    r.down(4, Spot::Content, PLAIN);
    r.to(0.0, 12.0);
    r.to(0.0, 0.0);
    r.up();
    let o = r.out();
    assert!(o.iter().any(drag(&[4])) && !o.iter().any(|o| matches!(o, Outcome::Activate { .. })));
    r.wait(0.1).click(4, Spot::Content, PLAIN);
    assert_eq!(r.out(), [act(4, ActivateBy::Click)]);
    r.wait(1.0).down(4, Spot::Content, PLAIN);
    r.up_at(Point::default(), PLAIN, true);
    assert!(r.out().is_empty());
    r.wait(1.0).down(1, Spot::Content, PLAIN);
    r.f.src.sort_by(|a, b| b.id.cmp(&a.id));
    r.f.sel.sync(&r.f.src, SyncRule::default());
    r.up();
    assert!(r.out().is_empty());

    let mut r = Rig::dbl();
    for _ in 0..3 {
        r.click(4, Spot::Name, PLAIN);
        r.wait(0.1);
    }
    r.settle();
    assert_eq!(
        r.out(),
        [
            Outcome::Clicked { id: id(4) },
            act(4, ActivateBy::DoubleClick)
        ]
    );
    r.f.settings.modes.folders = ClickCount::One;
    r.wait(1.0).click(2, Spot::Content, PLAIN);
    assert_eq!(r.out(), [act(2, ActivateBy::Click)]);

    // Slow-click rename, double-click preemption, cancel paths, guards, already_open.
    let mut r = Rig::dbl();
    r.arm(4);
    r.wait(0.1);
    assert!(!r.m.tick(r.now, &mut r.f));
    r.settle();
    assert_eq!(r.out().last(), Some(&Outcome::BeginRename { id: id(4) }));
    r.arm(4);
    r.wait(0.1).click(4, Spot::Name, PLAIN);
    r.settle();
    assert_eq!(r.out(), [act(4, ActivateBy::DoubleClick)]);

    let cancels: [fn(&mut Rig); 4] = [
        |r| r.click(7, Spot::Gutter, PLAIN),
        |r| {
            r.down(4, Spot::Content, PLAIN);
            r.to(0.0, 30.0);
        },
        |r| r.m.interrupt(),
        |r| {
            r.f.sel.move_cursor(&r.f.src, 5, AnchorRule::Keep);
        },
    ];
    for cancel in cancels {
        let mut r = Rig::dbl();
        r.arm(4);
        r.wait(0.1);
        cancel(&mut r);
        r.settle();
        assert!(!r.out().contains(&Outcome::BeginRename { id: id(4) }));
    }
    for (sel, spot, md, allow) in [
        (&[4][..], Spot::Content, PLAIN, true),
        (&[4], Spot::Name, PLAIN, false),
        (&[4, 5], Spot::Name, PLAIN, true),
    ] {
        let mut r = Rig::new(PointerSettings::default().rename(allow));
        r.select(sel);
        r.wait(1.0).click(4, spot, md);
        assert!(!r.m.rename_pending());
    }
    let mut r = Rig::new(modes(ClickCount::Two, ClickCount::One));
    r.f.settings.already_open = Some(id(1));
    r.select(&[1]);
    r.wait(1.0).click(1, Spot::Name, PLAIN);
    r.settle();
    assert_eq!(r.out().last(), Some(&Outcome::BeginRename { id: id(1) }));
}

#[test]
fn empty_space_middle_secondary_and_chooser_settings() {
    let (ctrl, shift, alt, ctrl_shift) = (
        m(true, false, false),
        m(false, true, false),
        m(false, false, true),
        m(true, true, false),
    );
    let mut r = Rig::dbl();
    r.select(&[3, 4]);
    r.down_w(Button::Primary, None, Spot::Gutter, PLAIN);
    r.to(0.0, -40.0);
    let out = r.out();
    assert!(r.sel().is_empty() && out[0] == Outcome::BlankPress && out.iter().any(is_marquee));
    r.up();
    r.select(&[3, 4]);
    r.down_w(Button::Primary, None, Spot::Gutter, ctrl);
    r.up_at(Point::default(), ctrl, false);
    assert!(r.sel() == [3, 4] && r.out().is_empty());

    // Middle click folder tab/window, dedup, drag suppression, file reveal.
    r.select(&[5]);
    for _ in 0..3 {
        r.mid(1, PLAIN);
        r.wait(0.1);
    }
    assert!(
        r.sel() == [5]
            && r.out()
                == [Outcome::OpenInNew {
                    id: id(1),
                    window: false
                }]
    );
    r.wait(1.0).mid(2, shift);
    assert_eq!(
        r.out(),
        [Outcome::OpenInNew {
            id: id(2),
            window: true
        }]
    );
    r.wait(1.0).mid(6, PLAIN);
    assert!(r.sel() == [6] && r.out() == [Outcome::Reveal { id: id(6) }]);

    // Secondary presses & missing_anchor_stays.
    r.select(&[3, 4]);
    let anchor = r.f.sel.anchor();
    r.down_w(Button::Secondary, Some(6), Spot::Content, PLAIN);
    assert!(
        r.sel() == [6]
            && r.f.sel.anchor() == anchor
            && matches!(r.out()[..], [Outcome::ContextMenu { target: Some(t), .. }] if t == id(6))
    );
    let mut r = Rig::new(PointerSettings::default().missing_anchor_stays(true));
    r.down_w(Button::Secondary, Some(1), Spot::Content, PLAIN);
    r.wait(1.0).click(3, Spot::Content, shift);
    assert!(r.sel() == [3] && r.f.sel.anchor().is_none());

    // ctrl_shift Replace vs Add, multiple(false), drag_selected_rows(false).
    for (mode, want) in [
        (Extend::Replace, vec![3, 4, 5]),
        (Extend::Add, vec![3, 4, 5, 8]),
    ] {
        let mut r = Rig::new(PointerSettings {
            ctrl_shift: mode,
            ..PointerSettings::default()
        });
        r.select(&[8]);
        r.click(3, Spot::Content, ctrl);
        r.wait(1.0).click(5, Spot::Content, ctrl_shift);
        assert_eq!(r.sel(), want);
    }
    let mut r = Rig::new(PointerSettings::default().multiple(false));
    r.click(3, Spot::Name, PLAIN);
    for (idx, spot, md) in [(5, Spot::Name, ctrl), (8, Spot::Gutter, shift)] {
        r.wait(1.0).down(idx, spot, md);
        r.wait(0.05).up_at(Point::default(), md, false);
        assert_eq!(r.sel(), [idx as u64]);
    }
    r.wait(1.0)
        .down_w(Button::Primary, Some(4), Spot::Gutter, alt);
    r.to(30.0, 30.0);
    r.up_at(Point::new(30.0, 30.0), alt, false);
    assert!(!r.out().iter().any(is_marquee));
    r.wait(1.0).select(&[2]);
    r.down(7, Spot::Name, ctrl);
    r.to(0.0, 30.0);
    assert!(r.out().iter().any(drag(&[7])));

    let mut r = Rig::new(PointerSettings::default().drag_selected_rows(false));
    r.select(&[2, 4]);
    r.down(4, Spot::Gutter, PLAIN);
    r.to(0.0, -30.0);
    r.up_at(Point::new(0.0, -30.0), PLAIN, false);
    assert!(r.out().iter().any(is_marquee));
    r.wait(1.0).select(&[2, 4]);
    r.down(4, Spot::Content, PLAIN);
    r.to(0.0, -30.0);
    r.up_at(Point::new(0.0, -30.0), PLAIN, false);
    assert!(r.out().iter().any(drag(&[2, 4])));
}

#[test]
fn rapid_ctrl_click_toggle_off_never_activates() {
    let ctrl = m(true, false, false);
    for count in [ClickCount::Two, ClickCount::One] {
        for (index, spot) in [(1, Spot::Name), (4, Spot::Name), (4, Spot::Gutter)] {
            let mut r = Rig::new(modes(count, count));
            r.select(&[6]);
            r.wait(1.0).click(index, spot, ctrl);
            assert_eq!(r.sel(), [index as u64, 6]);
            assert!(r.out().is_empty());

            // Rapid toggle-off within double-click interval must deselect without activating.
            r.wait(0.1).click(index, spot, ctrl);
            assert_eq!(r.sel(), [6], "{count:?} {spot:?} on {index}");
            assert!(r.out().is_empty(), "{count:?} {spot:?} on {index}");
            assert!(!r.m.rename_pending());

            // A rapid third Ctrl+click re-selects without activating either.
            r.wait(0.1).click(index, spot, ctrl);
            r.settle();
            assert_eq!(r.sel(), [index as u64, 6]);
            assert!(r.out().is_empty());
        }
    }
}

#[test]
fn modifier_mismatch_resets_click_run() {
    let (ctrl, shift) = (m(true, false, false), m(false, true, false));

    // Plain click then rapid Ctrl+click deselects without activating.
    let mut r = Rig::dbl();
    r.click(4, Spot::Name, PLAIN);
    assert_eq!(r.out(), [Outcome::Clicked { id: id(4) }]);
    r.wait(0.1).click(4, Spot::Name, ctrl);
    assert!(r.sel().is_empty() && r.out().is_empty());

    // Plain click then rapid Shift+click starts a fresh click run instead of activating.
    let mut r = Rig::dbl();
    r.click(4, Spot::Name, PLAIN);
    r.out();
    r.wait(0.1).click(4, Spot::Name, shift);
    assert_eq!(r.sel(), [4]);
    assert!(r.out().is_empty());

    // Ctrl+click then rapid plain click collapses selection without double-click activating.
    let mut r = Rig::dbl();
    r.select(&[6]);
    r.wait(1.0).click(4, Spot::Name, ctrl);
    assert_eq!(r.sel(), [4, 6]);
    r.wait(0.1).click(4, Spot::Name, PLAIN);
    assert_eq!(r.sel(), [4]);
    assert_eq!(r.out(), [Outcome::Clicked { id: id(4) }]);
}

#[test]
fn intentional_modified_double_click_still_activates() {
    struct Case {
        settings: PointerSettings,
        initial: &'static [usize],
        index: usize,
        mods: Mods,
        expected: &'static [u64],
    }
    let case = |settings, initial, index, mods, expected| Case {
        settings,
        initial,
        index,
        mods,
        expected,
    };
    let (ctrl, shift, ctrl_shift) = (
        m(true, false, false),
        m(false, true, false),
        m(true, true, false),
    );
    let two = modes(ClickCount::Two, ClickCount::Two);
    let one = modes(ClickCount::One, ClickCount::One);
    let single = PointerSettings::default().multiple(false);
    let cases = [
        case(two, &[6], 1, shift, &[1, 2, 3, 4, 5, 6]),
        case(one, &[6], 4, shift, &[4, 5, 6]),
        case(two, &[6], 4, ctrl_shift, &[4, 5, 6]),
        case(two, &[6, 4], 4, ctrl, &[4, 6]),
        case(one, &[6, 1], 1, ctrl, &[1, 6]),
        case(single, &[6], 4, ctrl, &[4]),
    ];

    for c in cases {
        let mut r = Rig::new(c.settings);
        r.select(c.initial);
        r.wait(1.0).click(c.index, Spot::Name, c.mods);
        assert!(r.out().is_empty() && !r.m.rename_pending());

        r.wait(0.1).click(c.index, Spot::Name, c.mods);
        assert_eq!(r.sel(), c.expected);
        assert_eq!(r.out(), [act(c.index as u64, ActivateBy::DoubleClick)]);
        assert!(!r.m.rename_pending());

        r.wait(0.1).click(c.index, Spot::Name, c.mods);
        r.settle();
        assert!(r.out().is_empty());
    }
}

#[test]
fn dragged_second_modified_press_begins_drag_without_activating() {
    let (ctrl, shift) = (m(true, false, false), m(false, true, false));
    for mods in [ctrl, shift] {
        let mut r = Rig::dbl();
        r.select(&[6]);
        r.wait(1.0).click(4, Spot::Content, mods);
        assert!(r.out().is_empty());

        r.wait(0.1).down(4, Spot::Content, mods);
        r.to(0.0, 20.0);
        r.up_at(Point::new(0.0, 20.0), mods, false);
        let out = r.out();
        assert!(out.iter().any(|o| matches!(o, Outcome::BeginDrag { .. })));
        assert!(!out.iter().any(|o| matches!(o, Outcome::Activate { .. })));
        assert!(r.sel().contains(&4));
    }
}

#[test]
fn focus_clicks_move_the_cursor_without_replacing_or_collapsing_marks() {
    let mut r = Rig::new(PointerSettings::default().selection(PointerSelection::Focus));
    r.select(&[2, 4]);
    for i in [6, 2] {
        r.down(i, Spot::Name, PLAIN);
        let target = id(i as u64);
        assert_eq!(
            (r.f.sel.cursor(), r.f.sel.anchor()),
            (Some(target), Some(target))
        );
        assert_eq!(r.sel(), [2, 4]);
        r.up();
        assert_eq!(r.sel(), [2, 4]);
        assert_eq!(r.out(), [Outcome::Clicked { id: target }]);
    }

    r.down_w(Button::Secondary, Some(5), Spot::Content, PLAIN);
    assert_eq!(
        (r.f.sel.cursor(), r.f.sel.anchor()),
        (Some(id(5)), Some(id(2)))
    );
    assert!(
        matches!(r.out().as_slice(), [Outcome::ContextMenu { target: Some(t), .. }] if *t == id(5))
    );
    assert_eq!(r.sel(), [2, 4]);
    r.down_w(Button::Primary, None, Spot::Gutter, PLAIN);
    r.up();
    assert_eq!(r.out(), [Outcome::BlankPress]);
    assert_eq!(r.sel(), [2, 4]);
    r.mid(8, PLAIN);
    assert_eq!(r.out(), [Outcome::Reveal { id: id(8) }]);
    assert_eq!(r.sel(), [2, 4]);
    assert_eq!(r.f.sel.cursor(), Some(id(5)));
}

#[test]
fn focus_reclick_follows_the_cursor_and_never_arms_rename() {
    let mut r = Rig::new(PointerSettings::default().selection(PointerSelection::Focus));
    r.select(&[3]);
    for i in [3, 7] {
        if i == 7 {
            r.click(i, Spot::Name, PLAIN);
            assert_eq!(r.out(), [Outcome::Clicked { id: id(7) }]);
        }
        r.wait(1.0).click(i, Spot::Name, PLAIN);
        let id = id(i as u64);
        assert_eq!(
            r.out(),
            [Outcome::Reclicked { id }, Outcome::Clicked { id }]
        );
        assert!(!r.m.rename_pending());
        assert_eq!(r.sel(), [3]);
    }
}

#[test]
fn focus_drag_uses_the_pressed_entry_or_its_group_and_skips_removed_entries() {
    let mut r = Rig::new(PointerSettings::default().selection(PointerSelection::Focus));
    r.select(&[2, 4]);
    for (i, expected) in [(2, &[2, 4][..]), (6, &[6][..])] {
        r.down(i, Spot::Content, PLAIN);
        r.to(30.0, 0.0);
        r.up();
        assert!(r.out().iter().any(drag(expected)));
        assert_eq!(r.sel(), [2, 4]);
    }
    r.down(6, Spot::Content, PLAIN);
    r.f.src.retain(|entry| entry.id != id(6));
    r.f.sel.sync(&r.f.src, SyncRule::default());
    r.to(30.0, 0.0);
    assert!(r.out().is_empty());
    assert_eq!(r.sel(), [2, 4]);
}

#[test]
fn focus_modified_clicks_start_from_committed_marks_only() {
    let ctrl = m(true, false, false);
    let shift = m(false, true, false);
    let both = m(true, true, false);
    for (mods, i, want) in [
        (ctrl, 3, &[3][..]),
        (ctrl, 6, &[6][..]),
        (shift, 5, &[3, 4, 5][..]),
        (both, 5, &[4, 5][..]),
    ] {
        for spot in [Spot::Content, Spot::Gutter] {
            let mut r = Rig::new(PointerSettings::default().selection(PointerSelection::Focus));
            r.f.settings.ctrl_shift = Extend::Add;
            r.f.sel.auto_select(&r.f.src, 3);
            if mods == both {
                // The provisional entry is outside the range added from the restored anchor.
                let mut pos = r.f.sel.position(&r.f.src);
                pos.anchor = Some(id(4));
                r.f.sel.restore(&pos);
            }
            r.click(i, spot, mods);
            assert_eq!(r.sel(), want);
            assert!(!r.f.sel.is_provisional());
        }
    }
    let mut r = Rig::new(PointerSettings::default().selection(PointerSelection::Focus));
    r.f.sel.auto_select(&r.f.src, 3);
    r.down(3, Spot::Content, ctrl);
    r.to(30.0, 0.0);
    r.up();
    assert!(r.out().iter().any(drag(&[3])));
    assert_eq!(r.sel(), [3]);
    assert!(!r.f.sel.is_provisional());
}
