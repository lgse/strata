// SPDX-License-Identifier: MIT

use std::path::Path;

use strata_components::contract::{EntryKind, EntrySource, LinkTarget};
use strata_core::model::{
    EntryKind as Kind, FileEntry, Location, MetadataValue as MV, ViewPreferences,
};
use strata_fs::{app::compare_type_groups, services::entry_type};

use super::{Column, Described, Edit, Load, Row, TypeGroup};
use crate::slots::Ids;

const FOLDER: &str = "/listing";

fn entry(name: &str) -> FileEntry {
    let kind = if name.ends_with('/') {
        Kind::Directory
    } else {
        Kind::File
    };
    let name = name.trim_end_matches('/');
    FileEntry {
        location: Location::local(Path::new(FOLDER).join(name)),
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.to_owned(),
        kind,
        size: MV::Unknown,
        modified_unix_seconds: MV::Unknown,
        created_unix_seconds: MV::Unknown,
        recent_unix_seconds: MV::Unknown,
        recent_uri: None,
        mode: MV::Unknown,
        image_dimensions: MV::Unknown,
        child_count: MV::Unknown,
        duration_seconds: MV::Unknown,
        listable: MV::Unknown,
        is_hidden: name.starts_with('.'),
    }
}

fn rows(ids: &Ids, names: &[&str]) -> Vec<Row> {
    names.iter().map(|n| Row::of(entry(n), ids)).collect()
}

fn col(ids: &Ids, names: &[&str]) -> Column {
    let mut c = Column::new(Location::local(FOLDER), false, None);
    c.apply(Edit::Replace(rows(ids, names)));
    c
}

fn shown(c: &Column) -> Vec<String> {
    (0..c.len()).map(|i| c.entry(i).name.to_owned()).collect()
}

fn photo(m: Option<i64>, s: Option<u64>) -> FileEntry {
    FileEntry {
        modified_unix_seconds: m.map_or(MV::Unknown, MV::Known),
        size: s.map_or(MV::Unknown, MV::Known),
        ..entry("photo.png")
    }
}

#[test]
fn edits_hidden_refill_and_grouping() {
    const LISTED: &[&str] = &[".git/", "docs/", ".env", "a.txt", "b.txt"];
    type EditCase = (&'static str, fn(&Ids) -> Edit, &'static [&'static str]);
    let cases: [EditCase; 4] = [
        (
            "insert",
            |ids| {
                Edit::Insert(vec![
                    (0, rows(ids, &["0.txt"])),
                    (4, rows(ids, &[".mid", "9.txt"])),
                ])
            },
            &["0.txt", "docs", "9.txt", "a.txt", "b.txt"],
        ),
        (
            "splice",
            |ids| Edit::Splice(vec![(1, 1, Vec::new()), (2, 2, rows(ids, &["z.txt"]))]),
            &["z.txt"],
        ),
        (
            "splices that start over from the top",
            |ids| {
                Edit::Splice(vec![
                    (1, 1, rows(ids, &["d.txt"])),
                    (4, 1, Vec::new()),
                    (0, 0, rows(ids, &["0.txt"])),
                    (5, 0, rows(ids, &["z.txt"])),
                ])
            },
            &["0.txt", "d.txt", "a.txt", "z.txt"],
        ),
        (
            "replace",
            |ids| Edit::Replace(rows(ids, &["only.txt", ".only"])),
            &["only.txt"],
        ),
    ];
    for (case, edit, expected) in cases {
        let ids = Ids::default();
        let mut c = col(&ids, LISTED);
        let ver = c.version;
        c.apply(edit(&ids));
        assert_eq!(shown(&c), expected, "{case}");
        for i in 0..c.len() {
            assert!(c.row_at(i) == c.row_of(c.id_at(i)) && c.index_of(c.id_at(i)) == Some(i));
        }
        assert!(c.row_at(c.len()).is_none() && c.version != ver);
    }

    let ids = Ids::default();
    let mut c = col(&ids, &[".git/", "docs/", ".env", "a.txt"]);
    let hidden = ids.of(&entry(".env").location);
    assert_eq!((c.index_of(hidden), c.position_of(hidden)), (None, Some(2)));
    c.set_show_hidden(true);
    assert!(shown(&c) == [".git", "docs", ".env", "a.txt"] && c.index_of(hidden) == Some(2));
    c.set_show_hidden(false);

    let locked = FileEntry {
        listable: MV::Known(false),
        ..entry("docs/")
    };
    let link = FileEntry {
        kind: Kind::FileSymbolicLink,
        ..entry("a.txt")
    };
    c.apply(Edit::Refill(vec![
        (1, Row::of(locked.clone(), &ids)),
        (3, Row::of(link.clone(), &ids)),
        (9, Row::of(entry("x"), &ids)),
    ]));
    assert!(
        c.entry(1).kind == EntryKind::Symlink(LinkTarget::File)
            && c.rows[1].described == Described::LockedFolder
            && c.rows[3].described == Described::FileLink
    );

    let prefs = ViewPreferences {
        folders_first: true,
        ..ViewPreferences::default()
    };
    let mut c = col(&ids, &["b.txt", "a.png", "docs/", "c.txt"]);
    let orig = shown(&c);
    assert_eq!(TypeGroup::interned(), 0);
    assert!(c.set_grouping(Some(prefs)));
    let d = |n: &str| entry_type(&entry(n)).description().to_owned();
    let mut files = [
        (d("b.txt"), vec!["b.txt", "c.txt"]),
        (d("a.png"), vec!["a.png"]),
    ];
    files.sort_by(|(l, _), (r, _)| compare_type_groups(l, r, prefs));
    let mut exp = vec!["docs".to_owned()];
    exp.extend(
        files
            .into_iter()
            .flat_map(|(_, v)| v.into_iter().map(str::to_owned)),
    );
    assert_eq!(shown(&c), exp);

    let groups = |c: &Column| (0..c.len()).map(|i| c.group_at(i)).collect::<Vec<_>>();
    let before = groups(&c);
    c.apply(Edit::Refill(vec![(
        0,
        Row::of(
            FileEntry {
                kind: Kind::Directory,
                ..entry("b.txt")
            },
            &ids,
        ),
    )]));
    assert!(groups(&c) != before && c.set_grouping(None) && shown(&c) == orig);

    let all = [
        "folder_a/",
        "a.jpg",
        ".hidden.png",
        "b.png",
        "c.jpg",
        "d.webp",
    ];
    let (mut replaced, mut staged) = (
        Column::new(Location::local(FOLDER), false, None),
        Column::new(Location::local(FOLDER), false, None),
    );
    replaced.set_grouping(Some(ViewPreferences::default()));
    replaced.apply(Edit::Replace(rows(&ids, &all)));
    staged.set_grouping(Some(ViewPreferences::default()));
    staged.apply(Edit::Replace(rows(&ids, &all[..2])));
    staged.apply(Edit::Insert(vec![(2, rows(&ids, &all[2..4]))]));
    staged.apply(Edit::Insert(vec![(4, rows(&ids, &all[4..]))]));
    assert!(shown(&staged) == shown(&replaced) && staged.group_runs() == replaced.group_runs());
}

#[test]
fn thumbnail_keys_versions_and_not_responding() {
    let ids = Ids::default();
    for (seq, kept) in [
        (vec![photo(None, None), photo(Some(1), Some(10))], true),
        (
            vec![photo(Some(1), Some(10)), photo(Some(2), Some(10))],
            false,
        ),
        (
            vec![
                photo(Some(1), Some(10)),
                photo(None, None),
                photo(Some(2), Some(10)),
            ],
            false,
        ),
    ] {
        let mut c = Column::new(Location::local(FOLDER), false, None);
        c.apply(Edit::Replace(vec![Row::of(seq[0].clone(), &ids)]));
        let k = c.entry(0).thumbnail.unwrap();
        for row in &seq[1..] {
            c.apply(Edit::Refill(vec![(
                0,
                Row::of(FileEntry::clone(row), &ids),
            )]));
        }
        assert_eq!(c.entry(0).thumbnail.unwrap() == k, kept);
    }

    let mut c = Column::new(Location::local(FOLDER), false, None);
    c.apply(Edit::Replace(vec![Row::of(photo(None, None), &ids)]));
    let (v, kv, tv) = (c.version(), c.key_version(), c.thumb_version());
    c.apply(Edit::Refill(vec![(
        0,
        Row::of(photo(Some(10), Some(100)), &ids),
    )]));
    assert!(c.version() != v && c.key_version() == kv && c.thumb_version() == tv);
    c.apply(Edit::Refill(vec![(
        0,
        Row::of(photo(Some(10), Some(200)), &ids),
    )]));
    assert!(c.key_version() == kv && c.thumb_version() != tv);
    c.apply(Edit::Refill(vec![(
        0,
        Row::of(
            FileEntry {
                is_hidden: true,
                ..photo(Some(10), Some(200))
            },
            &ids,
        ),
    )]));
    assert_ne!(c.key_version(), kv);
    c.set_show_hidden(true);
    assert!(c.entry(0).hidden);
    c.apply(Edit::Refill(vec![(
        0,
        Row::of(
            FileEntry {
                kind: Kind::Directory,
                ..photo(None, None)
            },
            &ids,
        ),
    )]));
    assert_eq!(c.entry(0).thumbnail, None);
    assert!(!c.entry(0).hidden);

    c.set_not_responding(true);
    c.set_load(Load::Listed);
    assert!(c.not_responding());
    c.set_load(Load::Failed("err".into()));
    c.set_not_responding(true);
    assert!(!c.not_responding());
    c.set_load(Load::Loading);
    c.set_not_responding(true);
    assert!(c.not_responding());
}

fn ranked_annotation(
    col_id: &str,
    entries: &[(&str, Option<f64>, Option<&str>)],
) -> std::sync::Arc<crate::plugins::ComposedDirectoryAnnotation> {
    use crate::plugins::annotations::compose::ComposedItemAnnotation;
    use std::collections::BTreeMap;
    use strata_plugin_ir::ColumnCell;
    let mut items = BTreeMap::new();
    for &(name, rank, sort_text) in entries {
        let mut cells = BTreeMap::new();
        cells.insert(
            col_id.to_owned(),
            ColumnCell {
                text: sort_text.unwrap_or("").to_owned(),
                tone: None,
                color: None,
                muted: false,
                mono: false,
                sort_rank: rank,
                sort_text: sort_text.map(str::to_owned),
            },
        );
        items.insert(
            name.to_owned(),
            ComposedItemAnnotation {
                cells,
                ..ComposedItemAnnotation::default()
            },
        );
    }
    std::sync::Arc::new(crate::plugins::ComposedDirectoryAnnotation {
        columns: Vec::new(),
        header_badges: Vec::new(),
        items,
    })
}

#[test]
fn plugin_sort_orders_by_rank_default_rank_text_folders_and_preserves_index_on_append_refill() {
    use super::PluginSortPlan;
    use strata_core::model::{NameComparison, SortDirection};

    let ids = Ids::default();
    let col_id = "plugin:strata.git-status:status";
    let mut c = col(
        &ids,
        &[
            "clean.rs",
            "ignored.log",
            "conflict.rs",
            "modified.rs",
            "dir_clean/",
        ],
    );
    let prefs = ViewPreferences {
        folders_first: true,
        ..ViewPreferences::default()
    };
    assert!(c.set_grouping(Some(prefs)) && c.is_grouped());

    let ann = ranked_annotation(
        col_id,
        &[
            ("conflict.rs", Some(70.0), None),
            ("modified.rs", Some(60.0), None),
            ("ignored.log", Some(10.0), None),
        ],
    );
    let plan = PluginSortPlan {
        column_id: col_id.to_owned(),
        direction: SortDirection::Descending,
        default_sort_rank: Some(20.0),
        folders_first: true,
        hidden_last: false,
        name_comparison: NameComparison::default(),
        annotation: Some(ann.clone()),
    };
    assert!(c.set_plugin_sort(Some(plan.clone())));
    assert!(!c.is_grouped(), "plugin sort suppresses type grouping");
    assert!(c.group_runs().is_empty());
    // Descending: Conflict(70) > Modified(60) > Clean(default=20, folders_first) > Ignored(10).
    assert_eq!(
        shown(&c),
        vec![
            "conflict.rs",
            "modified.rs",
            "dir_clean",
            "clean.rs",
            "ignored.log"
        ]
    );
    for i in 0..c.len() {
        assert_eq!(c.index_of(c.id_at(i)), Some(i));
    }

    let ann_with_staged = ranked_annotation(
        col_id,
        &[
            ("conflict.rs", Some(70.0), None),
            ("modified.rs", Some(60.0), None),
            ("staged.rs", Some(50.0), None),
            ("ignored.log", Some(10.0), None),
        ],
    );
    assert!(c.set_plugin_sort(Some(PluginSortPlan {
        annotation: Some(ann_with_staged.clone()),
        ..plan.clone()
    })));
    c.apply(Edit::Insert(vec![(
        c.rows.len(),
        rows(&ids, &["staged.rs"]),
    )]));
    assert_eq!(
        shown(&c),
        vec![
            "conflict.rs",
            "modified.rs",
            "staged.rs",
            "dir_clean",
            "clean.rs",
            "ignored.log"
        ]
    );
    for i in 0..c.len() {
        assert_eq!(c.index_of(c.id_at(i)), Some(i));
    }

    let clean_pos = c.position_of(ids.of(&entry("clean.rs").location)).unwrap();
    let renamed_native = FileEntry {
        native_name: "conflict.rs".into(),
        display_name: "clean.rs".to_owned(),
        ..entry("clean.rs")
    };
    c.apply(Edit::Refill(vec![(
        clean_pos,
        Row::of_with_id(renamed_native.clone(), ids.of(&entry("clean.rs").location)),
    )]));
    assert_eq!(c.rows[clean_pos].native_name(), "conflict.rs");
    assert_eq!(shown(&c)[0], "clean.rs");
    assert_eq!(shown(&c)[1], "conflict.rs");

    let mut unranked = col(&ids, &["unranked.txt", "b.txt", "a.txt"]);
    let sparse_ann = ranked_annotation(
        col_id,
        &[
            ("a.txt", Some(1.0), Some("item2")),
            ("b.txt", Some(2.0), Some("item10")),
        ],
    );
    for (dir, expected) in [
        (
            SortDirection::Ascending,
            vec!["a.txt", "b.txt", "unranked.txt"],
        ),
        (
            SortDirection::Descending,
            vec!["b.txt", "a.txt", "unranked.txt"],
        ),
    ] {
        unranked.set_plugin_sort(Some(PluginSortPlan {
            column_id: col_id.to_owned(),
            direction: dir,
            default_sort_rank: None,
            folders_first: false,
            hidden_last: false,
            name_comparison: NameComparison::default(),
            annotation: Some(sparse_ann.clone()),
        }));
        assert_eq!(shown(&unranked), expected, "{dir:?}");
    }

    assert!(c.set_plugin_sort(None));
    assert!(c.is_grouped());
    assert!(!c.group_runs().is_empty());
}

#[test]
fn plugin_sort_keeps_hidden_entries_last_over_rank_in_both_directions() {
    use crate::listing::PluginSortPlan;
    use strata_core::model::{NameComparison, SortDirection};

    let ids = Ids::default();
    let col_id = "plugin:strata.git-status:status";
    let annotation = ranked_annotation(
        col_id,
        &[
            (".env", Some(50.0), None),
            ("a.txt", Some(10.0), None),
            ("b.txt", Some(70.0), None),
        ],
    );
    for (direction, hidden_last, expected) in [
        (SortDirection::Ascending, false, ["a.txt", ".env", "b.txt"]),
        (SortDirection::Ascending, true, ["a.txt", "b.txt", ".env"]),
        (SortDirection::Descending, true, ["b.txt", "a.txt", ".env"]),
    ] {
        let mut c = col(&ids, &[".env", "a.txt", "b.txt"]);
        c.set_show_hidden(true);
        assert!(c.set_plugin_sort(Some(PluginSortPlan {
            column_id: col_id.to_owned(),
            direction,
            default_sort_rank: None,
            folders_first: true,
            hidden_last,
            name_comparison: NameComparison::default(),
            annotation: Some(annotation.clone()),
        })));
        assert_eq!(shown(&c), expected, "{direction:?} {hidden_last}");
    }
}

#[test]
fn plugin_sort_name_tie_break_is_natural_and_case_insensitive() {
    use crate::listing::PluginSortPlan;
    use strata_core::model::{NameComparison, SortDirection};

    let ids = Ids::default();
    let mut c = col(&ids, &["file10.txt", "File2.txt", "file1.txt", "FILE1.txt"]);
    let col_id = "plugin:strata.git-status:status";
    assert!(c.set_plugin_sort(Some(PluginSortPlan {
        column_id: col_id.to_owned(),
        direction: SortDirection::Descending,
        default_sort_rank: None,
        folders_first: false,
        hidden_last: false,
        name_comparison: NameComparison::default(),
        annotation: Some(ranked_annotation(col_id, &[])),
    })));
    assert_eq!(
        shown(&c),
        vec!["FILE1.txt", "file1.txt", "File2.txt", "file10.txt"]
    );

    let names = ["file10.txt", "File2.txt", "file1.txt", "FILE1.txt"];
    for (comparison, expected) in [
        (
            NameComparison {
                natural: false,
                case_sensitive: true,
            },
            vec!["FILE1.txt", "File2.txt", "file1.txt", "file10.txt"],
        ),
        (
            NameComparison {
                natural: false,
                case_sensitive: false,
            },
            vec!["FILE1.txt", "file1.txt", "file10.txt", "File2.txt"],
        ),
    ] {
        let mut c = col(&ids, &names);
        assert!(c.set_plugin_sort(Some(PluginSortPlan {
            column_id: col_id.to_owned(),
            direction: SortDirection::Ascending,
            default_sort_rank: None,
            folders_first: false,
            hidden_last: false,
            name_comparison: comparison,
            annotation: Some(ranked_annotation(col_id, &[])),
        })));
        assert_eq!(shown(&c), expected, "{comparison:?}");
    }

    let mut c = col(&ids, &["Éclair-10.txt", "éclair-2.txt"]);
    assert!(c.set_plugin_sort(Some(PluginSortPlan {
        column_id: col_id.to_owned(),
        direction: SortDirection::Ascending,
        default_sort_rank: None,
        folders_first: false,
        hidden_last: false,
        name_comparison: NameComparison::default(),
        annotation: Some(ranked_annotation(col_id, &[])),
    })));
    assert_eq!(shown(&c), vec!["éclair-2.txt", "Éclair-10.txt"]);
}

#[test]
fn refill_file_to_folder_resorts_under_plugin_sort_folders_first() {
    use crate::listing::PluginSortPlan;
    use strata_core::model::{EntryKind as FsKind, NameComparison, SortDirection};

    let ids = Ids::default();
    let mut c = col(&ids, &["alpha.txt", "z_target"]);
    let col_id = "plugin:strata.git-status:status";
    let plan = PluginSortPlan {
        column_id: col_id.to_owned(),
        direction: SortDirection::Descending,
        default_sort_rank: Some(20.0),
        folders_first: true,
        hidden_last: false,
        name_comparison: NameComparison::default(),
        annotation: Some(ranked_annotation(col_id, &[])),
    };
    assert!(c.set_plugin_sort(Some(plan)));
    assert_eq!(shown(&c), vec!["alpha.txt", "z_target"]);

    let target_id = ids.of(&entry("z_target").location);
    let pos = c.position_of(target_id).expect("z_target position");
    let now_dir = FileEntry {
        kind: FsKind::Directory,
        ..entry("z_target")
    };
    c.apply(Edit::Refill(vec![(
        pos,
        Row::of_with_id(now_dir.clone(), target_id),
    )]));
    assert_eq!(shown(&c), vec!["z_target", "alpha.txt"]);
    for i in 0..c.len() {
        assert_eq!(c.index_of(c.id_at(i)), Some(i));
    }
}

#[test]
fn an_edit_reports_the_thumbnails_of_files_whose_content_changed() {
    let ids = Ids::default();
    let image = |name: &str, size: u64, mode: u32| {
        let mut image = entry(name);
        image.size = MV::Known(size);
        image.modified_unix_seconds = MV::Known(100);
        image.mode = MV::Known(mode);
        Row::of(image.clone(), &ids)
    };
    let listed = || {
        let mut c = Column::new(Location::local(FOLDER), false, None);
        c.apply(Edit::Replace(vec![
            image("a.png", 1, 0o644),
            image("b.png", 2, 0o644),
        ]));
        c
    };
    let old = listed().rows[0].thumbnail.unwrap();
    let grown = || image("a.png", 3, 0o644);
    let new = grown().thumbnail.unwrap();

    for (edit, expected) in [
        (Edit::Splice(vec![(0, 1, vec![grown()])]), vec![(old, new)]),
        // Sorted by size, the file that grew also moves.
        (
            Edit::Splice(vec![(0, 1, Vec::new()), (1, 0, vec![grown()])]),
            vec![(old, new)],
        ),
        (Edit::Refill(vec![(0, grown())]), vec![(old, new)]),
        (
            Edit::Splice(vec![(0, 1, vec![image("a.png", 1, 0o600)])]),
            Vec::new(),
        ),
        (
            Edit::Splice(vec![(0, 1, vec![image("c.png", 9, 0o644)])]),
            Vec::new(),
        ),
    ] {
        assert_eq!(listed().apply(edit), expected);
    }
}
