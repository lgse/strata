// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::{Chord, ChordKey, ChordMod, Key, KeyEvent, Mods};

use super::*;
use crate::collection::element::KeyInput;
use crate::collection::selection::{
    AnchorRule, BandDirection, BandMode, Changed, Position, Selection,
};
use crate::contract::{
    CollectionGeometry, Direction, EntryId, EntryKind, EntrySource, IndexRanges, ListEntry,
    ListSource, Point, Rect, UniformRows,
};

mod adapter;

const ROW: f32 = 20.0;

fn mods(shift: bool, ctrl: bool, alt: bool, logo: bool) -> Mods {
    Mods {
        shift,
        cmd: ctrl,
        alt,
        ctrl,
        logo,
    }
}

const SHIFT: Mods = Mods {
    shift: true,
    cmd: false,
    alt: false,
    ctrl: false,
    logo: false,
};
const CTRL: Mods = Mods {
    shift: false,
    cmd: true,
    alt: false,
    ctrl: true,
    logo: false,
};

#[derive(Clone, Copy)]
struct Grid {
    len: usize,
    cols: usize,
    rows: usize,
}

impl CollectionGeometry for Grid {
    fn rect_of(&self, i: usize) -> Rect {
        Rect::new(
            (i % self.cols) as f32 * 100.0,
            (i / self.cols) as f32 * 100.0,
            100.0,
            100.0,
        )
    }
    fn index_at(&self, p: Point) -> Option<usize> {
        if p.x < 0.0 || p.y < 0.0 {
            return None;
        }
        let (c, r) = ((p.x / 100.0) as usize, (p.y / 100.0) as usize);
        (c < self.cols && r * self.cols + c < self.len).then_some(r * self.cols + c)
    }
    fn range_in(&self, _: Rect) -> IndexRanges {
        IndexRanges::new()
    }
    fn neighbor(&self, i: usize, d: Direction) -> Option<usize> {
        if i >= self.len {
            return None;
        }
        match d {
            Direction::Up => i.checked_sub(self.cols),
            Direction::Down => (i + self.cols < self.len).then_some(i + self.cols),
            Direction::Left => (!i.is_multiple_of(self.cols)).then(|| i - 1),
            Direction::Right => (i % self.cols + 1 < self.cols && i + 1 < self.len).then(|| i + 1),
        }
    }
    fn page_step(&self) -> usize {
        self.rows.saturating_sub(1).max(1) * self.cols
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
    fn emit(&mut self, outcome: Outcome) {
        self.out.push(outcome);
    }
}

struct Rig {
    m: KeyMachine,
    f: Fake,
    handle: KeyHandle,
    now: f64,
}

fn source(names: &[&str]) -> ListSource {
    let entries = names
        .iter()
        .enumerate()
        .map(|(i, n)| ListEntry::new(EntryId::new(i as u64), *n, EntryKind::File, ""))
        .collect();
    ListSource::new(entries)
}

fn num_source(n: u64) -> ListSource {
    let entries = (0..n)
        .map(|i| ListEntry::new(EntryId::new(i), format!("e{i}"), EntryKind::File, ""))
        .collect();
    ListSource::new(entries)
}

impl Rig {
    fn new(src: ListSource, geo: Box<dyn CollectionGeometry>, settings: KeySettings) -> Self {
        let handle = KeyHandle::new();
        Self {
            m: KeyMachine::new(handle.clone()),
            f: Fake {
                src,
                geo,
                settings,
                sel: Selection::new(),
                out: Vec::new(),
            },
            handle,
            now: 0.0,
        }
    }
    fn list_with(n: u64, s: KeySettings) -> Self {
        let geo = UniformRows::new(n as usize, ROW, 400.0).viewport_height(ROW * 10.0);
        Self::new(num_source(n), Box::new(geo), s)
    }
    fn list(n: u64) -> Self {
        Self::list_with(n, KeySettings::default())
    }
    fn tenxer(n: u64) -> Self {
        Self::list_with(n, KeySettings::tenxer())
    }
    fn grid_with(n: u64, cols: usize, s: KeySettings) -> Self {
        Self::new(
            num_source(n),
            Box::new(Grid {
                len: n as usize,
                cols,
                rows: 4,
            }),
            s,
        )
    }
    fn grid(n: u64, cols: usize) -> Self {
        Self::grid_with(
            n,
            cols,
            KeySettings {
                wrap_rows: true,
                ..KeySettings::default()
            },
        )
    }
    fn page(&self) -> usize {
        self.f.geo.page_step()
    }
    fn press(&mut self, key: Key, mods: Mods) -> bool {
        let event = KeyEvent { key, mods };
        let mut input = KeyInput::new(&event);
        input.now = self.now;
        self.m.key(&input, &mut self.f)
    }
    fn key(&mut self, key: Key) -> bool {
        self.press(key, Mods::default())
    }
    fn shift(&mut self, key: Key) -> bool {
        self.press(key, SHIFT)
    }
    fn ctrl(&mut self, key: Key) -> bool {
        self.press(key, CTRL)
    }
    fn typed(&mut self, c: &str) -> bool {
        self.press(
            Key::Text(c.into()),
            mods(c.chars().any(char::is_uppercase), false, false, false),
        )
    }
    fn ctrl_letter(&mut self, c: char) -> bool {
        self.press(Key::Command(c), CTRL)
    }
    fn click(&mut self, i: usize) {
        self.f.sel.select_only(&self.f.src, i);
    }
    fn selected(&self) -> Vec<u64> {
        self.f
            .sel
            .selected_ids(&self.f.src)
            .into_iter()
            .map(EntryId::get)
            .collect()
    }
    fn cursor(&self) -> Option<usize> {
        self.f.sel.cursor_index(&self.f.src)
    }
    fn anchor(&self) -> Option<usize> {
        self.f.sel.anchor_index(&self.f.src)
    }
    fn take(&mut self) -> Vec<Outcome> {
        std::mem::take(&mut self.f.out)
    }
}

fn range(a: u64, b: u64) -> Vec<u64> {
    (a..=b).collect()
}

fn activated(out: &[Outcome]) -> Vec<u64> {
    out.iter()
        .filter_map(|o| match o {
            Outcome::Activate { id } => Some(id.get()),
            _ => None,
        })
        .collect()
}

fn columns_keys() -> KeySettings {
    KeySettings {
        reselects_in_place: true,
        select_all_to_last: true,
        left_leaves_without_cursor: true,
        ..KeySettings::default()
    }
}

#[test]
fn arrows_hjkl_grid_wrapping_edges_and_repeat() {
    let mut r = Rig::list(8);
    r.click(2);
    assert!(r.key(Key::Down));
    assert_eq!(r.selected(), [3]);
    assert_eq!(r.cursor(), Some(3));
    assert_eq!(r.anchor(), Some(3));
    assert_eq!(r.take(), [Outcome::Reveal(3)]);
    assert!(r.key(Key::Up) && r.key(Key::Up));
    assert_eq!(r.selected(), [1]);
    assert!(activated(&r.take()).is_empty());
    assert!(r.key(Key::Right) && r.take() == [Outcome::Edge(Direction::Right)]);
    assert!(r.key(Key::Left) && r.take() == [Outcome::Edge(Direction::Left)]);
    r.click(0);
    assert!(r.key(Key::Up) && r.take() == [Outcome::Edge(Direction::Up)]);
    assert!(Rig::list(0).key(Key::Up));

    // Grid 2D movement, row wrapping, and edges.
    let mut g = Rig::grid(10, 4);
    g.click(5);
    g.key(Key::Right);
    assert_eq!(g.cursor(), Some(6));
    g.key(Key::Down);
    assert_eq!(g.cursor(), Some(6));
    assert_eq!(g.take().last(), Some(&Outcome::Edge(Direction::Down)));
    g.key(Key::Up);
    assert_eq!(g.cursor(), Some(2));
    g.take();
    g.key(Key::Up);
    assert_eq!(g.take(), [Outcome::Edge(Direction::Up)]);
    g.click(4);
    g.key(Key::Left);
    assert_eq!(g.cursor(), Some(3));
    g.key(Key::Right);
    assert_eq!(g.cursor(), Some(4));
    for (at, k, dir) in [
        (0, Key::Left, Direction::Left),
        (9, Key::Right, Direction::Right),
    ] {
        g.click(at);
        g.take();
        assert!(g.key(k) && g.take() == [Outcome::Edge(dir)]);
    }

    // hjkl moves only when Letters::Arrows, passes when Pass; Shift+J never moves.
    let mut pass = Rig::list(6);
    pass.click(1);
    assert!(["h", "j", "k", "l"].iter().all(|c| !pass.typed(c)));
    assert!(pass.cursor() == Some(1) && pass.take().is_empty());

    let s = KeySettings {
        letters: Letters::Arrows,
        wrap_rows: true,
        ..KeySettings::default()
    };
    let mut ga = Rig::grid_with(12, 4, s.clone());
    ga.click(5);
    for (ch, expected) in [("l", 6), ("j", 10), ("h", 9), ("k", 5)] {
        assert!(ga.typed(ch) && ga.cursor() == Some(expected));
    }
    let mut la = Rig::list_with(6, s);
    la.click(1);
    assert!(!la.typed("J") && la.selected() == [1]);

    // Key repeat advances and suppresses duplicate Edge until a fresh press.
    let mut r = Rig::list(5);
    r.click(0);
    let ev = KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    };
    let mut rep = KeyInput::new(&ev);
    rep.repeat = true;
    for _ in 0..3 {
        assert!(r.m.key(&rep, &mut r.f));
    }
    assert_eq!(r.cursor(), Some(3));

    let mut r = Rig::list(4);
    r.click(2);
    let ev = KeyEvent {
        key: Key::Up,
        mods: Mods::default(),
    };
    let mut held = KeyInput::new(&ev);
    held.repeat = true;
    for _ in 0..5 {
        assert!(r.m.key(&held, &mut r.f));
    }
    assert_eq!(
        r.take()
            .into_iter()
            .filter(|o| matches!(o, Outcome::Edge(_)))
            .count(),
        1
    );
    r.key(Key::Up);
    assert_eq!(r.take(), [Outcome::Edge(Direction::Up)]);
}

#[test]
fn shift_ranges_escape_no_cursor_starts_and_marquee_handoff() {
    let mut r = Rig::list(60);
    let page = r.page() as u64;
    r.click(5);
    r.shift(Key::Down);
    r.shift(Key::Down);
    assert_eq!(r.selected(), range(5, 7));
    assert_eq!(r.cursor(), Some(7));
    assert_eq!(r.anchor(), Some(5));
    for _ in 0..3 {
        r.shift(Key::Up);
    }
    assert_eq!(r.selected(), range(4, 5));
    assert_eq!(r.take().last(), Some(&Outcome::Reveal(4)));

    r.click(5);
    r.shift(Key::PageDown);
    r.shift(Key::PageDown);
    assert_eq!(r.selected(), range(5, 5 + 2 * page));
    r.shift(Key::PageUp);
    assert_eq!(r.selected(), range(5, 5 + page));
    r.shift(Key::End);
    assert_eq!(r.selected(), range(5, 59));
    r.shift(Key::Home);
    assert_eq!(r.selected(), range(0, 5));
    assert_eq!(r.anchor(), Some(5));

    // Plain moves re-anchor; Escape clears keeping cursor; Enter activates; next Shift starts at cursor.
    let mut r = Rig::list_with(
        60,
        KeySettings {
            letters: Letters::Arrows,
            ..KeySettings::default()
        },
    );
    r.click(3);
    r.key(Key::PageDown);
    assert_eq!(r.anchor(), Some(3 + r.page()));
    r.key(Key::End);
    assert_eq!(r.anchor(), Some(59));
    r.key(Key::Home);
    r.typed("j");
    r.shift(Key::PageDown);
    assert_eq!(r.selected(), range(1, 1 + page));

    assert!(r.key(Key::Escape));
    assert!(r.selected().is_empty() && r.cursor() == Some(1 + r.page()));
    assert!(r.take().contains(&Outcome::Keyboard));
    assert!(!r.key(Key::Escape));
    assert!(r.key(Key::Enter) && activated(&r.take()) == [1 + page]);
    r.shift(Key::Down);
    assert_eq!(r.selected(), [1 + page]);
    r.shift(Key::Down);
    assert_eq!(r.selected(), [1 + page, 2 + page]);

    // No-cursor starts (plain and Shift) and empty Enter guard.
    for (shift, k, landed) in [
        (false, Key::Down, 0),
        (false, Key::Up, 4),
        (true, Key::Down, 0),
        (true, Key::Up, 4),
        (true, Key::Home, 0),
        (true, Key::End, 4),
        (true, Key::PageDown, 0),
        (true, Key::PageUp, 4),
    ] {
        let mut r = Rig::list(5);
        assert!(if shift { r.shift(k) } else { r.key(k) });
        assert_eq!(r.selected(), [landed as u64]);
        assert_eq!(r.cursor(), Some(landed));
        assert_eq!(r.anchor(), Some(landed));
    }
    let mut r = Rig::list(5);
    assert!(r.key(Key::Enter) && r.selected() == [0] && activated(&r.take()) == [0]);
    assert!(!Rig::list(0).key(Key::Enter));

    // Restored selection without cursor/anchor steps Shift+Down from 0; marquee handoff preserves direction.
    let mut r = Rig::list(6);
    r.f.sel.restore(&Position {
        cursor: None,
        cursor_index: None,
        anchor: None,
        selected: vec![r.f.src.id_at(3), r.f.src.id_at(4)],
        provisional: false,
        scroll: None,
    });
    r.shift(Key::Down);
    assert_eq!(r.selected(), [0, 1]);
    assert_eq!(r.cursor(), Some(1));

    for (dir, band, s1, e1, s2, e2) in [
        (
            BandDirection::Forward,
            2..5,
            Key::Down,
            vec![2, 3, 4, 5],
            Key::Up,
            vec![2, 3, 4],
        ),
        (
            BandDirection::Backward,
            4..6,
            Key::Up,
            vec![3, 4, 5],
            Key::Down,
            vec![4, 5],
        ),
    ] {
        let mut r = Rig::list(6);
        r.click(0);
        r.f.sel.begin_band(BandMode::Replace);
        r.f.sel.band(&r.f.src, &band.into());
        r.f.sel.end_band(&r.f.src, dir);
        r.shift(s1);
        assert_eq!(r.selected(), e1);
        r.shift(s2);
        assert_eq!(r.selected(), e2);
    }
}

#[test]
fn paging_jumps_ctrl_cursor_and_modifier_rules() {
    let mut r = Rig::list(50);
    let page = r.page();
    r.click(2);
    r.key(Key::PageDown);
    assert_eq!(r.cursor(), Some(2 + page));
    r.key(Key::PageUp);
    assert_eq!(r.cursor(), Some(2));
    let mut fresh = Rig::list(50);
    fresh.key(Key::PageDown);
    assert_eq!(fresh.cursor(), Some(0));

    let mut g = Rig::grid(60, 5);
    let gp = g.page();
    g.click(1);
    g.key(Key::PageDown);
    assert_eq!(g.cursor(), Some(1 + gp));

    let mut r = Rig::list(15);
    r.click(12);
    r.key(Key::PageDown);
    assert_eq!(r.cursor(), Some(14));
    assert_eq!(r.take(), [Outcome::Reveal(14)]);
    r.click(3);
    r.key(Key::PageUp);
    assert_eq!(r.cursor(), Some(0));

    // Ctrl+Up/Down jumps, extra modifier guards, Ctrl+A.
    let mut r = Rig::list(30);
    r.click(10);
    r.shift(Key::Down);
    assert!(r.ctrl(Key::Down) && r.selected() == [29]);
    assert!(r.ctrl(Key::Up) && r.selected() == [0]);
    r.click(10);
    for extra in [
        mods(false, true, true, false),
        mods(false, true, false, true),
    ] {
        assert!(!r.press(Key::Up, extra) && !r.press(Key::Down, extra));
    }
    assert!(r.press(Key::Up, mods(true, true, false, false)) && r.selected() == [9, 10]);

    r.click(2);
    r.take();
    assert!(r.ctrl_letter('a') && r.selected() == range(0, 29) && r.cursor() == Some(2));
    assert_eq!(r.take(), [Outcome::Keyboard]);

    // Ctrl+arrows move cursor without selecting & pass at edge; Ctrl+Space toggles.
    let mut r = Rig::list(5);
    r.click(2);
    assert!(!r.ctrl(Key::Left) && !r.ctrl(Key::Right) && r.take().is_empty());
    let mut g = Rig::grid(8, 4);
    g.click(0);
    assert!(!g.ctrl(Key::Left) && g.take().is_empty());
    assert!(
        g.ctrl(Key::Right) && g.selected() == [0] && g.cursor() == Some(1) && g.anchor() == Some(0)
    );
    assert!(
        g.press(Key::Text(" ".into()), CTRL) && g.selected() == [0, 1] && g.anchor() == Some(1)
    );
    assert!(g.press(Key::Text(" ".into()), CTRL) && g.selected() == [0]);

    // Modifier tolerance rules: Shift+Up/Down tolerate Ctrl/Alt/Super; Shift+Left/Right are strict; Page ignores Super; Escape ignores Shift.
    let mut r = Rig::list(60);
    r.click(2);
    assert!(r.press(Key::Down, mods(true, false, true, false)));
    assert!(r.press(Key::Down, mods(true, false, false, true)));
    assert!(r.press(Key::Down, mods(true, true, true, true)));
    assert_eq!(r.selected(), range(2, 5));
    r.take();
    assert!(!r.press(Key::Left, mods(true, true, false, false)));
    assert!(!r.shift(Key::Right) && !r.shift(Key::Left) && r.take().is_empty());
    assert!(
        r.press(Key::PageDown, mods(false, false, false, true)) && r.cursor() == Some(5 + r.page())
    );
    assert!(
        r.press(Key::PageDown, mods(true, false, false, true))
            && r.selected().len() == r.page() + 1
    );
    assert!(r.press(Key::Escape, SHIFT) && r.selected().is_empty());

    let mut empty = Rig::list(0);
    assert!(!empty.shift(Key::Left) && !empty.shift(Key::Right) && empty.shift(Key::Down));
    let mut g = Rig::grid(8, 4);
    g.click(1);
    assert!(g.shift(Key::Right) && g.selected() == [1, 2]);
}

#[test]
fn key_map_rebind_aliases_precedence_and_unbind() {
    let mut map = KeyMap::default_map();
    let chords = map.chords_for(Command::Select(Target::Step(Direction::Down)));
    assert!(chords.contains(&Chord::new(ChordKey::Down)));
    assert!(chords.contains(&Chord::new(ChordKey::Char('j'))));
    map.alias(
        Chord::new(ChordKey::Char('n')).with(ChordMod::Ctrl),
        ChordKey::Down,
    );
    map.unbind(Command::SelectAll);
    let mut r = Rig::list_with(
        5,
        KeySettings {
            map,
            ..KeySettings::default()
        },
    );
    r.click(1);
    assert!(r.ctrl_letter('n') && r.cursor() == Some(2));
    assert!(!r.ctrl_letter('a') && r.selected() == [2]);

    let mut map = KeyMap::default_map();
    map.bind(
        Chord::new(ChordKey::Escape).with(ChordMod::Shift),
        Command::SelectAll,
    );
    map.bind(
        Chord::new(ChordKey::Up)
            .with(ChordMod::Ctrl)
            .with(ChordMod::Shift),
        Command::Select(Target::First),
    );
    let super_pgdn = Chord::new(ChordKey::PageDown).with(ChordMod::Super);
    map.unbind_chord(super_pgdn);
    let mut r = Rig::list_with(
        40,
        KeySettings {
            map: map.clone(),
            ..KeySettings::default()
        },
    );
    r.click(4);
    assert!(r.press(Key::Escape, SHIFT) && r.selected() == range(0, 39));
    assert!(r.press(Key::Up, mods(true, true, false, false)) && r.selected() == [0]);
    let sup = mods(false, false, false, true);
    assert!(!r.press(Key::PageDown, sup) && r.key(Key::PageDown) && r.cursor() == Some(r.page()));
    map.bind(super_pgdn, Command::Select(Target::Last));
    let mut r = Rig::list_with(
        40,
        KeySettings {
            map,
            ..KeySettings::default()
        },
    );
    r.click(2);
    assert!(r.press(Key::PageDown, sup) && r.cursor() == Some(39));
}

#[test]
fn tenxer_navigation_selection_ranges_and_reset() {
    let mut t = Rig::tenxer(80);
    let (page, half) = (t.page(), (t.page() / 2).max(1));
    t.click(30);
    assert!(t.typed("j") && t.key(Key::Down) && t.cursor() == Some(32));
    assert!(t.typed("k") && t.key(Key::Up) && t.cursor() == Some(30));
    assert!(t.ctrl_letter('d') && t.cursor() == Some(30 + half));
    assert!(t.ctrl_letter('u') && t.cursor() == Some(30));
    assert!(t.ctrl_letter('f') && t.cursor() == Some(30 + page));
    assert!(t.ctrl_letter('b') && t.cursor() == Some(30));
    assert!(t.key(Key::End) && t.cursor() == Some(79));
    assert!(t.key(Key::Home) && t.cursor() == Some(0));
    assert!(t.typed("G") && t.cursor() == Some(79));
    assert!(
        t.ctrl(Key::Up) && t.cursor() == Some(0) && t.ctrl(Key::Down) && t.cursor() == Some(79)
    );
    assert_eq!(t.selected(), [30]);
    t.take();
    assert!(t.key(Key::Enter) && t.typed("o") && activated(&t.take()) == [79, 79]);
    t.typed("h");
    t.key(Key::Left);
    assert_eq!(
        t.take(),
        [
            Outcome::Edge(Direction::Left),
            Outcome::Edge(Direction::Left)
        ]
    );

    let mut t = Rig::tenxer(7);
    t.handle.run(Command::Cursor(Target::First));
    assert!(t.handle.pending() && t.m.tick(&mut t.f) && t.cursor() == Some(0));
    assert_eq!(t.take(), [Outcome::Reveal(0)]);
    assert!(!t.m.tick(&mut t.f));
    t.handle.run(Command::Cursor(Target::Last));
    t.m.reset();
    assert!(!t.handle.pending() && !t.m.tick(&mut t.f) && t.cursor() == Some(0));

    let mut gs = KeySettings::tenxer();
    gs.wrap_rows = true;
    let mut g = Rig::grid_with(12, 4, gs);
    g.click(5);
    assert!(g.typed("l") && g.typed("j") && g.cursor() == Some(10));
    assert!(g.key(Key::Left) && g.key(Key::Up) && g.cursor() == Some(5));

    // Space toggle/advance, Ctrl+R/A, v/V ranges, Space flip inside range, external clear, empty guards.
    let mut t = Rig::tenxer(10);
    t.f.sel.auto_select(&t.f.src, 0);
    assert!(
        t.typed(" ") && t.selected() == [0] && t.cursor() == Some(1) && !t.f.sel.is_provisional()
    );
    assert!(t.typed(" ") && t.selected() == [0, 1] && t.cursor() == Some(2));
    assert!(t.typed("k") && t.typed(" ") && t.selected() == [0] && t.cursor() == Some(2));
    assert!(t.typed("G") && t.typed(" ") && t.selected() == [0, 9] && t.cursor() == Some(9));
    t.click(1);
    assert!(t.ctrl_letter('r') && t.selected() == [0, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert!(t.ctrl_letter('a') && t.selected() == range(0, 9));
    assert!(t.ctrl_letter('r') && t.selected().is_empty());

    t.click(2);
    assert!(
        [Key::Up, Key::Down, Key::Left, Key::Right]
            .into_iter()
            .all(|k| t.shift(k))
    );
    assert_eq!(t.selected(), [2]);
    assert!(t.typed("v") && t.handle.range() == Some(RangeKind::Select));
    t.typed("j");
    t.typed("j");
    assert_eq!(t.selected(), [2, 3, 4]);
    t.typed(" ");
    assert!(t.selected() == [2, 3] && t.handle.range() == Some(RangeKind::Select));
    t.typed("j");
    assert_eq!(t.selected(), [2, 3, 5]);
    t.typed("v");
    assert!(t.handle.range().is_none() && t.typed("k") && t.selected() == [2, 3, 5]);
    assert!(t.typed("V") && t.handle.range() == Some(RangeKind::Unset));
    t.typed("k");
    assert!(t.handle.end_range() && t.typed("k") && t.selected() == [2, 5]);

    t.typed("v");
    t.click(6);
    t.typed("j");
    assert!(t.handle.range().is_none() && t.selected() == [6] && t.cursor() == Some(7));

    let mut no_cur = Rig::tenxer(5);
    no_cur.typed("v");
    assert_eq!(no_cur.take(), [Outcome::NothingToSelect]);
    assert!(no_cur.handle.range().is_none() && no_cur.cursor().is_none());

    let mut empty = Rig::tenxer(0);
    assert!(empty.typed(" ") && empty.typed("v") && empty.typed("V"));
    assert!(empty.ctrl_letter('a') && empty.ctrl_letter('r'));
    assert_eq!(empty.take(), vec![Outcome::NothingToSelect; 5]);
    assert!(empty.handle.range().is_none());
}

#[test]
fn type_ahead_prefix_repeat_space_and_timeout() {
    let ta = |names: &[&str]| {
        let s = KeySettings {
            letters: Letters::TypeAhead,
            type_ahead_timeout: Duration::from_secs(1),
            ..KeySettings::default()
        };
        let geo = UniformRows::new(names.len(), ROW, 400.0).viewport_height(ROW * 10.0);
        Rig::new(source(names), Box::new(geo), s)
    };

    let mut r = ta(&["alpha", "Beta", "bravo", "brown", "charlie"]);
    assert!(r.typed("b") && r.selected() == [1]);
    r.now = 0.3;
    assert!(r.typed("r") && r.selected() == [2]);
    r.now = 0.6;
    assert!(r.typed("o") && r.selected() == [3] && r.take().last() == Some(&Outcome::Reveal(3)));
    r.now = 2.0;
    assert!(r.typed("a") && r.selected() == [0]);
    r.now = 4.0;
    assert!(r.typed("z") && r.selected() == [0]);

    let mut r = ta(&["bat", "cat", "bee", "bird"]);
    for (t, expected) in [(0.0, 0), (0.2, 2), (0.4, 3), (0.6, 0)] {
        r.now = t;
        r.typed("b");
        assert_eq!(r.cursor(), Some(expected));
    }

    let mut r = ta(&["my notes", "myth", "my files"]);
    assert!(!r.typed(" "));
    for (t, ch) in [(0.0, "m"), (0.1, "y"), (0.2, " "), (0.3, "f")] {
        r.now = t;
        assert!(r.typed(ch));
    }
    assert_eq!(r.selected(), [2]);
    r.key(Key::Up);
    assert_eq!(r.cursor(), Some(1));
    assert!(!Rig::list(3).typed("e") && KeySettings::default().letters == Letters::Pass);
}

#[test]
fn columns_and_single_selection_settings() {
    for (at, extend, key, edge) in [(5, Key::Up, Key::Down, true), (5, Key::Up, Key::End, false)] {
        for reselects in [true, false] {
            let s = if reselects {
                columns_keys()
            } else {
                KeySettings::default()
            };
            let mut r = Rig::list_with(6, s);
            r.click(at);
            r.shift(extend.clone());
            let nb = r.cursor().unwrap();
            r.f.sel.move_cursor(&r.f.src, at, AnchorRule::Keep);
            r.take();
            assert!(r.key(key.clone()));
            let out = r.take();
            let mut both = vec![at as u64, nb as u64];
            both.sort_unstable();
            assert_eq!(r.cursor(), Some(at));
            assert_eq!(out.contains(&Outcome::Rested), reselects);
            assert_eq!(
                r.selected(),
                if reselects || !edge {
                    vec![at as u64]
                } else {
                    both
                }
            );
            assert_eq!(out.iter().any(|o| matches!(o, Outcome::Edge(_))), edge);
        }
    }
    for (leaves, s) in [(true, columns_keys()), (false, KeySettings::default())] {
        let mut r = Rig::list_with(4, s);
        assert!(r.key(Key::Left));
        assert_eq!(r.take().contains(&Outcome::Edge(Direction::Left)), leaves);
        assert_eq!(r.cursor(), if leaves { None } else { Some(3) });
        assert_eq!(r.selected().is_empty(), leaves);
    }
    let mut r = Rig::list_with(5, columns_keys());
    r.click(2);
    assert!(
        r.ctrl_letter('a')
            && r.selected() == range(0, 4)
            && r.cursor() == Some(4)
            && r.anchor() == Some(2)
    );
    assert_eq!(r.take(), [Outcome::Keyboard]);
    r.shift(Key::Up);
    assert_eq!(r.selected(), range(2, 3));
    let mut fresh = Rig::list_with(5, columns_keys());
    assert!(fresh.ctrl_letter('a') && fresh.cursor() == Some(4) && fresh.anchor() == Some(4));

    // Single-selection chooser refuses multi-select fills & ranges (default and 10xer).
    let mut r = Rig::list_with(8, KeySettings::default().multiple(false));
    r.click(2);
    assert!(r.shift(Key::Down) && r.shift(Key::Down) && r.selected() == [4]);
    r.shift(Key::End);
    r.take();
    assert!(
        !r.ctrl_letter('a')
            && !r.press(Key::Text(" ".into()), CTRL)
            && r.selected() == [7]
            && r.take().is_empty()
    );

    let mut t = Rig::list_with(6, KeySettings::tenxer().multiple(false));
    t.click(1);
    assert!(
        !t.typed(" ")
            && !t.ctrl_letter('r')
            && !t.ctrl_letter('a')
            && !t.typed("v")
            && !t.typed("V")
    );
    assert!(t.selected() == [1] && t.handle.range().is_none());
}
