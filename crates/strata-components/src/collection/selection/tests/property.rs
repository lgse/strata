// SPDX-License-Identifier: MIT

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use super::*;

const SEEDS: Range<u64> = 0..256;
const STEPS: usize = 200;
const MAX_LEN: usize = 48;

fn seeds() -> Range<u64> {
    let Ok(t) = std::env::var("STRATA_PROPTEST_SEEDS") else {
        return SEEDS;
    };
    let p = |s: &str| s.trim().parse::<u64>().expect("bad STRATA_PROPTEST_SEEDS");
    t.split_once("..")
        .map_or_else(|| 0..p(&t), |(a, b)| p(a)..p(b))
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.next() % 100 < pct
    }
    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Gesture {
    #[default]
    None,
    Extend(Extend),
    Band(BandMode),
}

#[derive(Clone, Debug)]
struct Removal {
    cursor: EntryId,
    before: Vec<EntryId>,
    gone: BTreeSet<EntryId>,
}

#[derive(Clone, Debug, Default)]
struct Model {
    sel: BTreeSet<EntryId>,
    cursor: Option<EntryId>,
    seen_at: Option<usize>,
    anchor: Option<EntryId>,
    provisional: bool,
    gesture: Gesture,
    base: BTreeSet<EntryId>,
    covered: BTreeSet<EntryId>,
    flipped: BTreeSet<EntryId>,
    removal: Option<Removal>,
}

fn listed(s: &ListSource) -> impl Iterator<Item = EntryId> + '_ {
    (0..s.len()).map(|i| s.id_at(i))
}

impl Model {
    fn apply_gesture(&mut self) {
        let (b, c) = (&self.base, &self.covered);
        let r: BTreeSet<EntryId> = match self.gesture {
            Gesture::None => return,
            Gesture::Extend(Extend::Replace | Extend::Add)
            | Gesture::Band(BandMode::Replace | BandMode::Add) => b.union(c).copied().collect(),
            Gesture::Extend(Extend::Remove) => b.difference(c).copied().collect(),
            Gesture::Band(BandMode::Toggle) => b.symmetric_difference(c).copied().collect(),
        };
        self.sel = r.symmetric_difference(&self.flipped).copied().collect();
    }

    fn place(&mut self, s: &ListSource, i: usize) {
        (self.cursor, self.seen_at, self.removal) = (Some(s.id_at(i)), Some(i), None);
    }

    fn pick(&mut self, s: &ListSource, i: usize, provisional: bool) {
        let id = s.id_at(i);
        (self.gesture, self.provisional, self.anchor) = (Gesture::None, provisional, Some(id));
        self.sel = BTreeSet::from([id]);
        self.place(s, i);
    }

    fn toggle(&mut self, s: &ListSource, i: usize) {
        let id = s.id_at(i);
        (self.gesture, self.provisional, self.anchor) = (Gesture::None, false, Some(id));
        if !self.sel.remove(&id) {
            self.sel.insert(id);
        }
        self.place(s, i);
    }

    fn extend(&mut self, s: &ListSource, i: usize, mode: Extend) {
        let id = s.id_at(i);
        let a = self.anchor.and_then(|a| s.index_of(a)).unwrap_or_else(|| {
            self.anchor = Some(id);
            i
        });
        if mode == Extend::Replace {
            self.base.clear();
            self.flipped.clear();
        } else if self.gesture != Gesture::Extend(mode) {
            self.base = self.sel.clone();
            self.flipped.clear();
        }
        self.gesture = Gesture::Extend(mode);
        self.covered = (a.min(i)..=a.max(i)).map(|j| s.id_at(j)).collect();
        self.apply_gesture();
        self.provisional = false;
        self.place(s, i);
    }

    fn toggle_in_run(&mut self, s: &ListSource, i: usize) {
        if !matches!(self.gesture, Gesture::Extend(Extend::Add | Extend::Remove)) {
            return self.toggle(s, i);
        }
        let id = s.id_at(i);
        if !self.flipped.remove(&id) {
            self.flipped.insert(id);
        }
        self.apply_gesture();
    }

    fn move_cursor(&mut self, s: &ListSource, i: usize, rule: AnchorRule) {
        let id = s.id_at(i);
        self.gesture = Gesture::None;
        if self.provisional && self.cursor != Some(id) {
            self.provisional = false;
            self.sel.clear();
        }
        self.place(s, i);
        if rule == AnchorRule::Move {
            self.anchor = Some(id);
        }
    }

    fn select_all(&mut self, s: &ListSource) {
        if s.is_empty() {
            return;
        }
        (self.gesture, self.provisional) = (Gesture::None, false);
        self.sel = listed(s).collect();
        if self.cursor.is_none() {
            self.place(s, 0);
        }
        self.anchor = self.anchor.or(self.cursor);
    }

    fn invert(&mut self, s: &ListSource) {
        self.gesture = Gesture::None;
        if std::mem::take(&mut self.provisional) {
            self.sel.clear();
        }
        self.sel = listed(s).filter(|id| !self.sel.contains(id)).collect();
    }

    fn clear(&mut self) {
        (self.gesture, self.provisional) = (Gesture::None, false);
        self.sel.clear();
    }

    fn begin_band(&mut self, mode: BandMode) {
        if mode == BandMode::Replace {
            self.sel.clear();
        }
        self.base = self.sel.clone();
        self.covered.clear();
        self.flipped.clear();
        (self.gesture, self.provisional) = (Gesture::Band(mode), false);
    }

    fn band(&mut self, s: &ListSource, crossed: &[Range<usize>]) {
        if matches!(self.gesture, Gesture::Band(_)) {
            self.covered = crossed
                .iter()
                .flat_map(Clone::clone)
                .map(|i| s.id_at(i))
                .collect();
            self.apply_gesture();
        }
    }

    fn end_band(&mut self, s: &ListSource, dir: BandDirection) {
        if !matches!(self.gesture, Gesture::Band(_)) {
            return;
        }
        let covered = std::mem::take(&mut self.covered);
        self.gesture = Gesture::None;
        if covered.is_empty() {
            return;
        }
        let bounds = |ids: &BTreeSet<EntryId>, filter: bool| -> Option<(usize, usize)> {
            ids.iter()
                .filter(|id| !filter || self.sel.contains(id))
                .filter_map(|&id| s.index_of(id))
                .fold(None, |a, i| {
                    Some(a.map_or((i, i), |(lo, hi)| (lo.min(i), hi.max(i))))
                })
        };
        if let Some((first, last)) = bounds(&covered, true).or_else(|| bounds(&self.sel, false)) {
            let (a, c) = if dir == BandDirection::Forward {
                (first, last)
            } else {
                (last, first)
            };
            self.place(s, c);
            self.anchor = Some(s.id_at(a));
        }
    }

    fn cancel_band(&mut self) {
        if matches!(self.gesture, Gesture::Band(_)) {
            self.gesture = Gesture::None;
            self.sel = self.base.clone();
        }
    }

    fn before_removal(&mut self, before: &ListSource, gone: BTreeSet<EntryId>) {
        self.removal = self
            .cursor
            .filter(|c| gone.contains(c) && before.index_of(*c).is_some())
            .map(|cursor| Removal {
                cursor,
                before: listed(before).collect(),
                gone,
            });
    }

    fn neighbour(&self, s: &ListSource, cursor: EntryId, rem: Option<&Removal>) -> Option<usize> {
        if let Some(r) = rem.filter(|r| r.cursor == cursor)
            && let Some(at) = r.before.iter().position(|&id| id == cursor)
        {
            let keep = |id: &&EntryId| !r.gone.contains(id);
            return r.before[at + 1..]
                .iter()
                .find(keep)
                .or_else(|| r.before[..at].iter().rev().find(keep))
                .and_then(|&id| s.index_of(id));
        }
        let old = self.seen_at.unwrap_or(0);
        (old..s.len()).next().or_else(|| (0..s.len()).next_back())
    }

    fn sync(&mut self, s: &ListSource, rule: SyncRule) {
        if rule.listing == Listing::Loading {
            if let Some(i) = self.cursor.and_then(|c| s.index_of(c)) {
                self.seen_at = Some(i);
            }
            return;
        }
        let removal = self.removal.take();
        for set in [
            &mut self.sel,
            &mut self.base,
            &mut self.covered,
            &mut self.flipped,
        ] {
            set.retain(|id| s.index_of(*id).is_some());
        }
        match self.cursor {
            Some(c) => match s.index_of(c) {
                Some(i) => self.seen_at = Some(i),
                None => {
                    self.provisional = false;
                    let to = match rule.cursor_gone {
                        CursorGone::Clear => None,
                        _ => self.neighbour(s, c, removal.as_ref()),
                    };
                    if let Some(i) = to {
                        let id = s.id_at(i);
                        (self.cursor, self.seen_at) = (Some(id), Some(i));
                        if rule.cursor_gone == CursorGone::NeighborSelected {
                            if self.gesture == Gesture::None {
                                self.sel.insert(id);
                            } else {
                                self.base.insert(id);
                                self.apply_gesture();
                            }
                        }
                    } else {
                        (self.cursor, self.seen_at) = (None, None);
                    }
                }
            },
            None => self.seen_at = None,
        }
        if self.cursor.is_none() {
            self.anchor = None;
        } else if self.anchor.is_some_and(|a| s.index_of(a).is_none()) {
            self.anchor = self.cursor;
        }
    }

    fn relocate(&mut self, from: EntryId, to: EntryId) {
        for set in [
            &mut self.sel,
            &mut self.base,
            &mut self.covered,
            &mut self.flipped,
        ] {
            if set.remove(&from) {
                set.insert(to);
            }
        }
        for held in [&mut self.cursor, &mut self.anchor] {
            if *held == Some(from) {
                *held = Some(to);
            }
        }
        if let Some(r) = &mut self.removal {
            for id in r.before.iter_mut().chain([&mut r.cursor]) {
                if *id == from {
                    *id = to;
                }
            }
            if r.gone.remove(&from) {
                r.gone.insert(to);
            }
        }
    }

    fn restore(&mut self, p: &Position) {
        (self.gesture, self.removal) = (Gesture::None, None);
        self.sel = p.selected.iter().copied().collect();
        self.provisional =
            p.provisional && self.sel.len() == 1 && p.cursor.is_some_and(|c| self.sel.contains(&c));
        self.cursor = p.cursor;
        self.seen_at = p.cursor.and(p.cursor_index);
        self.anchor = p.anchor.filter(|_| p.cursor.is_some());
    }

    fn selected_in_order(&self, s: &ListSource) -> Vec<EntryId> {
        listed(s).filter(|id| self.sel.contains(id)).collect()
    }

    fn targets(&self, s: &ListSource) -> Targets {
        let filled = self.selected_in_order(s);
        if !self.provisional && !filled.is_empty() {
            return Targets::Filled(filled);
        }
        self.cursor
            .filter(|&c| s.index_of(c).is_some())
            .map_or(Targets::Nothing, Targets::Cursor)
    }

    fn position(&self, s: &ListSource) -> Position {
        Position {
            cursor: self.cursor,
            cursor_index: self.cursor.and_then(|c| s.index_of(c)).or(self.seen_at),
            anchor: self.anchor,
            selected: self.selected_in_order(s),
            provisional: self.provisional,
            scroll: None,
        }
    }
}

const COV_NAMES: [&str; 9] = [
    "extend_runs_over_base",
    "flips_inside_run",
    "extend_steps_over_flip",
    "band_moves_over_base",
    "changes_mid_gesture",
    "neighbours_into_gesture",
    "deletes_past_old_index",
    "deletes_through_loading",
    "unfinished_deletes_then_reload",
];

struct Run<'a> {
    seed: u64,
    rng: Rng,
    s: ListSource,
    sel: Selection,
    model: Model,
    next_id: u64,
    saved: Vec<Position>,
    complete: bool,
    cov: &'a mut [usize; 9],
}

impl<'a> Run<'a> {
    fn new(seed: u64, cov: &'a mut [usize; 9]) -> Self {
        let mut rng = Rng(seed);
        let n = rng.below(25) as u64;
        Self {
            seed,
            rng,
            s: ListSource::new((0..n).map(entry).collect()),
            sel: Selection::new(),
            model: Model::default(),
            next_id: n,
            saved: Vec::new(),
            complete: true,
            cov,
        }
    }

    fn fresh_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id + 1_000
    }

    fn op(&mut self, f: impl FnOnce(&mut Selection, &mut Model, &ListSource) -> Changed) {
        let before = self.model.clone();
        let rev = self.sel.revision();
        let changed = f(&mut self.sel, &mut self.model, &self.s);
        let expected = Changed {
            selection: before.sel != self.model.sel || before.provisional != self.model.provisional,
            cursor: before.cursor != self.model.cursor,
            anchor: before.anchor != self.model.anchor,
        };
        assert_eq!(changed, expected, "seed={}", self.seed);
        assert_eq!(
            self.sel.revision() != rev,
            changed.any(),
            "seed={}",
            self.seed
        );
        self.check();
    }

    fn check(&self) {
        let (s, sel, m, seed) = (&self.s, &self.sel, &self.model, self.seed);
        for i in 0..s.len() {
            assert_eq!(
                sel.is_selected_at(s, i),
                m.sel.contains(&s.id_at(i)),
                "seed={seed}"
            );
        }
        assert!(
            m.sel.iter().all(|&id| sel.contains(s, id))
                && sel.len() == m.sel.len()
                && sel.cursor() == m.cursor
                && sel.anchor() == m.anchor
                && sel.is_provisional() == m.provisional
                && sel.is_banding() == matches!(m.gesture, Gesture::Band(_))
                && sel.selected_ids(s) == m.selected_in_order(s)
                && sel.targets(s) == m.targets(s),
            "seed={seed}"
        );
        if !self.complete {
            return;
        }
        let ok = |id: EntryId| s.index_of(id).is_some();
        assert!(
            sel.cursor().is_none_or(ok)
                && sel.anchor().is_none_or(ok)
                && (sel.anchor().is_none() || sel.cursor().is_some())
                && m.sel.iter().all(|&id| ok(id)),
            "seed={seed}"
        );
        if sel.is_provisional() {
            assert_eq!(
                m.sel.iter().copied().collect::<Vec<_>>(),
                Vec::from_iter(m.cursor)
            );
        }
    }

    fn index(&mut self) -> Option<usize> {
        (!self.s.is_empty()).then(|| self.rng.below(self.s.len()))
    }

    fn extend(&mut self, mode: Extend) {
        let Some(i) = self.index() else { return };
        if mode != Extend::Replace
            && self.model.gesture == Gesture::Extend(mode)
            && !self.model.base.is_empty()
        {
            self.cov[0] += 1;
        }
        if self.model.gesture == Gesture::Extend(mode) && !self.model.flipped.is_empty() {
            self.cov[2] += 1;
        }
        self.op(|sel, m, s| {
            m.extend(s, i, mode);
            sel.extend_to(s, i, mode)
        });
    }

    fn toggle_in_run(&mut self) {
        let here = self.model.cursor.and_then(|c| self.s.index_of(c));
        let Some(i) = here
            .filter(|_| self.rng.chance(70))
            .or_else(|| self.index())
        else {
            return;
        };
        if matches!(
            self.model.gesture,
            Gesture::Extend(Extend::Add | Extend::Remove)
        ) {
            self.cov[1] += 1;
        }
        self.op(|sel, m, s| {
            m.toggle_in_run(s, i);
            sel.toggle_in_run(s, i)
        });
    }

    fn band_move(&mut self) {
        if matches!(self.model.gesture, Gesture::Band(_)) && !self.model.base.is_empty() {
            self.cov[3] += 1;
        }
        let (n, mut crossed, mut set, mut at) = (self.s.len(), Vec::new(), IndexRanges::new(), 0);
        while at < n && crossed.len() < 3 {
            let start = at + self.rng.below(n - at + 1);
            if start >= n {
                break;
            }
            let end = start + 1 + self.rng.below(n - start);
            crossed.push(start..end);
            set.push(start..end);
            at = end + 1;
        }
        self.op(|sel, m, s| {
            m.band(s, &crossed);
            sel.band(s, &set)
        });
    }

    fn random_op(&mut self) {
        match self.model.gesture {
            Gesture::Band(_) if self.rng.chance(70) => return self.band_move(),
            Gesture::Extend(_) if self.rng.chance(10) => return self.toggle_in_run(),
            Gesture::Extend(mode) if self.rng.chance(60) => return self.extend(mode),
            _ => {}
        }
        match self.rng.below(16) {
            0..=2 => {
                let prov = self.rng.chance(33);
                if let Some(i) = self.index() {
                    self.op(|sel, m, s| {
                        m.pick(s, i, prov);
                        if prov {
                            sel.auto_select(s, i)
                        } else {
                            sel.select_only(s, i)
                        }
                    });
                }
            }
            3 | 4 => {
                if let Some(i) = self.index() {
                    self.op(|sel, m, s| {
                        m.toggle(s, i);
                        sel.toggle(s, i)
                    });
                }
            }
            5..=7 => {
                let mode = self
                    .rng
                    .pick(&[Extend::Replace, Extend::Add, Extend::Remove]);
                self.extend(mode);
            }
            8 => {
                if let Some(i) = self.index() {
                    let rule = self.rng.pick(&[AnchorRule::Keep, AnchorRule::Move]);
                    self.op(|sel, m, s| {
                        m.move_cursor(s, i, rule);
                        sel.move_cursor(s, i, rule)
                    });
                }
            }
            9 => self.op(|sel, m, s| {
                m.select_all(s);
                sel.select_all(s)
            }),
            10 => self.op(|sel, m, s| {
                m.invert(s);
                sel.invert(s)
            }),
            11 if self.rng.chance(50) => self.op(|sel, m, _| {
                m.clear();
                sel.clear()
            }),
            11 => self.op(|sel, m, _| {
                if m.provisional {
                    m.clear();
                }
                sel.discard_provisional()
            }),
            12 | 13 => match self.rng.below(4) {
                0 => {
                    let dir = self
                        .rng
                        .pick(&[BandDirection::Forward, BandDirection::Backward]);
                    self.op(|sel, m, s| {
                        m.end_band(s, dir);
                        sel.end_band(s, dir)
                    });
                }
                1 => self.op(|sel, m, _| {
                    m.cancel_band();
                    sel.cancel_band()
                }),
                2 => self.band_move(),
                _ => {
                    let mode = self
                        .rng
                        .pick(&[BandMode::Replace, BandMode::Toggle, BandMode::Add]);
                    self.op(|sel, m, _| {
                        m.begin_band(mode);
                        sel.begin_band(mode)
                    });
                }
            },
            14 => {
                let p = self.sel.position(&self.s);
                assert_eq!(p, self.model.position(&self.s));
                self.saved.push(p);
            }
            _ if !self.saved.is_empty() && self.complete => {
                let p = self.saved[self.rng.below(self.saved.len())].clone();
                self.complete = false;
                self.op(|sel, m, _| {
                    m.restore(&p);
                    sel.restore(&p)
                });
                self.sync(Listing::Complete);
            }
            _ => {}
        }
    }

    fn sync(&mut self, listing: Listing) {
        let cg = self.rng.pick(&[
            CursorGone::Neighbor,
            CursorGone::NeighborSelected,
            CursorGone::Clear,
        ]);
        let rule = SyncRule {
            listing,
            cursor_gone: cg,
        };
        self.complete = listing == Listing::Complete;
        if self.model.gesture != Gesture::None {
            self.cov[4] += 1;
            if self
                .model
                .cursor
                .is_some_and(|c| self.s.index_of(c).is_none())
                && listing == Listing::Complete
                && cg == CursorGone::NeighborSelected
            {
                self.cov[5] += 1;
            }
        }
        self.op(|sel, m, s| {
            m.sync(s, rule);
            sel.sync(s, rule)
        });
    }

    fn delete(&mut self, gone: BTreeSet<EntryId>) {
        let loading = self.rng.chance(25);
        if loading && self.model.cursor.is_some_and(|c| gone.contains(&c)) {
            self.cov[7] += 1;
        }
        if let Some(at) = self.model.cursor.and_then(|c| self.s.index_of(c))
            && gone.contains(&self.s.id_at(at))
            && (0..at).any(|i| gone.contains(&self.s.id_at(i)))
            && (at..self.s.len()).any(|i| !gone.contains(&self.s.id_at(i)))
        {
            self.cov[6] += 1;
        }
        self.model.before_removal(&self.s, gone.clone());
        self.sel.before_removal(&self.s, |id| gone.contains(&id));
        self.s.retain(|e| !gone.contains(&e.id));
        if loading {
            self.sync(Listing::Loading);
        }
        self.sync(Listing::Complete);
    }

    fn unfinished_delete(&mut self) {
        let mut gone = self.model.sel.clone();
        let takes = self.rng.chance(50);
        if let Some(c) = self.model.cursor {
            if takes {
                gone.insert(c);
            } else {
                gone.remove(&c);
            }
        }
        self.model.before_removal(&self.s, gone.clone());
        self.sel.before_removal(&self.s, |id| gone.contains(&id));
        if takes && self.rng.chance(50) {
            let here = self.model.cursor.and_then(|c| self.s.index_of(c));
            if let Some(i) = here
                .filter(|_| self.rng.chance(70))
                .or_else(|| self.index())
            {
                self.op(|sel, m, s| {
                    m.move_cursor(s, i, AnchorRule::Keep);
                    sel.move_cursor(s, i, AnchorRule::Keep)
                });
            }
        } else if takes || self.rng.chance(50) {
            self.sync(Listing::Complete);
        }
        if self.model.cursor.is_some() {
            self.cov[8] += 1;
        }
        self.reload();
    }

    fn reload(&mut self) {
        let mut full = self.s.entries().to_vec();
        full.retain(|_| !self.rng.chance(20));
        self.s.replace(Vec::new());
        self.sync(Listing::Loading);
        let mut shown = 0;
        while shown < full.len() {
            shown += 1 + self.rng.below(full.len() - shown);
            self.s.replace(full[..shown].to_vec());
            self.sync(Listing::Loading);
            for _ in 0..self.rng.below(3) {
                self.random_op();
            }
        }
        self.s.replace(full);
        self.sync(Listing::Complete);
    }

    fn random_change(&mut self) {
        let mut entries = self.s.entries().to_vec();
        match self.rng.below(7) {
            6 => return self.unfinished_delete(),
            0 => {
                let keys: HashMap<_, _> = entries.iter().map(|e| (e.id, self.rng.next())).collect();
                self.s.sort_by(|a, b| keys[&a.id].cmp(&keys[&b.id]));
            }
            1 => {
                let mut gone = self.model.sel.clone();
                gone.extend(self.model.cursor);
                return self.delete(gone);
            }
            2 => {
                let pct = self.rng.pick(&[10, 30, 100]);
                let gone: BTreeSet<_> = entries
                    .iter()
                    .map(|e| e.id)
                    .filter(|_| self.rng.chance(pct))
                    .collect();
                if self.rng.chance(50) {
                    return self.delete(gone);
                }
                self.s.retain(|e| !gone.contains(&e.id));
            }
            3 => {
                for _ in 0..1 + self.rng.below(4) {
                    if entries.len() < MAX_LEN {
                        let at = self.rng.below(entries.len() + 1);
                        let raw = self.fresh_id();
                        entries.insert(at, entry(raw));
                    }
                }
                self.s.replace(entries);
            }
            4 if !entries.is_empty() => {
                let at = self.rng.below(entries.len());
                let (from, to) = (entries[at].id, EntryId::new(self.fresh_id()));
                entries[at] = entry(to.get());
                self.s.replace(entries);
                if self.model.gesture != Gesture::None {
                    self.cov[4] += 1;
                }
                self.op(|sel, m, _| {
                    m.relocate(from, to);
                    sel.relocate(from, to)
                });
            }
            _ => return self.reload(),
        }
        self.sync(Listing::Complete);
    }
}

#[test]
fn random_operations_keep_cursor_and_anchor_on_listed_entries() {
    let mut cov = [0usize; 9];
    for seed in seeds() {
        let mut run = Run::new(seed, &mut cov);
        run.check();
        for _ in 0..STEPS {
            if run.rng.chance(25) {
                run.random_change();
            } else {
                run.random_op();
            }
        }
    }
    for (i, name) in COV_NAMES.iter().enumerate() {
        assert!(cov[i] > 0, "property run never reached {name}");
    }
}
