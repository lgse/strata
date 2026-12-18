// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn boundary_worker_validation_retry_cancellation_and_recent() {
    struct BoundarySource(RecordingFileSource);
    impl FileSource for BoundarySource {
        fn allows_navigation(&self, l: &Location) -> bool {
            l.native_path()
                .is_some_and(|p| p.starts_with("/fixture/device"))
        }
        fn validate_location(&self, l: &Location) -> Result<(), LocationValidationError> {
            self.0.validate_location(l)
        }
        fn enumerate(&self, r: DirectoryRequest, e: DirectoryEmit) -> LoadHandle {
            self.0.enumerate(r, e)
        }
    }
    let reqs = Rc::new(Cell::new(0));
    let browser = Browser::new(Rc::new(BoundarySource(RecordingFileSource {
        request_count: reqs.clone(),
    })));
    let (root, child, outside) = (
        loc("/fixture/device"),
        loc("/fixture/device/child"),
        loc("/fixture/outside"),
    );
    browser.navigate(root.clone());
    assert!(!browser.can_go_parent());
    browser.parent();
    browser.navigate(outside.clone());
    browser.descend(0, outside.clone());
    browser.show_child(0, outside);
    assert_eq!(browser.active_location(), Some(root.clone()));
    assert_eq!(reqs.get(), 1);
    browser.navigate(child.clone());
    assert!(browser.can_go_parent());
    browser.parent();
    browser.back();
    assert_eq!(browser.active_location(), Some(child));
    browser.forward();
    assert_eq!(browser.active_location(), Some(root));

    // Local folders validate off-caller; show_child skips validation.
    let (browser, _, tree) = folder_browser(FolderTree::default());
    tree.hold_validation.set(true);
    let (child, shown, typed) = (
        loc("/fixture/child"),
        loc("/fixture/child/shown"),
        loc("/elsewhere"),
    );
    browser.navigate(loc("/fixture"));
    browser.descend(0, child.clone());
    assert_eq!(browser.location_at(1), None);
    tree.answer_validation(&child);
    assert_eq!(browser.location_at(1), Some(child.clone()));
    let gen_before_show = browser.navigation_generation();
    browser.show_child(1, shown.clone());
    assert!(tree.validations.borrow().is_empty());
    assert_eq!(browser.location_at(2), Some(shown));
    assert_eq!(browser.navigation_generation(), gen_before_show);
    assert_eq!(browser.navigate_input("/elsewhere"), Ok(()));
    assert_eq!(browser.active_location(), Some(child));
    tree.answer_validation(&typed);
    assert_eq!(browser.active_location(), Some(typed));

    // Retry preserves history without Reset; duplicate navigate is noop; navigating away cancels previous.
    let attempts = Rc::new(Cell::new(0));
    let browser = Browser::new(Rc::new(RetryFileSource {
        attempts: attempts.clone(),
    }));
    let events = observe_events(&browser);
    browser.navigate(loc("/fixture"));
    assert_eq!(
        browser.column_snapshot(0).expect("ok").error.as_deref(),
        Some("temporarily unavailable")
    );
    events.borrow_mut().clear();
    browser.retry_column(0);
    assert_eq!(attempts.get(), 2);
    assert!(has_ev!(events, BrowserEvent::ColumnReloaded { depth: 0 }));
    assert!(!has_ev!(events, BrowserEvent::Reset));

    let cancels = Rc::new(Cell::new(0));
    let browser = Browser::new(Rc::new(TrackingFileSource {
        cancellations: cancels.clone(),
    }));
    let events = observe_events(&browser);
    browser.navigate(uri("trash:///"));
    browser.navigate(uri("trash:///"));
    assert_eq!(cancels.get(), 0);
    assert_eq!(count_ev!(events, BrowserEvent::Reset), 1);
    browser.navigate(loc("/second"));
    assert_eq!(cancels.get(), 1);

    // Recent is parentless.
    let browser = Browser::new(Rc::new(ScriptedSource::scripted(vec!["t.txt"], vec![])));
    browser.navigate(uri("recent:///"));
    assert!(!browser.can_go_parent());
}

#[test]
fn peek_pointer_keyboard_escape_and_file_preview_open_navigation() {
    // Peek streams without history, commits with history, and skips already-open child.
    let browser = Browser::new(Rc::new(FakeFileSource));
    let events = observe_events(&browser);
    let child = loc("/fixture/child");
    browser.navigate(loc("/fixture"));
    browser.begin_peek(0, child.clone());
    assert!(has_ev!(events, BrowserEvent::PeekEntriesAdded { entries } if entries.len() == 1));
    assert!(has_ev!(events, BrowserEvent::PeekFinished));
    browser.back();
    assert_eq!(count_ev!(events, BrowserEvent::Reset), 1);
    browser.begin_peek(0, child.clone());
    browser.commit_peek();
    assert_eq!(browser.location_at(1), Some(child.clone()));
    events.borrow_mut().clear();
    browser.begin_peek(0, child);
    assert!(!has_ev!(events, BrowserEvent::PeekStarted { .. }));

    // Preview toggle, activate focusing open column, Escape precedence, and in-place replace.
    let browser = Browser::new(Rc::new(FakeFileSource));
    let events = observe_events(&browser);
    let loader = browser.clone();
    browser.observe(move |e| {
        if matches!(e, BrowserEvent::ColumnAdded { depth: 0, .. }) {
            loader.select_first_on_load(0);
        }
    });
    browser.navigate(loc("/fixture"));
    assert_eq!(browser.selected_positions(0), [0]);
    browser.preview(0, 0);
    assert_eq!(browser.active_depth(), Some(1));
    browser.preview(0, 0);
    assert_eq!(browser.active_depth(), Some(0));
    browser.activate(0, 0);
    browser.focus_parent();
    events.borrow_mut().clear();
    browser.activate(0, 0);
    assert_eq!(browser.active_depth(), Some(1));
    assert!(!has_ev!(
        events,
        BrowserEvent::ColumnsTruncated { .. } | BrowserEvent::ColumnAdded { .. }
    ));
    browser.begin_peek(1, loc("/fixture/child/child"));
    events.borrow_mut().clear();
    browser.escape();
    assert!(has_ev!(events, BrowserEvent::PeekClosed));
    assert!(!has_ev!(events, BrowserEvent::ColumnsTruncated { .. }));
    browser.select(1, 0);
    browser.escape();
    assert!(browser.selected_positions(1).is_empty() && browser.active_depth() == Some(1));
    browser.escape();
    assert_eq!(browser.location_at(1), None);
    browser.activate_in_place(0, 0);
    assert_eq!(
        (browser.active_location(), browser.location_at(1)),
        (Some(loc("/fixture/child")), None)
    );

    // File preview closes deeper column before preview; right enters open child; open emits OpenRequested.
    let browser = Browser::new(Rc::new(OpenChildBesideFileSource));
    let events = observe_events(&browser);
    browser.navigate(loc("/fixture"));
    browser.select(0, 0);
    browser.enter_focused_directory();
    browser.focus_parent();
    browser.select(0, 1);
    browser.enter_focused_directory();
    assert_eq!(browser.active_depth(), Some(1));
    events.borrow_mut().clear();
    browser.preview(0, 1);
    assert_eq!(browser.location_at(1), None);
    let conf = loc("/fixture/example.conf");
    let ev = events.borrow();
    let fp = ev.iter().rposition(|e| {
        matches!(
            e,
            BrowserEvent::FocusChanged {
                depth: 0,
                position: Some(1),
                ..
            }
        )
    });
    let pp = ev.iter().position(|e| {
        matches!(e, BrowserEvent::PreviewRequested { entry, automatic: false } if entry.location == conf)
    });
    assert!(fp.zip(pp).is_some_and(|(f, p)| f < p));
    drop(ev);
    events.borrow_mut().clear();
    browser.enter_focused_directory();
    assert!(events.borrow().is_empty());
    browser.activate_focused();
    assert!(has_ev!(events, BrowserEvent::OpenRequested { location } if *location == conf));
}

#[test]
fn keeping_selection_targets_the_cursor_for_preview_open_and_extract() {
    let browser = Browser::new(Rc::new(ArchiveFileSource));
    let events = observe_events(&browser);
    browser.navigate(loc("/fixture"));
    assert!(browser.selection_is_load_cursor());
    browser.preview_keeping_selection(0, 1);
    assert!(!browser.selection_is_load_cursor());
    assert!(browser.selected_positions(0).is_empty());

    let notes = loc("/fixture/notes.txt");
    for marks in [&[][..], &[0, 2]] {
        assert!(browser.install_pane_fill(0, marks, 0));
        events.borrow_mut().clear();
        browser.preview_keeping_selection(0, 1);
        assert_eq!(browser.selected_positions(0), marks);
        assert_eq!(
            browser.focused_entry().expect("preview cursor").location,
            notes
        );
        assert!(
            has_ev!(events, BrowserEvent::PreviewRequested { entry, automatic: false } if entry.location == notes)
        );

        for activate in [
            Browser::activate_keeping_selection,
            Browser::activate_in_place_keeping_selection,
        ] {
            assert!(browser.install_pane_fill(0, marks, 0));
            events.borrow_mut().clear();
            activate(&browser, 0, 1);
            assert_eq!(browser.selected_positions(0), marks);
            assert_eq!(
                browser.focused_entry().expect("open cursor").location,
                notes
            );
            assert!(
                has_ev!(events, BrowserEvent::OpenRequested { location } if *location == notes)
            );
        }
    }

    assert!(browser.install_pane_fill(0, &[1, 2], 0));
    for activate in [
        Browser::activate_focused_keeping_selection,
        Browser::activate_focused_in_place_keeping_selection,
    ] {
        events.borrow_mut().clear();
        activate(&browser);
        assert!(
            has_ev!(events, BrowserEvent::ExtractRequested { entry } if entry.location == loc("/fixture/archive.zip"))
        );
        assert_eq!(browser.selected_positions(0), [1, 2]);
    }
}

#[test]
fn keeping_selection_preserves_parent_marks_across_directory_activation() {
    let (browser, events, tree) = folder_browser(FolderTree::with(&[
        ("/fixture", &["a", "b", "child"]),
        ("/fixture/child", &["nested"]),
    ]));
    let child = loc("/fixture/child");
    browser.navigate(loc("/fixture"));
    assert!(browser.install_pane_fill(0, &[0, 1], 0));
    tree.hold_validation.set(true);
    browser.activate_keeping_selection(0, 2);
    assert_eq!(
        browser.focused_entry().expect("folder cursor").location,
        child
    );
    assert_eq!(browser.selected_positions(0), [0, 1]);
    assert_eq!(browser.location_at(1), None);
    tree.answer_validation(&child);
    assert_eq!(browser.active_location(), Some(child.clone()));
    assert!(browser.focused_item().is_none());
    assert_eq!(browser.selected_positions(0), [0, 1]);

    browser.focus_parent();
    events.borrow_mut().clear();
    browser.activate_keeping_selection(0, 2);
    assert_eq!(browser.active_depth(), Some(1));
    assert!(!has_ev!(events, BrowserEvent::ColumnAdded { .. }));
    browser.activate_focused_keeping_selection();
    assert_eq!(
        browser.focused_entry().expect("folder cursor").location,
        loc("/fixture/child/nested")
    );
    assert!(browser.selected_positions(1).is_empty());

    browser.place_cursor(0, 0, None);
    browser.preview_keeping_selection(0, 2);
    assert_eq!(browser.location_at(1), None);
    assert_eq!(
        browser.focused_entry().expect("folder cursor").location,
        child
    );
    assert_eq!(browser.selected_positions(0), [0, 1]);
    browser.activate_focused_keeping_selection();
    tree.answer_validation(&child);
    assert!(browser.selection_is_load_cursor());
    assert_eq!(browser.selected_positions(0), [0, 1]);
}

#[test]
fn keeping_selection_in_place_preserves_marks_until_the_source_column_is_replaced() {
    for focused in [false, true] {
        let (browser, _, tree) = folder_browser(FolderTree::with(&[
            ("sftp://host/root", &["a", "b", "child"]),
            ("sftp://host/root/child", &["nested"]),
        ]));
        browser.navigate(uri("sftp://host/root"));
        tree.hold_validation.set(true);
        let child = uri("sftp://host/root/child");
        assert!(browser.install_pane_fill(0, &[0, 1], 0));
        if focused {
            browser.place_cursor(0, 2, None);
            browser.activate_focused_in_place_keeping_selection();
        } else {
            browser.activate_in_place_keeping_selection(0, 2);
        }
        assert_eq!(
            browser.focused_entry().expect("folder cursor").location,
            child
        );
        assert_eq!(browser.selected_positions(0), [0, 1]);
        tree.answer_validation(&child);
        assert_eq!(browser.active_location(), Some(child));
        assert_eq!(browser.active_depth(), Some(0));
        assert_eq!(browser.focused_item().is_some(), focused);
    }
}

#[test]
fn keeping_selection_reveals_a_created_folder_without_extending_a_visual_range() {
    let (browser, _, tree) = folder_browser(FolderTree::with(&[
        ("/fixture", &["a", "b", "child"]),
        ("/fixture/child", &["nested"]),
    ]));
    browser.navigate_with_selection(loc("/fixture"), false);
    browser.enter_focused_directory_keeping_selection();
    assert!(browser.selected_positions(0).is_empty());
    assert!(browser.toggle_visual(VisualKind::Select, None));
    browser.place_cursor(0, 1, None);
    tree.hold_validation.set(true);
    browser.reveal_created_entry_keeping_selection(0, 2);
    assert_eq!(browser.selected_positions(0), [0, 1]);
    assert_eq!(browser.active_depth(), Some(0));
    let child = loc("/fixture/child");
    assert_eq!(
        browser.focused_entry().expect("created folder").location,
        child
    );
    assert_eq!(browser.location_at(1), Some(child));
    assert!(tree.validations.borrow().is_empty());
}

type Validation = (Location, Rc<dyn Fn(Result<(), LocationValidationError>)>);

#[derive(Default)]
struct FolderTree {
    listings: RefCell<HashMap<Location, Vec<FileEntry>>>,
    held: Cell<bool>,
    pending: RefCell<Vec<(DirectoryRequest, DirectoryEmit)>>,
    hold_validation: Cell<bool>,
    validations: RefCell<Vec<Validation>>,
}

impl FolderTree {
    fn with(folders: &[(&str, &[&str])]) -> Self {
        let tree = Self::default();
        for (d, c) in folders {
            tree.list(d, c);
        }
        tree
    }

    fn list(&self, dir: &str, children: &[&str]) {
        let entries = children
            .iter()
            .map(|n| FileEntry {
                is_hidden: n.starts_with('.'),
                ..entry_at(any_loc(&format!("{dir}/{n}")), EntryKind::Directory)
            })
            .collect();
        self.listings.borrow_mut().insert(any_loc(dir), entries);
    }

    fn release(&self) {
        self.held.set(false);
        for (req, emit) in self.pending.take() {
            self.answer(&req, &emit);
        }
    }

    fn answer_validation(&self, loc: &Location) {
        self.validations
            .take()
            .into_iter()
            .find(|(l, _)| l == loc)
            .expect("ok")
            .1(Ok(()));
    }

    fn answer(&self, req: &DirectoryRequest, emit: &DirectoryEmit) {
        let rows = self
            .listings
            .borrow()
            .get(&req.location)
            .cloned()
            .unwrap_or_default();
        emit(batch_event(req.id, rows));
        emit(finish_event(req.id));
    }
}

impl FileSource for FolderTree {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn validate_location_async(
        &self,
        l: Location,
        emit: Rc<dyn Fn(Result<(), LocationValidationError>)>,
    ) -> LoadHandle {
        if self.hold_validation.get() {
            self.validations.borrow_mut().push((l, emit));
        } else {
            emit(Ok(()));
        }
        LoadHandle::new(|| {})
    }
    fn enumerate(&self, req: DirectoryRequest, emit: DirectoryEmit) -> LoadHandle {
        if self.held.get() {
            self.pending.borrow_mut().push((req, emit));
        } else {
            self.answer(&req, &emit);
        }
        LoadHandle::new(|| {})
    }
}

fn folder_browser(
    tree: FolderTree,
) -> (Rc<Browser>, Rc<RefCell<Vec<BrowserEvent>>>, Rc<FolderTree>) {
    let tree = Rc::new(tree);
    let browser = Browser::new(tree.clone());
    let events = observe_events(&browser);
    (browser, events, tree)
}

fn wait_loaded(browser: &Browser, depth: usize) {
    pump_until(|| browser.column_snapshot(depth).is_some_and(|s| !s.loading));
}

#[test]
fn returning_to_ancestor_make_first_column_fallback_and_ancestor_file_commands() {
    // 1. Returning to ancestor selects came-from child via Back, Parent (nested), and Ancestor jump.
    let folders: &[(&str, &[&str])] = &[
        ("/fx", &["aa", "docs"]),
        ("/fx/docs", &["a1", "b2", "sub"]),
        ("/fx/docs/b2", &["in"]),
        ("/fx/docs/sub", &["leaf"]),
    ];
    for route in ["back", "parent", "ancestor"] {
        let (browser, events, _) = folder_browser(FolderTree::with(folders));
        let (depth, child) = if route == "back" {
            browser.navigate(loc("/fx/docs"));
            browser.navigate(loc("/fx/docs/b2"));
            (0, loc("/fx/docs/b2"))
        } else {
            browser.navigate(loc("/fx"));
            browser.descend(0, loc("/fx/docs"));
            browser.descend(1, loc("/fx/docs/sub"));
            (usize::from(route != "ancestor"), loc("/fx/docs/sub"))
        };
        let dest = child.parent().expect("ok");
        events.borrow_mut().clear();
        match route {
            "back" => browser.back(),
            "parent" => browser.parent(),
            _ => browser.navigate_to_ancestor(dest.clone()),
        }
        wait_loaded(&browser, depth);
        assert_eq!(browser.active_location(), Some(dest), "{route}");
        assert_eq!(
            browser.focused_entry().map(|e| e.location),
            Some(child.clone()),
            "{route}"
        );
        assert_eq!(
            super::location_input::selected_locations(&browser),
            [child],
            "{route}"
        );
        assert!(!has_ev!(events, BrowserEvent::ColumnAdded { depth: d, .. } if *d == depth + 1));
    }

    // 2. Non-ancestor return keeps first; make_first_column shifts root & history restores it.
    let (browser, ..) = folder_browser(FolderTree::with(&[
        ("/a", &["a1", "b"]),
        ("/a/b", &["c", "d"]),
        ("/a/b/c", &["e"]),
        ("/x", &["x1"]),
    ]));
    let strip = |b: &Browser| (0..).map_while(|d| b.location_at(d)).collect::<Vec<_>>();
    browser.navigate(loc("/a"));
    browser.navigate(loc("/x"));
    browser.back();
    assert_eq!(
        browser.focused_entry().map(|e| e.location),
        Some(loc("/a/a1"))
    );
    browser.descend(0, loc("/a/b"));
    browser.descend(1, loc("/a/b/c"));
    browser.select(1, 0);
    browser.extend_selection(1);
    assert!(browser.make_first_column(1));
    assert_eq!(strip(&browser), [loc("/a/b"), loc("/a/b/c")]);
    assert_eq!(browser.active_depth(), Some(0));
    assert_eq!(
        super::location_input::selected_locations(&browser),
        [loc("/a/b/c"), loc("/a/b/d")]
    );
    assert!(!browser.make_first_column(0) && !browser.make_first_column(2));
    browser.back();
    assert_eq!(strip(&browser), [loc("/a"), loc("/a/b"), loc("/a/b/c")]);

    // 3. Missing or hidden came-from child falls back silently; remote reload announces inactive neighbour cursor.
    for (child, after) in [("b2", &["a1", "c3"][..]), (".b2", &["a1", ".b2", "c3"])] {
        let (browser, events, tree) = folder_browser(FolderTree::with(&[
            ("/docs", &["a1", "b2", ".b2", "c3"]),
            ("/docs/b2", &["in"]),
            ("/docs/.b2", &["in"]),
        ]));
        browser.navigate(loc("/docs"));
        browser.navigate(loc(&format!("/docs/{child}")));
        tree.list("/docs", after);
        events.borrow_mut().clear();
        browser.back();
        wait_loaded(&browser, 0);
        assert_eq!(
            browser.focused_entry().map(|e| e.location),
            Some(loc("/docs/a1"))
        );
        assert!(!browser.preferences().show_hidden);
        assert!(!has_ev!(events, BrowserEvent::LocationRevealFailed { .. }));
    }
    let (browser, events, tree) = folder_browser(FolderTree::with(&[
        ("smb://host/docs", &["a1", "b2"]),
        ("smb://host/docs/b2", &["x", "y", "z"]),
    ]));
    browser.navigate(uri("smb://host/docs"));
    browser.show_child(0, uri("smb://host/docs/b2"));
    browser.set_selection(1, &[], Some(1));
    browser.set_active_column(0);
    tree.list("smb://host/docs/b2", &["x", "z"]);
    events.borrow_mut().clear();
    browser.refresh_all();
    wait_loaded(&browser, 1);
    assert!(has_ev!(
        events,
        BrowserEvent::SelectionSetChanged {
            depth: 1,
            focused: 1,
            ..
        }
    ));

    // 4. After Back, file commands in an ancestor column target only its own child (or none if gone).
    let path = [
        loc("/fx"),
        loc("/fx/alpha"),
        loc("/fx/alpha/sub"),
        loc("/fx/alpha/sub/inner"),
    ];
    for (gone, target) in [(false, Some(&path[2])), (true, None)] {
        let (browser, _, tree) = folder_browser(FolderTree::with(&[
            ("/fx", &["aa", "alpha"]),
            ("/fx/alpha", &["a0", "sub"]),
            ("/fx/alpha/sub", &["inner"]),
            ("/fx/alpha/sub/inner", &["x"]),
            ("/else", &["e"]),
        ]));
        browser.navigate(path[0].clone());
        for d in 0..3 {
            browser.descend(d, path[d + 1].clone());
        }
        browser.navigate(loc("/else"));
        tree.held.set(true);
        browser.back();
        browser.focus_parent();
        browser.focus_parent();
        if gone {
            tree.list("/fx/alpha", &["a0"]);
        }
        tree.release();
        for d in 0..4 {
            wait_loaded(&browser, d);
        }
        assert_eq!(browser.active_depth(), Some(1));
        assert_eq!(
            browser.rename_item().map(|(_, _, e)| e.location).as_ref(),
            target
        );
        let dels: Vec<_> = browser
            .deletion_entries()
            .into_iter()
            .map(|e| e.location)
            .collect();
        assert_eq!(dels, target.into_iter().cloned().collect::<Vec<_>>());
    }
}

mod returning_columns;
