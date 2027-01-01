// SPDX-License-Identifier: MIT

use std::fs;

use strata_components::preview_drawer::PreviewTarget;
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_desktop::settings::PreviewDestination;

use super::*;
use crate::{
    preview::{
        self,
        window::{
            PendingOpen, PreviewWindowHost, RuntimeBinding, WINDOW_SIZE, attach_runtime,
            forget_browser, init_app, is_open_for, on_closed, single_click_enabled,
            take_browser_focus_return, take_focus_request, take_pending_open, uses_window,
        },
    },
    shell,
    test_support::PATIENCE,
};

fn wait_both(
    browser: &mut Offscreen,
    preview_win: &mut Offscreen,
    pred: impl Fn(&Offscreen, &Offscreen) -> bool,
) {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        browser.turn();
        preview_win.turn();
        if pred(browser, preview_win) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("condition timed out across browser and preview window");
}

fn spawn_preview_window(browser: &mut Offscreen) -> (Offscreen, bool) {
    let browser_id = shell::window_id(browser.app());
    let pending = take_pending_open(browser_id).expect("pending preview window open");
    let focused = pending.focus_on_open;
    let PendingOpen {
        generation,
        browser_id,
        browser_key,
        browser_later,
        browser_window,
        settings,
        initial,
        link,
        ..
    } = pending;
    let ui = browser.ui();
    let host = PreviewWindowHost {
        generation,
        browser_id,
        browser_key,
        browser_later,
        browser_window,
        link: link.clone(),
        source_depth: None,
        source_listing: None,
        source_cursor: None,
    };
    let mut app = App::new_preview_window(&ui, settings, host, focused);
    init_app(&mut app, initial);
    let preview_later = shell::window_later(&app);
    attach_runtime(
        &link,
        RuntimeBinding {
            generation,
            later: preview_later,
            handle: None,
            window: None,
            key: Some("preview".to_owned()),
        },
    );
    let mut win = Offscreen::from_app(ui, app, WINDOW_SIZE).without_animations();
    win.runtime().window_focus(focused);
    while win.turn() {}
    (win, focused)
}

fn open_fixture(h: &mut Offscreen) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("alpha.txt"), "alpha body\nline two\n").unwrap();
    fs::write(dir.path().join("beta.txt"), "beta body\n").unwrap();
    fs::write(dir.path().join("binary.bin"), [0u8, 1, 2, 0, 255, 0, 42]).unwrap();
    fs::create_dir(dir.path().join("folder")).unwrap();
    fs::write(dir.path().join("folder/inner.txt"), "inner body\n").unwrap();
    h.app().open(Location::local(dir.path()));
    wait_until(h, |h| {
        h.app().browser().column_entry_counts(0).map(|c| c.total) == Some(4)
    });
    while h.turn() {}
    dir
}

fn set_destination(h: &mut Offscreen, dest: PreviewDestination) {
    upd(h, move |a, tx| {
        shell::saved(a).change(|s| s.preview_destination = dest);
        shell::sync_live_preferences(a, tx);
    });
}

hosted_test!(
    settings_switch_panel_window_live_and_chooser_keeps_embedded,
    |h| {
        let dir = open_fixture(&mut h);
        let alpha = Location::local(dir.path().join("alpha.txt"));

        // Default is Panel with Columns reserved slot and single-click previews enabled.
        assert_eq!(
            shell::preferences(h.app()).preview_destination,
            PreviewDestination::Panel
        );
        assert!(h.app().preview.reserves_column_space(h.app()));
        assert!(single_click_enabled(h.app()));

        // Open Settings -> General -> Browsing and click "Window" segment live.
        run_cmd(&mut h, "settings");
        wait_until(&mut h, |h| {
            has_element_key(h, "settings-preview-destination-1")
        });
        let (cx, cy) = element_center(&mut h, "settings-preview-destination-1");
        click_at(&mut h, cx, cy);
        wait_until(&mut h, |h| {
            shell::preferences(h.app()).preview_destination == PreviewDestination::Window
        });

        // Panel closed, Columns reserved slot released, single-click saved value preserved but disabled.
        assert!(!h.app().preview.drawer.is_open());
        assert!(!h.app().preview.drawer.is_reserved());
        assert!(!h.app().preview.reserves_column_space(h.app()));
        assert!(!panel_pressed(h.app()));
        assert!(!is_open_for(shell::window_id(h.app())));
        assert!(shell::preferences(h.app()).single_click_previews);
        assert!(!single_click_enabled(h.app()));
        assert!(tree_has_name(
            &h.tree(),
            "Available when previews open in the panel."
        ));

        // Close Settings; single-clicking a file must NOT open a preview window.
        esc(&mut h);
        select(&mut h, &alpha);
        assert!(!is_open_for(shell::window_id(h.app())));

        // Appearance popover hides "Preview panel" in Window mode.
        let (ax, ay) = element_center(&mut h, "header-appearance");
        click_at(&mut h, ax, ay);
        wait_until(&mut h, |h| has_element_key(h, "appearance-popover"));
        assert!(!has_element_key(&h, "appearance-preview"));
        esc(&mut h);

        // File choosers keep their embedded preview even when preview_destination = Window.
        let chooser_settings = shell::share_settings(h.app());
        let chooser_req = crate::portal::ChooserRequest {
            token: "test-chooser".into(),
            title: "Choose".into(),
            accept_label: "Open".into(),
            modal: true,
            parent: None,
            parent_size_hint: None,
            initial_directory: dir.path().to_path_buf(),
            kind: crate::portal::ChooserKind::Open {
                multiple: false,
                directory: false,
            },
            filters: Vec::new(),
            current_filter: None,
            choices: Vec::new(),
        };
        let chooser = App::new_chooser(
            &h.ui(),
            chooser_settings,
            (
                chooser_req,
                crate::chooser::source::ChooserFileSource::new(None),
                None,
                Box::new(|_| {}),
            ),
        );
        assert!(!uses_window(&chooser));
        assert!(single_click_enabled(&chooser));

        // Open preview window manually, then switch back to Panel: closes separate preview and restores panel slot.
        focus_view(&mut h);
        space(&mut h);
        assert!(is_open_for(shell::window_id(h.app())));
        let (mut preview_win, _) = spawn_preview_window(&mut h);
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "alpha.txt")
        });

        set_destination(&mut h, PreviewDestination::Panel);
        while preview_win.turn() {}
        assert!(!is_open_for(shell::window_id(h.app())));
        assert!(h.app().preview.reserves_column_space(h.app()));
        assert!(single_click_enabled(h.app()));
    }
);

hosted_test!(
    window_lifecycle_selection_follow_tabs_unsupported_and_close,
    |h| {
        let dir = open_fixture(&mut h);
        switch_view(&mut h, "list");
        set_destination(&mut h, PreviewDestination::Window);

        let alpha = Location::local(dir.path().join("alpha.txt"));
        let beta = Location::local(dir.path().join("beta.txt"));
        let unsupported = Location::local(dir.path().join("binary.bin"));
        let folder = Location::local(dir.path().join("folder"));
        let inner = Location::local(dir.path().join("folder/inner.txt"));

        // Verify classify_entry maps known unsupported entries (e.g. remote PDF) to Unsupported.
        let remote_pdf = FileEntry {
            location: Location::uri("sftp://example.invalid/doc.pdf"),
            native_name: "doc.pdf".into(),
            thumbnail_path: None,
            display_name: "doc.pdf".into(),
            kind: EntryKind::File,
            size: MetadataValue::Known(64),
            modified_unix_seconds: MetadataValue::Unknown,
            created_unix_seconds: MetadataValue::Unknown,
            recent_unix_seconds: MetadataValue::Unknown,
            is_hidden: false,
            mode: MetadataValue::Unknown,
            image_dimensions: MetadataValue::Unknown,
            child_count: MetadataValue::Unknown,
            duration_seconds: MetadataValue::Unknown,
            listable: MetadataValue::Unknown,
            recent_uri: None,
        };
        assert!(matches!(
            crate::preview::window::classify_entry(Some(remote_pdf), Some(0)),
            crate::preview::window::WindowSelection::Unsupported { .. }
        ));

        // Selecting alpha.txt alone does not open a preview window.
        select(&mut h, &alpha);
        assert!(!is_open_for(shell::window_id(h.app())));

        // Space opens the preview window inactive (focus stays in the list).
        focus_view(&mut h);
        space(&mut h);
        assert!(is_open_for(shell::window_id(h.app())));
        let (mut preview_win, focused_on_open) = spawn_preview_window(&mut h);
        assert!(!focused_on_open, "Space opens inactive");
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "alpha.txt")
                && tree_has_name(&p.tree(), "alpha body")
        });
        assert_eq!(preview_win.app().title(), "alpha.txt — Preview");

        // Selection change updates the same window without raising/focusing it.
        select(&mut h, &beta);
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "beta.txt")
                && tree_has_name(&p.tree(), "beta body")
        });
        assert!(!take_focus_request(shell::window_id(h.app())));

        // Selecting a folder clears the viewer while keeping the window open.
        select(&mut h, &folder);
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app().preview.current.is_none()
                && tree_has_name(&p.tree(), "No preview for this selection")
        });
        assert!(is_open_for(shell::window_id(h.app())));

        // Selecting an unsupported file shows "No preview available.".
        select(&mut h, &unsupported);
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "binary.bin")
                && tree_has_name(&p.tree(), "No preview available.")
        });

        // Multiple selection clears the viewer until one file is selected.
        select(&mut h, &alpha);
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "alpha.txt")
        });
        run_cmd(&mut h, "select-all");
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app().preview.current.is_none()
        });

        // Empty selection clears the viewer while keeping the window open.
        select(&mut h, &alpha);
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "alpha.txt")
        });
        upd(&mut h, |a, tx| {
            a.browser.clear_active_selection();
            preview::dismiss_for_blank_press(a, tx);
        });
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app().preview.current.is_none()
        });
        assert!(is_open_for(shell::window_id(h.app())));

        // Switching tabs updates the same preview window to follow the newly active tab.
        select(&mut h, &alpha);
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "alpha.txt")
        });
        let folder_loc = folder.clone();
        upd(&mut h, move |a, tx| {
            let key = shell::tabs::open_background(a, folder_loc, 1, tx);
            shell::tabs::show(a, key, tx);
        });
        wait_until(&mut h, |h| {
            h.app().browser().column_entry_counts(0).map(|c| c.total) == Some(1)
        });
        select(&mut h, &inner);
        wait_both(&mut h, &mut preview_win, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "inner.txt")
        });

        // Pressing Space again closes the preview window; moving does not reopen it.
        focus_view(&mut h);
        space(&mut h);
        assert!(!is_open_for(shell::window_id(h.app())));
        assert!(
            h.app()
                .browser()
                .focused_entry()
                .is_some_and(|e| e.display_name == "inner.txt")
        );

        // Switch back to tab 1 and move selection: preview window stays closed.
        run_cmd(&mut h, "tab-previous");
        select(&mut h, &beta);
        assert!(!is_open_for(shell::window_id(h.app())));
    }
);

hosted_test!(
    tenxer_i_and_l_focus_and_escape_priority_in_preview_window,
    |h| {
        let dir = open_fixture(&mut h);
        switch_view(&mut h, "list");
        set_destination(&mut h, PreviewDestination::Window);
        upd(&mut h, |a, tx| crate::tenxer::set_mode(a, true, tx));

        let alpha = Location::local(dir.path().join("alpha.txt"));
        select(&mut h, &alpha);
        focus_view(&mut h);

        // In 10xer mode, `i` opens the preview window without taking focus, and `i` again closes it.
        ch(&mut h, "i");
        assert!(is_open_for(shell::window_id(h.app())));
        let (mut preview_win, focused_on_open) = spawn_preview_window(&mut h);
        assert!(!focused_on_open, "10xer i opens inactive");
        ch(&mut h, "i");
        while preview_win.turn() {}
        assert!(!is_open_for(shell::window_id(h.app())));

        // In 10xer List/Columns, `l` opens and focuses the preview window.
        ch(&mut h, "l");
        assert!(is_open_for(shell::window_id(h.app())));
        let (mut preview_win, focused_on_open) = spawn_preview_window(&mut h);
        assert!(focused_on_open, "10xer l opens and focuses viewer");
        wait_both(&mut h, &mut preview_win, |_, p| {
            tree_has_name(&p.tree(), "alpha body")
        });

        // Open find inside the focused preview window: Escape clears find FIRST, leaving window open.
        ch(&mut preview_win, "/");
        assert!(preview_win.app().preview.drawer.is_finding());
        esc(&mut preview_win);
        assert!(!preview_win.app().preview.drawer.is_finding());
        assert!(is_open_for(shell::window_id(h.app())));

        // In 10xer mode inside a standalone preview window, `g` arms only the Top option
        // (no browser navigation destinations like Home/Downloads).
        ch(&mut preview_win, "g");
        assert!(crate::tenxer::has_armed_chord(preview_win.app()));
        let chord_options = preview_win
            .app()
            .tenxer
            .chord
            .armed()
            .map(|m| m.options.len());
        assert_eq!(
            chord_options,
            Some(1),
            "preview window g chord should only offer Top"
        );
        esc(&mut preview_win);
        assert!(!crate::tenxer::has_armed_chord(preview_win.app()));
        assert!(is_open_for(shell::window_id(h.app())));

        // Second Escape closes the focused preview window and returns focus to the source list.
        esc(&mut preview_win);
        assert!(!is_open_for(shell::window_id(h.app())));
        assert!(take_browser_focus_return(shell::window_id(h.app())));

        // Closing the browser closes any owned preview window.
        ch(&mut h, "l");
        let (_preview_win2, _) = spawn_preview_window(&mut h);
        let browser_id = shell::window_id(h.app());
        assert!(is_open_for(browser_id));
        forget_browser(browser_id);
        assert!(!is_open_for(browser_id));
    }
);

hosted_test!(
    panel_restore_stale_close_race_and_preview_window_isolation,
    |h| {
        let dir = open_fixture(&mut h);
        let alpha = Location::local(dir.path().join("alpha.txt"));
        let beta = Location::local(dir.path().join("beta.txt"));
        let folder = Location::local(dir.path().join("folder"));

        // Open an embedded panel on alpha.txt in Columns, open a second tab, then switch:
        // Panel -> Window -> switch to tab 2 (parking tab 1) -> Panel -> switch back to tab 1.
        select(&mut h, &alpha);
        wait_for_code_preview(&mut h);
        assert!(h.app().preview.is_enabled_for_test());
        let folder_loc = folder.clone();
        upd(&mut h, move |a, tx| {
            let _ = shell::tabs::open_background(a, folder_loc, 1, tx);
        });

        set_destination(&mut h, PreviewDestination::Window);
        assert!(!h.app().preview.is_enabled_for_test());
        assert!(!h.app().preview.drawer.is_open());
        assert!(!h.app().preview.reserves_column_space(h.app()));

        run_cmd(&mut h, "tab-next");
        set_destination(&mut h, PreviewDestination::Panel);
        assert!(h.app().preview.reserves_column_space(h.app()));
        run_cmd(&mut h, "tab-previous");
        assert!(h.app().preview.is_enabled_for_test());
        assert!(h.app().preview.reserves_column_space(h.app()));
        wait_for_code_preview(&mut h);

        // Explicitly disabling Preview panel in Columns + Panel mode must NOT be clobbered by
        // subsequent live preference syncs or tab switches.
        upd(&mut h, |a, tx| {
            preview::session::toggle_panel(a, None, None, tx);
        });
        assert!(!h.app().preview.reserves_column_space(h.app()));
        upd(&mut h, |a, tx| {
            shell::saved(a).change(|s| s.show_hidden = !s.show_hidden);
            shell::sync_live_preferences(a, tx);
        });
        assert!(
            !h.app().preview.reserves_column_space(h.app()),
            "live preference sync must keep explicit Preview panel OFF"
        );
        run_cmd(&mut h, "tab-next");
        run_cmd(&mut h, "tab-previous");
        assert!(
            !h.app().preview.reserves_column_space(h.app()),
            "tab switch must keep explicit Preview panel OFF"
        );

        // Switch to Window mode and test rapid close + reopen: stale P1 `on_closed` must not clobber P2.
        set_destination(&mut h, PreviewDestination::Window);
        focus_view(&mut h);
        space(&mut h);
        let (mut p1, _) = spawn_preview_window(&mut h);
        wait_both(&mut h, &mut p1, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "alpha.txt")
        });

        // Close P1 via Space, immediately move to beta.txt and reopen P2 before P1's on_closed fires.
        space(&mut h);
        select(&mut h, &beta);
        space(&mut h);
        let (mut p2, _) = spawn_preview_window(&mut h);
        wait_both(&mut h, &mut p2, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "beta.txt")
        });

        // Now fire P1's late on_closed callback: P2 must remain open and keep following selection!
        upd(&mut p1, |a, _| on_closed(a));
        assert!(is_open_for(shell::window_id(h.app())));
        select(&mut h, &alpha);
        wait_both(&mut h, &mut p2, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "alpha.txt")
        });

        // Browser-only shortcuts in the preview window (e.g. Ctrl+2 Icons view, Ctrl+H hidden) are ignored.
        let mode_before = shell::preferences(h.app()).browser_mode.clone();
        let hidden_before = shell::preferences(h.app()).show_hidden;
        press(&mut p2, Key::Text("2".into()), CTRL);
        press(&mut p2, Key::Text("h".into()), CTRL);
        assert_eq!(shell::preferences(h.app()).browser_mode, mode_before);
        assert_eq!(shell::preferences(h.app()).show_hidden, hidden_before);

        // Ctrl+F opens Find even when nothing inside preview-drawer was focused yet.
        upd(&mut p2, |_, tx| tx.blur());
        press(&mut p2, Key::Text("f".into()), CTRL);
        assert!(p2.app().preview.drawer.is_finding());
        // Escape with focus outside preview-drawer still closes Find FIRST, keeping P2 open.
        upd(&mut p2, |_, tx| tx.blur());
        esc(&mut p2);
        assert!(!p2.app().preview.drawer.is_finding());
        assert!(is_open_for(shell::window_id(h.app())));

        // Live window button preference changes propagate to the preview window.
        upd(&mut h, |a, tx| {
            shell::saved(a).change(|s| {
                s.window_show_minimize = false;
                s.window_show_maximize = false;
                s.window_show_close = false;
            });
            shell::sync_live_preferences(a, tx);
        });
        while p2.turn() {}
        assert!(!has_element_key(&p2, "preview-window-close"));

        // Second browser window owns its own independent preview window.
        let shared = shell::share_settings(h.app());
        let app2 = App::new(&h.ui(), shared);
        let mut b2 = Offscreen::from_app(h.ui(), app2, (1200.0, 760.0)).without_animations();
        b2.app().open(Location::local(dir.path()));
        wait_until(&mut b2, |b| {
            b.app().browser().column_entry_counts(0).map(|c| c.total) == Some(4)
        });
        select(&mut b2, &beta);
        focus_view(&mut b2);
        space(&mut b2);
        assert!(is_open_for(shell::window_id(b2.app())));
        let (mut p_b2, _) = spawn_preview_window(&mut b2);
        wait_both(&mut b2, &mut p_b2, |_, p| {
            p.app()
                .preview
                .current
                .as_ref()
                .is_some_and(|e| e.display_name == "beta.txt")
        });
        // Closing browser 1's preview leaves browser 2's preview open.
        forget_browser(shell::window_id(h.app()));
        assert!(!is_open_for(shell::window_id(h.app())));
        assert!(is_open_for(shell::window_id(b2.app())));
        forget_browser(shell::window_id(b2.app()));
    }
);

hosted_test!(a_search_result_target_reaches_the_preview_window, |h| {
    let dir = open_fixture(&mut h);
    set_destination(&mut h, PreviewDestination::Window);
    let alpha = Location::local(dir.path().join("alpha.txt"));
    let line = |line| Some(PreviewTarget::Line { line, column: None });
    let open_at = |h: &mut Offscreen, target| {
        let found = alpha.clone();
        upd(h, move |a, tx| {
            preview::show_search_file_at(a, found, "alpha.txt".into(), target, tx);
        });
        select(h, &alpha);
    };
    let wait_for_line = |h: &mut Offscreen, p: &mut Offscreen, text: &str| {
        let deadline = Instant::now() + PATIENCE;
        while p.runtime().selected_text().as_deref() != Some(text) {
            assert!(Instant::now() < deadline, "{text} is selected");
            h.turn();
            p.turn();
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    open_at(&mut h, line(2));
    let (mut preview_win, _) = spawn_preview_window(&mut h);
    wait_for_line(&mut h, &mut preview_win, "line two");

    open_at(&mut h, line(1));
    wait_for_line(&mut h, &mut preview_win, "alpha body");
});
