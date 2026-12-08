// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::{Chord, ChordKey, ChordMod, Key, KeyEvent, Mods};

use super::*;
use crate::collection::element::KeyInput;
use crate::collection::selection::{AnchorRule, BandDirection, BandMode, Changed, Selection};
use crate::contract::{
    CollectionGeometry, Direction, EntryId, EntryKind, EntrySource, IndexRanges, ListEntry,
    ListSource, Point, Rect, UniformRows,
};

mod adapter;

const ROW: f32 = 20.0;
const SHIFT: Mods = mods(true, false, false, false);
const CTRL: Mods = mods(false, true, false, false);

const fn mods(shift: bool, ctrl: bool, alt: bool, logo: bool) -> Mods {
    Mods {
        shift,
        cmd: ctrl,
        alt,
        ctrl,
        logo,
    }
}

#[derive(Clone, Copy)]
struct Grid(usize, usize, usize);
impl CollectionGeometry for Grid {
    fn rect_of(&self, i: usize) -> Rect {
        Rect::new(
            (i % self.1) as f32 * 100.0,
            (i / self.1) as f32 * 100.0,
            100.0,
            100.0,
        )
    }
    fn index_at(&self, p: Point) -> Option<usize> {
        let (c, r) = ((p.x / 100.0) as usize, (p.y / 100.0) as usize);
        (p.x >= 0.0 && p.y >= 0.0 && c < self.1 && r * self.1 + c < self.0)
            .then_some(r * self.1 + c)
    }
    fn range_in(&self, _: Rect) -> IndexRanges {
        IndexRanges::new()
    }
    fn neighbor(&self, i: usize, d: Direction) -> Option<usize> {
        if i >= self.0 {
            return None;
        }
        match d {
            Direction::Up => i.checked_sub(self.1),
            Direction::Down => (i + self.1 < self.0).then_some(i + self.1),
            Direction::Left => (!i.is_multiple_of(self.1)).then(|| i - 1),
            Direction::Right => (i % self.1 + 1 < self.1 && i + 1 < self.0).then(|| i + 1),
        }
    }
    fn page_step(&self) -> usize {
        self.2.saturating_sub(1).max(1) * self.1
    }
}

struct Fake {
    src: ListSource,
    geo: Box<dyn CollectionGeometry>,
    settings: KeySettings,
    sel: Selection,
    out: Vec<Outcome>,
}
impl Surface for Fake {
    fn settings(&self) -> &KeySettings {
        &self.settings
    }
    fn source(&self) -> &dyn EntrySource {
        &self.src
    }
    fn geometry(&self) -> &dyn CollectionGeometry {
        &*self.geo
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
    m: KeyMachine,
    f: Fake,
    h: KeyHandle,
    now: f64,
}

fn source(names: &[&str]) -> ListSource {
    ListSource::new(
        names
            .iter()
            .enumerate()
            .map(|(i, n)| ListEntry::new(EntryId::new(i as u64), *n, EntryKind::File, ""))
            .collect(),
    )
}
fn num_src(n: u64) -> ListSource {
    ListSource::new(
        (0..n)
            .map(|i| ListEntry::new(EntryId::new(i), format!("e{i}"), EntryKind::File, ""))
            .collect(),
    )
}

impl Rig {
    fn new(src: ListSource, geo: Box<dyn CollectionGeometry>, settings: KeySettings) -> Self {
        let h = KeyHandle::new();
        Self {
            m: KeyMachine::new(h.clone()),
            f: Fake {
                src,
                geo,
                settings,
                sel: Selection::new(),
                out: Vec::new(),
            },
            h,
            now: 0.0,
        }
    }
    fn list_with(n: u64, s: KeySettings) -> Self {
        Self::new(
            num_src(n),
            Box::new(UniformRows::new(n as usize, ROW, 400.0).viewport_height(ROW * 10.0)),
            s,
        )
    }
    fn list(n: u64) -> Self {
        Self::list_with(n, KeySettings::default())
    }
    fn tx(n: u64) -> Self {
        Self::list_with(n, KeySettings::tenxer())
    }
    fn grid_with(n: u64, cols: usize, s: KeySettings) -> Self {
        Self::new(num_src(n), Box::new(Grid(n as usize, cols, 4)), s)
    }
    fn press(&mut self, key: Key, mods: Mods) -> bool {
        let ev = KeyEvent { key, mods };
        let mut i = KeyInput::new(&ev);
        i.now = self.now;
        self.m.key(&i, &mut self.f)
    }
    fn k(&mut self, k: Key) -> bool {
        self.press(k, Mods::default())
    }
    fn sh(&mut self, k: Key) -> bool {
        self.press(k, SHIFT)
    }
    fn ct(&mut self, k: Key) -> bool {
        self.press(k, CTRL)
    }
    fn ty(&mut self, c: &str) -> bool {
        self.press(
            Key::Text(c.into()),
            mods(c.chars().any(char::is_uppercase), false, false, false),
        )
    }
    fn cl(&mut self, c: char) -> bool {
        self.press(Key::Command(c), CTRL)
    }
    fn click(&mut self, i: usize) {
        self.f.sel.select_only(&self.f.src, i);
    }
    fn sel(&self) -> Vec<u64> {
        self.f
            .sel
            .selected_ids(&self.f.src)
            .into_iter()
            .map(EntryId::get)
            .collect()
    }
    fn cur(&self) -> Option<usize> {
        self.f.sel.cursor_index(&self.f.src)
    }
    fn anchor(&self) -> Option<usize> {
        self.f.sel.anchor_index(&self.f.src)
    }
    fn out(&mut self) -> Vec<Outcome> {
        std::mem::take(&mut self.f.out)
    }
}

#[test]
fn arrows_grid_repeat_shift_ranges_marquee_and_key_map() {
    let mut r = Rig::list(8);
    r.click(2);
    assert!(
        r.k(Key::Down)
            && r.sel() == [3]
            && r.out() == [Outcome::Reveal(3)]
            && r.k(Key::Right)
            && r.out() == [Outcome::Edge(Direction::Right)]
            && Rig::list(0).k(Key::Up)
    );

    // Grid 2D, wrap_rows, hjkl with Letters::Arrows, repeat edge dedup.
    let mut g = Rig::grid_with(
        10,
        4,
        KeySettings {
            letters: Letters::Arrows,
            wrap_rows: true,
            ..KeySettings::default()
        },
    );
    g.click(5);
    assert!(
        g.ty("l")
            && g.cur() == Some(6)
            && g.k(Key::Down)
            && g.out().last() == Some(&Outcome::Edge(Direction::Down))
    );
    g.click(4);
    assert!(g.ty("h") && g.cur() == Some(3) && g.k(Key::Right) && g.cur() == Some(4) && !g.ty("J"));

    let mut r = Rig::list(4);
    r.click(2);
    let ev = KeyEvent::from(Key::Up);
    let mut held = KeyInput::new(&ev);
    held.repeat = true;
    for _ in 0..5 {
        assert!(r.m.key(&held, &mut r.f));
    }
    assert!(
        r.cur() == Some(0)
            && r.out()
                .into_iter()
                .filter(|o| matches!(o, Outcome::Edge(_)))
                .count()
                == 1
            && r.k(Key::Up)
            && r.out() == [Outcome::Edge(Direction::Up)]
    );

    // Shift ranges, Escape keeps cursor + Enter activates, marquee handoff, Ctrl+Space toggle.
    let mut r = Rig::list(60);
    let pg = r.f.geo.page_step() as u64;
    r.click(5);
    r.sh(Key::Down);
    r.sh(Key::PageDown);
    assert!(r.sel() == (5..=6 + pg).collect::<Vec<_>>() && r.anchor() == Some(5));
    r.sh(Key::Home);
    assert!(
        r.sel() == [0, 1, 2, 3, 4, 5]
            && r.k(Key::Escape)
            && r.sel().is_empty()
            && r.cur() == Some(0)
            && !r.k(Key::Escape)
    );
    r.out();
    assert!(r.k(Key::Enter) && matches!(&r.out()[..], [Outcome::Activate { id }] if id.get() == 0));

    for (dir, band, s1, e1) in [
        (BandDirection::Forward, 2..5, Key::Down, vec![2, 3, 4, 5]),
        (BandDirection::Backward, 4..6, Key::Up, vec![3, 4, 5]),
    ] {
        let mut r = Rig::list(6);
        r.click(0);
        r.f.sel.begin_band(BandMode::Replace);
        r.f.sel.band(&r.f.src, &band.into());
        r.f.sel.end_band(&r.f.src, dir);
        assert!(r.sh(s1) && r.sel() == e1);
    }

    let mut g = Rig::grid_with(8, 4, KeySettings::default());
    g.click(0);
    assert!(
        g.ct(Key::Right)
            && g.sel() == [0]
            && g.cur() == Some(1)
            && g.press(Key::Text(" ".into()), CTRL)
            && g.sel() == [0, 1]
            && g.press(Key::Text(" ".into()), CTRL)
            && g.sel() == [0]
    );

    // KeyMap alias, unbind, rebind.
    let mut map = KeyMap::default_map();
    map.alias(
        Chord::new(ChordKey::Char('n')).with(ChordMod::Ctrl),
        ChordKey::Down,
    );
    map.unbind(Command::SelectAll);
    map.bind(
        Chord::new(ChordKey::Escape).with(ChordMod::Shift),
        Command::SelectAll,
    );
    let mut r = Rig::list_with(
        40,
        KeySettings {
            map,
            ..KeySettings::default()
        },
    );
    r.click(1);
    assert!(
        r.cl('n')
            && r.cur() == Some(2)
            && !r.cl('a')
            && r.press(Key::Escape, SHIFT)
            && r.sel().len() == 40
    );
}

#[test]
fn tenxer_type_ahead_columns_and_single_selection() {
    let mut t = Rig::tx(80);
    let half = (t.f.geo.page_step() / 2).max(1);
    t.click(30);
    assert!(
        t.ty("j")
            && t.cur() == Some(31)
            && t.cl('d')
            && t.cur() == Some(31 + half)
            && t.cl('u')
            && t.cur() == Some(31)
            && t.ty("G")
            && t.cur() == Some(79)
            && t.sel() == [30]
    );
    t.h.run(Command::Cursor(Target::First));
    assert!(t.h.pending() && t.m.tick(&mut t.f) && t.cur() == Some(0));
    t.h.run(Command::Cursor(Target::Last));
    t.m.reset();
    assert!(!t.h.pending() && !t.m.tick(&mut t.f));

    // Space advance, Ctrl+R invert, v/V ranges, Space flip inside range.
    let mut t = Rig::tx(10);
    t.f.sel.auto_select(&t.f.src, 0);
    assert!(t.ty(" ") && t.sel() == [0] && t.cur() == Some(1) && !t.f.sel.is_provisional());
    assert!(t.ty(" ") && t.sel() == [0, 1] && t.cl('r') && t.sel().len() == 8);
    t.click(2);
    assert!(
        t.ty("v")
            && t.h.range() == Some(RangeKind::Select)
            && t.ty("j")
            && t.ty("j")
            && t.sel() == [2, 3, 4]
    );
    assert!(t.ty(" ") && t.sel() == [2, 3] && t.ty("j") && t.sel() == [2, 3, 5]);
    assert!(
        t.ty("v")
            && t.h.range().is_none()
            && t.ty("k")
            && t.ty("V")
            && t.ty("k")
            && t.h.end_range()
            && t.sel() == [2, 5]
    );

    // Type-ahead: prefix, timeout, repeat cycle, embedded space.
    let ta = |names: &[&str]| {
        Rig::new(
            source(names),
            Box::new(UniformRows::new(names.len(), ROW, 400.0).viewport_height(ROW * 10.0)),
            KeySettings {
                letters: Letters::TypeAhead,
                type_ahead_timeout: Duration::from_secs(1),
                ..KeySettings::default()
            },
        )
    };
    let mut r = ta(&["alpha", "Beta", "bravo", "brown"]);
    for (t, ch, want) in [(0.0, "b", 1), (0.3, "r", 2), (0.6, "o", 3), (2.0, "a", 0)] {
        r.now = t;
        assert!(r.ty(ch) && r.sel() == [want]);
    }
    let mut r = ta(&["bat", "cat", "bee", "bird"]);
    for (t, want) in [(0.0, 0), (0.2, 2), (0.4, 3), (0.6, 0)] {
        r.now = t;
        r.ty("b");
        assert_eq!(r.cur(), Some(want));
    }
    let mut r = ta(&["my notes", "my files"]);
    assert!(!r.ty(" "));
    for (t, ch) in [(0.0, "m"), (0.1, "y"), (0.2, " "), (0.3, "f")] {
        r.now = t;
        assert!(r.ty(ch));
    }
    assert_eq!(r.sel(), [1]);
    let mut r = ta(&["alpha", "İzmir", "kapalı"]);
    assert!(r.ty("i") && r.sel() == [1]);
    r.now = 2.0;
    for ch in ["K", "A", "P", "A", "L", "I"] {
        assert!(r.ty(ch));
    }
    assert_eq!(r.sel(), [2]);

    // Columns & single-selection settings.
    let col_keys = KeySettings {
        reselects_in_place: true,
        select_all_to_last: true,
        left_leaves_without_cursor: true,
        ..KeySettings::default()
    };
    let mut r = Rig::list_with(6, col_keys.clone());
    r.click(5);
    r.sh(Key::Up);
    r.f.sel.move_cursor(&r.f.src, 5, AnchorRule::Keep);
    r.out();
    assert!(r.k(Key::Down) && r.out().contains(&Outcome::Rested) && r.sel() == [5]);
    r.click(2);
    assert!(
        r.cl('a')
            && r.cur() == Some(5)
            && r.anchor() == Some(2)
            && r.sh(Key::Up)
            && r.sel() == [2, 3, 4]
    );

    let mut r = Rig::list_with(8, KeySettings::default().multiple(false));
    r.click(2);
    assert!(
        r.sh(Key::Down)
            && r.sh(Key::Down)
            && r.sel() == [4]
            && !r.cl('a')
            && !r.press(Key::Text(" ".into()), CTRL)
    );
    let mut t = Rig::list_with(6, KeySettings::tenxer().multiple(false));
    t.click(1);
    assert!(!t.ty(" ") && !t.cl('r') && !t.cl('a') && !t.ty("v") && !t.ty("V") && t.sel() == [1]);
}
