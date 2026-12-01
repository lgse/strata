// SPDX-License-Identifier: MIT

use super::*;

fn copy_req(id: u64, dest: &Path, sources: &[PathBuf]) -> PasteRequest {
    request(
        id,
        dest,
        sources
            .iter()
            .map(|s| item(s, TransferConflict::FailIfExists))
            .collect(),
        false,
    )
}

fn warns_pending(event: Option<&OperationEvent>) -> bool {
    matches!(event, Some(OperationEvent::TransferFailed { message, .. })
        if message.contains("writes may still be pending") && message.contains("wait for safe eject"))
}

fn stop_with(
    dest: PathBuf,
    id: u64,
    failure: Option<&str>,
    skip_flush: bool,
) -> Vec<OperationEvent> {
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let emit: Rc<dyn Fn(OperationEvent)> = Rc::new(move |e| em.borrow_mut().push(e));
    let stop = TransferStop {
        completed: vec![],
        failed: vec![],
        not_attempted: vec![],
        affected_locations: HashSet::new(),
        failure: failure.map(str::to_owned),
        skip_flush,
    };
    glib::MainContext::default().block_on(stop_transfer(
        &[dest],
        &emit,
        OperationRequestId(id),
        stop,
    ));
    ev.take()
}

#[test]
fn removable_flush_covers_cancellation_failure_errors_and_fat32_skip() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (dest, src) = (root.path().join("usb"), root.path().join("photo.bin"));
    fs::create_dir(&dest)?;
    fs::write(&src, b"pixels")?;

    // Cancel during FlushingToDevice flushes written bytes and never emits Pasted.
    {
        let _g = RemovableFlushGuard::install(root.path(), None);
        let (ev, handle) = (
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(None)),
        );
        let (em, slot) = (ev.clone(), handle.clone());
        let op = LocalOperationProvider.paste(
            copy_req(100, &dest, std::slice::from_ref(&src)),
            Rc::new(move |e| {
                let stop = matches!(e, OperationEvent::FlushingToDevice { .. });
                em.borrow_mut().push(e);
                if stop {
                    slot.borrow_mut().take();
                }
            }),
        );
        *handle.borrow_mut() = Some(op);
        pump_until_transfer(&ev);
        let ev = ev.take();
        assert!(matches!(
            terminal_transfer(&ev),
            Some(OperationEvent::Cancelled { .. })
        ));
        assert!(
            !ev.iter()
                .any(|e| matches!(e, OperationEvent::Pasted { .. }))
                && !sync_probe_observations().is_empty()
        );
    }

    // Transfer failure still flushes bytes already written; FAT32 skip_flush skips device flush.
    let _ = fs::remove_file(dest.join("photo.bin"));
    {
        let _g = RemovableFlushGuard::install(root.path(), None);
        let (_op, ev) = paste_pumped(copy_req(
            101,
            &dest,
            &[src.clone(), root.path().join("missing.bin")],
        ));
        assert!(
            matches!(
                terminal_transfer(&ev),
                Some(OperationEvent::TransferFailed { .. })
            ) && !sync_probe_observations().is_empty()
        );
    }
    {
        let _g = RemovableFlushGuard::install(root.path(), None);
        let ev = stop_with(dest.clone(), 104, Some("FAT32 limit"), true);
        assert!(
            matches!(ev.last(), Some(OperationEvent::TransferFailed { .. }))
                && sync_probe_observations().is_empty()
        );
    }

    // Failed final flush and failed cancel flush both warn about pending writes.
    let _ = fs::remove_file(dest.join("photo.bin"));
    let _g = RemovableFlushGuard::install(root.path(), Some(io::ErrorKind::Other));
    assert!(warns_pending(terminal_transfer(
        &paste_pumped(copy_req(106, &dest, &[src])).1
    )));
    assert!(warns_pending(stop_with(dest, 105, None, false).last()));
    Ok(())
}
