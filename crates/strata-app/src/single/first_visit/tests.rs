// SPDX-License-Identifier: MIT

use strata_components::{
    collection::{element::CollectionState, selection::AnchorRule},
    contract::{EntryId, EntrySource},
};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};

use super::FirstVisit;
use crate::{
    events::{Added, Change, Marks, Moved},
    listing::{Edit, Load, Row},
    pane::Pane,
    slots::Ids,
};

const NAMES: [&str; 3] = ["a", "b", "c"];

fn entry_in(folder: &Location, name: &str) -> FileEntry {
    FileEntry {
        location: Location::local(folder.native_path().expect("local").join(name)),
        thumbnail_path: None,
        native_name: name.into(),
        display_name: name.to_owned(),
        kind: EntryKind::File,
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

#[derive(Clone, Copy)]
enum Step {
    Rows(&'static [&'static str]),
    Loaded(Option<&'static str>),
    Failed,
    Moves(&'static str),
    Touches,
    Relocated,
    Child,
    Closed,
}

fn run_visit(steps: &[Step]) -> Option<String> {
    let (root, renamed) = (Location::local("/root"), Location::local("/renamed"));
    let mut pane = Pane::new("pane", CollectionState::new());
    let mut visit = FirstVisit::default();
    let ids = Ids::default();
    let mut tx = rune::Tx::default();

    let added = |depth, location| {
        Change::Added(Added {
            depth,
            location,
            show_hidden: false,
            active: true,
            grouping: None,
            reveal: false,
            not_responding: false,
        })
    };
    let rows = |depth, dir: &Location, ns: &[&str]| Change::Rows {
        depth,
        edit: Edit::Replace(
            ns.iter()
                .map(|n| Row::of(&entry_in(dir, n), &ids))
                .collect(),
        ),
        marks: Some(Marks::default()),
        grouping: None,
    };
    let loaded = |depth, load, cursor: Option<EntryId>| Change::Loaded {
        depth,
        load,
        truncated: false,
        marks: Marks {
            cursor,
            selected: cursor.into_iter().collect(),
            ..Marks::default()
        },
        grouping: None,
    };
    let apply = |p: &mut Pane, v: &mut FirstVisit, tx: &mut rune::Tx, c: Change| {
        let a = p.apply(c, tx);
        v.follow(a, p);
    };
    let id_of = |name: &str| ids.of(&entry_in(&root, name).location);

    apply(&mut pane, &mut visit, &mut tx, added(0, root.clone()));
    for &step in steps {
        match step {
            Step::Rows(ns) => apply(&mut pane, &mut visit, &mut tx, rows(0, &root, ns)),
            Step::Loaded(c) => apply(
                &mut pane,
                &mut visit,
                &mut tx,
                loaded(0, Load::Listed, c.map(id_of)),
            ),
            Step::Failed => apply(
                &mut pane,
                &mut visit,
                &mut tx,
                loaded(0, Load::Failed("err".into()), None),
            ),
            Step::Moves(name) => {
                let id = id_of(name);
                visit.interrupt();
                let (src, col) = pane.parts_mut();
                let idx = (0..src.len()).find(|i| src.id_at(*i) == id).expect("row");
                let _ = col.selection.move_cursor(src, idx, AnchorRule::Move);
            }
            Step::Touches => visit.interrupt(),
            Step::Child => {
                let child = Location::local("/root/inner");
                let cid = Some(ids.of(&entry_in(&child, "deep").location));
                for c in [
                    added(1, child.clone()),
                    rows(1, &child, &["deep"]),
                    loaded(1, Load::Listed, cid),
                ] {
                    apply(&mut pane, &mut visit, &mut tx, c);
                    let _ = visit.settle(&mut pane, &mut tx);
                }
            }
            Step::Closed => apply(
                &mut pane,
                &mut visit,
                &mut tx,
                Change::Truncated {
                    len: 1,
                    replacing: false,
                    active: Some(0),
                },
            ),
            Step::Relocated => apply(
                &mut pane,
                &mut visit,
                &mut tx,
                Change::Relocated {
                    from_depth: 0,
                    columns: vec![Moved {
                        location: renamed.clone(),
                        rows: NAMES
                            .iter()
                            .map(|n| Row::of(&entry_in(&renamed, n), &ids))
                            .collect(),
                        marks: Marks::default(),
                        grouping: None,
                        not_responding: false,
                    }],
                },
            ),
        }
        let _ = visit.settle(&mut pane, &mut tx);
    }
    let cursor = pane.collection().selection.cursor()?;
    let listing = pane.listing()?;
    Some(listing.entry(listing.index_of(cursor)?).name.to_owned())
}

#[test]
fn first_row_cursor_placement_matrix() {
    use Step::{Child, Closed, Failed, Loaded, Moves, Relocated, Rows, Touches};
    for (case, steps, expected) in [
        (
            "rows then load end",
            &[Rows(&NAMES), Loaded(None)][..],
            Some("a"),
        ),
        ("rows before load end", &[Rows(&NAMES)], None),
        (
            "browser cursor at load",
            &[Rows(&NAMES), Loaded(Some("c"))],
            Some("c"),
        ),
        (
            "move before load end",
            &[Rows(&NAMES), Moves("b"), Loaded(Some("b"))],
            Some("b"),
        ),
        (
            "scroll before load end",
            &[Rows(&NAMES), Touches, Loaded(None)],
            None,
        ),
        (
            "empty gains file later",
            &[Loaded(None), Rows(&NAMES[..1])],
            None,
        ),
        ("failed folder", &[Failed, Rows(&NAMES)], None),
        (
            "relocated no nav",
            &[Rows(&NAMES), Touches, Loaded(None), Relocated],
            None,
        ),
        (
            "closed child restores",
            &[Rows(&NAMES), Touches, Loaded(None), Child, Closed],
            None,
        ),
    ] {
        assert_eq!(run_visit(steps).as_deref(), expected, "{case}");
    }
}
