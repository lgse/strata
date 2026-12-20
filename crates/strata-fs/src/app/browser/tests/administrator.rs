// SPDX-License-Identifier: MIT

use super::*;

const LOCKED: &str = "/fixture/locked";
const ADMIN_LOCKED: &str = "admin:///fixture/locked";

struct LockedFolderSource(bool);

impl FileSource for LockedFolderSource {
    fn offers_administrator_access(&self) -> bool {
        self.0
    }
    fn validate_location(&self, l: &Location) -> Result<(), LocationValidationError> {
        (*l != loc(LOCKED))
            .then_some(())
            .ok_or(LocationValidationError::Inaccessible)
    }
    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        if req.location == loc(LOCKED) {
            emit(DirectoryEvent::Failed {
                request_id: req.id,
                message: "Permission denied".into(),
                refused: false,
                denied: true,
                not_mounted: false,
            });
            return LoadHandle::new(|| {});
        }
        if req.location == loc("/fixture") {
            let rows = vec![
                FileEntry {
                    listable: MetadataValue::Known(false),
                    ..directory_entry(LOCKED)
                },
                FileEntry {
                    listable: MetadataValue::Known(true),
                    ..directory_entry("/fixture/open")
                },
            ];
            emit(batch_event(req.id, rows));
        }
        emit(finish_event(req.id));
        LoadHandle::new(|| {})
    }
}

fn browse(offers: bool) -> (Rc<Browser>, Rc<RefCell<Vec<BrowserEvent>>>) {
    let browser = Browser::new(Rc::new(LockedFolderSource(offers)));
    let events = observe_events(&browser);
    browser.navigate(loc("/fixture"));
    events.borrow_mut().clear();
    (browser, events)
}

#[test]
fn locked_folder_activation_and_selection_offer_or_open_administrator_access() {
    type Action = fn(&Rc<Browser>);
    let routes: [(&str, Action); 3] = [
        ("activate", |b| b.activate(0, 0)),
        ("in_place", |b| b.activate_in_place(0, 0)),
        ("focused", |b| {
            b.select(0, 0);
            b.activate_focused();
        }),
    ];
    for (route, activate) in routes {
        let (browser, _) = browse(true);
        activate(&browser);
        assert_eq!(
            browser.active_location(),
            Some(uri(ADMIN_LOCKED)),
            "{route}"
        );

        let (browser, events) = browse(false);
        activate(&browser);
        assert!(
            has_ev!(
                events,
                BrowserEvent::NavigationRejected {
                    error: LocationValidationError::Inaccessible,
                    ..
                } | BrowserEvent::LoadFailed {
                    administrator: None,
                    ..
                }
            ),
            "{route}"
        );
        assert!(
            !browser
                .active_location()
                .is_some_and(|l| l.is_administrator()),
            "{route}"
        );
    }

    for offers in [true, false] {
        let (browser, events) = browse(offers);
        let expected = offers.then(|| uri(ADMIN_LOCKED));
        browser.select(0, 0);
        browser.show_child(0, loc(LOCKED));
        assert_eq!(browser.location_at(1), Some(loc(LOCKED)));
        assert!(!has_ev!(
            events,
            BrowserEvent::NavigationRejected { .. }
                | BrowserEvent::LocationNavigationRejected { .. }
        ));
        assert!(
            has_ev!(events, BrowserEvent::LoadFailed { depth: 1, administrator, .. } if *administrator == expected)
        );
        assert_eq!(
            browser.column_snapshot(1).and_then(|s| s.administrator),
            expected
        );
        browser.activate(0, 0);
        assert_eq!(browser.active_location() == Some(uri(ADMIN_LOCKED)), offers);
    }
}
