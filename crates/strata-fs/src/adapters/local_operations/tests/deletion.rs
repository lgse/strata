// SPDX-License-Identifier: MIT

use super::fs_quirks::{Births, HoldGuard, Op, Racer, Trash, hold};
use super::*;
use crate::adapters::local_operations::{
    Deadline, LocalDeleteJob, LocalDeleteQueue, PinnedEntry, RemovedReporter,
    parallel_delete_local_blocking_with_workers, parallel_delete_local_with,
    process_local_delete_job, retry_local_open, run_local_delete_workers,
};
use crate::{
    adapters::trash_support::SystemTrash,
    model::hidden_names::foreign_leftover,
    services::{Holder, file_activity},
};
use std::sync::{Barrier, Mutex, atomic::Ordering, mpsc};

mod mounts;
mod open_files;
mod pins;
mod reporting;
mod symlinks;
mod trash;
mod workers;

fn delete_root(path: &Path) -> Result<PinnedEntry, Box<dyn Error>> {
    Ok(PinnedEntry {
        parent: Arc::new(open_local_parent_directory(path.parent().ok_or("p")?)?),
        name: path.file_name().ok_or("n")?.to_owned(),
        identity: None,
    })
}

fn enqueue_root(queue: &Arc<LocalDeleteQueue>, root: PinnedEntry) {
    queue.enqueue(LocalDeleteJob::Entry {
        parent: root.parent,
        name: root.name,
        expected: root.identity,
        guard: None,
        completion: None,
        deadline: Default::default(),
    });
}

fn process_next(queue: &Arc<LocalDeleteQueue>) {
    process_local_delete_job(queue, queue.next_job().expect("job"));
    queue.finish_job();
}

fn delete_settled(event: &OperationEvent) -> bool {
    matches!(
        event,
        OperationEvent::Deleted { .. }
            | OperationEvent::CompletedWithErrors { .. }
            | OperationEvent::Failed { .. }
            | OperationEvent::Cancelled { .. }
    )
}

fn delete_and_wait(entries: Vec<FileEntry>, permanent: bool) -> Vec<OperationEvent> {
    delete_checked(entries, permanent, None)
}

fn capture_source(entry: &FileEntry) -> crate::services::ExpectedSources {
    let answer = glib::MainContext::default()
        .block_on(super::super::probes::sources(
            std::slice::from_ref(&entry.location),
            &gio::Cancellable::new(),
        ))
        .pop()
        .expect("source answer")
        .expect("capture original");
    Arc::new([(entry.location.clone(), answer.expected)].into())
}

#[test]
fn checked_trash_rejects_a_replacement_and_permanent_escalation() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let path = root.path().join("file");
    fs::write(&path, "first")?;
    let entry = file_entry(&path);
    let expected = capture_source(&entry);
    for permanent in [true, false] {
        if !permanent {
            fs::rename(&path, root.path().join("saved"))?;
            fs::write(&path, "other")?;
        }
        let events = delete_checked(vec![entry.clone()], permanent, Some(expected.clone()));
        assert!(matches!(events.last(), Some(OperationEvent::Failed { .. })));
        assert_eq!(
            fs::read(&path)?,
            if permanent { b"first" } else { b"other" }
        );
    }
    Ok(())
}

fn delete_checked(
    entries: Vec<FileEntry>,
    permanent: bool,
    expected: Option<crate::services::ExpectedSources>,
) -> Vec<OperationEvent> {
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let req = DeleteRequest {
        expected,
        id: OperationRequestId(20),
        entries,
        permanent,
    };
    let _op = LocalOperationProvider.delete(req, Rc::new(move |e| em.borrow_mut().push(e)));
    wait_for_operation(&ev, delete_settled);
    ev.take()
}

fn delete_folders(folders: &[PathBuf], permanent: bool) -> Vec<OperationEvent> {
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let targets = folders
        .iter()
        .map(|f| DeletionTarget::from_entry(&directory_entry(f)))
        .collect();
    glib::MainContext::default().block_on(run_deletion_in(
        Rc::new(SystemTrash),
        OperationRequestId(1590),
        targets,
        permanent,
        Rc::new(move |e| em.borrow_mut().push(e)),
        gio::Cancellable::new(),
    ));
    ev.take()
}

fn perm_del(
    path: PathBuf,
    exp: Option<super::super::native_fs::Recorded>,
) -> Result<(), glib::Error> {
    glib::MainContext::default().block_on(permanently_delete_local_path_if_unchanged(
        path,
        exp,
        gio::Cancellable::new(),
    ))
}
