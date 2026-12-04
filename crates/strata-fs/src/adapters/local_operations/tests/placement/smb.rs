// SPDX-License-Identifier: MIT

use super::*;

#[derive(Clone, Copy)]
enum Renaming {
    Rename,
    Move,
    Trash,
}

fn run_op(op: Renaming, item: &Path, cancel: &gio::Cancellable) -> Result<(), glib::Error> {
    let (ctx, parent) = (glib::MainContext::default(), item.parent().unwrap_or(item));
    match op {
        Renaming::Rename => ctx.block_on(super::super::super::rename_native(
            item.to_path_buf(),
            parent.join("renamed"),
            cancel,
        )),
        Renaming::Move => ctx
            .block_on(move_local(
                gio::File::for_path(item),
                gio::File::for_path(parent.join("elsewhere/moved")),
                Taken::Fail,
                cancel.clone(),
                None,
                NamePolicy::default(),
            ))
            .map(drop),
        Renaming::Trash => ctx
            .block_on(super::super::super::trash::trash_entry(
                &gio::File::for_path(item),
                cancel,
                &super::super::super::Deadline::default(),
            ))
            .map(drop),
    }
}

fn fs_op(r: Renaming) -> Op {
    if matches!(r, Renaming::Trash) {
        Op::Trash
    } else {
        Op::Rename
    }
}

#[derive(Clone, Copy)]
enum Below {
    Closes,
    StaysOpen(Option<&'static str>),
    Cancelled,
    FailsWhileCancelled,
    PosixShare,
}

#[test]
fn smb_open_folder_waits_and_busy_item_errors() -> Result<(), Box<dyn Error>> {
    use {Below::*, Renaming::*};
    let _serial = serial()?;
    let (closetimeo, budget) = (Duration::from_secs(1), Duration::from_millis(1500));

    for (op, below) in [
        (Rename, Closes),
        (Move, Closes),
        (Trash, Closes),
        (Rename, StaysOpen(Some("Text Editor"))),
        (Rename, StaysOpen(None)),
        (Move, Cancelled),
        (Rename, FailsWhileCancelled),
        (Trash, PosixShare),
    ] {
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let _clock = ClockGuard::set(start);
        let root = tempfile::tempdir()?;
        let folder = root.path().join("folder");
        fs::create_dir(&folder)?;
        fs::create_dir(root.path().join("elsewhere"))?;
        fs::write(folder.join("open.txt"), b"open")?;
        let cancel = gio::Cancellable::new();
        let held = Arc::new(std::sync::Mutex::new(None));
        let fop = fs_op(op);
        let holder = match below {
            StaysOpen(p) => p.map(|p| Holder::Program(p.into())),
            PosixShare => Some(Holder::Program("Text Editor".into())),
            _ => None,
        };
        let mut q = Quirks {
            folder_renames_refused_below: Some(closetimeo),
            holder,
            ..if matches!(below, PosixShare) {
                Quirks::cifs_posix()
            } else {
                Quirks::cifs()
            }
        };
        match below {
            Closes => {
                let h = held.clone();
                q = q_after(
                    q,
                    fop,
                    "folder",
                    0,
                    Box::new(move || drop(h.lock().expect("ok").take())),
                );
            }
            Cancelled => {
                let c = cancel.clone();
                q = q_after(q, fop, "folder", 0, Box::new(move || c.cancel()));
            }
            FailsWhileCancelled => {
                let c = cancel.clone();
                q = q_before(
                    q_fail(q, fop, "folder", 0, Errno::IO),
                    fop,
                    "folder",
                    0,
                    Box::new(move || c.cancel()),
                );
            }
            StaysOpen(_) | PosixShare => {}
        }
        let _s = FsQuirks::install(root.path(), q);
        *held.lock().expect("ok") = Some(hold(&folder.join("open.txt")));
        let res = run_op(op, &folder, &cancel);
        let waited = super::super::super::copy_engine::clock_for_test().duration_since(start)?;
        match below {
            Closes => {
                assert!(res.is_ok() && !folder.exists() && closetimeo <= waited && waited < budget)
            }
            StaysOpen(prog) => assert!(
                folder.is_dir()
                    && waited == budget
                    && res
                        .expect_err("open")
                        .message()
                        .contains(prog.unwrap_or("Permission denied"))
            ),
            Cancelled => assert!(
                folder.is_dir()
                    && res.expect_err("c").matches(gio::IOErrorEnum::Cancelled)
                    && waited < budget
            ),
            FailsWhileCancelled | PosixShare => {
                let err = res.expect_err("imm");
                assert!(folder.is_dir() && waited == Duration::ZERO);
                assert!(if matches!(op, Trash) {
                    err.matches(gio::IOErrorEnum::PermissionDenied)
                } else {
                    err.message().contains("input/output")
                });
            }
        }
        drop(held.lock().expect("ok").take());
    }

    for (op, preset, smb) in [
        (Rename, Quirks::cifs as Preset, true),
        (Move, Quirks::cifs, true),
        (Trash, Quirks::cifs, true),
        (Rename, Quirks::ext4, false),
    ] {
        let root = tempfile::tempdir()?;
        let item = root.path().join("notes.txt");
        fs::write(&item, b"notes")?;
        fs::create_dir(root.path().join("elsewhere"))?;
        let _s = FsQuirks::install(
            root.path(),
            q_fail(preset(), fs_op(op), "notes.txt", 0, Errno::BUSY),
        );
        let err = run_op(op, &item, &gio::Cancellable::new()).expect_err("busy");
        assert_eq!(
            err.message().contains(&crate::i18n::tr(
                "It is still open in a program on this or another computer."
            )),
            smb
        );
    }
    Ok(())
}
