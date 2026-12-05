// SPDX-License-Identifier: MIT

use super::{location_input::listing_file, *};
use crate::{
    model::hidden_names::Leftover,
    services::file_activity::{self, OperationScope},
};

const UUID: &str = "0b4c7e1a-93f2-4d6e-8a51-2f9c0d7b6e34";

fn browsing(listings: &[(&Location, &[String])]) -> (Rc<Browser>, Rc<RefCell<Vec<BrowserEvent>>>) {
    let source = MapSource::default();
    for (dir, names) in listings {
        let entries = names
            .iter()
            .map(|n| {
                let mut e =
                    listing_file(dir.child(OsStr::new(n)).expect("ok"), n, n.starts_with('.'));
                if !n.contains('.') || n.starts_with(".strata-originals-") {
                    e.kind = EntryKind::Directory;
                }
                e
            })
            .collect();
        source.listings.borrow_mut().insert((*dir).clone(), entries);
    }
    let browser = Browser::new(Rc::new(source));
    browser.set_operation_provider(Rc::new(ImmediateOperationProvider));
    let events = observe_events(&browser);
    (browser, events)
}

fn announced(events: &RefCell<Vec<BrowserEvent>>) -> Vec<(usize, bool)> {
    events
        .borrow()
        .iter()
        .filter_map(|e| match e {
            BrowserEvent::LeftoversChanged { depth, announce } => Some((*depth, *announce)),
            _ => None,
        })
        .collect()
}

fn surfaced(browser: &Browser, depth: usize) -> Vec<(String, Leftover)> {
    browser
        .column_leftovers(depth)
        .into_iter()
        .map(|(e, k)| (e.display_name, k))
        .collect()
}

fn hidden(prefix: &str) -> String {
    format!("{prefix}{UUID}")
}

#[test]
fn leftovers_activity_scoping_surfacing_sweeping_peeks_and_once_per_session() {
    let _serial = lock_async();

    // 1. Active operations defer leftovers only in affected folders (write, rename, gvfs).
    for (row, base, writes_into, renames, during, after) in [
        (
            "parent",
            "/leftovers-wait",
            Some(0),
            None,
            vec![(1, false)],
            vec![(0, true)],
        ),
        (
            "rename",
            "/leftovers-wait",
            None,
            Some(0),
            vec![],
            vec![(0, true), (1, false)],
        ),
        (
            "gvfs",
            "sftp://host/leftovers-wait",
            Some(0),
            None,
            vec![(1, false)],
            vec![(0, true)],
        ),
    ] {
        let parent = any_loc(&format!("{base}/{row}"));
        let child = parent.child(OsStr::new("child")).expect("ok");
        let (originals, stage) = (hidden(".strata-originals-"), hidden(".strata-copy-"));
        let (browser, events) = browsing(&[
            (&parent, &[originals, "notes.txt".into(), "child".into()]),
            (&child, &[stage]),
        ]);
        let cols = [parent.clone(), child.clone()];
        let act = file_activity::begin(OperationScope {
            roots: renames
                .map(|d: usize| cols[d].native_path().expect("ok").to_path_buf())
                .into_iter()
                .collect(),
            folders: Vec::new(),
        });
        if let Some(d) = writes_into {
            act.include_folder(&cols[d]);
        }
        browser.navigate(parent);
        browser.show_child(0, child);
        assert_eq!(announced(&events), during, "{row}");
        let busy: Vec<_> = cols.iter().map(Browser::leftovers_busy).collect();
        let exp_busy: Vec<_> = (0..2)
            .map(|d| !during.iter().any(|(s, _)| *s == d))
            .collect();
        assert_eq!(busy, exp_busy, "{row}");
        events.borrow_mut().clear();
        drop(act);
        assert_eq!(announced(&events), after, "{row}");
        assert_eq!(
            (surfaced(&browser, 0).len(), surfaced(&browser, 1).len()),
            (1, 1),
            "{row}"
        );
    }

    // 2. Surfacing, probe sweeping, chooser/trash/recent filtering, and sort stability.
    let (probe, stage, replaced, legacy) = (
        hidden(".strata-probe-"),
        hidden(".strata-copy-"),
        hidden(".strata-replaced-"),
        ".strata-replacement-aB3xY9".to_owned(),
    );
    let names = [
        probe.clone(),
        stage.clone(),
        replaced.clone(),
        legacy.clone(),
        ".nfs000000000000001a00000002".into(),
        ".strata-copy-notes".into(),
        "report.txt".into(),
    ];
    let all = vec![
        (stage, Leftover::IncompleteCopy),
        (replaced, Leftover::Original),
        (legacy, Leftover::MaybeOriginal),
    ];
    for (path, chooser, resort, exp, swept) in [
        ("/leftovers-listed/local", false, true, true, true),
        ("sftp://host/leftovers-listed", false, false, true, false),
        ("/leftovers-listed/chooser", true, false, false, false),
        ("trash:///leftovers-listed", false, false, false, false),
        ("recent:///leftovers-listed", false, false, false, false),
    ] {
        let l = any_loc(path);
        let (browser, events) = browsing(&[(&l, &names)]);
        browser.set_chooser_mode(chooser);
        SWEPT_PROBES.with_borrow_mut(Vec::clear);
        browser.navigate(l.clone());
        if resort {
            browser.set_sort_direction(0, SortDirection::Descending);
            pump_until(|| finish_count(&events) == 1 && browser.sort_resync_settled());
        }
        let mut shown = surfaced(&browser, 0);
        shown.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(shown, if exp { all.clone() } else { Vec::new() }, "{path}");
        assert_eq!(
            announced(&events),
            if exp { vec![(0, true)] } else { vec![] },
            "{path}"
        );
        let got_swept = SWEPT_PROBES.with_borrow_mut(std::mem::take);
        assert_eq!(
            got_swept,
            if swept {
                vec![(l, vec![OsString::from(&probe)])]
            } else {
                vec![]
            },
            "{path}"
        );
    }

    // 3. Peek announces nothing; show_child does; originals announce once per session & incomplete copies never announce.
    let (parent, copies, elsewhere) = (
        any_loc("/leftovers-once"),
        any_loc("/leftovers-once/copies"),
        any_loc("/leftovers-once/else"),
    );
    let child = parent.child(OsStr::new("album")).expect("ok");
    let merge = hidden(".strata-merge-");
    let (browser, events) = browsing(&[
        (&parent, &["album".into()]),
        (&child, &[merge.clone(), "track.flac".into()]),
        (&copies, &[hidden(".strata-extraction-")]),
        (&elsewhere, &["notes.txt".into()]),
    ]);
    browser.navigate(parent);
    browser.begin_peek(0, child.clone());
    assert!(announced(&events).is_empty());
    browser.close_peek();
    browser.show_child(0, child.clone());
    assert_eq!(announced(&events), [(1, true)]);
    assert_eq!(surfaced(&browser, 1), [(merge, Leftover::MergeOriginals)]);
    events.borrow_mut().clear();
    browser.navigate(elsewhere);
    browser.navigate(child);
    browser.navigate(copies);
    assert_eq!(announced(&events), [(0, false), (0, false)]);
}
