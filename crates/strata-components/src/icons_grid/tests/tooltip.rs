// SPDX-License-Identifier: MIT

use rune::{Cx, Env, Runtime, col, el};
use strata_kit::look::Look;

use crate::collection::element::{Collection, CollectionState, RowMarks, Slot};
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource};
use crate::icons_grid::{IconsGrid, IconsGridState, IconsParts};

const LONG_NAME: &str = "2026-10-07-release-candidate-build-final-v3-with-a-very-long-tail.tar.gz";

struct Host {
    src: ListSource,
    coll: CollectionState,
    grid: IconsGridState,
    look: Look,
    date: Option<String>,
    version: u64,
    marks: RowMarks,
    renaming: Option<EntryId>,
}

fn runtime(date: Option<&str>) -> Runtime<Host> {
    let host = Host {
        src: ListSource::new(vec![
            ListEntry::new(EntryId::new(1), "note.txt", EntryKind::File, ""),
            ListEntry::new(EntryId::new(2), LONG_NAME, EntryKind::File, ""),
        ]),
        coll: CollectionState::new(),
        grid: IconsGridState::new(),
        look: Look::fallback(false),
        date: date.map(str::to_owned),
        version: 1,
        marks: RowMarks::default(),
        renaming: None,
    };
    let mut rt = Runtime::new(
        host,
        |s: &Host, _: &mut Cx<Host>| {
            let g = IconsGrid::new(
                "grid",
                |_: &Host| {
                    Collection::new(
                        "grid",
                        |s: &Host| (&s.src, &s.coll),
                        |s: &mut Host| (&s.src, &mut s.coll),
                        |s: &Host| &s.look,
                        |_: &Host| 1,
                    )
                    .marks(|s: &Host, _| s.marks)
                    .rename(
                        |s: &Host| s.renaming,
                        Slot::pure(|_, _| el().key("rename-editor").w(80.0).h(20.0)),
                    )
                },
                |s: &Host| IconsParts {
                    source: &s.src,
                    collection: &s.coll,
                    grid: &s.grid,
                    size: 64.0,
                    listing: 1,
                    look: &s.look,
                    thumbs: None,
                },
                |s: &mut Host| &mut s.grid,
            )
            .tooltip(
                |s: &Host, _| s.version,
                |s: &Host, rcx, truncated| match s.date.as_deref().filter(|d| !d.is_empty()) {
                    Some(d) => Some(format!("{}\n{d}", rcx.entry.name)),
                    None if truncated => Some(rcx.entry.name.to_owned()),
                    None => None,
                },
            );
            col().size(420.0, 300.0).child(g.build(s))
        },
        (420.0, 300.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn hover_icon(rt: &mut Runtime<Host>, row: &str) -> Option<String> {
    let suffix = format!("{row}/icon");
    let r = rt
        .elements()
        .into_iter()
        .find(|e| e.path.ends_with(&suffix))
        .unwrap()
        .rect;
    rt.pointer_move(r[0] + r[2] * 0.5, r[1] + r[3] * 0.5);
    rt.frame(1.0 / 60.0);
    rt.frame(crate::tooltip::ENTRY_DELAY_SECS + 0.1);
    rt.help_tooltip().map(|(text, _)| text.to_owned())
}

#[test]
fn icons_tile_tooltip_lifecycle_truncation_and_suppression() {
    let mut rt = runtime(None);
    assert_eq!(hover_icon(&mut rt, "row-1"), None);
    let r2 = rt
        .elements()
        .into_iter()
        .find(|e| e.path.ends_with("row-2/icon"))
        .unwrap()
        .rect;
    rt.pointer_move(r2[0] + r2[2] * 0.5, r2[1] + r2[3] * 0.5);
    rt.frame(1.0 / 60.0);
    rt.frame(rt.help_delay + 0.1);
    assert_eq!(
        rt.help_tooltip(),
        None,
        "icons tile waits 900 ms before opening"
    );
    rt.frame(crate::tooltip::ENTRY_DELAY_SECS);
    assert_eq!(rt.help_tooltip().map(|(t, _)| t), Some(LONG_NAME));

    let mut rt = runtime(Some("2026-11-12 09:00"));
    assert_eq!(
        hover_icon(&mut rt, "row-1").as_deref(),
        Some("note.txt\n2026-11-12 09:00")
    );
    rt.state.date = Some("Nov 12, 2026".into());
    rt.state.version = 2;
    rt.frame(1.0 / 60.0);
    assert_eq!(
        hover_icon(&mut rt, "row-1").as_deref(),
        Some("note.txt\nNov 12, 2026")
    );

    rt.state.marks.dragging = true;
    rt.frame(1.0 / 60.0);
    assert_eq!(hover_icon(&mut rt, "row-1"), None);
    rt.state.marks.dragging = false;
    rt.state.renaming = Some(EntryId::new(1));
    rt.frame(1.0 / 60.0);
    assert_eq!(hover_icon(&mut rt, "row-1"), None);
    rt.state.renaming = None;
    rt.frame(1.0 / 60.0);
    assert_eq!(
        hover_icon(&mut rt, "row-1").as_deref(),
        Some("note.txt\nNov 12, 2026")
    );

    // Keyboard navigation suppresses tooltip while preserving accessible name.
    rt.update(|s, _| s.coll.keyboard_moved());
    rt.frame(1.0 / 60.0);
    rt.frame(crate::tooltip::ENTRY_DELAY_SECS + 0.1);
    assert_eq!(rt.help_tooltip(), None);
    assert!(
        rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some("note.txt"))
    );
}
