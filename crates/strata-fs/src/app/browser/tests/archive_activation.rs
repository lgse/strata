// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn archive_activation_routes_extract_vs_open_by_mode_and_entry_kind() {
    let browser = Browser::new(Rc::new(ArchiveFileSource));
    let events = observe_events(&browser);
    browser.navigate(loc("/fixture"));
    let zip = loc("/fixture/archive.zip");

    let routes: [fn(&Rc<Browser>); 4] = [
        |b| b.activate(0, 0),
        |b| b.activate_in_place(0, 0),
        |b| {
            b.select(0, 0);
            b.activate_focused();
        },
        |b| {
            b.select(0, 0);
            b.activate_focused_in_place();
        },
    ];
    for route in routes {
        events.borrow_mut().clear();
        route(&browser);
        assert!(has_ev!(events, BrowserEvent::ExtractRequested { entry } if entry.location == zip));
    }

    // Non-archive, remote archive, and non-file socket.zip open externally instead of extracting.
    for (pos, expected) in [
        (1, loc("/fixture/notes.txt")),
        (2, uri("sftp://example.com/remote-archive.zip")),
        (3, loc("/fixture/socket.zip")),
    ] {
        events.borrow_mut().clear();
        browser.activate(0, pos);
        assert!(!has_ev!(events, BrowserEvent::ExtractRequested { .. }));
        assert!(has_ev!(events, BrowserEvent::OpenRequested { location } if *location == expected));
    }

    // Chooser mode opens recognized local archive for selection instead of extracting.
    browser.set_chooser_mode(true);
    events.borrow_mut().clear();
    browser.activate(0, 0);
    assert!(has_ev!(events, BrowserEvent::OpenRequested { location } if *location == zip));
}
