// SPDX-License-Identifier: MIT

use std::os::unix::ffi::OsStringExt;

use super::{
    location_input::{listing_file, selected_locations},
    *,
};

fn file(path: &str) -> FileEntry {
    listing_file(any_loc(path), path.rsplit('/').next().expect("ok"), false)
}

fn reveal_browser(
    dirs: Vec<(&str, Vec<FileEntry>)>,
    unmounted: Option<&str>,
) -> (Rc<Browser>, Rc<RefCell<Vec<BrowserEvent>>>, Rc<MapSource>) {
    let source = Rc::new(MapSource {
        listings: RefCell::new(dirs.into_iter().map(|(d, e)| (any_loc(d), e)).collect()),
        unmounted: unmounted.map(any_loc),
        missing_if_absent: false,
    });
    let browser = Browser::new(source.clone());
    let events = observe_events(&browser);
    (browser, events, source)
}

#[test]
fn reveal_locations_exact_matching_multi_open_parent_mount_round_trip_and_cancel() {
    // 1. Exact non-UTF-8 location matching (not colliding display_name).
    let colliding = |bytes: &[u8]| {
        let name = OsString::from_vec(bytes.to_vec());
        let mut e = listing_file(
            Location::local(Path::new("/fixture").join(&name)),
            "bad\u{FFFD}name.txt",
            false,
        );
        e.native_name = name;
        e
    };
    let req = colliding(b"bad\xe9name.txt");
    let (browser, ..) = reveal_browser(
        vec![("/fixture", vec![colliding(b"bad\xe8name.txt"), req.clone()])],
        None,
    );
    browser.navigate(loc("/start"));
    browser.reveal_locations(loc("/fixture"), vec![req.location.clone()]);
    assert_eq!(selected_locations(&browser), [req.location]);
    assert_eq!(
        browser.focused_entry().map(|e| e.native_name),
        Some(req.native_name)
    );

    // 2. Multi-target focuses first requested; missing sibling does not fail; open parent closes child & reloads if unlisted.
    let (browser, events, source) = reveal_browser(
        vec![
            (
                "/fixture",
                vec![
                    file("/fixture/a.txt"),
                    file("/fixture/b.txt"),
                    file("/fixture/sub"),
                ],
            ),
            ("/fixture/sub", vec![file("/fixture/sub/x")]),
        ],
        None,
    );
    browser.navigate(loc("/start"));
    browser.reveal_locations(
        loc("/fixture"),
        vec![
            loc("/fixture/b.txt"),
            loc("/fixture/missing.txt"),
            loc("/fixture/a.txt"),
        ],
    );
    assert_eq!(
        selected_locations(&browser),
        [loc("/fixture/a.txt"), loc("/fixture/b.txt")]
    );
    assert_eq!(
        browser.focused_entry().map(|e| e.location),
        Some(loc("/fixture/b.txt"))
    );
    assert!(!has_ev!(events, BrowserEvent::LocationRevealFailed { .. }));

    browser.descend(0, loc("/fixture/sub"));
    events.borrow_mut().clear();
    assert!(browser.reveal_locations(
        loc("/fixture"),
        vec![loc("/fixture/b.txt"), loc("/fixture/a.txt")]
    ));
    assert_eq!(
        (browser.active_depth(), browser.location_at(1)),
        (Some(0), None)
    );
    assert!(!has_ev!(
        events,
        BrowserEvent::Reset | BrowserEvent::ColumnAdded { .. }
    ));

    source.listings.borrow_mut().insert(
        loc("/fixture"),
        vec![file("/fixture/a.txt"), file("/fixture/copy.txt")],
    );
    assert!(!browser.reveal_locations(
        loc("/fixture"),
        vec![loc("/fixture/copy.txt"), loc("/fixture/a.txt")]
    ));
    assert_eq!(
        selected_locations(&browser),
        [loc("/fixture/a.txt"), loc("/fixture/copy.txt")]
    );

    // 3. Mount round-trip preserves deferred reveal; descend_revealing selects in child column.
    let share = "sftp://host/share";
    let (browser, events, _) = reveal_browser(
        vec![
            (
                share,
                vec![
                    file("sftp://host/share/report.pdf"),
                    file("sftp://host/share/sub"),
                ],
            ),
            (
                "sftp://host/share/sub",
                vec![
                    file("sftp://host/share/sub/w"),
                    file("sftp://host/share/sub/x"),
                ],
            ),
        ],
        Some(share),
    );
    browser.reveal_locations(uri(share), vec![uri("sftp://host/share/report.pdf")]);
    assert!(has_ev!(
        events,
        BrowserEvent::LocationNavigationRejected {
            error: LocationValidationError::NotMounted(_),
            ..
        }
    ));
    browser.navigate(uri(share));
    assert_eq!(
        selected_locations(&browser),
        [uri("sftp://host/share/report.pdf")]
    );
    assert!(browser.deferred_reveal.borrow().is_none());
    browser.descend_revealing(
        0,
        uri("sftp://host/share/sub"),
        vec![uri("sftp://host/share/sub/x")],
    );
    assert_eq!(browser.location_at(1), Some(uri("sftp://host/share/sub")));
    assert_eq!(
        selected_locations(&browser),
        [uri("sftp://host/share/sub/x")]
    );

    // 4. Moving cursor cancels pending reveal awaiting later remote batches.
    let _serial = lock_async();
    let mut src = ScriptedSource::manual(vec![], vec![]);
    src.uri_base = Some("sftp://host/share");
    let (browser, events, source) = scripted_browser(src);
    let [a, b, c] = ["a", "b", "c"].map(|n| source.entry_location(n));
    browser.reveal_locations(uri("sftp://host/share"), vec![c.clone(), a.clone()]);
    let (id, emit) = source.enumerate_calls.borrow()[0].clone();
    emit(batch_event(
        id,
        vec![
            source.listed_entry("a", false),
            source.listed_entry("b", false),
        ],
    ));
    assert_eq!(selected_locations(&browser), [a]);
    browser.place_cursor(0, 1, None);
    events.borrow_mut().clear();
    emit(batch_event(id, vec![source.listed_entry("c", false)]));
    emit(finish_event(id));
    assert_eq!(browser.focused_entry().map(|e| e.location), Some(b));
    assert!(!selected_locations(&browser).contains(&c));
    assert!(!has_ev!(
        events,
        BrowserEvent::SelectionSetChanged {
            take_focus: true,
            ..
        }
    ));
}
