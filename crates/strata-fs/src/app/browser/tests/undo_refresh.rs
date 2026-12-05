// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn move_undo_refreshes_both_ends_without_repeating_shared_parents() {
    let items: Vec<_> = [
        ("/source/a", "/target/a"),
        ("/source/b", "sftp://host/target/b"),
        ("/other/c", "/target/c"),
    ]
    .into_iter()
    .map(|(from, to)| UndoMoveItem {
        record: MoveRecord {
            original: any_loc(from),
            current: any_loc(to),
            renamed: vec![],
            replaced: None,
        },
        conflict: TransferConflict::FailIfExists,
    })
    .collect();
    assert_eq!(
        undo_move_parents(&items),
        HashSet::from([
            loc("/source"),
            loc("/target"),
            loc("/other"),
            uri("sftp://host/target")
        ])
    );
}
