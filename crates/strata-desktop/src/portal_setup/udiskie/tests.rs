// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    time::Duration,
};

use serde_norway::{Mapping, Value};

use super::{
    ProcessSignal, RestartMode, RestartOps, RestartOutcome, config_json, config_yml,
    discover_udiskie_at, install_at, managed_event_hook, read_state, restart_udiskie_at,
    state_directory, status_at, uninstall_at,
};
use crate::portal_setup::SetupContext;

fn setup() -> (tempfile::TempDir, SetupContext, PathBuf) {
    let target = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target"));
    fs::create_dir_all(target).expect("ok");
    let dir = tempfile::Builder::new()
        .prefix("strata-udiskie-")
        .tempdir_in(target.canonicalize().expect("ok"))
        .expect("ok");
    let root = dir.path();
    let (data_home, config_home) = (root.join("data"), root.join("config"));
    let ctx = SetupContext {
        search_roots: vec![config_home.clone()],
        data_home,
        config_home,
        config_names: vec!["portals.conf".into()],
    };
    let exe = root.join("bin/strata");
    fs::create_dir_all(exe.parent().expect("ok")).expect("ok");
    fs::write(&exe, b"binary").expect("ok");
    chmod(&exe, 0o755);
    (dir, ctx, exe)
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("ok");
}

fn write_yml(ctx: &SetupContext, contents: &str) {
    let yml = config_yml(ctx);
    fs::create_dir_all(yml.parent().expect("ok")).expect("ok");
    fs::write(yml, contents).expect("ok");
}

fn mapping(path: &Path) -> Mapping {
    super::into_mapping(super::parse_yaml(&fs::read_to_string(path).expect("ok")).expect("ok"))
        .expect("ok")
}

fn with_ro<T>(path: &Path, f: impl FnOnce() -> T) -> T {
    chmod(path, 0o555);
    let out = f();
    chmod(path, 0o755);
    out
}

fn write_proc(root: &Path, pid: u32, euid: u32, comm: &str, cmdline: &[&str]) {
    let dir = root.join(pid.to_string());
    fs::create_dir_all(&dir).expect("ok");
    fs::write(dir.join("comm"), format!("{comm}\n")).expect("ok");
    let bytes: Vec<u8> = cmdline
        .iter()
        .flat_map(|t| t.as_bytes().iter().copied().chain([0]))
        .collect();
    fs::write(dir.join("cmdline"), bytes).expect("ok");
    fs::write(
        dir.join("status"),
        format!("Name:\t{comm}\nUid:\t{euid}\t{euid}\t{euid}\t{euid}\n"),
    )
    .expect("ok");
}

#[test]
fn yaml_and_json_install_uninstall_preserve_options_luks_and_backups() {
    let (_d, ctx, exe) = setup();
    let yml = config_yml(&ctx);
    let dir = yml.parent().expect("ok").to_path_buf();
    install_at(&ctx, &exe).expect("ok");
    assert!(
        fs::read_to_string(&yml)
            .expect("ok")
            .starts_with(super::MANAGED_HEADER)
    );
    let root = mapping(&yml);
    let opts = root
        .get("program_options")
        .and_then(Value::as_mapping)
        .expect("ok");
    let hook: Vec<_> = opts
        .get("event_hook")
        .and_then(Value::as_sequence)
        .expect("ok")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        hook == managed_event_hook(&fs::canonicalize(&exe).expect("ok"))
            && opts.get("password_prompt") == Some(&Value::Bool(false))
    );
    assert!(
        root.get("device_config")
            .and_then(Value::as_sequence)
            .expect("ok")[0..1]
            .iter()
            .all(super::is_luks_automount_off)
    );
    assert!(
        read_state(&state_directory(&ctx))
            .expect("ok")
            .expect("ok")
            .added_luks_automount_rule
    );
    uninstall_at(&ctx).expect("ok");
    assert!(!yml.exists() && !dir.exists() && !state_directory(&ctx).exists());

    // Existing YAML: status read-only, unrelated options & LUKS prepend/skip, reinstall+uninstall restores byte-for-byte.
    for (orig, added, after_len) in [
        (
            "# tuned\nprogram_options:\n  file_manager: thunar\n  password_prompt: false\ndevice_config:\n  - is_ntfs: true\n    automount: true\necho: stay\n",
            true,
            1,
        ),
        (
            "device_config:\n  - is_luks: true\n    automount: false\n  - is_ntfs: true\n",
            false,
            2,
        ),
    ] {
        let (_d, ctx, exe) = setup();
        write_yml(&ctx, orig);
        status_at(&ctx, &exe, true, true).expect("ok");
        assert_eq!(fs::read_to_string(config_yml(&ctx)).expect("ok"), orig);
        install_at(&ctx, &exe).expect("ok");
        install_at(&ctx, &exe).expect("ok");
        let devs = mapping(&config_yml(&ctx))
            .get("device_config")
            .and_then(Value::as_sequence)
            .cloned()
            .expect("ok");
        assert!(super::is_luks_automount_off(&devs[0]) && devs.len() == 2);
        assert_eq!(
            read_state(&state_directory(&ctx))
                .expect("ok")
                .expect("ok")
                .added_luks_automount_rule,
            added
        );
        uninstall_at(&ctx).expect("ok");
        assert_eq!(fs::read_to_string(config_yml(&ctx)).expect("ok"), orig);
        assert_eq!(
            mapping(&config_yml(&ctx))
                .get("device_config")
                .and_then(Value::as_sequence)
                .expect("ok")
                .len(),
            after_len
        );
    }

    // JSON migration preserves later edits on uninstall and refuses to overwrite a new config.json.
    let (_d, ctx, exe) = setup();
    let (json, yml) = (config_json(&ctx), config_yml(&ctx));
    fs::create_dir_all(json.parent().expect("ok")).expect("ok");
    let mut want = serde_json::json!({ "program_options": { "file_manager": "thunar", "event_hook": "echo old" }, "keep": 1 });
    fs::write(&json, serde_json::to_vec_pretty(&want).expect("ok")).expect("ok");
    install_at(&ctx, &exe).expect("ok");
    assert!(
        yml.is_file() && !json.exists() && state_directory(&ctx).join("config.json.bak").is_file()
    );
    let mut updated = mapping(&yml);
    updated.insert("keep".into(), Value::Number(2.into()));
    fs::write(&yml, super::emit_managed(&updated).expect("ok")).expect("ok");
    uninstall_at(&ctx).expect("ok");
    want["keep"] = 2.into();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(&json).expect("ok")).expect("ok"),
        want
    );
    install_at(&ctx, &exe).expect("ok");
    fs::write(&json, b"{\"keep\":true}").expect("ok");
    assert!(
        uninstall_at(&ctx).is_err()
            && fs::read(&json).expect("ok") == b"{\"keep\":true}"
            && yml.exists()
    );
}

#[test]
fn security_rejection_rollback_and_process_restart() {
    for (orig, needle) in [
        (
            "device_config:\n  is_luks: true\n",
            "device_config must be a sequence",
        ),
        (
            "program_options: true\n",
            "program_options must be a mapping",
        ),
    ] {
        let (_d, ctx, exe) = setup();
        write_yml(&ctx, orig);
        assert!(
            install_at(&ctx, &exe).expect_err("err").contains(needle)
                && fs::read_to_string(config_yml(&ctx)).expect("ok") == orig
        );
    }
    let (d, ctx, exe) = setup();
    let yml = config_yml(&ctx);
    fs::create_dir_all(yml.parent().expect("ok")).expect("ok");
    let target = d.path().join("elsewhere.yml");
    fs::write(&target, "program_options: {}\n").expect("ok");
    std::os::unix::fs::symlink(&target, &yml).expect("ok");
    assert!(
        install_at(&ctx, &exe)
            .expect_err("err")
            .contains("non-regular")
    );

    let (_d, ctx, exe) = setup();
    chmod(&exe, 0o777);
    assert!(install_at(&ctx, &exe).is_err() && !config_yml(&ctx).exists());

    // Rollback on read-only state dir cleans fresh dir and preserves existing state on reinstall.
    let (_d, ctx, exe) = setup();
    let (cfg_dir, st_dir) = (
        config_yml(&ctx).parent().expect("ok").to_path_buf(),
        state_directory(&ctx),
    );
    fs::create_dir_all(&st_dir).expect("ok");
    assert!(with_ro(&st_dir, || install_at(&ctx, &exe)).is_err() && !cfg_dir.exists());
    install_at(&ctx, &exe).expect("ok");
    let (before_cfg, before_st) = (
        fs::read(config_yml(&ctx)).expect("ok"),
        fs::read(st_dir.join(super::STATE_FILE)).expect("ok"),
    );
    assert!(with_ro(&st_dir, || install_at(&ctx, &exe)).is_err());
    assert!(
        fs::read(config_yml(&ctx)).expect("ok") == before_cfg
            && fs::read(st_dir.join(super::STATE_FILE)).expect("ok") == before_st
    );

    // Process discovery & restart signaling policies.
    let (dir, _, _) = setup();
    let proc_root = dir.path().join("proc");
    let (euid, me) = (rustix::process::geteuid().as_raw(), std::process::id());
    for (pid, uid, comm, args) in [
        (
            11,
            euid,
            "python3",
            &["/usr/bin/python3", "/usr/bin/udiskie", "--automount"][..],
        ),
        (12, euid, "udiskie", &["/usr/bin/udiskie"][..]),
        (
            14,
            euid,
            "udiskie-mount",
            &["/usr/bin/udiskie-mount", "/dev/sdb1"][..],
        ),
        (
            me,
            euid,
            "python3",
            &["/usr/bin/python3", "/usr/bin/udiskie"][..],
        ),
        (
            15,
            euid.wrapping_add(1),
            "udiskie",
            &["/usr/bin/udiskie"][..],
        ),
    ] {
        write_proc(&proc_root, pid, uid, comm, args);
    }
    let pids: Vec<_> = discover_udiskie_at(&proc_root, euid, me)
        .into_iter()
        .map(|p| p.pid)
        .collect();
    assert_eq!(pids, [11, 12]);

    let run = |proc_dir: &Path, mode: RestartMode, fail_spawn: bool| {
        let (spawned, signals) = (RefCell::new(None), RefCell::new(Vec::new()));
        let mut spawn = |argv: &[String]| {
            if fail_spawn {
                return Err("spawn failed".into());
            }
            let strs: Vec<_> = argv.iter().map(String::as_str).collect();
            write_proc(proc_dir, 303, euid, "udiskie", &strs);
            *spawned.borrow_mut() = Some(argv.to_vec());
            Ok(())
        };
        let mut signal = |pid, kind| signals.borrow_mut().push((pid, kind));
        let (mut wait, mut alive) = (|_: Duration| {}, |_: u32| true);
        let mut ops = RestartOps {
            lookup: &|n| (n == "udiskie").then(|| PathBuf::from("/usr/bin/udiskie")),
            spawn: &mut spawn,
            signal: &mut signal,
            wait: &mut wait,
            is_alive: &mut alive,
        };
        (
            restart_udiskie_at(proc_dir, euid, 1, &mut ops, mode).expect("ok"),
            spawned.into_inner(),
            signals.into_inner(),
        )
    };
    let (d1, _, _) = setup();
    let p1 = d1.path().join("proc");
    write_proc(
        &p1,
        101,
        euid,
        "python3",
        &["/usr/bin/python3", "/usr/bin/udiskie", "--automount"],
    );
    write_proc(
        &p1,
        202,
        euid,
        "udiskie",
        &["/usr/bin/udiskie", "--no-notify"],
    );
    assert_eq!(
        run(&p1, RestartMode::EnsureRunning, true),
        (RestartOutcome::ManualRestartNeeded, None, vec![])
    );
    let (out, sp, sigs) = run(&p1, RestartMode::EnsureRunning, false);
    assert!(
        out == RestartOutcome::Done
            && sp.expect("ok") == ["/usr/bin/python3", "/usr/bin/udiskie", "--automount"]
    );
    assert_eq!(
        sigs,
        [
            (101, ProcessSignal::Term),
            (202, ProcessSignal::Term),
            (101, ProcessSignal::Kill),
            (202, ProcessSignal::Kill)
        ]
    );

    let (d2, _, _) = setup();
    let p2 = d2.path().join("proc");
    fs::create_dir_all(&p2).expect("ok");
    assert_eq!(
        run(&p2, RestartMode::ReloadIfRunning, false),
        (RestartOutcome::Done, None, vec![])
    );
    let (out, sp, sigs) = run(&p2, RestartMode::EnsureRunning, false);
    assert!(
        out == RestartOutcome::Done
            && sigs.is_empty()
            && sp.expect("ok")
                == [
                    "/usr/bin/udiskie",
                    "--automount",
                    "--no-notify",
                    "--no-tray"
                ]
    );
}
