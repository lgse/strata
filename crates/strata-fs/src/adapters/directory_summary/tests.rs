// SPDX-License-Identifier: MIT

mod mount_lanes;

use std::{cell::RefCell, fs, path::Path, rc::Rc, time::Duration};

use super::*;
use crate::test_support::PrivateContext;

async fn summarize_budget(
    root: &Path,
    max_depth: usize,
    time_budget: Duration,
) -> Result<DirectorySummary, glib::Error> {
    summarize_directory_with_budget(&gio::File::for_path(root), max_depth, time_budget, |_| {})
        .await
}

#[test]
fn measurement_symlinks_budgets_degradation_fences_progress_and_abort() {
    use std::os::unix::fs::PermissionsExt;
    let ctx = PrivateContext::new();

    // Empty, missing, nested hidden/visible counts without following symlinks (loops/broken/outside).
    let root = tempfile::tempdir().expect("fixture");
    let outside = tempfile::tempdir().expect("outside");
    assert!(
        ctx.block_on(summarize_directory(&gio::File::for_path(
            root.path().join("missing")
        )))
        .is_err()
    );
    let empty = ctx
        .block_on(summarize_directory(&gio::File::for_path(root.path())))
        .expect("empty");
    assert!(
        empty.item_count == 0
            && empty.child_count == 0
            && empty.child_count_complete()
            && empty.total_size == 0
            && !empty.truncated()
    );

    fs::create_dir(root.path().join("nested")).expect("d");
    fs::write(root.path().join("top"), b"abc").expect("f");
    fs::write(root.path().join("nested/child"), b"12345").expect("f");
    fs::write(root.path().join("nested/.hidden"), b"hidden").expect("f");
    std::os::unix::fs::symlink(root.path(), root.path().join("nested/loop")).expect("s");
    std::os::unix::fs::symlink(root.path().join("missing"), root.path().join("broken")).expect("s");
    fs::write(outside.path().join("excluded"), b"excluded content").expect("f");
    std::os::unix::fs::symlink(outside.path(), root.path().join("link")).expect("s");
    fs::create_dir_all(root.path().join(".hidden/visible")).expect("d");
    fs::write(root.path().join(".hidden/visible/file"), b"1234").expect("f");
    let s = ctx
        .block_on(summarize_directory(&gio::File::for_path(root.path())))
        .expect("summary");
    assert!(
        s.item_count == 10
            && s.child_count == 5
            && s.child_count_complete()
            && s.total_size == 18
            && s.visible_file_count == 5
            && s.visible_folder_count == 1
            && !s.truncated()
    );

    // Time budget (Duration::ZERO) & depth budget (continues across sibling batches & matches reported progress).
    let timed = ctx
        .block_on(summarize_budget(root.path(), MAX_DEPTH, Duration::ZERO))
        .expect("timed");
    assert!(
        timed.truncated()
            && timed.issues.timed_out
            && !timed.issues.depth_limited
            && !timed.child_count_complete()
            && timed.item_count == 0
    );

    let deep = tempfile::tempdir().expect("deep");
    let siblings = ENUMERATION_BATCH_SIZE as usize + 8;
    for i in 0..siblings {
        fs::create_dir_all(deep.path().join("parent").join(format!("sub-{i:03}/inner")))
            .expect("d");
    }
    let last = Rc::new(Cell::new(DirectorySummary::default()));
    let obs = last.clone();
    let ds = ctx
        .block_on(summarize_directory_with_budget(
            &gio::File::for_path(deep.path()),
            1,
            TIME_BUDGET,
            move |t| obs.set(t),
        ))
        .expect("deep");
    assert!(
        ds.truncated()
            && ds.issues.depth_limited
            && ds.child_count == 1
            && ds.child_count_complete()
            && ds.item_count == 1 + siblings
            && ds.item_count == last.get().item_count
    );

    // Inaccessible subdir, closed enumerator mid-walk, & operation fences (pre + mid-walk) degrade gracefully.
    let blocked_root = tempfile::tempdir().expect("b");
    let blocked = blocked_root.path().join("blocked");
    fs::create_dir_all(&blocked).expect("d");
    fs::create_dir_all(blocked_root.path().join("visible/deep/inner")).expect("d");
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).expect("p");
    let is_root = fs::read_dir(&blocked).is_ok();
    let bs = ctx
        .block_on(summarize_budget(blocked_root.path(), 1, TIME_BUDGET))
        .expect("inacc");
    let _ = fs::set_permissions(&blocked, fs::Permissions::from_mode(0o755));
    if !is_root {
        assert!(
            bs.truncated()
                && bs.issues.unreadable
                && bs.issues.depth_limited
                && bs.child_count == 2
                && bs.child_count_complete()
        );
    }

    let closed_root = tempfile::tempdir().expect("c");
    for i in 0..200 {
        fs::write(closed_root.path().join(i.to_string()), b"abc").expect("f");
    }
    let cf = gio::File::for_path(closed_root.path());
    let enumerator = ctx.block_on(enumerate_children(&cf)).expect("e");
    let handle = enumerator.clone();
    let budget = MeasurementBudget::for_test(move |_| {
        assert!(handle.close(gio::Cancellable::NONE).0);
    });
    let cs = ctx
        .block_on(measure_children(&cf, enumerator, 0, false, budget.clone()))
        .expect("p");
    assert!(
        cs.issues.unreadable
            && !cs.child_count_complete()
            && cs.total_size > 0
            && cs.total_size < 600
            && cs.total_size == budget.reported.get().total_size
    );

    for mid_walk in [false, true] {
        let fr = tempfile::tempdir().expect("f");
        fs::create_dir(fr.path().join("sub")).expect("d");
        for i in 0..100 {
            fs::write(fr.path().join(format!("f-{i}")), b"c").expect("f");
        }
        fs::write(fr.path().join("sub/inner"), b"c").expect("f");
        let op = crate::services::file_activity::begin(Default::default());
        let fences = Rc::new(RefCell::new(Vec::new()));
        let ch = fences.clone();
        let fp = fr.path().to_path_buf();
        let cb: Box<dyn Fn(DirectorySummary)> = if !mid_walk {
            fences.borrow_mut().push(op.fence([fr.path().join("sub")]));
            Box::new(|_| {})
        } else {
            Box::new(move |p: DirectorySummary| {
                if p.item_count > 0 && ch.borrow().is_empty() {
                    let fence = op.fence([fp.clone()]);
                    fence.stop_reads();
                    ch.borrow_mut().push(fence);
                }
            })
        };
        let fs_res = ctx
            .block_on(summarize_directory_with_budget(
                &gio::File::for_path(fr.path()),
                MAX_DEPTH,
                TIME_BUDGET,
                cb,
            ))
            .expect("fenced");
        fences.borrow_mut().clear();
        assert!(fs_res.issues.unreadable && fs_res.item_count < if mid_walk { 100 } else { 102 });
    }

    // Batched monotonic progress and immediate abort stop.
    let updates = Rc::new(RefCell::new(Vec::new()));
    let obs = updates.clone();
    let ps = ctx
        .block_on(summarize_directory_with_progress(&cf, move |t| {
            obs.borrow_mut().push(t)
        }))
        .expect("p");
    let u = updates.borrow();
    assert!(
        ps.total_size == 600
            && u.first() == Some(&DirectorySummary::default())
            && u.last() == Some(&ps)
    );
    assert!(u.len() < 200 && u.windows(2).all(|p| p[0].item_count < p[1].item_count));

    let abort_dir = tempfile::tempdir().expect("a");
    for i in 0..600 {
        fs::write(abort_dir.path().join(i.to_string()), b"abc").expect("f");
    }
    ctx.with_thread_default(|| {
        let updates = Rc::new(RefCell::new(Vec::new()));
        let obs = updates.clone();
        let file = gio::File::for_path(abort_dir.path());
        let task = ctx.spawn_local(async move {
            summarize_directory_with_progress(&file, move |t| obs.borrow_mut().push(t)).await
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while updates.borrow().last().is_none_or(|t| t.item_count == 0) {
            assert!(Instant::now() < deadline);
            ctx.iteration(false);
        }
        let before = updates.borrow().clone();
        task.abort();
        ctx.block_on(glib::timeout_future(Duration::from_millis(20)));
        assert_eq!(*updates.borrow(), before);
    })
    .expect("ctx");

    // measure_entry never triggers GLib-GIO criticals on unset optional attributes.
    let logs = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let rec = logs.clone();
    let tid = std::thread::current().id();
    let handler = glib::log_set_handler(
        Some("GLib-GIO"),
        glib::LogLevels::LEVEL_CRITICAL,
        false,
        false,
        move |_, _, msg| {
            if std::thread::current().id() == tid
                && (msg.contains("standard::") || msg.contains("gfileinfo.c"))
            {
                rec.lock().expect("l").push(msg.to_owned());
            }
        },
    );
    for kind in [gio::FileType::Regular, gio::FileType::Directory] {
        let info = gio::FileInfo::new();
        info.set_name("nested");
        info.set_file_type(kind);
        let scope = WalkScope {
            directory: gio::File::for_path(root.path()),
            depth: 0,
            hidden_ancestor: false,
            budget: MeasurementBudget::for_test(|_| {}),
        };
        ctx.block_on(measure_entry(&scope, info));
    }
    glib::log_remove_handler(Some("GLib-GIO"), handler);
    assert!(logs.lock().expect("l").is_empty());
}

fn fill_folders(folder: &Path, levels: usize) {
    if levels == 0 {
        fs::write(folder.join("file"), b"1234").expect("f");
        fs::write(folder.join(".hidden"), b"12").expect("h");
        return;
    }
    for i in 0..PARALLEL_DIRECTORIES {
        let child = folder.join(format!("d-{i}"));
        fs::create_dir(&child).expect("d");
        fill_folders(&child, levels - 1);
    }
}

#[test]
fn overlapped_folder_reads_keep_totals_under_a_descriptor_limit() {
    crate::test_support::isolated_test(
        "adapters::directory_summary::tests::overlapped_folder_reads_keep_totals_under_a_descriptor_limit",
        || {
            let ctx = PrivateContext::new();
            let root = tempfile::tempdir().expect("fixture");
            fill_folders(root.path(), 3);
            fs::write(root.path().join("top"), b"abc").expect("top");
            let fan = PARALLEL_DIRECTORIES;
            let leaves = fan * fan * fan;
            let folders = fan + fan * fan + leaves;

            // Fewer descriptors than folders: overlapping every level's siblings at once
            // would run out and report readable folders as unreadable.
            let limit = 256;
            assert!(folders > limit as usize);
            rustix::process::setrlimit(
                rustix::process::Resource::Nofile,
                rustix::process::Rlimit {
                    current: Some(limit),
                    maximum: Some(limit),
                },
            )
            .expect("limit");

            let summary = ctx
                .block_on(summarize_directory(&gio::File::for_path(root.path())))
                .expect("summary");
            assert!(!summary.truncated());
            assert_eq!(summary.item_count, 1 + folders + 2 * leaves);
            assert_eq!(summary.total_size, 3 + 6 * leaves as u64);
            assert_eq!(summary.visible_file_count, 1 + leaves);
            assert_eq!(summary.visible_folder_count, folders);
        },
    );
}
