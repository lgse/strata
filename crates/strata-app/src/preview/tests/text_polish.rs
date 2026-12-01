// SPDX-License-Identifier: MIT

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use rune::{Key, KeyEvent, Mods, clipboard::MemoryClipboard};
use strata_components::preview_drawer::{DrawerIntent, FindStatus, HostedPreview};
use strata_core::model::{FileEntry, Location};
use strata_fs::services::PdfTextLayer;

use super::*;
use crate::{
    App,
    host::offscreen::Offscreen,
    preview::{document, pdf, viewer::CODE_KEY},
    shell,
    test_support::PATIENCE,
};

const CTRL_SHIFT_ONLY: Mods = mods(true, false, true, false);

fn enable_tenxer(h: &mut Offscreen) {
    h.runtime().update(|a, _| {
        shell::saved(a).change(|s| s.tenxer_mode = true);
        shell::live_keys(a).follow(shell::preferences(a));
    });
    while h.turn() {}
}
fn attach_clipboard(h: &mut Offscreen) -> MemoryClipboard {
    let mem = rune::clipboard::memory();
    h.runtime().use_clipboard(&mem);
    mem
}
fn clip(mem: &MemoryClipboard) -> Option<String> {
    mem.text().as_deref().cloned()
}
fn menu_items(h: &Offscreen) -> Vec<(String, bool)> {
    h.app()
        .menu
        .state
        .model()
        .unwrap()
        .sections
        .iter()
        .flat_map(|s| s.items.iter())
        .map(|i| (i.action.to_string(), i.enabled))
        .collect()
}
fn scroll_offset(h: &Offscreen) -> f32 {
    match &h.app().preview.viewer {
        Viewer::Code(c) => c.scroll_offset(),
        Viewer::Document(d) => d.scroll_offset_for_test().unwrap(),
        Viewer::Pdf(p) => p.state.scroll_offset(),
        _ => panic!("scrollable"),
    }
}
fn wait_doc(h: &mut Offscreen) {
    wait_until(
        h,
        |h| matches!(&h.app().preview.viewer, Viewer::Document(d) if d.is_rendered_document_for_test()),
    );
}
fn mount_pdf(h: &mut Offscreen, pages: &Recorded, text: &str) {
    install(h, pages);
    let glyphs = text
        .char_indices()
        .enumerate()
        .map(|(i, _)| [20.0 + i as f32 * 8.0, 20.0, 28.0 + i as f32 * 8.0, 34.0])
        .collect();
    let layer = Arc::new(PdfTextLayer {
        width: 400.0,
        height: 550.0,
        text: text.to_owned(),
        glyphs,
    });
    h.runtime().update(move |a, _| {
        let e: FileEntry = a.preview.current.clone().unwrap();
        a.preview.viewer = pdf::viewer(e, (&png(80, 110), 0, 20), Some(layer));
    });
    while h.turn() {}
}
fn code_sel(a: &App) -> Option<String> {
    a.preview.viewer.code_state().and_then(|c| {
        let (lo, hi) = c.keyboard_selection()?;
        c.text().get(lo..hi).map(str::to_owned)
    })
}
fn live_sel(h: &mut Offscreen) -> Option<String> {
    let mut out = None;
    h.runtime().update(|_, tx| {
        if let Some(s) = tx.text_selection()
            && !s.text().is_empty()
        {
            out = Some(s.text().to_owned());
        }
    });
    out
}
fn drag(h: &mut Offscreen, from: (f32, f32), to: (f32, f32)) {
    h.runtime().pointer_move(from.0, from.1);
    while h.turn() {}
    h.runtime().pointer_down(from.0, from.1);
    while h.turn() {}
    h.runtime().pointer_move(to.0, to.1);
    while h.turn() {}
    h.runtime().pointer_up(to.0, to.1);
    while h.turn() {}
}
fn text_rect(h: &mut Offscreen, needle: &str) -> [f32; 4] {
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && e.text.as_deref().is_some_and(|t| t.contains(needle))
                && e.rect[2] > 10.0
                && e.rect[3] > 5.0
        })
        .unwrap()
        .rect
}
fn record_focus(h: &mut Offscreen, log: &mut Vec<bool>) {
    for _ in 0..8 {
        let w = h.turn();
        log.push(super::super::owns_focus(h.app()));
        if !w {
            break;
        }
    }
}

fn select_all_copy_menu(h: &mut Offscreen, x: f32, y: f32) {
    secondary_click_at(h, x, y);
    assert_eq!(
        menu_items(h),
        vec![("copy".into(), false), ("select-all".into(), true)]
    );
    click_key(h, "menu-item-select-all");
    secondary_click_at(h, x, y);
    assert_eq!(
        menu_items(h),
        vec![("copy".into(), true), ("select-all".into(), true)]
    );
    click_key(h, "menu-item-copy");
}

hosted_test!(
    code_preview_context_menu_selection_gutter_and_stale_guard,
    |h| {
        let mem = attach_clipboard(&mut h);
        let body = "alpha\nbeta\ngamma\ndelta\nepsilon\n";
        let dir = listed_with(&mut h, &[("lines.txt", body)]);
        select(&mut h, &Location::local(dir.path().join("lines.txt")));
        wait_for_code_preview(&mut h);

        // 1. Copy disabled -> Select All -> Copy -> Escape -> click-away.
        let (cx, cy) = element_center(&mut h, CODE_KEY);
        select_all_copy_menu(&mut h, cx, cy);
        assert_eq!(
            (focused_key(&h).as_deref(), clip(&mem).as_deref()),
            (Some(CODE_KEY), Some(body))
        );

        secondary_click_at(&mut h, cx, cy);
        esc(&mut h);
        assert!(!h.app().menu.state.is_open() && focused_key(&h).as_deref() == Some(CODE_KEY));
        secondary_click_at(&mut h, cx, cy);
        click_at(&mut h, 10.0, 10.0);
        assert!(!h.app().menu.state.is_open() && focused_key(&h).as_deref() == Some(CODE_KEY));

        // 2. Multi-line keyboard selection & gutter drag copy via Ctrl+C & menu.
        press(&mut h, Key::Home, CTRL);
        press(&mut h, Key::Down, SHIFT);
        press(&mut h, Key::End, SHIFT);
        secondary_click_at(&mut h, cx, cy);
        esc(&mut h);
        secondary_click_at(&mut h, cx, cy);
        click_key(&mut h, "menu-item-copy");
        assert_eq!(
            (clip(&mem).as_deref(), code_sel(h.app()).as_deref()),
            (Some("alpha\nbeta"), Some("alpha\nbeta"))
        );

        let row = |h: &mut Offscreen, r: usize| {
            let n = format!("/{CODE_KEY}-l{r}/");
            h.runtime()
                .elements()
                .into_iter()
                .find(|e| e.path.contains(&n) && e.path.ends_with("/n"))
                .unwrap()
                .rect
        };
        let (r1, r3) = (row(&mut h, 1), row(&mut h, 3));
        let gx = r1[0] + r1[2] * 0.4;
        drag(&mut h, (gx, r1[1] + r1[3] * 0.5), (gx, r3[1] + r3[3] * 0.5));
        press(&mut h, Key::Command('c'), CMD);
        assert_eq!(
            (code_sel(h.app()).as_deref(), clip(&mem).as_deref()),
            (Some("beta\ngamma\ndelta\n"), Some("beta\ngamma\ndelta\n"))
        );

        // 3. Stale menu on shorter UTF-8 reload or closed preview clears owns_focus cleanly.
        secondary_click_at(&mut h, cx, cy);
        h.runtime().update(|a, _| {
            if let Viewer::Code(c) = &mut a.preview.viewer {
                c.set_text("é\n");
            }
        });
        while h.turn() {}
        esc(&mut h);
        assert!(
            !h.app().menu.state.is_open()
                && !super::super::owns_focus(h.app())
                && h.app()
                    .preview
                    .viewer
                    .code_state()
                    .and_then(|c| c.keyboard_selection())
                    .is_none()
        );

        secondary_click_at(&mut h, cx, cy);
        h.runtime().update(super::super::session::close);
        while h.turn() {}
        click_key(&mut h, "menu-item-select-all");
        assert!(
            !h.app().menu.state.is_open()
                && !h.app().preview.enabled
                && !super::super::owns_focus(h.app())
        );
    }
);

hosted_test!(
    document_and_pdf_context_menu_selection_find_and_tenxer_modes,
    |h| {
        let mem = attach_clipboard(&mut h);
        let phrase = "CROSS CHUNK TARGET PHRASE";
        let mut md = String::from(
            "# Title Heading\n\nFirst paragraph alpha beta.\n\nSecond paragraph gamma delta.\n\n| Name | Value |\n| --- | --- |\n| Alpha | 42 |\n| Beta | 99 |\n\n",
        );
        for i in 0..80 {
            md.push_str(&format!("Paragraph {i} body text for scrolling.\n\n"));
        }
        let split_md = format!(
            "{}{phrase}! {}\n\nLater paragraph with {phrase} intact.\n",
            "word ".repeat(408),
            "tail ".repeat(520)
        );
        let dir = listed_with(&mut h, &[("notes.md", &md), ("split.md", &split_md)]);
        select(&mut h, &Location::local(dir.path().join("notes.md")));
        wait_doc(&mut h);

        // 1. Prose context menu + embedded table cell copy.
        let (dx, dy) = element_center(&mut h, document::DOCUMENT_KEY);
        select_all_copy_menu(&mut h, dx, dy);
        let all = clip(&mem).unwrap_or_default();
        assert!(all.contains("First paragraph") && all.contains("Alpha"));

        let cell: String = h
            .runtime()
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("r0c0"))
            .unwrap()
            .path
            .split('/')
            .filter(|s| !s.starts_with('#'))
            .collect::<Vec<_>>()
            .join("/");
        h.runtime().update(move |_, tx| {
            tx.clear_text_selection();
            tx.select_text(cell, 0..5);
        });
        while h.turn() {}
        let tc = element_center(&mut h, "r0c0");
        secondary_click_at(&mut h, tc.0, tc.1);
        click_key(&mut h, "menu-item-copy");
        assert_eq!(clip(&mem).as_deref(), Some("Alpha"));

        // 2. Multi-paragraph drag survives context menu Copy & click-away without dropping owns_focus.
        focus_view(&mut h);
        key(&mut h, Key::Right);
        let (p1, p2) = (
            text_rect(&mut h, "First paragraph"),
            text_rect(&mut h, "Second paragraph"),
        );
        let mid = (p1[0] + p1[2] * 0.5, p1[1] + p1[3] * 0.5);
        drag(
            &mut h,
            (p1[0] + 4.0, mid.1),
            (p2[0] + p2[2] - 4.0, p2[1] + p2[3] * 0.5),
        );
        let mut trace = vec![super::super::owns_focus(h.app())];
        h.runtime().secondary_down(mid.0, mid.1);
        record_focus(&mut h, &mut trace);
        h.runtime().secondary_up(mid.0, mid.1);
        record_focus(&mut h, &mut trace);
        let cp = element_center(&mut h, "menu-item-copy");
        h.runtime().pointer_down(cp.0, cp.1);
        record_focus(&mut h, &mut trace);
        h.runtime().pointer_up(cp.0, cp.1);
        record_focus(&mut h, &mut trace);
        let copied = clip(&mem).unwrap_or_default();
        assert!(
            copied.contains("First paragraph")
                && copied.contains("Second paragraph")
                && trace.iter().all(|&on| on)
        );

        secondary_click_at(&mut h, mid.0, mid.1);
        secondary_click_at(&mut h, 10.0, 10.0);
        assert!(
            !h.app().menu.state.is_open()
                && live_sel(&mut h).is_some()
                && super::super::owns_focus(h.app())
        );

        // 3. Keyboard selection: default mode (End stays 0) vs 10xer (End/Home scroll); Find across 2 KiB split.
        press(&mut h, Key::Home, CTRL);
        press(&mut h, Key::Right, CTRL_SHIFT_ONLY);
        press(&mut h, Key::Command('c'), CMD);
        assert_eq!(clip(&mem).as_deref(), Some("Title"));
        press(&mut h, Key::Down, SHIFT);
        press(&mut h, Key::End, SHIFT);
        press(&mut h, Key::Command('c'), CMD);
        assert_eq!(
            clip(&mem).as_deref(),
            Some("Title Heading\nFirst paragraph alpha beta.\n")
        );
        secondary_click_at(&mut h, dx, dy);
        esc(&mut h);
        assert!(
            h.app()
                .preview
                .viewer
                .document_state()
                .and_then(|d| d.keyboard_selection())
                .is_some()
        );
        key(&mut h, Key::End);
        assert_eq!(scroll_offset(&h), 0.0);

        select(&mut h, &Location::local(dir.path().join("split.md")));
        wait_doc(&mut h);
        fn doc(a: &App) -> &strata_components::document_view::DocumentState {
            a.preview.viewer.document_state().unwrap()
        }
        assert!(doc(h.app()).document().units.len() >= 3);
        focus_view(&mut h);
        key(&mut h, Key::Right);
        press(&mut h, Key::Text("f".into()), CTRL);
        type_text(&mut h, phrase);
        let st = |c| {
            Some(FindStatus {
                current: Some(c),
                total: 2,
            })
        };
        let m1 = doc(h.app()).current_match().unwrap();
        assert!(h.app().preview.viewer.find_status() == st(1) && m1.start.unit < m1.end.unit);
        key(&mut h, Key::Enter);
        assert!(
            h.app().preview.viewer.find_status() == st(2)
                && doc(h.app()).current_match().unwrap().start.unit
                    == doc(h.app()).current_match().unwrap().end.unit
        );
        press(&mut h, Key::Enter, SHIFT);
        esc(&mut h);
        assert!(
            !h.app().preview.drawer.is_finding()
                && focused_key(&h).as_deref() == Some(document::DOCUMENT_KEY)
        );
        press(&mut h, Key::Command('c'), CMD);
        assert_eq!(clip(&mem).as_deref(), Some(phrase));
        press(&mut h, Key::Right, SHIFT);
        press(&mut h, Key::Command('c'), CMD);
        assert_eq!(clip(&mem).as_deref(), Some("CROSS CHUNK TARGET PHRASE!"));

        select(&mut h, &Location::local(dir.path().join("notes.md")));
        wait_doc(&mut h);
        enable_tenxer(&mut h);
        focus_view(&mut h);
        key(&mut h, Key::Right);
        key(&mut h, Key::End);
        wait_until(&mut h, |h| scroll_offset(h) > 0.0);
        key(&mut h, Key::Home);
        wait_until(&mut h, |h| scroll_offset(h) == 0.0);

        // 4. PDF context menu Select All & Copy.
        let pages = Recorded::default();
        mount_pdf(&mut h, &pages, "Hello PDF");
        let (px, py) = element_center(&mut h, pdf::PDF_KEY);
        select_all_copy_menu(&mut h, px, py);
        assert_eq!(
            (focused_key(&h).as_deref(), clip(&mem).as_deref()),
            (Some(pdf::PDF_KEY), Some("Hello PDF"))
        );
    }
);

fn assert_scroll_cycle(h: &mut Offscreen, k: &str, full: bool) {
    assert_eq!(focused_key(h).as_deref(), Some(k));
    let mut prev = scroll_offset(h);
    let mut step = |kk: Key, m: Mods, down: bool| {
        press(h, kk, m);
        let cur = scroll_offset(h);
        assert!(
            if down { cur > prev } else { cur < prev },
            "{k}: {prev} -> {cur}"
        );
        prev = cur;
    };
    step(Key::Down, Mods::default(), true);
    step(Key::PageDown, Mods::default(), true);
    if full {
        for (kk, m, d) in [
            (Key::Up, Mods::default(), false),
            (Key::PageUp, Mods::default(), false),
            (Key::Text("j".into()), Mods::default(), true),
            (Key::Text("d".into()), CTRL, true),
            (Key::Text("u".into()), CTRL, false),
            (Key::Text("k".into()), Mods::default(), false),
        ] {
            step(kk, m, d);
        }
    }
    press(h, Key::Text("G".into()), SHIFT);
    assert!(scroll_offset(h) > prev);
    ch(h, "g");
    ch(h, "g");
    wait_until(h, |h| scroll_offset(h) == 0.0);
}

fn assert_monotonic(h: &mut Offscreen, k: Key, exp: &str) {
    assert!(!super::super::owns_focus(h.app()));
    let mut samples = vec![false];
    h.runtime().key(KeyEvent {
        key: k,
        mods: Mods::default(),
    });
    let end = Instant::now() + PATIENCE;
    let mut settled = 0;
    loop {
        let w = h.turn();
        samples.push(super::super::owns_focus(h.app()));
        if focused_key(h).as_deref() == Some(exp) && super::super::owns_focus(h.app()) {
            settled += 1;
            if settled >= 6 && !w {
                break;
            }
        }
        assert!(Instant::now() < end, "timeout {exp}");
        if !w {
            h.wait(Duration::from_millis(10));
        }
    }
    let (mut seen, mut dropped) = (false, false);
    for &on in &samples {
        if on {
            assert!(!dropped);
            seen = true;
        } else if seen {
            dropped = true;
        }
    }
    assert!(seen && !dropped);
}

hosted_test!(
    tenxer_scroll_monotonic_focus_indicator_and_cancelled_handoff,
    |h| {
        let long_code: String = (0..250).map(|i| format!("let line_{i} = {i};\n")).collect();
        let long_md: String = (0..120)
            .map(|i| format!("## Section {i}\n\nParagraph {i}.\n\n"))
            .collect();
        let dir = listed_with(
            &mut h,
            &[
                ("long.rs", &long_code),
                ("long.md", &long_md),
                ("slow.txt", "pending\n"),
            ],
        );
        enable_tenxer(&mut h);

        select(&mut h, &Location::local(dir.path().join("long.rs")));
        wait_for_code_preview(&mut h);
        focus_view(&mut h);
        assert_monotonic(&mut h, Key::Right, CODE_KEY);
        assert_scroll_cycle(&mut h, CODE_KEY, true);

        ch(&mut h, "/");
        assert!(h.app().preview.drawer.is_find_focused());
        for kk in [Key::Text("j".into()), Key::Text("k".into()), Key::Left] {
            key(&mut h, kk);
        }
        assert_eq!(h.app().preview.drawer.find_query(), "jk");
        esc(&mut h);
        assert!(!h.app().preview.drawer.is_find_focused());

        key(&mut h, Key::Left);
        assert_eq!(focused_key(&h).as_deref(), Some(crate::columns::VIEW));
        assert_monotonic(&mut h, Key::Text("l".into()), CODE_KEY);
        ch(&mut h, "h");
        assert_eq!(focused_key(&h).as_deref(), Some(crate::columns::VIEW));

        select(&mut h, &Location::local(dir.path().join("long.md")));
        wait_doc(&mut h);
        esc(&mut h);
        focus_view(&mut h);
        assert_monotonic(&mut h, Key::Right, document::DOCUMENT_KEY);
        assert_scroll_cycle(&mut h, document::DOCUMENT_KEY, false);
        key(&mut h, Key::Left);

        switch_view(&mut h, "list");
        select(&mut h, &Location::local(dir.path().join("long.rs")));
        wait_for_code_preview(&mut h);
        focus_view(&mut h);
        assert_monotonic(&mut h, Key::Right, CODE_KEY);
        esc(&mut h);
        focus_view(&mut h);
        assert_monotonic(&mut h, Key::Text("l".into()), CODE_KEY);
        for (k, on) in [
            ("preview-close", true),
            (CODE_KEY, true),
            ("preview-grip", false),
        ] {
            if k == CODE_KEY {
                focus_view(&mut h);
                assert!(
                    !super::super::owns_focus(h.app())
                        && !has_element_key(&h, "preview-header-indicator")
                );
            }
            focus_key(&mut h, k);
            assert_eq!(
                (
                    super::super::owns_focus(h.app()),
                    has_element_key(&h, "preview-header-indicator")
                ),
                (on, on)
            );
        }

        switch_view(&mut h, "columns");
        let pages = Recorded::default();
        mount_pdf(&mut h, &pages, "Page one");
        focus_view(&mut h);
        key(&mut h, Key::Right);
        assert_scroll_cycle(&mut h, pdf::PDF_KEY, false);
        ch(&mut h, "h");
        assert_eq!(focused_key(&h).as_deref(), Some(crate::columns::VIEW));

        esc(&mut h);
        disable_auto_preview(&mut h);
        let pending = Recorded::default();
        install(&mut h, &pending);
        select(&mut h, &Location::local(dir.path().join("slow.txt")));
        focus_view(&mut h);
        h.runtime().key(KeyEvent {
            key: Key::Right,
            mods: Mods::default(),
        });
        h.turn();
        assert!(h.app().preview.loader.is_active() && super::super::owns_focus(h.app()));
        h.runtime()
            .update(|a, tx| super::super::on_intent(a, DrawerIntent::Suspend(true), tx));
        while h.turn() {}
        assert!(!super::super::owns_focus(h.app()));
        h.runtime().update(super::super::arm_focus_handoff);
        while h.turn() {}
        assert!(!super::super::owns_focus(h.app()));
    }
);

hosted_test!(
    code_and_document_previews_expose_accessible_position_scrollbars,
    |h| {
        use rune::accesskit::{Action as AkAction, Orientation as AkOrientation, Role as AkRole};
        let long_code: String = (0..250).map(|i| format!("let line_{i} = {i};\n")).collect();
        let long_md: String = (0..100)
            .map(|i| format!("## Section {i}\n\nParagraph {i}.\n\n"))
            .collect();
        let dir = listed_with(
            &mut h,
            &[
                ("long.rs", &long_code),
                ("long.md", &long_md),
                ("short.md", "# Short\n\nFits.\n"),
            ],
        );
        let has_bar = |h: &Offscreen| {
            h.runtime_ref()
                .accessibility_tree()
                .nodes
                .iter()
                .any(|(_, n)| {
                    n.role() == AkRole::ScrollBar && n.label() == Some("Document position")
                })
        };
        let check = |h: &mut Offscreen, k: &str, exp: &str| {
            wait_until(h, has_bar);
            let tree = h.runtime().accessibility_tree();
            let (_, bar) = tree
                .nodes
                .iter()
                .find(|(_, n)| {
                    n.role() == AkRole::ScrollBar && n.label() == Some("Document position")
                })
                .unwrap();
            assert!(
                bar.orientation() == Some(AkOrientation::Vertical)
                    && bar.value() == Some(exp)
                    && !bar.controls().is_empty()
                    && bar.supports_action(AkAction::Focus)
            );
            focus_key(h, k);
            wait_until(h, |h| super::super::owns_focus(h.app()));
            key(h, Key::End);
            wait_until(h, |h| scroll_offset(h) > 0.0);
            key(h, Key::Home);
            wait_until(h, |h| scroll_offset(h) == 0.0);
        };

        select(&mut h, &Location::local(dir.path().join("long.rs")));
        wait_for_code_preview(&mut h);
        check(&mut h, "preview-code-position", "Line 1 of 250");
        select(&mut h, &Location::local(dir.path().join("long.md")));
        wait_doc(&mut h);
        check(&mut h, "preview-document-position", "0%");
        select(&mut h, &Location::local(dir.path().join("short.md")));
        wait_doc(&mut h);
        wait_until(&mut h, |h| !has_bar(h));
    }
);
