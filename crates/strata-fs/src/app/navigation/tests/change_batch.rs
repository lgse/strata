// SPDX-License-Identifier: MIT

use super::*;
use DirectoryChange::{Move, Remove, Upsert};

fn numbered(index: usize, size: u64) -> FileEntry {
    let name = format!("{}entry-{index:03}", if index % 11 == 5 { "." } else { "" });
    FileEntry {
        size: MetadataValue::Known(size),
        is_hidden: name.starts_with('.'),
        ..if index.is_multiple_of(7) {
            named(&format!("/fixture/{name}"), &name)
        } else {
            file(&format!("/fixture/{name}"), &name)
        }
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }

    fn change(&mut self, names: usize) -> DirectoryChange {
        let entry = numbered(self.below(names), self.below(4) as u64);
        match self.below(3) {
            0 => Upsert(entry),
            1 => Remove(entry.location),
            _ => Move {
                from: numbered(self.below(names), 0).location,
                entry,
            },
        }
    }
}

fn cursor(s: &NavigationState) -> Option<Location> {
    let column = &s.columns[0];
    Some(column.entries[column.selected?].location.clone())
}

fn copied(s: &NavigationState) -> NavigationState {
    let mut copy = loaded("/fixture", Vec::new());
    copy.columns[0] = s.columns[0].clone();
    copy
}

fn replay(mut entries: Vec<Arc<FileEntry>>, splices: Vec<EntrySplice>) -> Vec<Arc<FileEntry>> {
    for splice in splices {
        let end = splice.position + splice.removed;
        entries.splice(splice.position..end, splice.entries);
    }
    entries
}

/// Applies random changes in one batch and one at a time. The cursor's entry is never taken
/// away here: which neighbour replaces it may depend on when its removal is seen.
fn assert_batch_matches_single_changes(seed: u64, names: usize, sort_key: SortKey) {
    let mut random = Random(seed);
    let listed = (0..names)
        .filter(|index| index % 3 != 0)
        .map(|index| numbered(index, (index % 4) as u64))
        .collect();
    let mut single = loaded("/fixture", listed);
    single.apply_sort_preferences(
        0,
        ViewPreferences {
            sort_key,
            show_hidden: random.below(2) == 0,
            ..Default::default()
        },
    );
    if random.below(2) == 0 {
        single.select_all(0);
    } else {
        single.select(0, random.below(names / 2));
    }
    let mut batched = copied(&single);
    let before = batched.columns[0].entries.clone();
    let mut changes = Vec::new();
    for _ in 0..1 + random.below(12) {
        let change = random.change(names);
        let mut next = copied(&single);
        next.apply_directory_change(0, &loc("/fixture"), change.clone());
        let expected = match &change {
            Move { from, entry } if cursor(&single).as_ref() == Some(from) => {
                Some(entry.location.clone())
            }
            _ => cursor(&single),
        };
        if cursor(&next) == expected {
            single = next;
            changes.push(change);
        }
    }
    let context = format!("seed {seed}, {names} names, {sort_key:?}: {changes:?}");
    let splices = batched
        .apply_changes_batch(0, changes)
        .map_or_else(Vec::new, |(splices, _)| splices);
    assert_eq!(
        col_names(&batched, 0),
        col_names(&single, 0),
        "order, {context}"
    );
    assert_eq!(
        batched.columns[0].entries, single.columns[0].entries,
        "{context}"
    );
    assert_eq!(
        replay(before, splices),
        single.columns[0].entries,
        "splices, {context}"
    );
    assert_eq!(cursor(&batched), cursor(&single), "cursor, {context}");
    assert_eq!(
        scanned(&batched, 0),
        scanned(&single, 0),
        "selection, {context}"
    );
    assert_eq!(
        batched.columns[0].selected_count(),
        single.columns[0].selected_count(),
        "selected count, {context}"
    );
}

#[test]
fn a_batch_leaves_the_listing_that_single_changes_leave() {
    for sort_key in [
        SortKey::Name,
        SortKey::Size,
        SortKey::Unsorted,
        SortKey::DeviceOrder,
    ] {
        for seed in 1..200 {
            // Few names make changes hit the same entries; many reach the sparse merge.
            for names in [12, 300] {
                assert_batch_matches_single_changes(seed, names, sort_key);
            }
        }
    }
}

#[test]
fn a_batch_that_takes_the_cursors_entry_moves_to_the_nearest_one_left() {
    let start = || {
        let mut s = loaded("/fixture", (0..200).map(|i| numbered(i, 0)).collect());
        s.select(0, 100);
        s
    };
    let column = &start().columns[0];
    let (at_cursor, below) = (
        column.entries[100].location.clone(),
        column.entries[101..=103].to_vec(),
    );
    let changes = || {
        vec![
            Upsert(numbered(300, 0)),
            Remove(at_cursor.clone()),
            Remove(below[0].location.clone()),
        ]
    };

    let mut s = start();
    s.apply_changes_batch(0, changes()).expect("changed");
    assert_eq!(cursor(&s), Some(below[1].location.clone()));
    assert_eq!(sel_names(&s), [below[1].display_name.clone()]);

    let mut s = start();
    s.set_selectionless_removals([at_cursor.clone()]);
    s.apply_changes_batch(0, changes()).expect("changed");
    assert_eq!((cursor(&s), sel_names(&s)), (None, Vec::new()));
}

#[test]
fn the_cursor_returns_to_an_entry_that_the_batch_removes_and_lists_again() {
    let mut s = loaded("/fixture", (0..20).map(|i| numbered(i, 0)).collect());
    let relisted = numbered(10, 1);
    let at_cursor = relisted.location.clone();
    let position = s.location_position(0, &at_cursor).expect("listed");
    s.select(0, position);
    s.set_selectionless_removals([at_cursor.clone()]);
    s.apply_changes_batch(0, vec![Remove(at_cursor.clone()), Upsert(relisted)])
        .expect("changed");
    assert_eq!(cursor(&s), Some(at_cursor));
}

#[test]
fn a_removal_takes_every_row_that_repeats_its_location() {
    let repeated = numbered(4, 0);
    let mut listed: Vec<_> = (0..20).map(|i| numbered(i, 0)).collect();
    listed.insert(5, repeated.clone());
    listed.insert(6, repeated.clone());
    let kept = numbered(7, 0).location;
    for (relisted, expected) in [(false, 0), (true, 1)] {
        let mut s = loaded("/fixture", listed.clone());
        let before = s.columns[0].entries.clone();
        let mut changes = vec![Upsert(numbered(30, 0)), Remove(repeated.location.clone())];
        changes.extend(relisted.then(|| Upsert(repeated.clone())));
        let (splices, _) = s.apply_changes_batch(0, changes).expect("changed");
        let entries = &s.columns[0].entries;
        let count = |location: &Location| {
            let rows = entries.iter().filter(|entry| entry.location == *location);
            rows.count()
        };
        assert_eq!((count(&repeated.location), count(&kept)), (expected, 1));
        assert_eq!(&replay(before, splices), entries);
    }
}

#[test]
fn the_cursor_stays_on_its_entry_when_a_change_above_moves_it() {
    // Long enough for a location index, which a change makes stale.
    let entries: Vec<_> = (0..200).map(|i| numbered(i * 2, 0)).collect();
    let above = entries[8].location.clone();
    let changes: [fn(Location) -> DirectoryChange; 3] = [
        Remove,
        |_| Upsert(numbered(9, 0)),
        |from| Move {
            from,
            entry: numbered(399, 0),
        },
    ];
    for change in changes {
        let mut s = loaded("/fixture", entries.clone());
        s.select(0, 100);
        let expected = cursor(&s);
        // Builds the index, as reading the selection anchor does.
        s.location_position(0, &above);
        s.apply_directory_change(0, &loc("/fixture"), change(above.clone()))
            .expect("changed");
        assert_eq!(cursor(&s), expected);
    }
    let mut s = loaded("/fixture", entries);
    s.select(0, 100);
    let expected = cursor(&s);
    s.location_position(0, &above);
    s.apply_removals_batch(0, &loc("/fixture"), [above])
        .expect("removed");
    assert_eq!(cursor(&s), expected);
}
