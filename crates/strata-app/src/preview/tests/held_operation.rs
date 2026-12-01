// SPDX-License-Identifier: MIT

use std::time::Duration;

use strata_core::{file_activity::HELD_FOR_OPERATION, model::Location};
use strata_fs::{adapters::ActiveOperation, services::PreviewContent};

use super::*;
use crate::preview::media::START_DECODER;

fn release(op: &ActiveOperation, path: std::path::PathBuf) {
    glib::MainContext::default().block_on(op.release(vec![path], &gio::Cancellable::new()));
}

hosted_test!(
    held_preview_defers_recovers_for_direct_and_symlink_and_does_not_clobber,
    |h| {
        for (symlink, name, body) in [
            (false, "direct.txt", "direct fence body"),
            (true, "linked.txt", "symlinked fence body"),
        ] {
            let (real, links) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let link = links.path().join("linked");
            if symlink {
                std::os::unix::fs::symlink(real.path(), &link).unwrap();
            }
            let shown = if symlink { link.as_path() } else { real.path() };
            let real_path = real.path().join(name);
            std::fs::write(&real_path, body).unwrap();
            std::fs::write(real.path().join("other.txt"), "other body").unwrap();

            h.app().open(Location::local(shown));
            wait_until(&mut h, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            });
            disable_auto_preview(&mut h);

            let op = ActiveOperation::begin([]);
            release(&op, real_path.clone());
            select(&mut h, &Location::local(shown.join(name)));
            focus_view(&mut h);
            space(&mut h);
            wait_until(&mut h, |h| h.app().preview.released_from.is_some());
            assert!(
                h.app().preview.viewer.is_empty()
                    && !tree_has_name(&h.tree(), "Preview unavailable")
            );
            drop(op);
            wait_for_code_preview(&mut h);
            assert!(tree_has_name(&h.tree(), body) && h.app().preview.released_from.is_none());

            if !symlink {
                let other = Location::local(shown.join("other.txt"));
                let op2 = ActiveOperation::begin([]);
                release(&op2, real_path.clone());
                esc(&mut h);
                select(&mut h, &Location::local(shown.join(name)));
                focus_view(&mut h);
                space(&mut h);
                wait_until(&mut h, |h| h.app().preview.released_from.is_some());
                select(&mut h, &other);
                wait_until(&mut h, |h| {
                    matches!(h.app().preview.viewer, Viewer::Code(_))
                        && h.app()
                            .preview
                            .current
                            .as_ref()
                            .is_some_and(|e| e.location == other)
                });
                drop(op2);
                h.run_until(Duration::from_millis(150), |_| false);
                assert!(
                    h.app().preview.current.as_ref().map(|e| &e.location) == Some(&other)
                        && tree_has_name(&h.tree(), "other body")
                );

                let op3 = ActiveOperation::begin([]);
                release(&op3, real_path);
                select(&mut h, &Location::local(shown.join(name)));
                wait_until(&mut h, |h| h.app().preview.released_from.is_some());
                esc(&mut h);
                drop(op3);
                h.run_until(Duration::from_millis(150), |_| false);
                assert!(!h.app().preview.enabled && h.app().preview.current.is_none());
            } else {
                esc(&mut h);
            }
        }
    }
);

hosted_test!(
    post_lift_held_retries_are_bounded_for_text_pdf_and_media,
    |h| {
        let dir = listed_with(
            &mut h,
            &[("doc.pdf", ""), ("other.txt", "x"), ("clip.mp4", MP4)],
        );
        disable_auto_preview(&mut h);

        // 1. Text: post-lift HELD_FOR_OPERATION retries cleanly once, saturates after 3 retries.
        let p = Recorded::default();
        install(&mut h, &p);
        select(&mut h, &Location::local(dir.path().join("todo.txt")));
        focus_view(&mut h);
        space(&mut h);
        p.wait_for(&mut h, 0);
        p.fail(0, HELD_FOR_OPERATION);
        p.wait_for(&mut h, 1);
        assert!(!matches!(h.app().preview.viewer, Viewer::Message { .. }));
        p.answer_as(
            1,
            "text/plain",
            PreviewContent::Text {
                content: "retried".into(),
                truncated: false,
            },
        );
        wait_for_code_preview(&mut h);
        assert!(tree_has_name(&h.tree(), "retried"));

        select(&mut h, &Location::local(dir.path().join("readme.md")));
        p.wait_for(&mut h, 2);
        for i in 2..6 {
            p.fail(i, HELD_FOR_OPERATION);
            if i < 5 {
                p.wait_for(&mut h, i + 1);
            }
        }
        wait_until(&mut h, |h| {
            matches!(h.app().preview.viewer, Viewer::Message { .. })
        });
        assert_eq!(p.count(), 6);

        // 2. PDF: active fence defers & reloads on lift; post-lift secondary retries cap at 4 primary loads.
        let pdf_page0 = || PreviewContent::Pdf {
            png: png(120, 160),
            page: 0,
            pages: 2,
            text_layer: None,
        };
        let p_pdf = Recorded::default();
        install(&mut h, &p_pdf);
        select(&mut h, &Location::local(dir.path().join("doc.pdf")));
        p_pdf.wait_for(&mut h, 0);
        p_pdf.answer_as(0, "application/pdf", pdf_page0());
        wait_until(&mut h, |h| matches!(h.app().preview.viewer, Viewer::Pdf(_)));
        p_pdf.wait_for(&mut h, 1);

        let op = ActiveOperation::begin([]);
        release(&op, dir.path().join("other.txt"));
        p_pdf.fail(1, HELD_FOR_OPERATION);
        wait_until(&mut h, |h| h.app().preview.released_from.is_some());
        assert!(h.app().preview.viewer.is_empty());
        drop(op);

        let mut next = 2;
        for _ in 0..4 {
            p_pdf.wait_for(&mut h, next);
            p_pdf.answer_as(next, "application/pdf", pdf_page0());
            next += 1;
            p_pdf.wait_for(&mut h, next);
            p_pdf.fail(next, HELD_FOR_OPERATION);
            next += 1;
        }
        h.run_until(Duration::from_millis(150), |_| false);
        while next < p_pdf.count() {
            p_pdf.fail(next, HELD_FOR_OPERATION);
            next += 1;
            while h.turn() {}
        }
        h.run_until(Duration::from_millis(150), |_| false);
        let primary = (2..p_pdf.count())
            .filter(|&i| p_pdf.request(i).id.0 < u64::MAX / 2)
            .count();
        assert!(primary == 4 && matches!(h.app().preview.viewer, Viewer::Pdf(_)));

        // 3. Media stream: post-lift HELD_FOR_OPERATION stops after 4 attempts.
        let pm = Recorded::default();
        install(&mut h, &pm);
        START_DECODER.set(Some(|_, _| Err(HELD_FOR_OPERATION.to_owned())));
        let clip = dir.path().join("clip.mp4");
        select(&mut h, &Location::local(&clip));
        for i in 0..4 {
            pm.wait_for(&mut h, i);
            pm.answer_as(i, "video/mp4", sandboxed(clip.clone(), false));
        }
        wait_until(
            &mut h,
            |h| matches!(&h.app().preview.viewer, Viewer::Media(m) if m.state.error().is_some()),
        );
        for _ in 0..8 {
            h.step_virtual(0.1);
            while h.turn() {}
        }
        assert_eq!(pm.count(), 4);
        START_DECODER.set(None);
    }
);
