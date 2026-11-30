// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::{Key, Mods};
use strata_core::{file_activity::HELD_FOR_OPERATION, model::Location};
use strata_fs::{
    adapters::ActiveOperation,
    services::{MediaPreviewSize, PreviewContent, SandboxedMedia},
};
use strata_preview::sandbox::MediaPreviewBackend;

use super::{
    disable_auto_preview, focus_view, listed, press,
    provider::{Recorded, install, listed_with, png},
    select, space, tree_has_name, wait_for_code_preview,
};
use crate::{
    host::offscreen::Offscreen,
    preview::{media::START_DECODER, viewer::Viewer},
    test_support::{PATIENCE, hosted},
};

const MODULE: &str = "preview::tests::held_operation";

fn release_path(operation: &ActiveOperation, path: std::path::PathBuf) {
    glib::MainContext::default().block_on(operation.release(vec![path], &gio::Cancellable::new()));
}

fn assert_held_preview_recovers(
    host: &mut Offscreen,
    row: &str,
    use_symlink: bool,
    name: &str,
    body: &str,
) {
    let real_folder = tempfile::tempdir().expect("real folder");
    let links = tempfile::tempdir().expect("link folder");
    let link = links.path().join("linked");
    if use_symlink {
        std::os::unix::fs::symlink(real_folder.path(), &link).expect("symlink");
    }
    let shown_in = if use_symlink {
        link.as_path()
    } else {
        real_folder.path()
    };
    let real_path = real_folder.path().join(name);
    std::fs::write(&real_path, body).expect("write fixture file");

    host.app().open(Location::local(shown_in));
    let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, counted), "{row}: folder listed");
    while host.turn() {}
    disable_auto_preview(host);

    let operation = ActiveOperation::begin([]);
    release_path(&operation, real_path);

    let shown_file = Location::local(shown_in.join(name));
    select(host, &shown_file);
    focus_view(host);
    space(host);

    let deferred = host.run_until(PATIENCE, |host| host.app().preview.released_from.is_some());
    assert!(deferred, "{row}: HELD_FOR_OPERATION records released_from");
    while host.turn() {}
    assert!(
        host.app().preview.viewer.is_empty(),
        "{row}: deferred preview keeps clean empty viewer instead of error card"
    );
    assert!(
        !tree_has_name(&host.tree(), "Preview unavailable"),
        "{row}: must not render Preview unavailable while held"
    );

    drop(operation);

    wait_for_code_preview(host);
    assert!(
        tree_has_name(&host.tree(), body),
        "{row}: preview automatically reloads and renders content after Notice::Lifted"
    );
    assert!(
        host.app().preview.released_from.is_none(),
        "{row}: released_from clears once reloaded"
    );

    press(host, Key::Escape, Mods::default());
}

#[test]
fn held_preview_defers_while_fenced_and_reloads_when_operation_lifts() {
    hosted(
        MODULE,
        "held_preview_defers_while_fenced_and_reloads_when_operation_lifts",
        |mut host| {
            for (row, use_symlink, name, body) in [
                ("direct folder", false, "direct.txt", "direct fence body"),
                (
                    "symlinked folder",
                    true,
                    "linked.txt",
                    "symlinked fence body",
                ),
            ] {
                assert_held_preview_recovers(&mut host, row, use_symlink, name, body);
            }
        },
    );
}

#[test]
fn held_failure_after_release_ended_retries_immediately_and_bounds_retries() {
    hosted(
        MODULE,
        "held_failure_after_release_ended_retries_immediately_and_bounds_retries",
        |mut host| {
            let folder = listed(&mut host);
            disable_auto_preview(&mut host);
            let provider = Recorded::default();
            install(&mut host, &provider);

            let todo = Location::local(folder.path().join("todo.txt"));
            select(&mut host, &todo);
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);

            assert!(!strata_core::file_activity::is_releasing());
            provider.fail(0, HELD_FOR_OPERATION);
            provider.wait_for(&mut host, 1);
            assert!(
                !matches!(host.app().preview.viewer, Viewer::Message { .. }),
                "post-lift HELD_FOR_OPERATION retries without flashing error card"
            );
            assert_eq!(provider.request(1).entry.location, todo);
            provider.answer_as(
                1,
                "text/plain",
                PreviewContent::Text {
                    content: "retried after post-lift race".into(),
                    truncated: false,
                },
            );
            wait_for_code_preview(&mut host);
            assert!(tree_has_name(&host.tree(), "retried after post-lift race"));

            // Repeated HELD_FOR_OPERATION without any active fence stops after the retry budget.
            let readme = Location::local(folder.path().join("readme.md"));
            select(&mut host, &readme);
            provider.wait_for(&mut host, 2);
            for index in 2..6 {
                provider.fail(index, HELD_FOR_OPERATION);
                if index < 5 {
                    provider.wait_for(&mut host, index + 1);
                }
            }
            let failed = host.run_until(PATIENCE, |host| {
                matches!(host.app().preview.viewer, Viewer::Message { .. })
            });
            assert!(
                failed,
                "exhausting retry budget falls back to Viewer::Message instead of looping forever"
            );
            while host.turn() {}
            assert_eq!(
                provider.count(),
                6,
                "initial attempt plus 3 retries must not issue unbounded loads"
            );
        },
    );
}

#[test]
fn switching_or_closing_while_held_does_not_clobber_after_operation_lifts() {
    hosted(
        MODULE,
        "switching_or_closing_while_held_does_not_clobber_after_operation_lifts",
        |mut host| {
            let folder = tempfile::tempdir().expect("tempdir");
            let held_path = folder.path().join("held.txt");
            let other_path = folder.path().join("other.txt");
            std::fs::write(&held_path, "held text content").expect("write held.txt");
            std::fs::write(&other_path, "other text content").expect("write other.txt");

            host.app().open(Location::local(folder.path()));
            let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
            assert!(host.run_until(PATIENCE, counted));
            while host.turn() {}
            disable_auto_preview(&mut host);

            let held_loc = Location::local(&held_path);
            let other_loc = Location::local(&other_path);

            // Subcase A: switch to another file while held; Notice::Lifted must not clobber it.
            let operation = ActiveOperation::begin([]);
            release_path(&operation, held_path.clone());

            select(&mut host, &held_loc);
            focus_view(&mut host);
            space(&mut host);
            assert!(
                host.run_until(PATIENCE, |host| host.app().preview.released_from.is_some()),
                "held.txt is deferred"
            );

            select(&mut host, &other_loc);
            let switched = host.run_until(PATIENCE, |host| {
                matches!(host.app().preview.viewer, Viewer::Code(_))
                    && host
                        .app()
                        .preview
                        .current
                        .as_ref()
                        .is_some_and(|entry| entry.location == other_loc)
            });
            assert!(switched, "switching to unfenced file loads it immediately");
            assert!(host.app().preview.released_from.is_none());

            drop(operation);
            host.run_until(Duration::from_millis(150), |_| false);
            assert_eq!(
                host.app()
                    .preview
                    .current
                    .as_ref()
                    .map(|entry| &entry.location),
                Some(&other_loc),
                "Notice::Lifted must not clobber the newly selected file"
            );
            assert!(tree_has_name(&host.tree(), "other text content"));

            // Subcase B: close preview while held; Notice::Lifted must not reopen it.
            let operation = ActiveOperation::begin([]);
            release_path(&operation, held_path);

            select(&mut host, &held_loc);
            assert!(
                host.run_until(PATIENCE, |host| host.app().preview.released_from.is_some()),
                "re-selecting fenced held.txt defers again"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().preview.enabled);
            assert!(host.app().preview.released_from.is_none());

            drop(operation);
            host.run_until(Duration::from_millis(150), |_| false);
            assert!(
                !host.app().preview.enabled,
                "Notice::Lifted must not reopen a closed preview"
            );
            assert!(host.app().preview.current.is_none());
        },
    );
}

#[test]
fn pdf_page_held_for_operation_defers_and_reloads_on_lift() {
    hosted(
        MODULE,
        "pdf_page_held_for_operation_defers_and_reloads_on_lift",
        |mut host| {
            let folder = listed_with(&mut host, &[("doc.pdf", ""), ("other.txt", "x")]);
            disable_auto_preview(&mut host);
            let provider = Recorded::default();
            install(&mut host, &provider);

            let doc = Location::local(folder.path().join("doc.pdf"));
            select(&mut host, &doc);
            focus_view(&mut host);
            space(&mut host);
            provider.wait_for(&mut host, 0);
            provider.answer_as(
                0,
                "application/pdf",
                PreviewContent::Pdf {
                    png: png(120, 160),
                    page: 0,
                    pages: 2,
                    text_layer: None,
                },
            );
            assert!(
                host.run_until(PATIENCE, |host| {
                    matches!(host.app().preview.viewer, Viewer::Pdf(_))
                }),
                "PDF viewer mounted"
            );
            provider.wait_for(&mut host, 1);

            let operation = ActiveOperation::begin([]);
            release_path(&operation, folder.path().join("other.txt"));

            provider.fail(1, HELD_FOR_OPERATION);
            assert!(
                host.run_until(PATIENCE, |host| host.app().preview.released_from.is_some()),
                "PDF page refusal defers reload while a fence is active"
            );
            assert!(host.app().preview.viewer.is_empty());

            drop(operation);
            provider.wait_for(&mut host, 2);
            assert_eq!(provider.request(2).entry.location, doc);
            provider.answer_as(
                2,
                "application/pdf",
                PreviewContent::Pdf {
                    png: png(120, 160),
                    page: 0,
                    pages: 2,
                    text_layer: None,
                },
            );
            assert!(
                host.run_until(PATIENCE, |host| {
                    matches!(host.app().preview.viewer, Viewer::Pdf(_))
                }),
                "PDF reloads cleanly once Notice::Lifted fires"
            );
        },
    );
}

#[test]
fn pdf_page_post_lift_held_retries_are_bounded() {
    hosted(
        MODULE,
        "pdf_page_post_lift_held_retries_are_bounded",
        |mut host| {
            let folder = listed_with(&mut host, &[("doc.pdf", "")]);
            disable_auto_preview(&mut host);
            let provider = Recorded::default();
            install(&mut host, &provider);

            let doc = Location::local(folder.path().join("doc.pdf"));
            select(&mut host, &doc);
            focus_view(&mut host);
            space(&mut host);

            assert!(!strata_core::file_activity::is_releasing());
            for attempt in 0..4 {
                let primary = attempt * 2;
                let secondary = primary + 1;
                provider.wait_for(&mut host, primary);
                provider.answer_as(
                    primary,
                    "application/pdf",
                    PreviewContent::Pdf {
                        png: png(120, 160),
                        page: 0,
                        pages: 2,
                        text_layer: None,
                    },
                );
                provider.wait_for(&mut host, secondary);
                provider.fail(secondary, HELD_FOR_OPERATION);
            }

            host.run_until(Duration::from_millis(150), |_| false);
            // If PdfState pops another page render after PageReply::Failed, failing it must
            // still see the saturated retry budget and never trigger another primary reload.
            let mut next = 8;
            while next < provider.count() {
                provider.fail(next, HELD_FOR_OPERATION);
                next += 1;
                while host.turn() {}
            }
            host.run_until(Duration::from_millis(150), |_| false);

            let primary_loads = (0..provider.count())
                .filter(|&index| provider.request(index).id.0 < u64::MAX / 2)
                .count();
            assert_eq!(
                primary_loads, 4,
                "initial PDF load plus 3 retries must not reset across primary Ready events"
            );
            assert!(
                matches!(host.app().preview.viewer, Viewer::Pdf(_)),
                "exhausted secondary PDF retry falls back to page failure without looping"
            );
        },
    );
}

#[test]
fn media_stream_post_lift_held_retries_stay_stopped_across_polls() {
    hosted(
        MODULE,
        "media_stream_post_lift_held_retries_stay_stopped_across_polls",
        |mut host| {
            let folder = listed_with(&mut host, &[("clip.mp4", "\0\0\0\u{18}ftypmp42\0\0\0\0")]);
            disable_auto_preview(&mut host);
            let provider = Recorded::default();
            install(&mut host, &provider);
            START_DECODER.set(Some(|_, _| Err(HELD_FOR_OPERATION.to_owned())));

            let clip_path = folder.path().join("clip.mp4");
            let clip = Location::local(&clip_path);
            select(&mut host, &clip);
            focus_view(&mut host);
            space(&mut host);

            assert!(!strata_core::file_activity::is_releasing());
            for attempt in 0..4 {
                provider.wait_for(&mut host, attempt);
                provider.answer_as(
                    attempt,
                    "video/mp4",
                    PreviewContent::SandboxedMedia {
                        media: SandboxedMedia {
                            path: clip_path.clone(),
                            size: MediaPreviewSize::new(320, 240),
                            backend: MediaPreviewBackend::Software,
                            audio_only: false,
                            input_owner: None,
                        },
                    },
                );
            }

            let failed = host.run_until(PATIENCE, |host| {
                matches!(&host.app().preview.viewer, Viewer::Media(media) if media.state.error().is_some())
            });
            assert!(
                failed,
                "exhausted media retries fall back to media error state"
            );

            // Repeated poll turns must see the saturated retry budget and never restart.
            for _ in 0..8 {
                host.step_virtual(0.1);
                while host.turn() {}
            }
            assert_eq!(
                provider.count(),
                4,
                "saturated retry budget prevents media::poll from looping forever"
            );

            START_DECODER.set(None);
        },
    );
}
