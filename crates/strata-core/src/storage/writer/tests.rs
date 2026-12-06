// SPDX-License-Identifier: MIT

use std::{
    fs, io,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    sync::{
        Arc, Barrier, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use super::{Contents, Policy, Writer};
use crate::storage::{DestinationError, FileStamp, atomic_write, file_stamp};

#[test]
fn writer_serializes_jobs_survives_panics_coalesces_saves_and_tracks_rereads() {
    let writer = Writer::start("strata-settings-test");
    let ran = Arc::new(Mutex::new(Vec::new()));
    let held = writer.hold();
    let answers: Vec<_> = (0..3)
        .map(|i| {
            let ran = ran.clone();
            writer.run(move || {
                assert_ne!(i, 1, "injected failure");
                ran.lock()
                    .expect("ok")
                    .push((i, std::thread::current().id()));
                i
            })
        })
        .collect();
    assert!(!writer.flush(Duration::from_millis(50)) && ran.lock().expect("ok").is_empty());
    drop(held);
    assert!(writer.flush(Duration::from_secs(10)));
    let ran = ran.lock().expect("ok").clone();
    assert_eq!(ran.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 2]);
    assert!(
        ran.iter()
            .all(|(_, tid)| *tid != std::thread::current().id())
    );
    let got: Vec<_> = answers
        .into_iter()
        .map(|mut a| a.try_recv().ok().flatten())
        .collect();
    assert_eq!(got, [Some(0), None, Some(2)]);

    let dir = tempfile::tempdir().expect("ok");
    let (settings, state, gone) = (
        dir.path().join("config/settings.toml"),
        dir.path().join("state.json"),
        dir.path().join("tabs.toml"),
    );
    std::fs::write(&gone, b"old tabs").expect("ok");
    let produced = Arc::new(Mutex::new(Vec::new()));
    let held = writer.hold();
    let save_answers: Vec<_> = ["first", "second"]
        .into_iter()
        .map(|contents| {
            let produced = produced.clone();
            let prod = Contents::Produced(Box::new(move || {
                produced.lock().expect("ok").push(contents);
                Ok(contents.as_bytes().to_vec())
            }));
            writer.save(settings.clone(), prod, Policy::Config, None)
        })
        .collect();
    drop(writer.save(
        state.clone(),
        Contents::Bytes(b"{}".to_vec()),
        Policy::State,
        None,
    ));
    drop(writer.save(gone.clone(), Contents::Removed, Policy::State, None));
    drop(held);
    assert!(writer.flush(Duration::from_secs(10)));
    assert_eq!(*produced.lock().expect("ok"), ["second"]);
    assert_eq!(std::fs::read(&settings).expect("ok"), b"second");
    assert_eq!(std::fs::read(&state).expect("ok"), b"{}");
    assert!(!gone.exists());
    assert!(
        save_answers
            .into_iter()
            .all(|mut a| matches!(a.try_recv(), Ok(Some(Ok(Some(_))))))
    );

    let reread = || writer.reread(&state, |c| Ok(c.to_owned())).expect("ok");
    assert_eq!(reread(), None);
    std::fs::write(&state, b"{\"external\":true}").expect("ok");
    assert_eq!(reread().as_deref(), Some("{\"external\":true}"));
    assert_eq!(reread(), None);
}

#[test]
fn save_coalescing_respects_run_barrier() {
    let writer = Writer::start("strata-settings-barrier-test");
    let dir = tempfile::tempdir().expect("ok");
    let primary = dir.path().join("primary.toml");
    let other = dir.path().join("other.toml");
    let produced = Arc::new(Mutex::new(Vec::new()));
    let make_save = |label: &'static str| {
        let produced = produced.clone();
        Contents::Produced(Box::new(move || {
            produced.lock().expect("ok").push(label);
            Ok(label.as_bytes().to_vec())
        }))
    };

    let held = writer.hold();
    let mut s1 = writer.save(primary.clone(), make_save("v1"), Policy::State, None);
    let mut other_done = writer.save(
        other.clone(),
        Contents::Bytes(b"o1".to_vec()),
        Policy::State,
        None,
    );
    let mut s2 = writer.save(primary.clone(), make_save("v2"), Policy::State, None);
    let (read_primary, read_other) = (primary.clone(), other.clone());
    let mut observed = writer.run(move || {
        (
            fs::read_to_string(&read_primary).ok(),
            fs::read_to_string(&read_other).ok(),
        )
    });
    let mut s3 = writer.save(primary.clone(), make_save("v3"), Policy::State, None);
    let mut s4 = writer.save(primary.clone(), make_save("v4"), Policy::State, None);
    drop(held);

    assert!(writer.flush(Duration::from_secs(10)));
    assert_eq!(
        observed.try_recv().ok().flatten(),
        Some((Some("v2".to_owned()), Some("o1".to_owned())))
    );
    assert_eq!(*produced.lock().expect("ok"), ["v2", "v4"]);
    assert_eq!(fs::read(&primary).expect("ok"), b"v4");
    assert_eq!(fs::read(&other).expect("ok"), b"o1");

    let stamp =
        |rx: &mut futures_channel::oneshot::Receiver<std::io::Result<Option<FileStamp>>>| {
            rx.try_recv()
                .expect("closed")
                .expect("delivered")
                .expect("saved")
                .expect("stamped")
        };
    let (st1, st2, st3, st4) = (
        stamp(&mut s1),
        stamp(&mut s2),
        stamp(&mut s3),
        stamp(&mut s4),
    );
    assert_eq!(st1, st2);
    assert_eq!(st3, st4);
    assert_eq!(Some(st4), file_stamp(&primary));
    assert_eq!(Some(stamp(&mut other_done)), file_stamp(&other));
}

#[test]
fn concurrent_save_and_flush_waits_for_disk_write() {
    const ROUNDS: usize = 500;
    let writer = Writer::start("strata-settings-flush-race-test");
    let dir = tempfile::tempdir().expect("ok");
    let paths: Vec<_> = (0..ROUNDS)
        .map(|i| dir.path().join(format!("item-{i}.toml")))
        .collect();
    let ready = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let error = Mutex::new(None::<String>);
    let end = Barrier::new(2);

    let save_and_verify = |path: &std::path::Path, payload: &'static [u8], round: usize| {
        drop(writer.save(
            path.to_path_buf(),
            Contents::Bytes(payload.to_vec()),
            Policy::State,
            None,
        ));
        let problem = if !writer.flush(Duration::from_secs(10)) {
            Some(format!("round {round}: flush timed out"))
        } else {
            match fs::read(path) {
                Ok(bytes) if bytes == b"v1" || bytes == b"v2" => None,
                Ok(bytes) => Some(format!("round {round}: unexpected bytes {bytes:?}")),
                Err(err) => Some(format!("round {round}: missing on disk after flush: {err}")),
            }
        };
        if let Some(message) = problem {
            *error.lock().expect("ok") = Some(message);
            failed.store(true, Ordering::Release);
        }
    };

    std::thread::scope(|scope| {
        scope.spawn(|| {
            for (round, path) in paths.iter().enumerate() {
                while ready.load(Ordering::Acquire) != round + 1 {
                    if failed.load(Ordering::Acquire) {
                        return;
                    }
                    std::hint::spin_loop();
                }
                save_and_verify(path, b"v1", round);
                end.wait();
                if failed.load(Ordering::Acquire) {
                    return;
                }
            }
        });

        for (round, path) in paths.iter().enumerate() {
            if !writer.flush(Duration::from_secs(10)) {
                *error.lock().expect("ok") = Some(format!("round {round}: idle flush timed out"));
                failed.store(true, Ordering::Release);
                break;
            }
            ready.store(round + 1, Ordering::Release);
            save_and_verify(path, b"v2", round);
            end.wait();
            if failed.load(Ordering::Acquire) {
                break;
            }
        }
    });

    assert_eq!(error.into_inner().expect("ok"), None);
}

fn finish_save(
    writer: &Writer,
    mut rx: futures_channel::oneshot::Receiver<io::Result<Option<FileStamp>>>,
) -> io::Result<Option<FileStamp>> {
    assert!(writer.flush(Duration::from_secs(10)));
    rx.try_recv().expect("closed").expect("delivered")
}

fn assert_dest_error(
    result: io::Result<Option<FileStamp>>,
    kind: io::ErrorKind,
    check: impl FnOnce(&DestinationError) -> bool,
) {
    let err = result.expect_err("expected destination error");
    assert_eq!(err.kind(), kind);
    let dest_err = err
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<DestinationError>())
        .expect("error should wrap DestinationError");
    assert!(check(dest_err), "unexpected DestinationError: {dest_err:?}");
}

#[test]
fn removed_under_state_policy_rejects_symlinks_and_non_regular_entries() -> io::Result<()> {
    let writer = Writer::start("strata-settings-remove-state-test");
    let dir = tempfile::tempdir()?;

    let missing = dir.path().join("missing.toml");
    let res = finish_save(
        writer,
        writer.save(missing, Contents::Removed, Policy::State, None),
    )?;
    assert_eq!(res, None);

    let regular = dir.path().join("regular.toml");
    fs::write(&regular, b"state")?;
    let res = finish_save(
        writer,
        writer.save(regular.clone(), Contents::Removed, Policy::State, None),
    )?;
    assert_eq!(res, None);
    assert!(!regular.exists());

    let target = dir.path().join("target.toml");
    let link_to_file = dir.path().join("link-to-file.toml");
    fs::write(&target, b"keep")?;
    symlink(&target, &link_to_file)?;
    assert_dest_error(
        finish_save(
            writer,
            writer.save(link_to_file.clone(), Contents::Removed, Policy::State, None),
        ),
        io::ErrorKind::InvalidInput,
        |e| matches!(e, DestinationError::NonRegular { .. }),
    );
    assert!(
        fs::symlink_metadata(&link_to_file)?
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&target)?, b"keep");

    let dangling = dir.path().join("dangling.toml");
    symlink(dir.path().join("absent.toml"), &dangling)?;
    assert_dest_error(
        finish_save(
            writer,
            writer.save(dangling.clone(), Contents::Removed, Policy::State, None),
        ),
        io::ErrorKind::InvalidInput,
        |e| matches!(e, DestinationError::NonRegular { .. }),
    );
    assert!(fs::symlink_metadata(&dangling)?.file_type().is_symlink());

    let subdir = dir.path().join("subdir");
    fs::create_dir(&subdir)?;
    assert_dest_error(
        finish_save(
            writer,
            writer.save(subdir.clone(), Contents::Removed, Policy::State, None),
        ),
        io::ErrorKind::InvalidInput,
        |e| matches!(e, DestinationError::NonRegular { .. }),
    );
    assert!(subdir.is_dir());
    Ok(())
}

#[test]
fn removed_under_config_policy_follows_user_owned_links_and_rejects_unsafe_entries()
-> io::Result<()> {
    let writer = Writer::start("strata-settings-remove-config-test");
    let dir = tempfile::tempdir()?;

    for name in ["a", "b", "c"] {
        fs::create_dir(dir.path().join(name))?;
    }
    let target = dir.path().join("c/real.toml");
    let hop = dir.path().join("b/hop");
    let link = dir.path().join("a/config.toml");
    fs::write(&target, b"cfg")?;
    symlink("../c/real.toml", &hop)?;
    symlink("../b/hop", &link)?;
    let res = finish_save(
        writer,
        writer.save(link.clone(), Contents::Removed, Policy::Config, None),
    )?;
    assert_eq!(res, None);
    assert!(!target.exists());
    assert_eq!(fs::read_link(&link)?, PathBuf::from("../b/hop"));
    assert_eq!(fs::read_link(&hop)?, PathBuf::from("../c/real.toml"));

    assert_dest_error(
        finish_save(
            writer,
            writer.save(link.clone(), Contents::Removed, Policy::Config, None),
        ),
        io::ErrorKind::NotFound,
        |e| matches!(e, DestinationError::MissingTarget { .. }),
    );
    assert!(fs::symlink_metadata(&link)?.file_type().is_symlink());

    let folder = dir.path().join("folder");
    let link_to_dir = dir.path().join("dir-link");
    fs::create_dir(&folder)?;
    symlink(&folder, &link_to_dir)?;
    assert_dest_error(
        finish_save(
            writer,
            writer.save(link_to_dir.clone(), Contents::Removed, Policy::Config, None),
        ),
        io::ErrorKind::InvalidInput,
        |e| matches!(e, DestinationError::NonRegular { .. }),
    );
    assert!(folder.is_dir() && fs::symlink_metadata(&link_to_dir)?.file_type().is_symlink());

    let (loop_a, loop_b) = (dir.path().join("loop-a"), dir.path().join("loop-b"));
    symlink("loop-b", &loop_a)?;
    symlink("loop-a", &loop_b)?;
    assert_dest_error(
        finish_save(
            writer,
            writer.save(loop_a, Contents::Removed, Policy::Config, None),
        ),
        io::ErrorKind::InvalidInput,
        |e| matches!(e, DestinationError::TooManyLinks { .. }),
    );
    Ok(())
}

#[test]
fn removed_under_config_policy_checks_ownership_and_wraps_target_errors() -> io::Result<()> {
    if rustix::process::geteuid().is_root() {
        return Ok(());
    }
    let writer = Writer::start("strata-settings-remove-config-perm-test");
    let dir = tempfile::tempdir()?;

    let foreign_link = dir.path().join("foreign.toml");
    symlink("/proc/version", &foreign_link)?;
    assert_dest_error(
        finish_save(
            writer,
            writer.save(
                foreign_link.clone(),
                Contents::Removed,
                Policy::Config,
                None,
            ),
        ),
        io::ErrorKind::PermissionDenied,
        |e| matches!(e, DestinationError::NotOwned { symlink: false, .. }),
    );
    assert!(
        fs::symlink_metadata(&foreign_link)?
            .file_type()
            .is_symlink()
    );

    let ro_dir = dir.path().join("ro");
    fs::create_dir(&ro_dir)?;
    let ro_target = ro_dir.join("locked.toml");
    let ro_link = dir.path().join("ro-link.toml");
    fs::write(&ro_target, b"locked")?;
    symlink(&ro_target, &ro_link)?;
    fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555))?;
    let res = finish_save(
        writer,
        writer.save(ro_link, Contents::Removed, Policy::Config, None),
    );
    fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755))?;
    assert_dest_error(res, io::ErrorKind::PermissionDenied, |e| {
        matches!(e, DestinationError::AtTarget { .. })
    });
    assert_eq!(fs::read(&ro_target)?, b"locked");
    Ok(())
}

#[test]
fn post_rename_external_edit_is_not_adopted_into_known_stamp() -> io::Result<()> {
    let writer = Writer::start("strata-settings-stamp-race-test");
    let dir = tempfile::tempdir()?;

    let regular = dir.path().join("state.toml");
    let written = finish_save(
        writer,
        writer.save(
            regular.clone(),
            Contents::Bytes(b"v1".to_vec()),
            Policy::State,
            None,
        ),
    )?;
    assert_eq!(written, file_stamp(&regular));
    assert_eq!(writer.reread(&regular, |c| Ok(c.to_owned()))?, None);

    // Atomic external replacement landing right after rename and before note().
    writer.on_next_disk_op(|path| {
        atomic_write(path, b"external-replaced").expect("external atomic write");
    });
    let raced = finish_save(
        writer,
        writer.save(
            regular.clone(),
            Contents::Bytes(b"ours".to_vec()),
            Policy::State,
            None,
        ),
    )?;
    assert!(raced.is_some());
    assert_ne!(raced, file_stamp(&regular));
    assert_eq!(
        writer.reread(&regular, |c| Ok(c.to_owned()))?.as_deref(),
        Some("external-replaced")
    );

    // External recreation landing right after Contents::Removed and before note().
    writer.on_next_disk_op(|path| {
        fs::write(path, b"external-recreated").expect("external recreate");
    });
    let removed = finish_save(
        writer,
        writer.save(regular.clone(), Contents::Removed, Policy::State, None),
    )?;
    assert_eq!(removed, None);
    assert_eq!(
        writer.reread(&regular, |c| Ok(c.to_owned()))?.as_deref(),
        Some("external-recreated")
    );
    Ok(())
}

#[test]
fn post_rename_external_edit_through_symlink_is_not_adopted() -> io::Result<()> {
    let writer = Writer::start("strata-settings-symlink-stamp-race-test");
    let dir = tempfile::tempdir()?;

    let real = dir.path().join("real-config.toml");
    let cfg_link = dir.path().join("config.toml");
    fs::write(&real, b"init")?;
    symlink(&real, &cfg_link)?;
    let link_written = finish_save(
        writer,
        writer.save(
            cfg_link.clone(),
            Contents::Bytes(b"cfg-v1".to_vec()),
            Policy::Config,
            None,
        ),
    )?;
    assert_eq!(link_written, file_stamp(&cfg_link));
    assert_eq!(writer.reread(&cfg_link, |c| Ok(c.to_owned()))?, None);

    writer.on_next_disk_op(|path| {
        fs::write(path, b"external-in-place-edit").expect("external in-place write");
    });
    let link_raced = finish_save(
        writer,
        writer.save(
            cfg_link.clone(),
            Contents::Bytes(b"cfg-ours".to_vec()),
            Policy::Config,
            None,
        ),
    )?;
    assert!(link_raced.is_some());
    assert_ne!(link_raced, file_stamp(&cfg_link));
    assert_eq!(
        writer.reread(&cfg_link, |c| Ok(c.to_owned()))?.as_deref(),
        Some("external-in-place-edit")
    );
    Ok(())
}
