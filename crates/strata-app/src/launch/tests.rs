// SPDX-License-Identifier: MIT

use std::{ffi::OsString, os::unix::ffi::OsStringExt};

use super::{Command, gvfs, is_browser_worker, is_preview_helper, parse, setup};

fn arguments(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn arguments_name_paths_the_portal_or_ask_for_help() {
    let open = |paths: &[&str]| Ok(Command::Open(arguments(paths)));
    for (list, expected) in [
        (&[][..], open(&[])),
        (&["/srv/files"], open(&["/srv/files"])),
        (&["--", "--help"], open(&["--help"])),
        (&["-"], open(&["-"])),
        (&["--help"], Ok(Command::Help)),
        (&["/srv/files", "-h"], Ok(Command::Help)),
        (&["--version"], Ok(Command::Version)),
        (&["-V"], Ok(Command::Version)),
        (&["--", "--version"], open(&["--version"])),
        (&["--qa"], Err("unknown option --qa".to_owned())),
        (&["--portal"], Ok(Command::Portal)),
        (&["--", "--portal"], open(&["--portal"])),
        (&["--portal", "--help"], Ok(Command::Help)),
        (
            &["--portal", "/srv/files"],
            Err("--portal cannot be combined with a directory".to_owned()),
        ),
        (
            &["/srv/files", "--portal"],
            Err("--portal cannot be combined with a directory".to_owned()),
        ),
        (
            &["--portal", "--portal"],
            Err("--portal cannot be combined with a directory".to_owned()),
        ),
        (
            &["/srv/files", "/srv/more"],
            open(&["/srv/files", "/srv/more"]),
        ),
        (&["--gapplication-service"], Ok(Command::Service)),
        (
            &["--gapplication-service", "/srv/files"],
            Err("--gapplication-service takes no directory".to_owned()),
        ),
        (&["--unlock-volume", "/dev/sdb1"], Ok(Command::Unlock)),
        (
            &["--unlock-volume", "01234567-89ab-cdef-0123-456789abcdef"],
            Ok(Command::Unlock),
        ),
        (
            &["--unlock-volume"],
            Err("invalid --unlock-volume operand".to_owned()),
        ),
        (
            &["--unlock-volume", "sdb1"],
            Err("invalid --unlock-volume operand".to_owned()),
        ),
        (
            &["--unlock-volume", "/dev/sdb1", "/srv/files"],
            Err("cannot combine --unlock-volume with file arguments".to_owned()),
        ),
        (&["--", "--unlock-volume"], open(&["--unlock-volume"])),
        (
            &["/srv/files", "--", "-x", "--"],
            open(&["/srv/files", "-x", "--"]),
        ),
    ] {
        assert_eq!(parse(arguments(list)), expected, "{list:?}");
    }
}

#[test]
fn an_argument_that_is_not_utf8_is_a_path() {
    let name = OsString::from_vec(b"-caf\xe9".to_vec());

    assert_eq!(parse([name.clone()]), Ok(Command::Open(vec![name])));
}

#[test]
fn only_a_first_argument_makes_a_thumbnail_worker() {
    for (list, worker) in [
        (&["strata", "--browser-worker"][..], true),
        (&["strata", "--", "--browser-worker"], false),
        (&["strata", "/srv/files", "--browser-worker"], false),
        (&["strata"], false),
    ] {
        assert_eq!(is_browser_worker(&arguments(list)), worker, "{list:?}");
    }
    for (list, helper) in [
        (&["strata", "--preview-helper"][..], true),
        (&["strata", "--", "--preview-helper"], false),
        (&["strata", "/srv/files", "--preview-helper"], false),
        (&["strata"], false),
    ] {
        assert_eq!(is_preview_helper(&arguments(list)), helper, "{list:?}");
    }
}

#[test]
fn a_udiskie_hook_names_only_an_added_encrypted_device() {
    for (list, device) in [
        (
            &["device_added", "crypto", "/dev/sdb1", "abcd"][..],
            Some("/dev/sdb1"),
        ),
        (&["device_added", "crypto", "", "abcd"], Some("abcd")),
        (&["device_added", "crypto", "", ""], None),
        (&["device_added", "filesystem", "/dev/sdb1", "abcd"], None),
        (&["device_removed", "crypto", "/dev/sdb1", "abcd"], None),
        (&["device_added", "crypto", "/dev/sdb1"], None),
    ] {
        assert_eq!(setup::hooked_device(&arguments(list)), device, "{list:?}");
    }
}

#[test]
fn a_restarted_gvfs_daemon_makes_the_probe_marker_stale() {
    let root = tempfile::tempdir().expect("fake /proc");
    let process = |pid: &str, comm: &str| {
        let folder = root.path().join(pid);
        std::fs::create_dir_all(&folder).expect("process folder");
        std::fs::write(folder.join("comm"), comm).expect("comm");
    };
    process("2200", "gvfsd\n");
    process("9", "gvfsd-fuse\n");
    process("77", "bash\n");
    let marker = root.path().join("marker");
    std::fs::write(&marker, "9,2200").expect("marker");

    assert_eq!(gvfs::daemon_pids(root.path()), vec![9, 2200]);
    assert!(gvfs::marker_is_fresh_at(&marker, root.path()));

    std::fs::remove_dir_all(root.path().join("2200")).expect("daemon exits");
    process("8400", "gvfsd\n");

    assert!(!gvfs::marker_is_fresh_at(&marker, root.path()));
}

#[test]
fn stale_portal_refresh_runs_off_the_calling_thread_and_tolerates_errors() {
    let caller = std::thread::current().id();
    let ran_on = std::sync::Arc::new(std::sync::Mutex::new(None));
    let slot = std::sync::Arc::clone(&ran_on);
    super::spawn_stale_portal_refresh_with(move || {
        *slot.lock().expect("lock") = Some(std::thread::current().id());
        Ok(())
    })
    .expect("refresh thread")
    .join()
    .expect("refresh thread completes");
    assert_ne!(
        *ran_on.lock().expect("lock"),
        Some(caller),
        "stale portal refresh runs on a background thread"
    );

    super::spawn_stale_portal_refresh_with(|| Err("portal service unavailable".to_owned()))
        .expect("error refresh thread")
        .join()
        .expect("error path completes without panicking");
}
