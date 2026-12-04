// SPDX-License-Identifier: MIT

use super::*;

fn position(selected: u64) -> Position {
    Position {
        selected: (0..selected).map(EntryId::new).collect(),
        ..Position::default()
    }
}

#[test]
fn restore_memory_lru_eviction_and_id_budget() {
    let mut mem = RestoreMemory::new();
    for folder in 0..130 {
        assert!(mem.remember(folder, position(1)));
    }
    assert_eq!(mem.len(), 128);
    assert!(mem.recall(&0).is_none() && mem.recall(&1).is_none());
    assert!(mem.recall(&2).is_some() && mem.recall(&129).is_some());

    // Re-remembering refreshes recency; recall alone does not.
    assert!(mem.recall(&3).is_some());
    mem.remember(2, position(1));
    mem.remember(130, position(1));
    assert!(mem.recall(&2).is_some() && mem.recall(&3).is_none());

    // ID budget evicts oldest entries, rejects oversized entries, and reclaims on forget.
    let mut budgeted = RestoreMemory::with_limits(10, 100);
    budgeted.remember("a", position(40));
    budgeted.remember("b", position(40));
    budgeted.remember("a", position(10));
    assert_eq!(budgeted.ids(), 50);
    budgeted.remember("c", position(60));
    assert_eq!(budgeted.ids(), 70);
    assert!(
        budgeted.recall(&"b").is_none()
            && budgeted.recall(&"a").is_some()
            && budgeted.recall(&"c").is_some()
    );
    assert!(
        !budgeted.remember("d", position(101))
            && budgeted.recall(&"d").is_none()
            && budgeted.ids() == 70
    );
    assert_eq!(budgeted.forget(&"c").map(|p| p.selected.len()), Some(60));
    assert_eq!(budgeted.ids(), 10);
}
