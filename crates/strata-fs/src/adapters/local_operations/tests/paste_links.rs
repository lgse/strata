// SPDX-License-Identifier: MIT

use std::os::unix::fs::symlink;

use super::copy::{dirs, paste_item};
use super::*;
use crate::services::{TransferConflict as TC, UndoCopyRequest, UndoMergeRequest};

fn link_req(dst: &Path, items: Vec<PasteItem>) -> PasteRequest {
    PasteRequest {
        id: OperationRequestId(3698),
        destination: Location::local(dst),
        items,
        move_sources: false,
        link_sources: true,
    }
}

fn created_in(events: &[OperationEvent]) -> Vec<Location> {
    events
        .iter()
        .filter_map(|event| match event {
            OperationEvent::TransferProgress {
                created_location, ..
            } => created_location.clone(),
            _ => None,
        })
        .collect()
}

fn wait_undo(
    events: &Rc<RefCell<Vec<OperationEvent>>>,
    terminal: impl Fn(&OperationEvent) -> bool,
) {
    wait_for_operation(events, |event| {
        terminal(event)
            || matches!(
                event,
                OperationEvent::Failed { .. } | OperationEvent::Cancelled { .. }
            )
    });
}

#[test]
fn link_paste_creates_symlinks_numbers_conflicts_and_keeps_sources() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (_root, src, dst) = dirs()?;
    let file = src.join("note.txt");
    let folder = src.join("docs");
    fs::write(&file, b"hello")?;
    fs::create_dir(&folder)?;
    fs::write(folder.join("inner.txt"), b"inner")?;

    let events = run_paste(link_req(
        &dst,
        vec![
            paste_item(&file, TC::FailIfExists),
            paste_item(&folder, TC::FailIfExists),
        ],
    ));
    assert!(matches!(events.last(), Some(OperationEvent::Pasted { .. })));
    assert_eq!(
        created_in(&events),
        [
            Location::local(dst.join("note.txt")),
            Location::local(dst.join("docs")),
        ]
    );
    assert_eq!(fs::read_link(dst.join("note.txt"))?, file);
    assert_eq!(fs::read_link(dst.join("docs"))?, folder);
    assert_eq!(fs::read(dst.join("note.txt"))?, b"hello");
    assert_eq!(fs::read(dst.join("docs/inner.txt"))?, b"inner");
    assert!(fs::symlink_metadata(&file)?.file_type().is_file());
    assert!(folder.is_dir());

    let events = run_paste(link_req(
        &dst,
        vec![paste_item(dst.join("note.txt"), TC::FailIfExists)],
    ));
    let duplicate = dst.join("note (1).txt");
    assert_eq!(created_in(&events), [Location::local(&duplicate)]);
    assert_eq!(fs::read_link(&duplicate)?, dst.join("note.txt"));
    assert_eq!(fs::read(&duplicate)?, b"hello");

    let incoming = src.join("report.txt");
    fs::write(&incoming, b"new")?;
    fs::write(dst.join("report.txt"), b"old")?;
    let events = run_paste(link_req(&dst, vec![paste_item(&incoming, TC::KeepBoth)]));
    let kept = dst.join("report (1).txt");
    assert_eq!(created_in(&events), [Location::local(&kept)]);
    assert_eq!(fs::read_link(&kept)?, incoming);
    assert_eq!(fs::read(dst.join("report.txt"))?, b"old");
    assert_eq!(fs::read(&kept)?, b"new");
    Ok(())
}

#[test]
fn undo_copy_trashes_pasted_symlink_and_keeps_source() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (_root, src, dst) = dirs()?;
    let file = src.join("note.txt");
    fs::write(&file, b"hello")?;
    let link = dst.join("note.txt");
    let pasted = run_paste(link_req(&dst, vec![paste_item(&file, TC::FailIfExists)]));
    assert!(matches!(pasted.last(), Some(OperationEvent::Pasted { .. })));
    assert_eq!(fs::read_link(&link)?, file);

    let events = Rc::new(RefCell::new(Vec::new()));
    let emitted = events.clone();
    let _operation = LocalOperationProvider.undo_copy(
        UndoCopyRequest {
            id: OperationRequestId(3699),
            locations: vec![Location::local(&link)],
        },
        Rc::new(move |event| emitted.borrow_mut().push(event)),
    );
    wait_undo(&events, |event| {
        matches!(event, OperationEvent::Deleted { .. })
    });
    let undone = events.take();
    assert!(matches!(
        undone.last(),
        Some(OperationEvent::Deleted { .. })
    ));
    assert!(fs::symlink_metadata(&link).is_err());
    assert_eq!(fs::read(&file)?, b"hello");
    Ok(())
}

#[test]
fn link_replace_reports_undo_state_and_merge_undo_restores_original() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    let (_root, src, dst) = dirs()?;
    let incoming = src.join("report.txt");
    let target = dst.join("report.txt");
    fs::write(&incoming, b"new")?;
    fs::write(&target, b"old")?;

    let events = run_paste(link_req(
        &dst,
        vec![paste_item(&incoming, TC::ReplaceExisting)],
    ));
    assert!(matches!(events.last(), Some(OperationEvent::Pasted { .. })));
    assert_eq!(fs::read_link(&target)?, incoming);
    assert_eq!(fs::read(&incoming)?, b"new");

    let trashed = events
        .iter()
        .find_map(|event| match event {
            OperationEvent::ItemTrashed {
                location, identity, ..
            } if *location == Location::local(&target) => Some(*identity),
            _ => None,
        })
        .expect("replaced original reported as trashed");
    let (overwritten, placed) = events
        .iter()
        .find_map(|event| match event {
            OperationEvent::Merged {
                overwritten,
                placed,
                ..
            } => Some((overwritten.clone(), placed.clone())),
            _ => None,
        })
        .expect("replaced original reported for undo");
    assert_eq!(overwritten, [Location::local(&target)]);
    assert!(placed.contains_key(&Location::local(&target)));

    let undone = Rc::new(RefCell::new(Vec::new()));
    let emitted = undone.clone();
    let _operation = LocalOperationProvider.undo_merge(
        UndoMergeRequest {
            id: OperationRequestId(3700),
            created: Vec::new(),
            overwritten,
            originals: HashMap::from([(Location::local(&target), trashed)]),
            placed,
        },
        Rc::new(move |event| emitted.borrow_mut().push(event)),
    );
    wait_undo(&undone, |event| {
        matches!(event, OperationEvent::Restored { .. })
    });
    let undone = undone.take();
    assert!(matches!(
        undone.last(),
        Some(OperationEvent::Restored { .. })
    ));
    assert!(fs::symlink_metadata(&target)?.file_type().is_file());
    assert_eq!(fs::read(&target)?, b"old");
    assert_eq!(fs::read(&incoming)?, b"new");
    Ok(())
}

#[test]
fn link_replace_never_removes_the_source_reached_through_a_symlinked_folder()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let (root, src, _dst) = dirs()?;
    let file = src.join("note.txt");
    fs::write(&file, b"hello")?;
    let alias = root.path().join("alias");
    symlink(&src, &alias)?;

    let events = run_paste(link_req(
        &alias,
        vec![paste_item(&file, TC::ReplaceExisting)],
    ));

    assert!(matches!(events.last(), Some(OperationEvent::Pasted { .. })));
    assert!(created_in(&events).is_empty());
    assert!(fs::symlink_metadata(&file)?.file_type().is_file());
    assert_eq!(fs::read(&file)?, b"hello");
    Ok(())
}
