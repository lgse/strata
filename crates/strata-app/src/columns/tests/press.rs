// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::path::Path;

use super::{Load, MODULE, click_pt, idle, open, ptr, row_pt, wait};
use crate::{
    host::offscreen::Offscreen,
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process},
};

fn markers(host: &Offscreen) -> (usize, Option<usize>, f32) {
    (
        host.app().columns.state.active(),
        host.app().browser().active_depth(),
        host.app().columns.state.strip_offset(),
    )
}

/// Opens `root` | Documents | infinitexyz, with the last column active.
fn open_infinitexyz(host: &mut Offscreen, root: &Path) {
    for dir in ["Documents/infinitexyz", "Documents/Versions", "Pictures"] {
        std::fs::create_dir_all(root.join(dir)).expect("dir");
    }
    std::fs::write(root.join("Documents/notes.txt"), "n").expect("file");
    open(host, root);
    let documents = row_pt(host, 0, "Documents", false);
    click_pt(host, documents);
    wait(host, "documents", |s| {
        s.pane("Documents")
            .is_some_and(|p| p.names().contains(&"infinitexyz"))
    });
    reopen_infinitexyz(host);
}

fn reopen_infinitexyz(host: &mut Offscreen) {
    // The strip may still be scrolling to the new column, which would leave the click beside it.
    idle(host);
    let infinitexyz = row_pt(host, 1, "infinitexyz", false);
    click_pt(host, infinitexyz);
    wait(host, "infinitexyz", |s| {
        s.pane("infinitexyz").is_some() && s.directory.as_deref() == Some("infinitexyz")
    });
    idle(host);
}

#[test]
fn parent_folder_press_keeps_child_active_and_strip_still() {
    in_own_process(
        &format!("{MODULE}::press::parent_folder_press_keeps_child_active_and_strip_still"),
        &[],
        || {
            let ui = UiThread::claim().expect("ui");
            let mut host = Offscreen::sized(ui, startup::load_settings(), (840.0, 600.0));
            // demo | Documents | infinitexyz, deep enough that the strip overflows.
            let root = tempfile::tempdir().expect("root");
            open_infinitexyz(&mut host, root.path());
            let state = &host.app().columns.state;
            assert!(
                state.active() == 2 && state.strip_overflows(),
                "setup wants an overflowing strip with column 2 active"
            );
            let before = state.strip_offset();
            assert!(before > 0.0, "setup wants a scrolled strip");
            // The last column's right edge sits flush with the strip's right edge; any
            // backward snap of the offset leaves it clipped.
            let content_right = before + state.strip_rect().w;

            let open_child = row_pt(&mut host, 1, "infinitexyz", false);
            ptr(&mut host, open_child, true);
            assert_eq!(
                markers(&host),
                (2, Some(2), before),
                "press moved the strip"
            );
            ptr(&mut host, open_child, false);
            assert_eq!(
                markers(&host),
                (2, Some(2), before),
                "re-entering the open child moved the strip"
            );

            // The press hands the browser the parent column; the view must not follow it
            // at any frame of the release, swap and settle.
            let sibling = row_pt(&mut host, 1, "Versions", false);
            ptr(&mut host, sibling, true);
            assert_eq!(
                markers(&host),
                (2, Some(1), before),
                "sibling press moved the strip"
            );
            let wrong_active = Cell::new(None);
            let min_offset = Cell::new(f32::MAX);
            let sample = |host: &Offscreen| {
                let (active, _, offset) = markers(host);
                if active != 2 && wrong_active.get().is_none() {
                    wrong_active.set(Some(active));
                }
                min_offset.set(min_offset.get().min(offset));
            };
            host.runtime().pointer_up(sibling.0, sibling.1);
            let listed = host.run_until(PATIENCE, |h| {
                sample(h);
                h.app().columns.load(2) == Some(&Load::Listed)
            });
            for _ in 0..300 {
                if !host.step_virtual(1.0 / 60.0) {
                    break;
                }
                sample(&host);
            }
            idle(&mut host);
            sample(&host);
            assert!(listed, "the sibling column never listed");
            assert_eq!(
                wrong_active.get(),
                None,
                "the view's active column became the parent mid-gesture"
            );
            assert!(
                min_offset.get() >= before - 0.5,
                "the strip's offset decreased: {} < {before}",
                min_offset.get()
            );
            let (active, browser, offset) = markers(&host);
            assert_eq!(
                (active, browser),
                (2, Some(2)),
                "opening the sibling moved the active column"
            );
            let page = host.app().columns.state.strip_rect().w;
            assert!(
                offset + page >= content_right - 0.5,
                "opening the sibling under-scrolled the strip: {offset} + {page} < {content_right}"
            );

            let file = row_pt(&mut host, 1, "notes.txt", false);
            ptr(&mut host, file, true);
            assert_eq!(host.app().columns.state.active(), 1);
            ptr(&mut host, file, false);
            wait(&mut host, "closed", |s| {
                s.directory.as_deref() == Some("Documents") && s.panes.len() == 2
            });
        },
    );
}

#[test]
fn parent_blank_press_focuses_parent_on_release() {
    in_own_process(
        &format!("{MODULE}::press::parent_blank_press_focuses_parent_on_release"),
        &[],
        || {
            let ui = UiThread::claim().expect("ui");
            // Narrow enough to overflow, wide enough that the parent column is not clipped:
            // a clipped column takes the peek path instead.
            let mut host = Offscreen::sized(ui, startup::load_settings(), (1150.0, 600.0));
            let root = tempfile::tempdir().expect("root");
            open_infinitexyz(&mut host, root.path());
            let before = markers(&host);
            assert!(
                before.0 == 2 && host.app().columns.state.strip_overflows(),
                "setup wants an overflowing strip with column 2 active"
            );
            let last = row_pt(&mut host, 1, "notes.txt", false);
            let blank = (last.0, last.1 + 100.0);

            // The browser may take the parent column with the press's cleared selection,
            // as with a sibling press; the view must not.
            ptr(&mut host, blank, true);
            let (active, _, offset) = markers(&host);
            assert_eq!(
                (active, host.app().columns.state.targeted(), offset),
                (before.0, before.0, before.2),
                "the blank press focused the parent column before release"
            );
            ptr(&mut host, blank, false);
            wait(&mut host, "the child column to close", |s| {
                s.directory.as_deref() == Some("Documents") && s.pane("infinitexyz").is_none()
            });
            let (active, browser, offset) = markers(&host);
            assert_eq!(
                (active, browser),
                (1, Some(1)),
                "the release did not focus the parent column"
            );
            assert!(
                offset < before.2,
                "the release did not reveal the parent column"
            );

            // Neither a marquee nor a cancelled press ends in a background click, and the
            // browser already took the parent column on press: the view has to follow it.
            reopen_infinitexyz(&mut host);
            ptr(&mut host, blank, true);
            assert_eq!(
                markers(&host).0,
                2,
                "the blank press moved the active column"
            );
            let dragged = (blank.0, blank.1 - 40.0);
            host.runtime().pointer_move(dragged.0, dragged.1);
            host.turn();
            idle(&mut host);
            let (active, browser, _) = markers(&host);
            assert_eq!(
                (active, browser),
                (1, Some(1)),
                "the marquee left its column inactive"
            );
            ptr(&mut host, dragged, false);

            reopen_infinitexyz(&mut host);
            ptr(&mut host, blank, true);
            host.runtime().cancel_pointer();
            host.turn();
            idle(&mut host);
            let (active, browser, _) = markers(&host);
            assert_eq!(
                (active, browser),
                (1, Some(1)),
                "the cancelled press left the view and the browser on different columns"
            );
        },
    );
}
