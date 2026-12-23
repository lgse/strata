// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    os::unix::{
        ffi::OsStrExt as _,
        fs::{MetadataExt as _, PermissionsExt as _},
        process::ExitStatusExt as _,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use super::{
    PORTAL_BACKEND_UNIT, PORTAL_RESTART_WARNING, PortalOwner, SetupContext, disable_config,
    enable_config, group_is_private, install_at, install_file_manager_at, is_stale_portal_process,
    output_within, refresh_backend_at, refresh_portal_backend_with, refresh_portals_with,
    secure_executable_for_user, stale_backend_runs, terminate_stale_portal_owner, uninstall_at,
    uninstall_file_manager_at,
};

const FILE_CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";

fn fixture() -> tempfile::TempDir {
    let target = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target"));
    fs::create_dir_all(target).expect("ok");
    tempfile::Builder::new()
        .prefix("strata-portal-")
        .tempdir_in(target.canonicalize().expect("ok"))
        .expect("ok")
}

fn setup() -> (tempfile::TempDir, SetupContext, PathBuf) {
    let dir = fixture();
    let root = dir.path();
    let (data_home, config_home) = (root.join("data"), root.join("config"));
    let ctx = SetupContext {
        search_roots: vec![config_home.clone(), root.join("system")],
        data_home,
        config_home,
        config_names: vec!["hyprland-portals.conf".into(), "portals.conf".into()],
    };
    let exe = root.join("bin/strata");
    fs::create_dir_all(exe.parent().expect("ok")).expect("ok");
    fs::write(&exe, b"binary").expect("ok");
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("ok");
    (dir, ctx, exe)
}

fn portal_process(proc_root: &Path, pid: u32, command: &Path, running: &Path) {
    if !running.exists() {
        fs::write(running, b"old").expect("ok");
    }
    let dir = proc_root.join(pid.to_string());
    fs::create_dir_all(&dir).expect("ok");
    let mut cmdline = command.as_os_str().as_bytes().to_vec();
    cmdline.extend_from_slice(b"\0--portal\0");
    fs::write(dir.join("cmdline"), cmdline).expect("ok");
    std::os::unix::fs::symlink(running, dir.join("exe")).expect("ok");
}

#[test]
fn portal_lifecycle_helpers_config_and_security() {
    let run = |script: &str| {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]).stdout(Stdio::piped());
        let t0 = Instant::now();
        let out = output_within(&mut cmd, Duration::from_millis(500));
        assert!(t0.elapsed() < Duration::from_secs(10));
        out
    };
    assert!(run("sleep 30; echo late").is_none());
    let ok = run("sleep 30 & echo ready").expect("ok");
    assert!(
        ok.status.success()
            && ok.stdout == b"ready\n"
            && !run("exit 3").expect("ok").status.success()
    );
    assert!(
        output_within(
            &mut Command::new("strata-definitely-missing-tool"),
            Duration::from_secs(1)
        )
        .is_none()
    );

    for (orig, want) in [
        (
            "[preferred]\ndefault=hyprland;gtk;\norg.example.Other=gtk;\n".into(),
            format!("{FILE_CHOOSER}=strata;hyprland;gtk;"),
        ),
        (
            format!("[preferred]\ndefault=gnome;gtk;\n{FILE_CHOOSER}=kde;gtk;\n"),
            format!("{FILE_CHOOSER}=strata;kde;gtk;"),
        ),
    ] {
        let en = enable_config(&orig).expect("ok");
        assert!(
            en.contains(&want)
                && enable_config(&en).expect("ok") == en
                && disable_config(&en).expect("ok") == orig
        );
    }

    let (d, ctx, exe) = setup();
    let hit = Cell::new(false);
    let mark_hit = || {
        hit.set(true);
        ""
    };
    refresh_backend_at(&ctx, &exe, || Ok(true), mark_hit).expect("ok");
    assert!(!hit.get());

    let cfg = ctx.portal_directory().join("portals.conf");
    fs::create_dir_all(cfg.parent().expect("ok")).expect("ok");
    fs::write(&cfg, "[preferred]\ndefault=gtk;\n").expect("ok");
    assert_eq!(install_at(&ctx, &exe).expect("ok"), cfg);
    assert!(
        fs::read_to_string(&cfg)
            .expect("ok")
            .contains("strata;gtk;")
            && ctx
                .data_home
                .join("xdg-desktop-portal/portals/strata.portal")
                .is_file()
    );
    assert!(
        fs::read_to_string(
            ctx.data_home
                .join("dbus-1/services")
                .join(super::SERVICE_FILE)
        )
        .expect("ok")
        .contains(&format!("Exec={} --portal", exe.display()))
    );
    refresh_backend_at(&ctx, &exe, || Ok(true), mark_hit).expect("ok");
    assert!(
        hit.get()
            && refresh_backend_at(&ctx, &exe, || Ok(true), || "\nrestart failed").expect_err("err")
                == "restart failed"
    );

    let proc_root = d.path().join("proc");
    let stale = || stale_backend_runs(&exe, &proc_root);
    portal_process(&proc_root, 123, &exe, &exe);
    hit.set(false);
    refresh_backend_at(&ctx, &exe, stale, mark_hit).expect("ok");
    assert!(!hit.get());
    fs::remove_dir_all(&proc_root).expect("ok");
    portal_process(&proc_root, 123, &exe, &d.path().join("old-strata"));
    refresh_backend_at(&ctx, &exe, stale, mark_hit).expect("ok");
    assert!(hit.get());

    // User-edited config survives uninstall with strata stripped.
    fs::write(
        &cfg,
        format!(
            "[preferred]\ndefault=gtk;\n{FILE_CHOOSER}=strata;gtk;\norg.example.Other=custom;\n"
        ),
    )
    .expect("ok");
    assert!(uninstall_at(&ctx).expect("ok"));
    let rem = fs::read_to_string(&cfg).expect("ok");
    assert!(!rem.contains("strata") && rem.contains("org.example.Other=custom;"));

    // Generated override from system config: clean uninstall removes it; status tracks service file.
    let (_d2, ctx2, exe2) = setup();
    let sys = ctx2.search_roots[1].join("xdg-desktop-portal/hyprland-portals.conf");
    fs::create_dir_all(sys.parent().expect("ok")).expect("ok");
    fs::write(&sys, "[preferred]\ndefault=hyprland;gtk;\n").expect("ok");
    let gen_cfg = install_at(&ctx2, &exe2).expect("ok");
    assert!(
        gen_cfg.ends_with("hyprland-portals.conf")
            && super::status_at(&ctx2).expect("ok").configured
    );
    assert!(!uninstall_at(&ctx2).expect("ok") && !gen_cfg.exists());
    install_at(&ctx2, &exe2).expect("ok");
    fs::remove_file(
        ctx2.data_home
            .join("dbus-1/services")
            .join(super::SERVICE_FILE),
    )
    .expect("ok");
    assert!(
        !super::status_at(&ctx2).expect("ok").configured
            && super::status_at(&ctx2).expect("ok").has_installation
    );

    // Executable security & private group checks.
    let (ds, _, se) = setup();
    let dir = se.parent().expect("ok");
    let (user, gid) = (
        rustix::process::geteuid().as_raw(),
        fs::metadata(&se).expect("ok").gid(),
    );
    let asked = std::cell::RefCell::new(Vec::new());
    let priv_fn = |ok: bool| {
        let asked = &asked;
        move |g: u32| {
            asked.borrow_mut().push(g);
            ok
        }
    };
    let chmod = |p: &Path, m| fs::set_permissions(p, fs::Permissions::from_mode(m)).expect("ok");
    chmod(&se, 0o775);
    assert!(secure_executable_for_user(&se, user, &priv_fn(false)).is_err());
    chmod(dir, 0o775);
    assert!(
        secure_executable_for_user(&se, user, &priv_fn(true)).is_ok()
            && asked.borrow().first() == Some(&gid)
    );
    chmod(dir, 0o757);
    assert!(secure_executable_for_user(&se, user, &priv_fn(true)).is_err());
    chmod(&se, 0o755);
    chmod(dir, 0o755);
    chmod(ds.path(), 0o777);
    assert!(secure_executable_for_user(&se, user, &priv_fn(false)).is_err());

    let passwd =
        "alice:x:1000:1000:A:/a:/sh\nbob:x:1001:1001:B:/b:/sh\ncarol:x:1002:100:C:/c:/sh\n";
    let groups = "alice:x:1000:\nbob:x:1001:\nstaff:x:50:alice,bob\nusers:x:100:\nhelpers:x:1010:alice\nmine:x:1012:alice\nours:x:1012:bob\n";
    for (u, g, want) in [
        (1000, 1000, true),
        (1000, 1010, true),
        (1002, 100, true),
        (1000, 50, false),
        (1000, 1012, false),
        (4242, 1000, false),
    ] {
        assert_eq!(group_is_private(u, g, passwd, groups), want);
    }
    assert!(!group_is_private(1000, 1000, "bad\n", "bad\n"));
}

#[test]
fn prompt_offer_concurrency_and_file_manager_lifecycle() {
    let (_d, ctx, exe) = setup();
    super::dismiss_prompt_at(&ctx).expect("ok");
    assert!(!super::take_prompt_offer_at(&ctx).expect("ok"));
    install_at(&ctx, &exe).expect("ok");
    uninstall_at(&ctx).expect("ok");
    assert!(
        !super::status_at(&ctx).expect("ok").configured
            && !super::take_prompt_offer_at(&ctx).expect("ok")
    );

    let dir = fixture();
    let wins: usize = (0..8)
        .map(|_| {
            let root = dir.path().to_owned();
            std::thread::spawn(move || {
                let (data_home, config_home) = (root.join("data"), root.join("config"));
                let c = SetupContext {
                    search_roots: vec![config_home.clone()],
                    data_home,
                    config_home,
                    config_names: vec!["portals.conf".into()],
                };
                usize::from(super::take_prompt_offer_at(&c).expect("ok"))
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|w| w.join().expect("ok"))
        .sum();
    assert_eq!(wins, 1);

    let (_df, ctx, exe) = setup();
    let svc = ctx
        .data_home
        .join("dbus-1/services")
        .join(super::FILE_MANAGER_SERVICE);
    let sd = ctx.data_home.join(super::FILE_MANAGER_STATE_DIRECTORY);
    install_file_manager_at(&ctx, &exe, Some("thunar.desktop")).expect("ok");
    assert!(
        fs::read_to_string(&svc)
            .expect("ok")
            .contains("Name=org.freedesktop.FileManager1")
    );
    assert_eq!(
        super::restore_file_manager_at(&ctx, |prev| {
            assert_eq!(prev, Some("thunar.desktop"));
            Err("fail".into())
        })
        .expect_err("err"),
        "fail"
    );
    assert!(svc.exists() && super::read_file_manager_state(&sd).expect("ok").is_some());
    assert_eq!(
        uninstall_file_manager_at(&ctx).expect("ok").as_deref(),
        Some("thunar.desktop")
    );
    assert!(!svc.exists() && super::read_file_manager_state(&sd).expect("ok").is_none());

    // Without recorded previous handler, restore falls back to detected handler or keeps service on error.
    install_file_manager_at(&ctx, &exe, None).expect("ok");
    assert!(
        super::restore_file_manager_at(&ctx, |p| super::restore_folder_handler(
            Some(super::DESKTOP_ID),
            p,
            || None,
            |_| Ok(())
        ))
        .is_err()
            && svc.exists()
    );
    let restored = super::restore_file_manager_at(&ctx, |p| {
        super::restore_folder_handler(
            Some(super::DESKTOP_ID),
            p,
            || Some("org.gnome.Nautilus.desktop".into()),
            |_| Ok(()),
        )
    })
    .expect("ok");
    assert!(restored.as_deref() == Some("org.gnome.Nautilus.desktop") && !svc.exists());

    fs::create_dir_all(svc.parent().expect("ok")).expect("ok");
    fs::write(
        svc.parent()
            .expect("ok")
            .join("org.other.FileManager1.service"),
        "[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec=/usr/bin/other\n",
    )
    .expect("ok");
    assert!(
        install_file_manager_at(&ctx, &exe, None)
            .expect_err("err")
            .contains("Another per-user FileManager1 provider")
    );

    for (cur, prev, det, want) in [
        (
            Some(super::DESKTOP_ID),
            Some("thunar.desktop"),
            Some("org.gnome.Nautilus.desktop"),
            Some("thunar.desktop"),
        ),
        (
            Some(super::DESKTOP_ID),
            None,
            Some("org.gnome.Nautilus.desktop"),
            Some("org.gnome.Nautilus.desktop"),
        ),
        (
            Some("dolphin.desktop"),
            None,
            Some("org.gnome.Nautilus.desktop"),
            None,
        ),
    ] {
        let mut applied = None;
        let res = super::restore_folder_handler(
            cur,
            prev,
            || det.map(str::to_owned),
            |id| {
                applied = Some(id.to_owned());
                Ok(())
            },
        )
        .expect("ok");
        assert_eq!((res.as_deref(), applied.as_deref()), (want, want));
    }
}

fn run_backend_refresh_case(
    owners: &[PortalOwner],
    stale_pids: &[u32],
    stop_ok: bool,
    terminate_ok: bool,
) -> (&'static str, Vec<String>) {
    let mut owner_iter = owners.iter().copied();
    let events = std::cell::RefCell::new(Vec::new());
    let result = refresh_portal_backend_with(
        || owner_iter.next().unwrap_or(PortalOwner::None),
        |pid| stale_pids.contains(&pid),
        |program, args| {
            events
                .borrow_mut()
                .push(format!("{program} {}", args.join(" ")));
            stop_ok
        },
        |pid| {
            events.borrow_mut().push(format!("terminate {pid}"));
            terminate_ok
        },
    );
    (result, events.into_inner())
}

#[test]
fn portal_refresh_verifies_stale_dbus_owner_success_paths() {
    let stop_backend = format!("systemctl --user stop {PORTAL_BACKEND_UNIT}");
    let (stale_1, stale_2, fresh_pid) = (4242, 4343, 5252);

    // Unowned, or owned by the updated binary.
    for owner in [PortalOwner::None, PortalOwner::Pid(fresh_pid)] {
        let (res, events) = run_backend_refresh_case(&[owner], &[stale_1], true, true);
        assert_eq!(res, "");
        assert!(events.is_empty());
    }

    // systemd stopped the owner's unit.
    for post_stop in [PortalOwner::None, PortalOwner::Pid(fresh_pid)] {
        let (res, events) = run_backend_refresh_case(
            &[PortalOwner::Pid(stale_1), post_stop],
            &[stale_1],
            true,
            false,
        );
        assert_eq!(res, "");
        assert_eq!(events, vec![stop_backend.clone()]);
    }

    // No unit matched (dbus-daemon, or a backend started by hand): whichever stale process
    // still owns the name is signalled.
    for (owners, stop_ok, terminated) in [
        (
            vec![
                PortalOwner::Pid(stale_1),
                PortalOwner::Pid(stale_1),
                PortalOwner::None,
            ],
            true,
            stale_1,
        ),
        (
            vec![
                PortalOwner::Pid(stale_1),
                PortalOwner::Pid(stale_1),
                PortalOwner::Pid(fresh_pid),
            ],
            false,
            stale_1,
        ),
        (
            vec![
                PortalOwner::Pid(stale_1),
                PortalOwner::Pid(stale_2),
                PortalOwner::None,
            ],
            true,
            stale_2,
        ),
    ] {
        let (res, events) = run_backend_refresh_case(&owners, &[stale_1, stale_2], stop_ok, true);
        assert_eq!(res, "");
        assert_eq!(
            events,
            vec![stop_backend.clone(), format!("terminate {terminated}")]
        );
    }
}

#[test]
fn portal_refresh_reports_failures_and_preserves_full_reload() {
    let stop_backend = format!("systemctl --user stop {PORTAL_BACKEND_UNIT}");
    let restart_frontend = "systemctl --user restart xdg-desktop-portal.service".to_owned();
    let stale_pid = 4242;

    for (owners, terminate_ok) in [
        (
            vec![PortalOwner::Pid(stale_pid), PortalOwner::Pid(stale_pid)],
            false,
        ),
        (
            vec![
                PortalOwner::Pid(stale_pid),
                PortalOwner::Pid(stale_pid),
                PortalOwner::Pid(stale_pid),
            ],
            true,
        ),
        (vec![PortalOwner::Unknown], true),
        (
            vec![PortalOwner::Pid(stale_pid), PortalOwner::Unknown],
            true,
        ),
        (
            vec![
                PortalOwner::Pid(stale_pid),
                PortalOwner::Pid(stale_pid),
                PortalOwner::Unknown,
            ],
            true,
        ),
    ] {
        let (res, events) = run_backend_refresh_case(&owners, &[stale_pid], true, terminate_ok);
        assert_eq!(res, PORTAL_RESTART_WARNING);
        assert!(!events.iter().any(|event| event == &restart_frontend));
    }

    // Install and uninstall still reload D-Bus and restart the frontend.
    let events = std::cell::RefCell::new(Vec::new());
    let full = refresh_portals_with(
        |program, args| {
            events
                .borrow_mut()
                .push(format!("{program} {}", args.join(" ")));
            true
        },
        || {
            events.borrow_mut().push("reload-dbus".to_owned());
            true
        },
    );
    assert_eq!(full, "");
    assert_eq!(
        *events.borrow(),
        vec![stop_backend, "reload-dbus".to_owned(), restart_frontend]
    );
    assert_eq!(
        refresh_portals_with(|_, _| true, || false),
        PORTAL_RESTART_WARNING
    );
    assert_eq!(
        refresh_portals_with(|_, _| false, || true),
        PORTAL_RESTART_WARNING
    );
}

#[test]
fn stale_portal_process_detects_dbus_and_manual_backends() {
    let (d, ctx, exe) = setup();
    let installed = fs::metadata(&exe).expect("ok");
    let proc_root = d.path().join("proc");

    portal_process(&proc_root, 10, &exe, &exe);
    assert!(!is_stale_portal_process(
        &proc_root.join("10"),
        &exe,
        &installed
    ));

    // D-Bus activation passes the installed path as argv[0].
    portal_process(&proc_root, 11, &exe, &d.path().join("old-strata"));
    assert!(is_stale_portal_process(
        &proc_root.join("11"),
        &exe,
        &installed
    ));

    // Started by hand through PATH: only the " (deleted)" exe link names the installed path.
    let mut deleted = exe.as_os_str().to_os_string();
    deleted.push(" (deleted)");
    portal_process(&proc_root, 12, Path::new("strata"), &PathBuf::from(deleted));
    assert!(is_stale_portal_process(
        &proc_root.join("12"),
        &exe,
        &installed
    ));

    // Another build, at another path.
    let other_exe = d.path().join("other/strata");
    fs::create_dir_all(other_exe.parent().expect("ok")).expect("ok");
    fs::write(&other_exe, b"other").expect("ok");
    fs::set_permissions(&other_exe, fs::Permissions::from_mode(0o755)).expect("ok");
    portal_process(&proc_root, 13, &other_exe, &other_exe);
    assert!(!is_stale_portal_process(
        &proc_root.join("13"),
        &exe,
        &installed
    ));

    // An update of a build the service file does not name leaves the portal alone.
    let cfg = ctx.portal_directory().join("portals.conf");
    fs::create_dir_all(cfg.parent().expect("ok")).expect("ok");
    fs::write(&cfg, "[preferred]\ndefault=gtk;\n").expect("ok");
    install_at(&ctx, &other_exe).expect("ok");
    let hit = Cell::new(false);
    refresh_backend_at(
        &ctx,
        &exe,
        || Ok(true),
        || {
            hit.set(true);
            ""
        },
    )
    .expect("ok");
    assert!(!hit.get());
    refresh_backend_at(
        &ctx,
        &other_exe,
        || Ok(true),
        || {
            hit.set(true);
            ""
        },
    )
    .expect("ok");
    assert!(hit.get());
}

#[test]
fn stale_owner_termination_signals_only_a_stale_backend() {
    let (d, _ctx, exe) = setup();
    let installed = fs::metadata(&exe).expect("ok");
    let proc_root = d.path().join("proc");
    // Reaped only at the end, so the PID cannot be reused while it is in play.
    let mut child = Command::new("sleep").arg("60").spawn().expect("ok");
    let pid = child.id();

    portal_process(&proc_root, pid, &exe, &exe);
    assert!(terminate_stale_portal_owner(
        pid, &exe, &installed, &proc_root
    ));
    std::thread::sleep(Duration::from_millis(100));
    assert!(child.try_wait().expect("ok").is_none());

    let own = std::process::id();
    portal_process(&proc_root, own, &exe, &d.path().join("old-strata"));
    assert!(!terminate_stale_portal_owner(
        own, &exe, &installed, &proc_root
    ));

    fs::remove_dir_all(proc_root.join(pid.to_string())).expect("ok");
    portal_process(&proc_root, pid, &exe, &d.path().join("old-strata"));
    assert!(terminate_stale_portal_owner(
        pid, &exe, &installed, &proc_root
    ));
    assert_eq!(
        child.wait().expect("ok").signal(),
        Some(rustix::process::Signal::TERM.as_raw())
    );
}
