// SPDX-License-Identifier: MIT

use super::*;
use crate::adapters::{
    directory_summary::summarize_directory,
    gio_close::tests::{Probe, probed_file, probed_folder, pump_until},
};

#[test]
fn what_an_operation_lets_go_of_is_closed_on_a_worker() {
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Site {
        TransferSize,
        Delete,
        DeleteKeeping,
        Summary,
        NewFile,
    }

    let _serial = serial().expect("lock");
    let ctx = glib::MainContext::default();
    let _owner = ctx.acquire().expect("main context");
    let ui = thread::current().id();
    let mut bad = Vec::new();
    for site in [
        Site::TransferSize,
        Site::Delete,
        Site::DeleteKeeping,
        Site::Summary,
        Site::NewFile,
    ] {
        for stop_open in [false, true] {
            let probe = Arc::new(Probe::default());
            let cancel = gio::Cancellable::new();
            if stop_open {
                probe.hold();
            }
            let walked = Rc::new(Cell::new(false));
            let folder = probed_folder(&probe);
            let file = (site == Site::NewFile).then(|| probed_file(&probe));
            let (c2, w2) = (cancel.clone(), walked.clone());
            let task = ctx.spawn_local(async move {
                match site {
                    Site::TransferSize => {
                        let _ = super::super::transfer_size(folder, c2, None).await;
                    }
                    Site::Delete => {
                        let _ = super::super::deletion::permanently_delete(folder, true, c2).await;
                    }
                    Site::DeleteKeeping => {
                        let kept = Rc::new(vec![folder.child("kept")]);
                        let _ =
                            super::super::deletion::permanently_delete_keeping(folder, kept, c2)
                                .await;
                    }
                    Site::Summary => {
                        let _ = summarize_directory(&folder).await;
                    }
                    Site::NewFile => {
                        let _ =
                            super::super::create_entry::create_empty_file(&file.expect("ok"), &c2)
                                .await;
                    }
                }
                w2.set(true);
            });
            if stop_open {
                pump_until(&ctx, "open", || probe.answering());
                if site == Site::Summary {
                    task.abort();
                    walked.set(true);
                } else {
                    cancel.cancel();
                }
                probe.release();
            }
            drop(task);
            pump_until(&ctx, "done", || walked.get() && probe.finalized());
            if probe.closed_on() == Some(ui) {
                bad.push((site, stop_open));
            }
        }
    }
    assert_eq!(bad, []);
}
