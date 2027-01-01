// SPDX-License-Identifier: MIT

use super::*;
use crate::contract::{Entry, EntryKind, ListEntry, ListSource};

mod property;

fn entry(raw: u64) -> ListEntry {
    ListEntry::new(EntryId::new(raw), format!("e{raw}"), EntryKind::File, "")
}

fn listing(n: u64) -> ListSource {
    ListSource::new((0..n).map(entry).collect())
}

fn id(raw: u64) -> EntryId {
    EntryId::new(raw)
}
fn selected(sel: &Selection, s: &ListSource) -> Vec<u64> {
    sel.selected_ids(s).into_iter().map(EntryId::get).collect()
}
fn cursor(sel: &Selection) -> Option<u64> {
    sel.cursor().map(EntryId::get)
}
fn anchor(sel: &Selection) -> Option<u64> {
    sel.anchor().map(EntryId::get)
}
fn remove(s: &mut ListSource, gone: &[u64]) {
    s.retain(|e| !gone.contains(&e.id.get()));
}

struct OddOnly(ListSource);

impl EntrySource for OddOnly {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn id_at(&self, index: usize) -> EntryId {
        self.0.id_at(index)
    }
    fn index_of(&self, id: EntryId) -> Option<usize> {
        self.0.index_of(id)
    }
    fn is_selectable(&self, index: usize) -> bool {
        index % 2 == 1
    }
    fn entry(&self, index: usize) -> Entry<'_> {
        self.0.entry(index)
    }
}

#[test]
fn picking_an_unselectable_entry_moves_the_cursor_and_selects_nothing() {
    let s = OddOnly(listing(4));
    let mut sel = Selection::new();
    sel.select_only(&s, 1);
    assert!(sel.select_only(&s, 2).selection);
    assert!(sel.is_empty() && cursor(&sel) == Some(2));
    sel.select_only(&s, 3);
    assert_eq!(sel.selected_ids(&s), [id(3)]);
    sel.auto_select(&s, 0);
    assert!(sel.is_empty() && !sel.is_provisional() && cursor(&sel) == Some(0));
}

#[test]
fn selection_anchor_provisional_run_flip_and_revisions() {
    let mut s = listing(8);
    let mut sel = Selection::new();
    sel.select_only(&s, 2);
    sel.toggle(&s, 5);
    assert!(selected(&sel, &s) == [2, 5] && anchor(&sel) == Some(5));
    sel.extend_to(&s, 2, Extend::Replace);
    assert!(selected(&sel, &s) == [2, 3, 4, 5] && cursor(&sel) == Some(2));
    assert!(sel.clear().selection && cursor(&sel) == Some(2) && anchor(&sel) == Some(5));
    let rev = sel.revision();
    assert!(!sel.clear().any() && sel.revision() == rev);

    // Entries added later are not implicitly selected by select_all; provisional targets Cursor.
    sel.select_all(&s);
    let mut more = s.entries().to_vec();
    more.push(entry(91));
    s.replace(more);
    assert!(!sel.sync(&s, SyncRule::default()).any() && !sel.contains(&s, id(91)));

    let mut p = Selection::new();
    p.auto_select(&s, 0);
    assert!(p.is_provisional() && p.targets(&s) == Targets::Cursor(id(0)));
    assert!(
        p.move_cursor(&s, 1, AnchorRule::Keep).selection && p.is_empty() && !p.is_provisional()
    );
    p.auto_select(&s, 0);
    assert!(p.invert(&s).selection && !p.is_provisional() && p.len() == s.len());
    p.auto_select(&s, 0);
    p.discard_provisional();
    p.toggle(&s, 0);
    assert_eq!(p.targets(&s), Targets::Filled(vec![id(0)]));
    assert!(Selection::new().revision() > p.revision());

    // toggle_in_run flips inside Add/Remove runs without moving cursor/anchor, and acts as toggle outside.
    let s = listing(6);
    let mut sel = Selection::new();
    sel.select_only(&s, 5);
    sel.move_cursor(&s, 3, AnchorRule::Move);
    sel.extend_to(&s, 1, Extend::Add);
    assert!(
        sel.toggle_in_run(&s, 1).selection && cursor(&sel) == Some(1) && anchor(&sel) == Some(3)
    );
    assert_eq!(selected(&sel, &s), [2, 3, 5]);
    sel.extend_to(&s, 0, Extend::Add);
    assert_eq!(selected(&sel, &s), [0, 2, 3, 5]);
    sel.select_only(&s, 0);
    sel.toggle_in_run(&s, 2);
    assert!(selected(&sel, &s) == [0, 2] && anchor(&sel) == Some(2));
}

#[test]
fn sync_band_ended_flag_unsynced_resort_and_holds() {
    // Loading holds selection until complete; before_removal survives loading; relocate rebinds id.
    let mut s = listing(10);
    let mut sel = Selection::new();
    sel.select_only(&s, 6);
    sel.before_removal(&s, |i| (2..=6).contains(&i.get()));
    remove(&mut s, &[2, 3, 4, 5, 6]);
    sel.sync(&s, SyncRule::loading());
    assert_eq!(cursor(&sel), Some(6));
    sel.sync(&s, SyncRule::default());
    assert_eq!(cursor(&sel), Some(7));

    let renamed: Vec<_> = s
        .entries()
        .iter()
        .map(|e| if e.id == id(7) { entry(70) } else { e.clone() })
        .collect();
    s.replace(renamed);
    assert!(sel.relocate(id(7), id(70)).cursor && !sel.sync(&s, SyncRule::default()).any());
    assert_eq!(cursor(&sel), Some(70));

    // Band alignment, ended_band flag behavior (preserved on clear/cancel, cleared on select_only no-op).
    let s = listing(10);
    let mut sel = Selection::new();
    sel.begin_band(BandMode::Replace);
    sel.band(&s, &(3..6).into());
    sel.end_band(&s, BandDirection::Forward);
    assert!(sel.ended_band() && anchor(&sel) == Some(3) && cursor(&sel) == Some(5));
    assert!(sel.clear().selection && sel.ended_band());
    sel.select_only(&s, 2);
    sel.begin_band(BandMode::Replace);
    sel.band(&s, &(2..3).into());
    sel.end_band(&s, BandDirection::Forward);
    assert!(!sel.select_only(&s, 2).any() && !sel.ended_band());
    sel.begin_band(BandMode::Add);
    sel.band(&s, &(2..3).into());
    assert!(!sel.cancel_band().any() && sel.ended_band());

    // Unsynced resort still yields accurate ids in source order; holds() inspects internal sets.
    let mut s = listing(6);
    let mut sel = Selection::new();
    sel.select_only(&s, 1);
    sel.extend_to(&s, 3, Extend::Replace);
    let order = [0, 1, 4, 3, 2, 5];
    s.sort_by(|a, b| {
        let pos = |x: &ListEntry| order.iter().position(|&r| r == x.id.get());
        pos(a).cmp(&pos(b))
    });
    assert_eq!(selected(&sel, &s), [1, 3, 2]);
    assert_eq!(sel.targets(&s), Targets::Filled([1, 3, 2].map(id).to_vec()));

    let mut s = listing(3);
    let mut sel = Selection::new();
    sel.select_all(&s);
    s.replace(vec![entry(0), entry(99), entry(2), entry(3)]);
    assert!(sel.holds(id(1)) && !sel.holds(id(99)));
    let s2 = listing(3);
    let mut sel2 = Selection::new();
    sel2.select_only(&s2, 0);
    sel2.toggle(&s2, 2);
    sel2.extend_to(&s2, 1, Extend::Add);
    sel2.toggle_in_run(&s2, 2);
    assert!(!sel2.contains(&s2, id(2)) && sel2.holds(id(2)));
}

#[test]
#[cfg_attr(
    debug_assertions,
    should_panic(expected = "the source changed without a Selection::sync")
)]
fn unsynced_shrink_then_extend_panics_only_in_debug() {
    let mut s = listing(10);
    let mut sel = Selection::new();
    sel.select_only(&s, 0);
    sel.extend_to(&s, 8, Extend::Replace);
    remove(&mut s, &[5, 6, 7, 8, 9]);
    sel.extend_to(&s, 4, Extend::Replace);
    assert_eq!(selected(&sel, &s), [0, 1, 2, 3, 4]);
}

#[test]
#[cfg_attr(
    debug_assertions,
    should_panic(expected = "which the selection already holds")
)]
fn relocate_onto_a_held_id_keeps_the_count_in_release() {
    let s = listing(4);
    let mut sel = Selection::new();
    sel.select_only(&s, 1);
    sel.toggle(&s, 2);
    sel.relocate(id(1), id(2));
    assert!(sel.len() == 1 && selected(&sel, &s) == [2]);
}
