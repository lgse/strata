// SPDX-License-Identifier: MIT

use std::sync::Arc;

use rune::{Key, Mods};
use strata_components::{
    pdf_view::PdfState,
    preview_drawer::{FindStatus, HostedPreview, PreviewTarget},
};
use strata_core::model::{FileEntry, Location};
use strata_fs::services::{MediaPreviewSize, PdfTextIndex, PdfTextLayer, PreviewContent};
use strata_preview::sandbox::PDF_PASSWORD_PROTECTED;

use super::*;
use crate::{host::offscreen::Offscreen, preview::pdf, test_support::PATIENCE};

pub(super) const PAGES: i32 = 30;

fn page_png(w: u32) -> Vec<u8> {
    png(w, w * 11 / 8)
}
fn text_layer(text: &str, width: f32, height: f32) -> Arc<PdfTextLayer> {
    let glyphs = text
        .chars()
        .enumerate()
        .map(|(i, c)| {
            let x = 10.0 + i as f32 * 8.0;
            if c == '\n' {
                [x, 12.0, x, 12.0]
            } else {
                [x, 12.0, x + 8.0, 26.0]
            }
        })
        .collect();
    Arc::new(PdfTextLayer {
        width,
        height,
        text: text.to_owned(),
        glyphs,
    })
}
fn mount_pdf(h: &mut Offscreen, p: &Recorded, total: i32, page0: Option<&str>) {
    install(h, p);
    h.runtime().update(|a, _| a.preview.viewer = Viewer::Empty);
    while h.turn() {}
    let layer = page0.map(|t| text_layer(t, 400.0, 550.0));
    h.runtime().update(move |a, _| {
        let e: FileEntry = a.preview.current.clone().unwrap();
        a.preview.viewer = pdf::viewer(e, (&page_png(80), 0, total), layer);
    });
    while h.turn() {}
}
pub(super) fn show_pdf(
    h: &mut Offscreen,
    p: &Recorded,
    total: i32,
    page0: Option<&str>,
) -> tempfile::TempDir {
    let dir = listed(h);
    disable_auto_preview(h);
    select(h, &Location::local(dir.path().join("todo.txt")));
    focus_view(h);
    space(h);
    wait_for_code_preview(h);
    mount_pdf(h, p, total, page0);
    dir
}
pub(super) fn pdf_state(h: &Offscreen) -> &PdfState {
    match &h.app().preview.viewer {
        Viewer::Pdf(p) => &p.state,
        _ => panic!("pdf"),
    }
}
fn find_st(h: &Offscreen) -> Option<FindStatus> {
    h.app().preview.viewer.find_status()
}
fn st(cur: Option<usize>, total: usize) -> Option<FindStatus> {
    Some(FindStatus {
        current: cur,
        total,
    })
}
fn start_find(h: &mut Offscreen, q: &str) {
    focus_key(h, pdf::PDF_KEY);
    press(h, Key::Command('f'), CTRL_CMD);
    type_text(h, q);
}
fn answer_page(p: &Recorded, i: usize, pages: i32, text_layer: Option<Arc<PdfTextLayer>>) -> usize {
    let req = p.request(i);
    let bytes = if req.media_size == MediaPreviewSize::new(16, 16) {
        Vec::new()
    } else {
        page_png(u32::try_from(req.media_size.width).unwrap())
    };
    p.answer(
        i,
        PreviewContent::Pdf {
            png: bytes,
            page: req.pdf_page,
            pages,
            text_layer,
        },
    );
    usize::try_from(req.pdf_page).unwrap()
}
fn rendering(h: &Offscreen) -> bool {
    matches!(&h.app().preview.viewer, Viewer::Pdf(pdf) if pdf.rendering())
}
/// Whether request `i` is asked once every render in flight has landed and the host is idle.
fn asked(h: &mut Offscreen, p: &Recorded, i: usize) -> bool {
    assert!(h.run_until(PATIENCE, |h| p.count() > i || !rendering(h)));
    while h.turn() {}
    p.count() > i
}
fn answer_pages(
    h: &mut Offscreen,
    p: &Recorded,
    total: i32,
    texts: &[Option<&str>],
    start: usize,
) -> usize {
    let mut i = start;
    while asked(h, p, i) {
        let req = p.request(i);
        let pg = usize::try_from(req.pdf_page).unwrap();
        let text = texts.get(pg).copied().flatten().map(|t| {
            let (w, hh) = if req.media_size == MediaPreviewSize::new(16, 16) {
                (16.0, 22.0)
            } else {
                (req.media_size.width as f32, req.media_size.height as f32)
            };
            text_layer(t, w, hh)
        });
        answer_page(p, i, total, text);
        while h.turn() {}
        i += 1;
        if i >= start + total as usize * 2 {
            break;
        }
    }
    i
}

hosted_test!(
    pdf_renders_serially_drops_stale_pages_jumps_and_handles_escape,
    |h| {
        let p = Recorded::default();
        let _dir = show_pdf(&mut h, &p, PAGES, None);

        assert!(h.run_until(PATIENCE, |_| p.count() == 1));
        for _ in 0..5 {
            h.turn();
        }
        assert_eq!(p.count(), 1);
        let pg = answer_page(&p, 0, PAGES, None);
        let w = u32::try_from(p.request(0).media_size.width).unwrap();
        wait_until(&mut h, |h| {
            pdf_state(h).held(pg).is_some_and(|[hw, _]| hw == w)
        });
        assert!(h.run_until(PATIENCE, |_| p.count() == 2));

        h.runtime()
            .update(|_, tx| tx.scroll_to_y(format!("{}-scroll", pdf::PDF_KEY), f32::MAX));
        assert!(h.run_until(PATIENCE, |_| p.dropped_unanswered(1)));

        let last = p.count() - 1;
        mount_pdf(&mut h, &p, PAGES, None);
        let stale = answer_page(&p, last, PAGES, None);
        for _ in 0..20 {
            h.turn();
        }
        assert_eq!(pdf_state(&h).held(stale), None);

        // Jump-to-page, Next button, Escape cancels edit then closes hovered preview.
        let (input_k, next_k) = (
            format!("{}-page-input", pdf::PDF_KEY),
            format!("{}-page-next", pdf::PDF_KEY),
        );
        fn page(h: &Offscreen) -> (usize, &str) {
            (pdf_state(h).current_page(), pdf_state(h).page_input_text())
        }
        assert_eq!(page(&h), (0, "1"));

        focus_key(&mut h, &input_k);
        assert!(pdf_state(&h).is_page_input_focused());
        type_text(&mut h, "15");
        key(&mut h, Key::Enter);
        for _ in 0..8 {
            h.turn();
        }
        assert!(
            page(&h) == (14, "15")
                && !pdf_state(&h).is_page_input_focused()
                && h.app().preview.enabled
        );

        click_key(&mut h, &next_k);
        assert_eq!(page(&h), (15, "16"));

        focus_key(&mut h, &input_k);
        ch(&mut h, "2");
        esc(&mut h);
        assert!(
            h.app().preview.enabled
                && !pdf_state(&h).is_page_input_focused()
                && page(&h) == (15, "16")
        );

        let (hx, hy) = element_center(&mut h, &format!("{}-scroll", pdf::PDF_KEY));
        h.runtime().pointer_move(hx, hy);
        while h.turn() {}
        focus_view(&mut h);
        esc(&mut h);
        assert!(!h.app().preview.enabled);
    }
);

fn pending_text_request(
    h: &mut Offscreen,
    p: &Recorded,
    start: usize,
    texts: &[Option<&str>],
) -> usize {
    // Visible pages and prefetch take priority over the fallback search.
    for i in start..start + texts.len() {
        p.wait_for(h, i);
        let req = p.request(i);
        if req.media_size == MediaPreviewSize::new(16, 16) {
            assert!(!p.dropped_unanswered(i), "search already cancelled");
            return i;
        }
        let size = req.media_size;
        let layer = texts[usize::try_from(req.pdf_page).unwrap()]
            .map(|text| text_layer(text, size.width as f32, size.height as f32));
        answer_page(p, i, i32::try_from(texts.len()).unwrap(), layer);
    }
    panic!("expected an in-flight text-only search request");
}

hosted_test!(
    pdf_find_per_page_fallback_stepping_offscreen_reveal_cancel_and_guards,
    |h| {
        // 1. Per-page TextOnly search, stepping/wrapping, Escape cleanup.
        let p = Recorded::default();
        let texts = [
            Some("Alpha intro p1"),
            Some("No match"),
            Some("Second ALPHA p3"),
            None,
            Some("Final alpha TREASURE p5"),
        ];
        let dir = show_pdf(&mut h, &p, 5, texts[0]);
        assert!(h.app().preview.viewer.searchable() && has_element_key(&h, "preview-find"));
        let next_i = answer_pages(&mut h, &p, 5, &texts, 0);

        start_find(&mut h, "alpha");
        assert!(h.app().preview.drawer.is_finding() && has_element_key(&h, "preview-find-field"));
        wait_until(&mut h, |h| find_st(h) == st(Some(1), 1));
        assert_eq!(pdf_state(&h).selected_text(), "Alpha");

        p.wait_for(&mut h, next_i);
        let after_i = answer_pages(&mut h, &p, 5, &texts, next_i);
        assert!(
            (next_i..after_i).any(|i| p.request(i).media_size == MediaPreviewSize::new(16, 16))
        );
        wait_until(&mut h, |h| find_st(h) == st(Some(1), 3));
        assert_eq!(pdf_state(&h).held(4), None);

        for (mods, cur, sel) in [
            (Mods::default(), 2, "ALPHA"),
            (Mods::default(), 3, "alpha"),
            (Mods::default(), 1, "Alpha"),
            (SHIFT, 3, "alpha"),
        ] {
            press(&mut h, Key::Enter, mods);
            assert_eq!(
                (find_st(&h), pdf_state(&h).selected_text().as_str()),
                (st(Some(cur), 3), sel)
            );
        }

        esc(&mut h);
        assert!(
            !h.app().preview.drawer.is_finding()
                && h.app().preview.enabled
                && focused_key(&h).as_deref() == Some(pdf::PDF_KEY)
                && find_st(&h) == st(None, 0)
                && pdf_state(&h).selected_text() == "alpha"
        );

        // 2. Offscreen async hit reveals page; 10xer `/` opens find & Escape returns focus.
        let po = Recorded::default();
        let off = [
            Some("p0"),
            Some("p1"),
            Some("p2"),
            Some("p3"),
            Some("p4 TREASURE"),
        ];
        mount_pdf(&mut h, &po, 5, off[0]);
        let idx = answer_pages(&mut h, &po, 5, &off, 0);
        assert_eq!(pdf_state(&h).scroll_offset(), 0.0);
        start_find(&mut h, "treasure");
        assert_eq!(find_st(&h), st(None, 0));
        po.wait_for(&mut h, idx);
        answer_pages(&mut h, &po, 5, &off, idx);
        wait_until(&mut h, |h| {
            find_st(h) == st(Some(1), 1) && pdf_state(h).scroll_offset() > 0.0
        });
        assert_eq!(pdf_state(&h).selected_text(), "TREASURE");
        esc(&mut h);

        set_prefs(&mut h, |s| s.tenxer_mode = true);
        focus_key(&mut h, pdf::PDF_KEY);
        ch(&mut h, "/");
        assert!(h.app().preview.drawer.is_finding() && h.app().preview.drawer.is_find_focused());
        type_text(&mut h, "treasure");
        assert_eq!(find_st(&h), st(Some(1), 1));
        esc(&mut h);
        assert_eq!(focused_key(&h).as_deref(), Some(pdf::PDF_KEY));
        set_prefs(&mut h, |s| s.tenxer_mode = false);

        // 3. In-flight TextOnly cancels on Escape, file switch, and preview close.
        let ct = [Some("First page text"); 8];
        for action in 0..3 {
            let pc = Recorded::default();
            mount_pdf(&mut h, &pc, 8, ct[0]);
            let start = answer_pages(&mut h, &pc, 8, &ct, 0);
            start_find(&mut h, "missing");
            let ci = pending_text_request(&mut h, &pc, start, &ct);
            match action {
                0 => esc(&mut h),
                1 => select(&mut h, &Location::local(dir.path().join("readme.md"))),
                _ => h.runtime().update(|a, tx| {
                    super::super::dismiss_escape(a, tx);
                }),
            }
            assert!(h.run_until(PATIENCE, |_| pc.dropped_unanswered(ci)));
            if action == 1 {
                select(&mut h, &Location::local(dir.path().join("todo.txt")));
            }
        }

        // 4. Locked and failed PDFs are not searchable and hide Find.
        for (name, msg, exp_open) in [
            ("readme.md", PDF_PASSWORD_PROTECTED, true),
            ("todo.txt", "Unable to parse damaged PDF", false),
        ] {
            let pm = Recorded::default();
            install(&mut h, &pm);
            select(&mut h, &Location::local(dir.path().join(name)));
            if !h.app().preview.enabled {
                focus_view(&mut h);
                space(&mut h);
            }
            pm.wait_for(&mut h, 0);
            pm.fail(0, msg);
            wait_until(
                &mut h,
                |h| matches!(h.app().preview.viewer, Viewer::Message { can_open, .. } if can_open == exp_open),
            );
            assert!(!h.app().preview.viewer.searchable() && !has_element_key(&h, "preview-find"));
            press(&mut h, Key::Command('f'), CTRL_CMD);
            assert!(!h.app().preview.drawer.is_finding());
        }
    }
);

hosted_test!(
    pdf_find_single_pass_index_cancel_failure_and_truncation,
    |h| {
        // 1. Single-pass index suppresses 16x16 TextOnly, reveals offscreen hit, upgrades glyphs, reuses index.
        let p = Recorded::default();
        p.enable_pdf_text();
        let texts = [
            Some("Page zero intro"),
            Some("p1"),
            Some("p2"),
            Some("p3"),
            Some("p4 TREASURE"),
        ];
        let dir = show_pdf(&mut h, &p, 5, texts[0]);
        let after_init = answer_pages(&mut h, &p, 5, &texts, 0);

        start_find(&mut h, "treasure");
        p.wait_for_pdf_text(&mut h, 0);
        wait_until(&mut h, |h| h.app().preview.viewer.busy().is_some());
        assert_eq!(p.count(), after_init);

        p.answer_pdf_text(
            0,
            Ok(PdfTextIndex {
                pages: texts.iter().map(|t| t.map(str::to_owned)).collect(),
                truncated: false,
            }),
        );
        wait_until(&mut h, |h| {
            find_st(h) == st(Some(1), 1)
                && h.app().preview.viewer.busy().is_none()
                && !h.app().preview.viewer.find_partial()
                && pdf_state(h).scroll_offset() > 0.0
        });
        assert!(!has_element_key(&h, "preview-find-partial"));
        p.wait_for(&mut h, after_init);
        let after_jump = answer_pages(&mut h, &p, 5, &texts, after_init);
        assert!(
            (after_init..after_jump)
                .all(|i| p.request(i).media_size != MediaPreviewSize::new(16, 16))
        );
        wait_until(&mut h, |h| pdf_state(h).selected_text() == "TREASURE");

        esc(&mut h);
        press(&mut h, Key::Command('f'), CTRL_CMD);
        type_text(&mut h, "intro");
        assert_eq!((find_st(&h), p.pdf_text_count()), (st(Some(1), 1), 1));
        esc(&mut h);

        // 2. Escape & file switch cancel in-flight index; single-page PDF skips extraction.
        let p2 = Recorded::default();
        p2.enable_pdf_text();
        mount_pdf(&mut h, &p2, 4, Some("Page zero"));
        let _ = answer_pages(&mut h, &p2, 4, &[Some("Page zero"); 4], 0);
        start_find(&mut h, "missing");
        p2.wait_for_pdf_text(&mut h, 0);
        esc(&mut h);
        assert!(h.run_until(PATIENCE, |_| p2.pdf_text_dropped_unanswered(0)));
        press(&mut h, Key::Command('f'), CTRL_CMD);
        p2.wait_for_pdf_text(&mut h, 1);
        select(&mut h, &Location::local(dir.path().join("readme.md")));
        assert!(h.run_until(PATIENCE, |_| p2.pdf_text_dropped_unanswered(1)));

        let single = Recorded::default();
        single.enable_pdf_text();
        mount_pdf(&mut h, &single, 1, Some("Only page"));
        start_find(&mut h, "only");
        assert_eq!((find_st(&h), single.pdf_text_count()), (st(Some(1), 1), 0));
        esc(&mut h);

        // 3. Failed and truncated indexes mark partial without fanning out to 16x16 TextOnly.
        let six = [
            Some("Alpha p0"),
            Some("No hit p1"),
            Some("Alpha p2"),
            Some("Alpha p3"),
            Some("Alpha p4"),
            Some("Alpha p5"),
        ];
        for (res, exp) in [
            (Err("sandboxed PDF text extraction timed out".into()), 1),
            (
                Ok(PdfTextIndex {
                    pages: vec![
                        Some("Alpha p0".into()),
                        Some("No hit p1".into()),
                        Some("Alpha p2".into()),
                    ],
                    truncated: true,
                }),
                2,
            ),
        ] {
            let pf = Recorded::default();
            pf.enable_pdf_text();
            mount_pdf(&mut h, &pf, 6, six[0]);
            let init = answer_pages(&mut h, &pf, 6, &six, 0);
            start_find(&mut h, "alpha");
            pf.wait_for_pdf_text(&mut h, 0);
            pf.answer_pdf_text(0, res);
            wait_until(&mut h, |h| {
                find_st(h) == st(Some(1), exp)
                    && h.app().preview.viewer.busy().is_none()
                    && h.app().preview.viewer.find_partial()
            });
            assert!(has_element_key(&h, "preview-find-partial") && !asked(&mut h, &pf, init));

            esc(&mut h);
            press(&mut h, Key::Command('f'), CTRL_CMD);
            assert!(
                !asked(&mut h, &pf, init)
                    && pf.pdf_text_count() == 1
                    && h.app().preview.viewer.find_partial()
            );
            esc(&mut h);
        }
    }
);

hosted_test!(
    pdf_initial_request_uses_target_page_and_already_open_jumps,
    |h| {
        let p = Recorded::default();
        install(&mut h, &p);
        let dir = listed(&mut h);
        let location = Location::local(dir.path().join("todo.txt"));

        let (loc, name) = (location.clone(), "todo.txt".to_owned());
        h.runtime().update(move |app, tx| {
            super::super::show_search_file_at(app, loc, name, Some(PreviewTarget::Page(4)), tx);
        });
        p.wait_for(&mut h, 0);
        assert_eq!(p.request(0).pdf_page, 3);
        assert_eq!(
            crate::preview::pending_target_for_test(h.app()),
            Some(PreviewTarget::Page(4))
        );

        let page = p.request(0).pdf_page;
        p.answer(
            0,
            PreviewContent::Pdf {
                png: page_png(80),
                page,
                pages: PAGES,
                text_layer: None,
            },
        );
        wait_until(&mut h, |h| matches!(h.app().preview.viewer, Viewer::Pdf(_)));
        assert_eq!(crate::preview::pending_target_for_test(h.app()), None);
        assert_eq!(pdf_state(&h).current_page(), 3);

        // Reopening the same file while its viewer is already open uses jump_to_page directly.
        let (loc, name) = (location, "todo.txt".to_owned());
        h.runtime().update(move |app, tx| {
            super::super::show_search_file_at(app, loc, name, Some(PreviewTarget::Page(2)), tx);
        });
        while h.turn() {}
        assert_eq!(crate::preview::pending_target_for_test(h.app()), None);
        assert_eq!(pdf_state(&h).current_page(), 1);

        // Reloading after the one-shot target was consumed starts at the first page again.
        let entry = h.app().preview.current.clone().unwrap();
        let before = p.count();
        h.runtime()
            .update(move |app, _| super::super::load::reload_keeping_view(app, entry));
        let reload = (before..p.count())
            .find(|&i| p.request(i).id.0 < u64::MAX / 2)
            .expect("reload request");
        assert_eq!(p.request(reload).pdf_page, 0);
        p.answer(
            reload,
            PreviewContent::Pdf {
                png: page_png(80),
                page: 0,
                pages: PAGES,
                text_layer: None,
            },
        );
        wait_until(&mut h, |h| {
            matches!(h.app().preview.viewer, Viewer::Pdf(_)) && pdf_state(h).current_page() == 0
        });
        assert_eq!(crate::preview::pending_target_for_test(h.app()), None);
    }
);
