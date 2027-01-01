// SPDX-License-Identifier: MIT

use std::{ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf, process::ExitCode};

use strata_core::model::Location;
use strata_fs::adapters::RevealRequest;
use strata_platform::single_instance::{Activation, Event, Reveal, RevealMethod};

use super::{
    Command, extract_path_overrides, gvfs, is_browser_worker, is_preview_helper, parse, run, setup,
    take_initial_asked,
};
use crate::application::{self, Asked, Opening};

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

#[test]
fn parse_and_run_flags_version_unlock_and_non_utf8() {
    let open = |p: &[&str]| Ok(Command::Open(args(p)));
    let err = |s: &str| Err(s.to_owned());
    let cases: &[(&[&str], Result<Command, String>)] = &[
        (&[], open(&[])),
        (
            &["/srv/files", "--", "-x", "--"],
            open(&["/srv/files", "-x", "--"]),
        ),
        (&["--help", "--version"], Ok(Command::Help)),
        (&["--version", "/srv/files"], Ok(Command::Version)),
        (&["-V"], Ok(Command::Version)),
        (
            &["/srv/files", "--version"],
            err("unknown option --version"),
        ),
        (&["/srv/files", "-V"], err("unknown option -V")),
        (&["--", "--version"], open(&["--version"])),
        (&["--qa"], err("unknown option --qa")),
        (&["--portal"], Ok(Command::Portal)),
        (
            &["--portal", "/srv/files"],
            err("--portal cannot be combined with a directory"),
        ),
        (&["--gapplication-service"], Ok(Command::Service)),
        (
            &["--gapplication-service", "/srv/files"],
            err("--gapplication-service takes no directory"),
        ),
        (&["--unlock-volume", "/dev/sdb1"], Ok(Command::Unlock)),
        (
            &["--unlock-volume=01234567-89ab-cdef-0123-456789abcdef"],
            Ok(Command::Unlock),
        ),
        (
            &["--unlock-volume", "sdb1", "--unlock-volume", "/dev/sdb1"],
            Ok(Command::Unlock),
        ),
        (
            &["--unlock-volume="],
            err("invalid --unlock-volume operand"),
        ),
        (
            &["--unlock-volume=/dev/sdb1", "/srv/files"],
            err("cannot combine --unlock-volume with file arguments"),
        ),
        (
            &["--unlock-volume", "/dev/sdb1", "--gapplication-service"],
            err("cannot combine --unlock-volume with --gapplication-service"),
        ),
        (
            &["--", "--unlock-volume=foo"],
            open(&["--unlock-volume=foo"]),
        ),
    ];
    for (list, expected) in cases {
        assert_eq!(&parse(args(list)), expected, "{list:?}");
    }

    let non_utf8 = OsString::from_vec(b"-caf\xe9".to_vec());
    assert_eq!(parse([non_utf8.clone()]), Ok(Command::Open(vec![non_utf8])));
    let inline = OsString::from_vec(b"--unlock-volume=/dev/sdb\xff".to_vec());
    let bad = err("invalid --unlock-volume operand");
    assert_eq!(parse([inline.clone()]), bad);
    assert_eq!(
        parse([
            "--unlock-volume".into(),
            OsString::from_vec(b"/dev/sdb\xff".to_vec())
        ]),
        bad
    );
    assert_eq!(
        parse([inline.clone(), "--unlock-volume".into(), "/dev/sdb1".into()]),
        Ok(Command::Unlock)
    );
    assert_eq!(
        parse(["--".into(), inline.clone()]),
        Ok(Command::Open(vec![inline]))
    );

    let code = |a: &[&str]| format!("{:?}", run(args(a)));
    assert_eq!(
        code(&["strata", "/srv/files", "--version"]),
        format!("{:?}", ExitCode::FAILURE)
    );
    assert_eq!(
        code(&["strata", "--version", "/srv/files"]),
        format!("{:?}", ExitCode::SUCCESS)
    );
    #[cfg(not(feature = "qa"))]
    assert_eq!(
        code(&["strata", "--qa"]),
        format!("{:?}", ExitCode::FAILURE)
    );
    #[cfg(feature = "qa")]
    assert_eq!(
        code(&["strata", "--qa"]),
        format!("{:?}", ExitCode::from(2))
    );
}

#[test]
fn workers_udiskie_gvfs_portal_refresh_and_activation_tokens() {
    assert!(
        is_browser_worker(&args(&["strata", "--browser-worker"]))
            && !is_browser_worker(&args(&["strata", "--", "--browser-worker"]))
    );
    assert!(
        is_preview_helper(&args(&["strata", "--preview-helper"]))
            && !is_preview_helper(&args(&["strata", "/srv", "--preview-helper"]))
    );

    for (list, dev) in [
        (
            &["device_added", "crypto", "/dev/sdb1", "abcd"][..],
            Some("/dev/sdb1"),
        ),
        (&["device_added", "crypto", "", "abcd"], Some("abcd")),
        (&["device_added", "filesystem", "/dev/sdb1", "abcd"], None),
    ] {
        assert_eq!(setup::hooked_device(&args(list)), dev);
    }

    let root = tempfile::tempdir().unwrap();
    let proc_entry = |pid: &str, comm: &str| {
        std::fs::create_dir_all(root.path().join(pid)).unwrap();
        std::fs::write(root.path().join(pid).join("comm"), comm).unwrap();
    };
    proc_entry("2200", "gvfsd\n");
    proc_entry("9", "gvfsd-fuse\n");
    proc_entry("77", "bash\n");
    let marker = root.path().join("marker");
    std::fs::write(&marker, "2200").unwrap();
    assert!(
        gvfs::daemon_pids(root.path()) == [2200] && gvfs::marker_is_fresh_at(&marker, root.path())
    );
    std::fs::remove_dir_all(root.path().join("2200")).unwrap();
    assert!(!gvfs::marker_is_fresh_at(&marker, root.path()));

    let caller = std::thread::current().id();
    let ran_on = std::sync::Arc::new(std::sync::Mutex::new(None));
    let slot = std::sync::Arc::clone(&ran_on);
    super::spawn_stale_portal_refresh_with(move || {
        *slot.lock().unwrap() = Some(std::thread::current().id());
        Ok(())
    })
    .unwrap()
    .join()
    .unwrap();
    assert_ne!(*ran_on.lock().unwrap(), Some(caller));

    let _ = application::take_asked();
    application::queue_event(Event::Reveal(Reveal {
        method: RevealMethod::Items,
        uris: vec![
            "file:///srv/a/one.txt".into(),
            "file:///srv/b/two.txt".into(),
        ],
        startup_id: "dbus-tok".into(),
    }));
    application::queue_event(Event::Activate(Activation {
        xdg_activation_token: Some("next".into()),
        desktop_startup_id: None,
    }));
    let rev = |dir, sel| Asked {
        opening: Opening::Reveal(RevealRequest {
            directory: Location::local(dir),
            selection: vec![Location::local(sel)],
            properties: false,
        }),
        token: Some("dbus-tok".into()),
    };
    assert_eq!(take_initial_asked(), Some(rev("/srv/a", "/srv/a/one.txt")));
    assert_eq!(
        application::take_asked(),
        [
            rev("/srv/b", "/srv/b/two.txt"),
            Asked {
                opening: Opening::Present,
                token: Some("next".into())
            }
        ]
    );
}

#[test]
fn extract_path_overrides_strips_config_and_themes_dir_flags() {
    let args = vec![
        OsString::from("strata"),
        OsString::from("--config"),
        OsString::from("/nix/store/cfg/settings.toml"),
        OsString::from("--themes-dir=/nix/store/themes"),
        OsString::from("--version"),
    ];
    let parsed = extract_path_overrides(args).expect("valid flags");
    assert_eq!(
        parsed.remaining,
        [OsString::from("strata"), OsString::from("--version")]
    );
    assert_eq!(
        parsed.config_path,
        Some(PathBuf::from("/nix/store/cfg/settings.toml"))
    );
    assert_eq!(parsed.themes_dir, Some(PathBuf::from("/nix/store/themes")));
}

#[test]
fn extract_path_overrides_handles_double_dash_non_utf8_and_missing_values() {
    let non_utf8_flag = OsString::from_vec(b"--config=/tmp/\xff/settings.toml".to_vec());
    let args = vec![
        OsString::from("strata"),
        non_utf8_flag,
        OsString::from("--"),
        OsString::from("--themes-dir"),
        OsString::from("/literal/path"),
    ];
    let parsed = extract_path_overrides(args).expect("valid flags");
    assert_eq!(
        parsed.remaining,
        [
            OsString::from("strata"),
            OsString::from("--"),
            OsString::from("--themes-dir"),
            OsString::from("/literal/path"),
        ]
    );
    assert_eq!(
        parsed.config_path,
        Some(PathBuf::from(OsString::from_vec(
            b"/tmp/\xff/settings.toml".to_vec()
        )))
    );
    assert_eq!(parsed.themes_dir, None);

    let missing = vec![OsString::from("strata"), OsString::from("--config")];
    assert!(extract_path_overrides(missing).is_err());

    let empty = vec![OsString::from("strata"), OsString::from("--themes-dir=")];
    assert!(extract_path_overrides(empty).is_err());
}
