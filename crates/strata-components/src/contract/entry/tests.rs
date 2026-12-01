// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn list_source_indexing_and_entry_kind_folder_like() {
    let mk = |id, name, kind| ListEntry::new(EntryId::new(id), name, kind, "");
    let mut s = ListSource::new(vec![
        mk(10, "charlie", EntryKind::File),
        mk(11, "alpha", EntryKind::Folder),
        mk(12, "bravo", EntryKind::File),
    ]);
    s.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(
        (0..s.len()).map(|i| s.entry(i).name).collect::<Vec<_>>(),
        ["alpha", "bravo", "charlie"]
    );
    assert_eq!(s.index_of(EntryId::new(10)), Some(2));
    for i in 0..s.len() {
        let id = s.id_at(i);
        assert!(s.index_of(id) == Some(i) && s.entry(i).id == id);
    }

    s.retain(|e| e.name != "alpha");
    assert_eq!(
        (
            s.len(),
            s.index_of(EntryId::new(11)),
            s.index_of(EntryId::new(12))
        ),
        (2, None, Some(0))
    );

    s.replace(vec![mk(20, "delta", EntryKind::File)]);
    assert_eq!(
        (s.index_of(EntryId::new(10)), s.index_of(EntryId::new(20))),
        (None, Some(0))
    );
    s.replace(Vec::new());
    assert!(s.is_empty());

    assert!(
        EntryKind::Folder.is_folder_like()
            && EntryKind::Symlink(LinkTarget::Folder).is_folder_like()
    );
    for kind in [
        EntryKind::File,
        EntryKind::Special,
        EntryKind::Symlink(LinkTarget::File),
        EntryKind::Symlink(LinkTarget::Broken),
    ] {
        assert!(!kind.is_folder_like());
    }
}
