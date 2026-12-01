// SPDX-License-Identifier: MIT

use std::{ffi::OsString, os::unix::ffi::OsStringExt, process::ExitCode};

use strata_core::model::Location;
use strata_fs::adapters::RevealRequest;
use strata_platform::single_instance::{Activation, Event, Reveal, RevealMethod};

use super::{
    Command, gvfs, is_browser_worker, is_preview_helper, parse, run, setup, take_initial_asked,
};
use crate::application::{self, Asked, Opening};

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
        (&["--version", "/srv/files"], Ok(Command::Version)),
        (&["--version", "--help"], Ok(Command::Version)),
        (&["-V"], Ok(Command::Version)),
        (&["-V", "/srv/files"], Ok(Command::Version)),
        (&["--help", "--version"], Ok(Command::Help)),
        (
            &["/srv/files", "--version"],
            Err("unknown option --version".to_owned()),
        ),
        (&["/srv/files", "-V"], Err("unknown option -V".to_owned())),
        (
            &["--gapplication-service", "--version"],
            Err("unknown option --version".to_owned()),
        ),
        (
            &["--unlock-volume", "/dev/sdb1", "--version"],
            Err("unknown option --version".to_owned()),
        ),
        (&["--", "--version"], open(&["--version"])),
        (&["--qa"], Err("unknown option --qa".to_owned())),
        (
            &["/srv/files", "--qa"],
            Err("unknown option --qa".to_owned()),
        ),
        (&["--", "--qa"], open(&["--qa"])),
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
        (&["--unlock-volume=/dev/sdb1"], Ok(Command::Unlock)),
        (
            &["--unlock-volume", "01234567-89ab-cdef-0123-456789abcdef"],
            Ok(Command::Unlock),
        ),
        (
            &["--unlock-volume=01234567-89ab-cdef-0123-456789abcdef"],
            Ok(Command::Unlock),
        ),
        (
            &["--unlock-volume"],
            Err("invalid --unlock-volume operand".to_owned()),
        ),
        (
            &["--unlock-volume="],
            Err("invalid --unlock-volume operand".to_owned()),
        ),
        (
            &["--unlock-volume", "sdb1"],
            Err("invalid --unlock-volume operand".to_owned()),
        ),
        (
            &["--unlock-volume=sdb1"],
            Err("invalid --unlock-volume operand".to_owned()),
        ),
        (
            &["--unlock-volume-extra=/dev/sdb1"],
            Err("unknown option --unlock-volume-extra=/dev/sdb1".to_owned()),
        ),
        (
            &[
                "--unlock-volume",
                "/dev/sda1",
                "--unlock-volume",
                "/dev/sdb1",
            ],
            Ok(Command::Unlock),
        ),
        (
            &["--unlock-volume=/dev/sda1", "--unlock-volume=/dev/sdb1"],
            Ok(Command::Unlock),
        ),
        (
            &["--unlock-volume", "/dev/sda1", "--unlock-volume=/dev/sdb1"],
            Ok(Command::Unlock),
        ),
        (
            &["--unlock-volume", "sdb1", "--unlock-volume", "/dev/sdb1"],
            Ok(Command::Unlock),
        ),
        (
            &["--unlock-volume", "/dev/sda1", "--unlock-volume", "sdb1"],
            Err("invalid --unlock-volume operand".to_owned()),
        ),
        (
            &["--unlock-volume", "/dev/sda1", "--unlock-volume="],
            Err("invalid --unlock-volume operand".to_owned()),
        ),
        (
            &["--unlock-volume", "/dev/sda1", "--unlock-volume"],
            Err("invalid --unlock-volume operand".to_owned()),
        ),
        (
            &["--unlock-volume", "/dev/sdb1", "/srv/files"],
            Err("cannot combine --unlock-volume with file arguments".to_owned()),
        ),
        (
            &["--unlock-volume=/dev/sdb1", "/srv/files"],
            Err("cannot combine --unlock-volume with file arguments".to_owned()),
        ),
        (
            &[
                "--unlock-volume",
                "/dev/sda1",
                "--unlock-volume",
                "/dev/sdb1",
                "/srv/files",
            ],
            Err("cannot combine --unlock-volume with file arguments".to_owned()),
        ),
        (
            &["--unlock-volume", "/dev/sdb1", "--gapplication-service"],
            Err("cannot combine --unlock-volume with --gapplication-service".to_owned()),
        ),
        (&["--", "--unlock-volume"], open(&["--unlock-volume"])),
        (
            &["--", "--unlock-volume=foo"],
            open(&["--unlock-volume=foo"]),
        ),
        (
            &["/srv/files", "--", "-x", "--"],
            open(&["/srv/files", "-x", "--"]),
        ),
    ] {
        assert_eq!(parse(arguments(list)), expected, "{list:?}");
    }
}

#[test]
fn cli_usage_errors_exit_with_failure_status_matching_main() {
    let expected_failure = format!("{:?}", ExitCode::FAILURE);
    let legacy_exit_two = format!("{:?}", ExitCode::from(2));
    assert_ne!(expected_failure, legacy_exit_two);

    for list in [
        &["strata", "--unlock-volume", "not-a-device"][..],
        &["strata", "--unlock-volume="],
        &["strata", "--unlock-volume=/dev/sdb1", "/srv/files"],
        &["strata", "/srv/files", "--version"],
        &["strata", "/srv/files", "-V"],
        &["strata", "/srv/files", "--qa"],
        &["strata", "--unknown-option"],
    ] {
        let actual = format!("{:?}", run(arguments(list)));
        assert_eq!(actual, expected_failure, "{list:?}");
    }

    let expected_success = format!("{:?}", ExitCode::SUCCESS);
    for list in [
        &["strata", "--version"][..],
        &["strata", "--version", "/srv/files"],
    ] {
        let actual = format!("{:?}", run(arguments(list)));
        assert_eq!(actual, expected_success, "{list:?}");
    }
}

#[cfg(not(feature = "qa"))]
#[test]
fn qa_flag_exits_with_failure_when_qa_feature_is_disabled() {
    assert_eq!(
        format!("{:?}", run(arguments(&["strata", "--qa"]))),
        format!("{:?}", ExitCode::FAILURE)
    );
}

#[cfg(feature = "qa")]
#[test]
fn qa_flag_without_target_uses_qa_usage_exit_status_when_qa_feature_is_enabled() {
    assert_eq!(
        format!("{:?}", run(arguments(&["strata", "--qa"]))),
        format!("{:?}", ExitCode::from(2))
    );
}

#[test]
fn an_argument_that_is_not_utf8_is_a_path() {
    let name = OsString::from_vec(b"-caf\xe9".to_vec());

    assert_eq!(parse([name.clone()]), Ok(Command::Open(vec![name])));
}

#[test]
fn non_utf8_inline_unlock_volume_operand_matches_space_separated_form() {
    let inline_non_utf8 = OsString::from_vec(b"--unlock-volume=/dev/sdb\xff".to_vec());
    let operand_non_utf8 = OsString::from_vec(b"/dev/sdb\xff".to_vec());
    let expected_err = Err("invalid --unlock-volume operand".to_owned());

    assert_eq!(parse([inline_non_utf8.clone()]), expected_err);
    assert_eq!(
        parse([OsString::from("--unlock-volume"), operand_non_utf8]),
        expected_err
    );
    assert_eq!(
        parse([
            inline_non_utf8.clone(),
            OsString::from("--unlock-volume"),
            OsString::from("/dev/sdb1"),
        ]),
        Ok(Command::Unlock)
    );
    assert_eq!(
        parse([
            OsString::from("--unlock-volume"),
            OsString::from("/dev/sda1"),
            inline_non_utf8.clone(),
        ]),
        expected_err
    );
    assert_eq!(
        parse([OsString::from("--"), inline_non_utf8.clone()]),
        Ok(Command::Open(vec![inline_non_utf8]))
    );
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

#[test]
fn initial_launch_preserves_activation_tokens_for_first_and_remaining_windows() {
    let _ = application::take_asked();
    assert_eq!(take_initial_asked(), None);

    application::queue_event(Event::Reveal(Reveal {
        method: RevealMethod::Items,
        uris: vec![
            "file:///srv/a/one.txt".to_owned(),
            "file:///srv/b/two.txt".to_owned(),
        ],
        startup_id: "dbus-activation-token".to_owned(),
    }));
    application::queue_event(Event::Activate(Activation {
        xdg_activation_token: Some("follow-up-token".to_owned()),
        desktop_startup_id: None,
    }));

    let expected_first = Asked {
        opening: Opening::Reveal(RevealRequest {
            directory: Location::local("/srv/a"),
            selection: vec![Location::local("/srv/a/one.txt")],
            properties: false,
        }),
        token: Some("dbus-activation-token".to_owned()),
    };
    let expected_second = Asked {
        opening: Opening::Reveal(RevealRequest {
            directory: Location::local("/srv/b"),
            selection: vec![Location::local("/srv/b/two.txt")],
            properties: false,
        }),
        token: Some("dbus-activation-token".to_owned()),
    };
    let expected_third = Asked {
        opening: Opening::Present,
        token: Some("follow-up-token".to_owned()),
    };

    assert_eq!(take_initial_asked(), Some(expected_first));
    assert_eq!(
        application::take_asked(),
        vec![expected_second, expected_third]
    );
    assert_eq!(application::take_asked(), Vec::new());

    application::queue_event(Event::Reveal(Reveal {
        method: RevealMethod::Folders,
        uris: vec!["file:///srv/c".to_owned()],
        startup_id: String::new(),
    }));
    assert_eq!(
        take_initial_asked(),
        Some(Asked {
            opening: Opening::Reveal(RevealRequest {
                directory: Location::local("/srv/c"),
                selection: Vec::new(),
                properties: false,
            }),
            token: None,
        })
    );
    assert_eq!(application::take_asked(), Vec::new());
}
