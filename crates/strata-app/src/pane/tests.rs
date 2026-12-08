// SPDX-License-Identifier: MIT

use strata_components::{
    collection::{element::CollectionState, selection::Position},
    contract::{EntryId, EntrySource},
};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue, ViewPreferences};

use super::{Applied, Pane};
use crate::{
    events::{Added, Change, Marks},
    listing::{Edit, Load, Row},
    slots::Ids,
};

fn loc(d: usize) -> Location {
    Location::local(["/root", "/root/a", "/root/a/b"][d])
}
fn entry(folder: &Location, name: &str, kind: EntryKind) -> FileEntry {
    FileEntry {
        location: Location::local(folder.native_path().unwrap().join(name)),
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.into(),
        kind,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}
fn mark(id: EntryId, provisional: bool) -> Marks {
    Marks {
        cursor: Some(id),
        selected: vec![id],
        anchor: Some(id),
        provisional,
    }
}

struct Fixture {
    pane: Pane,
    ids: Ids,
    tx: rune::Tx,
    grouping: Option<ViewPreferences>,
}
impl Fixture {
    fn new() -> Self {
        Self {
            pane: Pane::new("pane", CollectionState::new()),
            ids: Ids::default(),
            tx: rune::Tx::default(),
            grouping: None,
        }
    }
    fn apply(&mut self, c: Change) -> Applied {
        self.pane.apply(c, &mut self.tx)
    }
    fn id(&self, f: &Location, n: &str) -> EntryId {
        self.ids.of(&f.child(std::ffi::OsStr::new(n)).unwrap())
    }
    fn rows(&self, f: &Location, ns: &[&str], k: EntryKind) -> Vec<Row> {
        ns.iter()
            .map(|n| Row::of(&entry(f, n, k), &self.ids))
            .collect()
    }
    fn added(&mut self, depth: usize, f: &Location, active: bool, reveal: bool) -> Applied {
        let grouping = self.grouping;
        self.apply(Change::Added(Added {
            depth,
            location: f.clone(),
            show_hidden: false,
            active,
            grouping,
            reveal,
            not_responding: false,
        }))
    }
    fn replace(&mut self, depth: usize, rows: Vec<Row>, marks: Marks) -> Applied {
        let grouping = self.grouping;
        self.apply(Change::Rows {
            depth,
            edit: Edit::Replace(rows),
            marks: Some(marks),
            grouping,
        })
    }
    fn loaded(&mut self, depth: usize, load: Load, marks: Marks) -> Applied {
        let grouping = self.grouping;
        self.apply(Change::Loaded {
            depth,
            load,
            truncated: false,
            marks,
            grouping,
        })
    }
    fn list(&mut self, depth: usize, active: bool, f: &Location, rows: Vec<Row>) -> Applied {
        let a = self.added(depth, f, active, false);
        self.replace(depth, rows, Marks::default());
        self.loaded(depth, Load::Listed, Marks::default());
        a
    }
    fn open(&mut self, d: usize, active: bool) {
        let f = loc(d);
        let r = self.rows(&f, &[&format!("in-{d}")], EntryKind::Directory);
        self.list(d, active, &f, r);
    }
    fn visit(&mut self, f: &Location, ns: &[&str]) -> Applied {
        let r = self.rows(f, ns, EntryKind::File);
        self.list(0, true, f, r)
    }
    fn shows(&self) -> Option<(String, Vec<String>)> {
        let l = self.pane.listing()?;
        Some((
            l.title().into(),
            (0..l.len()).map(|i| l.entry(i).name.into()).collect(),
        ))
    }
    fn selected(&self) -> Vec<EntryId> {
        self.pane
            .collection()
            .selection
            .selected_ids(self.pane.source())
    }
    fn restore_sel(&mut self, cursor: EntryId, anchor: EntryId, selected: Vec<EntryId>) {
        let (s, c) = self.pane.parts_mut();
        let _ = c.selection.restore(&Position {
            cursor: Some(cursor),
            anchor: Some(anchor),
            selected,
            ..Position::default()
        });
        c.note_selection(s);
    }
}

#[test]
fn column_visibility_truncation_hidden_updates_grouping_and_reset() {
    let mut f = Fixture::new();
    let shown = |d| Some((loc(d).display_name(), vec![format!("in-{d}")]));
    f.open(0, true);
    f.open(1, false);
    assert_eq!((f.shows(), f.pane.depth()), (shown(0), Some(0)));

    f.open(1, true);
    f.open(2, true);
    let late = Row::of(&entry(&loc(0), "late", EntryKind::Directory), &f.ids);
    f.apply(Change::Rows {
        depth: 0,
        edit: Edit::Insert(vec![(1, vec![late])]),
        marks: Some(Marks::default()),
        grouping: None,
    });

    assert_eq!(
        f.apply(Change::Truncated {
            len: 2,
            replacing: false,
            active: Some(1)
        }),
        Applied::Entered
    );
    assert_eq!(f.shows(), shown(1));
    let left = f.id(&loc(1), "in-1");
    f.apply(Change::Selection {
        depth: 1,
        marks: mark(left, false),
        reveal: true,
        explicit: false,
        landed: None,
    });
    assert_eq!(
        (
            f.pane.collection().selection.cursor(),
            f.pane.collection().selection.len()
        ),
        (Some(left), 1)
    );

    f.apply(Change::Truncated {
        len: 1,
        replacing: false,
        active: Some(0),
    });
    assert_eq!(
        f.shows(),
        Some((loc(0).display_name(), vec!["in-0".into(), "late".into()]))
    );
    assert_eq!(f.apply(Change::Reset), Applied::Entered);
    assert_eq!((f.shows(), f.pane.source().len()), (None, 0));

    f.grouping = Some(ViewPreferences::default());
    let folder = loc(0);
    f.added(0, &folder, true, false);
    let rows = f.rows(&folder, &["b.txt", "a.png", "c.txt"], EntryKind::File);
    f.replace(0, rows, Marks::default());
    let (b, a, c) = (
        f.id(&folder, "b.txt"),
        f.id(&folder, "a.png"),
        f.id(&folder, "c.txt"),
    );
    assert_eq!(
        (
            f.pane.collection().groups().groups().len(),
            f.pane.neighbour(0, b, 1),
            f.pane.position(0, a)
        ),
        (2, Some(c), Some(1))
    );
    f.grouping = None;
    f.loaded(0, Load::Listed, Marks::default());
    assert!(f.pane.collection().groups().is_empty() && f.pane.neighbour(0, b, 1) == Some(a));
}

#[test]
fn remembered_position_reveal_failed_read_fallbacks_and_reload_restore() {
    let (folder, other) = (loc(0), Location::local("/elsewhere"));

    let mut f = Fixture::new();
    f.grouping = Some(ViewPreferences::default());
    f.visit(&folder, &["b.txt", "a.png", "c.txt"]);
    let (a, b, c) = (
        f.id(&folder, "a.png"),
        f.id(&folder, "b.txt"),
        f.id(&folder, "c.txt"),
    );
    f.pane.select_only(0, c);
    assert_eq!(f.visit(&other, &["x.txt"]), Applied::Entered);
    assert_eq!(
        f.visit(&folder, &["c.txt", "b.txt", "a.png"]),
        Applied::Returned
    );
    assert_eq!(
        (f.pane.collection().selection.cursor(), f.selected()),
        (Some(c), vec![c])
    );

    // Reveal overrides without erasing remembered position; failed read is never remembered.
    f.grouping = None;
    f.visit(&other, &["x.txt"]);
    assert_eq!(f.added(0, &folder, true, true), Applied::Entered);
    assert_eq!(f.pane.collection().selection.cursor(), None);
    f.visit(&other, &["x.txt"]);
    assert_eq!(f.visit(&folder, &["a.png", "b.txt"]), Applied::Returned);

    let mut failed = Fixture::new();
    failed.added(0, &folder, true, false);
    failed.loaded(0, Load::Failed("err".into()), Marks::default());
    failed.visit(&other, &["x.txt"]);
    assert_eq!(failed.visit(&folder, &["a.png"]), Applied::Entered);

    // Vanished cursor falls back to remaining selection; vanished sole entry falls back to row 0.
    f.visit(&folder, &["a.png", "b.txt", "c.txt"]);
    f.restore_sel(c, b, vec![b, c]);
    f.visit(&other, &["x.txt"]);
    assert_eq!(f.visit(&folder, &["a.png", "b.txt"]), Applied::Returned);
    assert_eq!(
        (f.pane.collection().selection.cursor(), f.selected()),
        (Some(b), vec![b])
    );

    f.visit(&folder, &["a.png", "b.txt", "c.txt"]);
    f.pane.select_only(0, c);
    f.visit(&other, &["x.txt"]);
    assert_eq!(f.visit(&folder, &["a.png", "b.txt"]), Applied::Returned);
    assert_eq!(
        (f.pane.collection().selection.cursor(), f.selected()),
        (Some(a), vec![])
    );

    // Reloading arms pending restore, survives burst reload & mid-load selection, preserves keyboard mode, and falls back on vanished entry.
    f.visit(&folder, &["a.png", "b.txt", "c.txt"]);
    f.restore_sel(b, c, vec![b, c]);
    f.pane.parts_mut().1.keyboard_moved();
    assert_eq!(f.apply(Change::Reloading { depth: 0 }), Applied::Within);
    assert!(f.pane.collection().restore_pending() && f.pane.collection().keyboard_mode());
    f.loaded(0, Load::Loading, Marks::default());
    f.replace(0, Vec::new(), Marks::default());
    f.apply(Change::Reloading { depth: 0 });
    let rows = f.rows(&folder, &["a.png", "b.txt", "c.txt"], EntryKind::File);
    f.replace(0, rows, mark(a, false));
    f.apply(Change::Selection {
        depth: 0,
        marks: mark(a, false),
        reveal: true,
        explicit: false,
        landed: None,
    });
    assert!(f.pane.collection().restore_pending());
    f.loaded(
        0,
        Load::Listed,
        Marks {
            cursor: Some(b),
            anchor: Some(c),
            selected: vec![b, c],
            provisional: false,
        },
    );
    assert!(!f.pane.collection().restore_pending() && f.pane.collection().keyboard_mode());
    assert_eq!(
        (f.pane.collection().selection.cursor(), f.selected()),
        (Some(b), vec![b, c])
    );

    f.pane.select_only(0, b);
    f.apply(Change::Reloading { depth: 0 });
    f.loaded(0, Load::Loading, Marks::default());
    f.replace(0, Vec::new(), Marks::default());
    let rows = f.rows(&folder, &["a.png", "c.txt"], EntryKind::File);
    f.replace(0, rows, Marks::default());
    f.loaded(
        0,
        Load::Listed,
        Marks {
            cursor: Some(c),
            ..Marks::default()
        },
    );
    assert_eq!(
        (f.pane.collection().selection.cursor(), f.selected()),
        (Some(c), vec![])
    );
}

#[test]
fn plugin_sort_defers_while_gesture_active_and_preserves_cursor_by_entry_id() {
    use crate::listing::PluginSortPlan;
    use crate::plugins::{
        ComposedDirectoryAnnotation, annotations::compose::ComposedItemAnnotation,
    };
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use strata_core::model::{NameComparison, SortDirection};
    use strata_plugin_ir::ColumnCell;

    let mut f = Fixture::new();
    f.grouping = Some(ViewPreferences::default());
    let folder = loc(0);
    f.visit(&folder, &["a.txt", "b.png", "c.txt"]);
    let (a, c) = (f.id(&folder, "a.txt"), f.id(&folder, "c.txt"));
    f.pane.select_only(0, c);
    assert!(!f.pane.collection().groups().is_empty());

    let col_id = "plugin:test:rank";
    let mut items = BTreeMap::new();
    for (name, rank) in [("a.txt", 10.0), ("b.png", 50.0), ("c.txt", 90.0)] {
        let mut cells = BTreeMap::new();
        cells.insert(
            col_id.to_owned(),
            ColumnCell {
                text: String::new(),
                tone: None,
                color: None,
                muted: false,
                mono: false,
                sort_rank: Some(rank),
                sort_text: None,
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
    let plan = PluginSortPlan {
        column_id: col_id.to_owned(),
        direction: SortDirection::Descending,
        default_sort_rank: None,
        folders_first: false,
        name_comparison: NameComparison::default(),
        annotation: Some(Arc::new(ComposedDirectoryAnnotation {
            columns: Vec::new(),
            header_badges: Vec::new(),
            items,
        })),
    };

    // Deferring (e.g. inline rename or active drag) queues without re-ordering yet.
    let mut tx = rune::Tx::default();
    assert!(!f.pane.set_plugin_sort(0, Some(plan), true, &mut tx));
    assert!(f.pane.has_pending_plugin_sort(0));
    assert!(!f.pane.collection().groups().is_empty());

    // Flushing once gesture ends applies sort, suppresses grouping, and keeps cursor on `c` (now index 0).
    assert!(f.pane.flush_pending_plugin_sort(false, &mut tx));
    assert!(!f.pane.has_pending_plugin_sort(0));
    assert!(f.pane.collection().groups().is_empty());
    assert_eq!(f.pane.source().id_at(0), c);
    assert_eq!(f.pane.source().id_at(2), a);
    assert_eq!(
        (f.pane.collection().selection.cursor(), f.selected()),
        (Some(c), vec![c])
    );
}
