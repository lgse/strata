// SPDX-License-Identifier: MIT

use std::sync::atomic::Ordering;

use rustix::io::Errno;

use super::copy::{copy_new, dirs, fq_at, paste_item, paste_req, q_before, q_fail, q_mt};
use super::fs_quirks::{Op, Support};
use super::progress::wait_flag;
use super::*;

const MIB: usize = 1 << 20;
const LARGEST_WINDOW: usize = 8;

fn external() -> Quirks {
    Quirks {
        external: true,
        ..Quirks::ext4()
    }
}

fn slow_destinations() -> [Quirks; 3] {
    [q_mt("cifs", "rw"), q_mt("nfs4", "rw,vers=4.2"), external()]
}

fn transferred(event: &OperationEvent) -> Option<u64> {
    match event {
        OperationEvent::TransferProgress {
            transferred_bytes, ..
        } => Some(*transferred_bytes),
        _ => None,
    }
}

#[test]
fn slow_destinations_count_only_written_bytes() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let data = vec![0x5a; 40 * MIB];
    for moving in [false, true] {
        for quirks in slow_destinations() {
            let (_root, sources, destination) = dirs()?;
            let source = sources.join("big.bin");
            fs::write(&source, &data)?;
            let _source_scope = fq_at(&sources, Quirks::ext4());
            let shown = Arc::new(AtomicBool::new(false));
            let parked = shown.clone();
            let second = q_before(quirks, Op::AwaitWriteBack, "*", 1, move || {
                wait_flag(&parked)
            });
            let scope = fq_at(
                &destination,
                q_fail(second, Op::AwaitWriteBack, "*", 1, Errno::IO),
            );
            let events = Rc::new(RefCell::new(Vec::new()));
            let emitted = events.clone();
            let item = paste_item(&source, TransferConflict::FailIfExists);
            let _operation = LocalOperationProvider.paste(
                paste_req(3739, &destination, vec![item], moving),
                Rc::new(move |event| {
                    if transferred(&event).is_some_and(|bytes| bytes > 0) {
                        shown.store(true, Ordering::Release);
                    }
                    emitted.borrow_mut().push(event);
                }),
            );
            drive_until_transfer_settles(&events);

            let events = events.take();
            assert!(matches!(
                events.last(),
                Some(OperationEvent::TransferFailed { .. })
            ));
            let most = events.iter().filter_map(transferred).max();
            assert_eq!(most, Some(MIB as u64));
            assert!(scope.count(Op::Write) > 1);
            assert!(names(&destination)?.is_empty() && fs::read(&source)? == data);
        }
    }
    Ok(())
}

#[test]
fn copies_to_slow_destinations_queue_little() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let data = vec![0x5a; 40 * MIB];
    for quirks in slow_destinations() {
        let (_root, sources, destination) = dirs()?;
        let (source, target) = (sources.join("big.bin"), destination.join("big.bin"));
        fs::write(&source, &data)?;
        let _source_scope = fq_at(&sources, Quirks::ext4());
        let scope = fq_at(&destination, quirks);
        copy_new(&source, &target)?;

        assert!(fs::read(&target)? == data);
        let mut unawaited = 0;
        for call in scope.calls() {
            match call.op {
                Op::Write => unawaited += 1,
                Op::AwaitWriteBack => unawaited = 0,
                _ => {}
            }
            assert!(
                unawaited <= LARGEST_WINDOW,
                "{unawaited} MiB without a wait"
            );
        }
    }
    Ok(())
}

#[test]
fn copies_within_a_slow_destination_queue_little() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let (source, target) = (root.path().join("s.bin"), root.path().join("t.bin"));
    fs::write(&source, vec![0x5a; 40 * MIB])?;
    let scope = fq_at(
        root.path(),
        Quirks {
            reflink: Support::Rejected(Errno::OPNOTSUPP),
            ..external()
        },
    );
    copy_new(&source, &target)?;
    assert!(scope.count(Op::CopyRange) > 0 && fs::read(&target)? == fs::read(&source)?);
    assert!(scope.count(Op::AwaitWriteBack) >= 40 / LARGEST_WINDOW);
    Ok(())
}

#[test]
fn fast_destinations_small_files_and_refusals_are_not_awaited() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let refused = q_fail(external(), Op::StartWriteBack, "*", 0, Errno::NOSYS);
    for (quirks, len, awaited) in [
        (Quirks::ext4(), 40 * MIB, 0),
        (external(), MIB - 1, 0),
        (external(), MIB, 1),
        (refused, 40 * MIB, 0),
    ] {
        let (_root, sources, destination) = dirs()?;
        let source = sources.join("file.bin");
        fs::write(&source, vec![0x5a; len])?;
        let _source_scope = fq_at(&sources, Quirks::ext4());
        let scope = fq_at(&destination, quirks);
        let item = paste_item(&source, TransferConflict::FailIfExists);
        let events = run_paste(paste_req(3739, &destination, vec![item], false));

        let most = events.iter().filter_map(transferred).max();
        assert_eq!(most, Some(len as u64));
        assert_eq!(scope.count(Op::AwaitWriteBack), awaited);
        assert!(fs::read(destination.join("file.bin"))? == fs::read(&source)?);
    }
    Ok(())
}

#[test]
fn errors_while_writing_back_fail_the_copy_and_interruptions_do_not() -> Result<(), Box<dyn Error>>
{
    let _serial = serial()?;
    for (op, errno, left) in [
        (Op::StartWriteBack, Errno::NOSPC, 0),
        (Op::AwaitWriteBack, Errno::NOSPC, 0),
        (Op::AwaitWriteBack, Errno::PERM, 0),
        (Op::StartWriteBack, Errno::INTR, 1),
        (Op::AwaitWriteBack, Errno::INTR, 1),
    ] {
        let (_root, sources, destination) = dirs()?;
        let source = sources.join("big.bin");
        fs::write(&source, vec![0x5a; 20 * MIB])?;
        let _source_scope = fq_at(&sources, Quirks::ext4());
        let _scope = fq_at(&destination, q_fail(external(), op, "*", 0, errno));
        let copied = copy_new(&source, &destination.join("big.bin"));
        assert_eq!(copied.is_ok(), left == 1, "{op:?} {errno}");
        assert_eq!(names(&destination)?.len(), left);
    }
    Ok(())
}
