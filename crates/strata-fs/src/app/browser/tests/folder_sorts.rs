// SPDX-License-Identifier: MIT

use super::*;
use crate::{app::navigation::FolderSortResolver, model::FolderSort};

type SavedSorts = Rc<RefCell<HashMap<Location, FolderSort>>>;
type ReportedSorts = Rc<RefCell<Vec<(Location, SortKey, SortDirection)>>>;

fn saved_sort(key: SortKey, dir: SortDirection) -> FolderSort {
    FolderSort::Saved(key, dir, crate::model::NameComparison::default())
}

fn resolver(saved: &SavedSorts) -> FolderSortResolver {
    let saved = saved.clone();
    Rc::new(move |l: &Location, _| {
        saved
            .borrow()
            .get(l)
            .copied()
            .unwrap_or(FolderSort::Default)
    })
}

fn remembering_browser(
    source: Rc<dyn FileSource>,
    saved: &SavedSorts,
) -> (Rc<Browser>, ReportedSorts) {
    let browser = Browser::with_preferences(source, ViewPreferences::default());
    browser.set_folder_sorts(Some(resolver(saved)));
    let reported = Rc::new(RefCell::new(Vec::new()));
    let obs = reported.clone();
    browser.observe(move |e| {
        if let BrowserEvent::FolderSortChosen {
            location,
            sort_key,
            sort_direction,
            ..
        } = e
        {
            obs.borrow_mut()
                .push((location.clone(), *sort_key, *sort_direction));
        }
    });
    (browser, reported)
}

pub(super) fn poll_until(condition: impl Fn() -> bool) {
    let dl = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let ctx = glib::MainContext::default();
    while !condition() {
        assert!(std::time::Instant::now() < dl, "timed out");
        if !ctx.iteration(false) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

fn wait_settled(browser: &Browser, cond: impl Fn() -> bool) {
    poll_until(|| cond() && browser.sort_resync_settled());
}

fn sorting(browser: &Browser, depth: usize) -> Option<(SortKey, SortDirection)> {
    browser.column_preferences(depth).map(|p| p.sort())
}

#[test]
fn remembered_sorts_isolation_unremembered_resync_and_abandoned_metadata() {
    let _serial = lock_async();
    let (asc, desc) = (SortDirection::Ascending, SortDirection::Descending);
    let saved: SavedSorts = Rc::new(RefCell::new(HashMap::from([(
        loc("/fixture"),
        saved_sort(SortKey::Size, desc),
    )])));
    let (browser, reported) = remembering_browser(Rc::new(RestoredSortingSource), &saved);
    browser.navigate(loc("/fixture"));
    browser.descend(0, loc("/fixture/child"));
    assert_eq!(sorting(&browser, 0), Some((SortKey::Size, desc)));
    assert_eq!(column_names(&browser, 0), ["large", "small"]);
    assert_eq!(sorting(&browser, 1), Some((SortKey::Name, asc)));

    browser.set_sort(1, SortKey::Type, desc);
    wait_settled(&browser, || {
        sorting(&browser, 1) == Some((SortKey::Type, desc))
    });
    assert_eq!(
        *reported.borrow(),
        [(loc("/fixture/child"), SortKey::Type, desc)]
    );
    assert_eq!(browser.preferences(), ViewPreferences::default());
    browser.descend(1, loc("/fixture/child/next"));
    assert_eq!(sorting(&browser, 2), Some((SortKey::Name, asc)));

    // Sort chosen just before replacing depth 1 is neither saved nor carried over.
    let (browser, reported) = remembering_browser(
        Rc::new(ScriptedSource::scripted(vec!["alpha", "beta"], vec![])),
        &Rc::default(),
    );
    browser.navigate(loc("/fixture"));
    browser.descend(0, loc("/fixture/chosen"));
    browser.set_sort(1, SortKey::Type, desc);
    browser.descend(0, loc("/fixture/other"));
    wait_settled(&browser, || {
        browser
            .pending_sorts
            .borrow()
            .get(&1)
            .is_none_or(|s| s.applied)
    });
    assert_eq!(sorting(&browser, 1), Some((SortKey::Name, asc)));
    assert!(reported.borrow().is_empty());

    // 1. Saved/default changes resync open columns while Unremembered columns keep their sort.
    let share = uri("smb://host/share");
    let saved: SavedSorts = Rc::new(RefCell::new(HashMap::from([(
        share.clone(),
        FolderSort::Unremembered,
    )])));
    let (folder, reported) = remembering_browser(Rc::new(RestoredSortingSource), &saved);
    let (remote, _) = remembering_browser(Rc::new(FakeFileSource), &saved);
    folder.navigate(loc("/fixture"));
    remote.navigate(share);
    remote.set_sort(0, SortKey::Type, asc);
    wait_settled(&remote, || {
        sorting(&remote, 0) == Some((SortKey::Type, asc))
    });
    saved
        .borrow_mut()
        .insert(loc("/fixture"), saved_sort(SortKey::Type, desc));
    folder.resync_column_sorts();
    wait_settled(&folder, || {
        sorting(&folder, 0) == Some((SortKey::Type, desc))
    });
    saved.borrow_mut().remove(&loc("/fixture"));
    let defaults = ViewPreferences {
        sort_direction: desc,
        ..Default::default()
    };
    for b in [&folder, &remote] {
        b.apply_default_preferences(defaults);
    }
    wait_settled(&folder, || {
        sorting(&folder, 0) == Some((SortKey::Name, desc))
    });
    assert_eq!(sorting(&remote, 0), Some((SortKey::Type, asc)));
    assert!(reported.borrow().is_empty());

    // Abandoned resync for missing metadata settles cleanly and allows subsequent chosen sort.
    let (browser, reported) = remembering_browser(Rc::new(FakeFileSource), &Rc::default());
    let events = observe_events(&browser);
    browser.navigate(loc("/fixture"));
    browser.apply_default_preferences(ViewPreferences {
        sort_key: SortKey::Size,
        ..Default::default()
    });
    wait_settled(&browser, || true);
    assert_eq!(finish_count(&events), 1);
    browser.set_sort(0, SortKey::Type, desc);
    wait_settled(&browser, || {
        sorting(&browser, 0) == Some((SortKey::Type, desc))
    });
    assert_eq!(reported.borrow().len(), 1);
}

#[test]
fn resync_races_folders_first_global_defaults_remote_resort_and_unsorted() {
    let _serial = lock_async();
    let desc = SortDirection::Descending;

    // Resync retries when superseded by another column's chosen sort, and waits for publishing 600-row sort.
    let saved = SavedSorts::default();
    let (browser, _) = remembering_browser(Rc::new(FakeFileSource), &saved);
    let (saved_cb, started) = (saved.clone(), Rc::new(Cell::new(false)));
    let st = started.clone();
    browser.observe(move |e| match e {
        BrowserEvent::FolderSortChosen {
            location,
            sort_key,
            sort_direction,
            ..
        } => {
            saved_cb
                .borrow_mut()
                .insert(location.clone(), saved_sort(*sort_key, *sort_direction));
        }
        BrowserEvent::SortingStarted { depth: 0 } => st.set(true),
        _ => {}
    });
    browser.navigate(loc("/fixture"));
    browser.descend(0, loc("/fixture/child"));
    saved
        .borrow_mut()
        .insert(loc("/fixture"), saved_sort(SortKey::Name, desc));
    browser.resync_column_sorts();
    poll_until(|| started.get());
    browser.set_sort(1, SortKey::Type, desc);
    wait_settled(&browser, || {
        sorting(&browser, 0) == Some((SortKey::Name, desc))
            && sorting(&browser, 1) == Some((SortKey::Type, desc))
    });

    let captured = CapturedLoad::default();
    let saved = SavedSorts::default();
    let src = Rc::new(BatchReplaySource {
        captured: captured.clone(),
    });
    let (browser, _) = remembering_browser(src, &saved);
    browser.navigate(loc("/fixture"));
    let (id, emit) = captured.borrow().clone().expect("ok");
    let rows: Vec<_> = (0..600)
        .map(|i| batch_entry(&format!("entry-{i:03}")))
        .collect();
    emit(batch_event(id, rows));
    emit(finish_event(id));
    wait_settled(&browser, || browser.staged_publishes.borrow().is_empty());
    let events = observe_events(&browser);
    browser.set_sort(0, SortKey::Type, desc);
    poll_until(|| browser.publishing_sort(0));
    saved
        .borrow_mut()
        .insert(loc("/fixture"), saved_sort(SortKey::Name, desc));
    browser.resync_column_sorts();
    wait_settled(&browser, || {
        sorting(&browser, 0) == Some((SortKey::Name, desc))
            && browser.staged_publishes.borrow().is_empty()
    });
    assert_eq!(finish_count(&events), 2);

    // folders_first is app-wide and resorts open + loading remote columns; without folder sorts, chosen sort becomes default; Unsorted reloads discovery order.
    let browser = Browser::new(Rc::new(FakeFileSource));
    browser.navigate(loc("/fixture"));
    browser.descend(0, loc("/fixture/child"));
    browser.set_folders_first(1, false);
    wait_settled(&browser, || {
        (0..2).all(|d| {
            browser
                .column_preferences(d)
                .is_some_and(|p| !p.folders_first)
        })
    });
    assert!(!browser.preferences().folders_first);
    browser.toggle_hidden_last(1);
    wait_settled(&browser, || {
        (0..2).all(|d| browser.column_preferences(d).is_some_and(|p| p.hidden_last))
    });
    browser.set_sort(0, SortKey::Type, desc);
    wait_settled(&browser, || {
        sorting(&browser, 0) == Some((SortKey::Type, desc))
    });
    browser.descend(1, loc("/fixture/child/next"));
    assert_eq!(sorting(&browser, 2), Some((SortKey::Type, desc)));

    let captured = CapturedLoad::default();
    let src = Rc::new(BatchReplaySource {
        captured: captured.clone(),
    });
    let (browser, _) = remembering_browser(src, &Rc::default());
    browser.navigate(uri("sftp://example.test/root"));
    let (id, emit) = captured.borrow().clone().expect("ok");
    let item = |n: &str, k| entry_at(uri(&format!("sftp://example.test/root/{n}")), k);
    emit(batch_event(
        id,
        vec![item("a", EntryKind::File), item("b", EntryKind::Directory)],
    ));
    browser.flush_coalesced_capped(Some(0));
    assert_eq!(column_names(&browser, 0), ["b", "a"]);
    browser.set_folders_first(0, false);
    wait_settled(&browser, || column_names(&browser, 0) == ["a", "b"]);
    emit(batch_event(
        id,
        vec![item("c", EntryKind::File), item("d", EntryKind::Directory)],
    ));
    emit(finish_event(id));
    browser.flush_coalesced_capped(Some(0));
    assert_eq!(column_names(&browser, 0), ["a", "b", "c", "d"]);

    let browser = Browser::new(Rc::new(RestoredSortingSource));
    browser.navigate(loc("/fixture"));
    browser.set_sort_key(0, SortKey::Unsorted);
    wait_settled(&browser, || column_names(&browser, 0) == ["small", "large"]);
    browser.set_sort_key(0, SortKey::Name);
    wait_settled(&browser, || column_names(&browser, 0) == ["large", "small"]);
}
