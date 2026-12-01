// SPDX-License-Identifier: MIT

use std::{ffi::OsString, os::unix::ffi::OsStringExt, path::Path};

use gtk::gio;

use super::{
    CommandLineAction, LaunchMode, RendererSelection, classify_command_line, classify_udiskie_hook,
    compatible_blob_is_asahi, drm_has_asahi_driver, encode_daemon_pids, gio_modules_loaded,
    gtk_environment_restart_required, gvfs_daemon_pids, gvfs_probe_marker_is_fresh_at,
    gvfs_probe_marker_path_in, is_asahi_platform_at, launch_mode,
    restart_with_local_vfs_if_gvfs_is_unresponsive, run_preview_helper, select_renderer,
    service_debug_environment, should_probe_asahi, should_select_cairo, should_select_gl,
    version_line,
};
use crate::ui::preferences::{InterfaceRenderer, PreferenceManager};

#[test]
fn service_activation_preserves_debug_flags_and_stops_restarting() {
    for arguments in [
        vec!["strata", "--gapplication-service"],
        vec!["strata", "--portal"],
    ] {
        let arguments: Vec<OsString> = arguments.into_iter().map(OsString::from).collect();
        for original in [
            OsString::new(),
            OsString::from("misc,portals"),
            OsString::from_vec(b"misc:\xff".to_vec()),
        ] {
            let updated = service_debug_environment(&arguments, Some(&original))
                .expect("service activation must avoid synchronous GTK portal calls");
            assert!(
                updated
                    .as_encoded_bytes()
                    .starts_with(original.as_encoded_bytes())
            );
            assert_eq!(service_debug_environment(&arguments, Some(&updated)), None);
        }
        for existing in [
            "no-portals",
            "misc;NO-PORTALS",
            "misc no-portals",
            "no-portals,portals",
        ] {
            assert_eq!(
                service_debug_environment(&arguments, Some(existing.as_ref())),
                None
            );
        }
    }
}

#[test]
fn service_activation_leaves_other_launches_and_literal_paths_alone() {
    for arguments in [
        vec!["strata"],
        vec!["strata", "/tmp"],
        vec!["strata", "--", "--gapplication-service"],
        vec!["strata", "--preview-helper", "--gapplication-service"],
    ] {
        let arguments: Vec<OsString> = arguments.into_iter().map(OsString::from).collect();
        assert_eq!(service_debug_environment(&arguments, None), None);
    }
}

#[test]
fn application_renderer_respects_saved_choice_and_explicit_environment() {
    assert!(should_select_cairo(None, InterfaceRenderer::Cairo));
    assert!(!should_select_cairo(None, InterfaceRenderer::System));
    for supplied in ["cairo", "gl", ""] {
        assert!(!should_select_cairo(
            Some(supplied.as_ref()),
            InterfaceRenderer::Cairo,
        ));
    }
}

#[test]
fn application_renderer_selects_gl_only_for_asahi_system_default() {
    assert!(should_select_gl(None, InterfaceRenderer::System, true));
    assert!(!should_select_gl(None, InterfaceRenderer::System, false));
    assert!(!should_select_gl(None, InterfaceRenderer::Cairo, true));
    for supplied in ["cairo", "gl", ""] {
        assert!(!should_select_gl(
            Some(supplied.as_ref()),
            InterfaceRenderer::System,
            true,
        ));
    }
}

#[test]
fn renderer_selection_prefers_cairo_and_explicit_environments() {
    assert_eq!(
        select_renderer(None, InterfaceRenderer::Cairo, true),
        RendererSelection::Cairo
    );
    assert_eq!(
        select_renderer(None, InterfaceRenderer::System, true),
        RendererSelection::Gl
    );
    assert_eq!(
        select_renderer(None, InterfaceRenderer::System, false),
        RendererSelection::Keep
    );
    assert_eq!(
        select_renderer(Some("vulkan".as_ref()), InterfaceRenderer::System, true),
        RendererSelection::Keep
    );
}

#[test]
fn asahi_probe_is_skipped_for_explicit_or_cairo_renderers() {
    assert!(should_probe_asahi(None, InterfaceRenderer::System));
    assert!(!should_probe_asahi(None, InterfaceRenderer::Cairo));
    for supplied in ["cairo", "gl", "vulkan", ""] {
        assert!(!should_probe_asahi(
            Some(supplied.as_ref()),
            InterfaceRenderer::System,
        ));
    }
}

#[test]
fn any_selected_renderer_restarts_like_theme_and_debug_do() {
    for renderer in [RendererSelection::Cairo, RendererSelection::Gl] {
        assert!(gtk_environment_restart_required(renderer, false, false));
        assert!(gtk_environment_restart_required(renderer, true, false));
        assert!(gtk_environment_restart_required(renderer, false, true));
    }
    assert!(gtk_environment_restart_required(RendererSelection::Keep, true, false));
    assert!(gtk_environment_restart_required(RendererSelection::Keep, false, true));
    assert!(!gtk_environment_restart_required(
        RendererSelection::Keep,
        false,
        false
    ));
}

#[test]
fn compatible_blob_matches_apple_entries_only() {
    assert!(compatible_blob_is_asahi(b"apple,arm64\0apple,t8103\0"));
    assert!(compatible_blob_is_asahi(b"\0apple,t8103\0"));
    assert!(!compatible_blob_is_asahi(b"rockchip,rk3588\0"));
    assert!(!compatible_blob_is_asahi(b"apple\0"));
    assert!(!compatible_blob_is_asahi(b"notapple,soc\0"));
    assert!(!compatible_blob_is_asahi(b""));
}

fn fake_drm_driver(root: &Path, card: &str, driver: &str) {
    let device = root.join(card).join("device");
    std::fs::create_dir_all(&device).expect("the fake DRM device should exist");
    std::os::unix::fs::symlink(
        format!("../../../bus/platform/drivers/{driver}"),
        device.join("driver"),
    )
    .expect("the fake DRM driver link should exist");
}

#[test]
fn drm_driver_detection_reads_the_link_basename() {
    let root = tempfile::tempdir().expect("a temporary DRM root");
    fake_drm_driver(root.path(), "card0", "panthor");
    assert!(!drm_has_asahi_driver(root.path()));

    fake_drm_driver(root.path(), "card1", "asahi");
    assert!(drm_has_asahi_driver(root.path()));
    assert!(!drm_has_asahi_driver(&root.path().join("missing")));
}

#[test]
fn asahi_platform_detection_uses_compatible_module_or_driver() {
    let root = tempfile::tempdir().expect("a temporary platform root");
    let missing = root.path().join("missing");
    let module = root.path().join("module/asahi");
    let drm = root.path().join("drm");
    let compatible = root.path().join("compatible");
    assert!(!is_asahi_platform_at(&[missing.as_path()], &drm, &module));

    std::fs::create_dir_all(&module).expect("the fake asahi module should exist");
    assert!(is_asahi_platform_at(&[missing.as_path()], &drm, &module));

    std::fs::remove_dir_all(&module).expect("the fake module should be removed");
    std::fs::write(&compatible, b"rockchip,rk3588\0").expect("a non-Apple compatible");
    assert!(!is_asahi_platform_at(&[compatible.as_path()], &drm, &module));

    std::fs::write(&compatible, b"apple,arm64\0").expect("an Apple compatible");
    assert!(is_asahi_platform_at(&[compatible.as_path()], &drm, &module));

    std::fs::write(&compatible, b"rockchip,rk3588\0").expect("a non-Apple compatible");
    fake_drm_driver(&drm, "card0", "asahi");
    assert!(is_asahi_platform_at(&[compatible.as_path()], &drm, &module));
}

#[test]
fn launch_mode_treats_non_utf8_arguments_as_an_ordinary_launch() {
    let program = OsString::from("strata");
    let non_utf8 = OsString::from_vec(b"/tmp/\xff".to_vec());

    assert_eq!(
        launch_mode(&[program.clone(), non_utf8]),
        LaunchMode::Application
    );
    assert_eq!(
        launch_mode(&[program.clone(), OsString::from("--portal")]),
        LaunchMode::Portal
    );
    assert_eq!(launch_mode(&[program]), LaunchMode::Application);
}

#[test]
fn launch_mode_recognizes_only_the_first_argument_as_a_mode() {
    for (flag, mode) in [
        ("--preview-helper", LaunchMode::PreviewHelper),
        ("--gvfs-probe", LaunchMode::GvfsProbe),
        ("--portal", LaunchMode::Portal),
        ("--install-portal", LaunchMode::InstallPortal),
        ("--dismiss-portal-prompt", LaunchMode::DismissPortalPrompt),
        ("--uninstall-portal", LaunchMode::UninstallPortal),
        ("--version", LaunchMode::Version),
        ("--udiskie-hook", LaunchMode::UdiskieHook),
        ("--install-udiskie-unlock", LaunchMode::InstallUdiskie),
        ("--uninstall-udiskie-unlock", LaunchMode::UninstallUdiskie),
        ("--unlock-volume", LaunchMode::Application),
        #[cfg(feature = "qa")]
        ("--qa", LaunchMode::Qa),
        #[cfg(not(feature = "qa"))]
        ("--qa", LaunchMode::Application),
    ] {
        assert_eq!(launch_mode(&["strata".into(), flag.into()]), mode);
        assert_eq!(
            launch_mode(&["strata".into(), "/tmp".into(), flag.into()]),
            LaunchMode::Application
        );
    }
}

#[test]
fn classify_udiskie_hook_encrypted_device_added() {
    let uuid = "6e5d75a7-e4e2-4c7d-9c1c-8e5a5e5d75a7";
    let cases: &[(&[&str], Option<&str>)] = &[
        (
            &["device_added", "crypto", "/dev/sdb1", uuid],
            Some("/dev/sdb1"),
        ),
        (&["device_added", "crypto", "", uuid], Some(uuid)),
        (&["device_added", "filesystem", "/dev/sdb1", uuid], None),
    ];
    for (arguments, expected) in cases {
        let arguments: Vec<OsString> = arguments.iter().copied().map(OsString::from).collect();
        assert_eq!(
            classify_udiskie_hook(&arguments),
            *expected,
            "hook arguments {arguments:?} should classify as {expected:?}"
        );
    }
}

#[test]
fn classify_udiskie_hook_non_utf8_fields() {
    let non_utf8 = OsString::from_vec(b"\xff".to_vec());
    assert_eq!(
        classify_udiskie_hook(&[
            "device_added".into(),
            "crypto".into(),
            non_utf8,
            "6e5d75a7-e4e2-4c7d-9c1c-8e5a5e5d75a7".into(),
        ]),
        None,
        "a non-UTF-8 device_file should reject rather than panic"
    );
}

#[test]
fn classify_command_line_unlock_volume() {
    match classify_command_line(Some("/dev/sdb1"), &[], false, false) {
        CommandLineAction::Unlock(target) => {
            assert_eq!(target.unix_device.as_deref(), Some(Path::new("/dev/sdb1")));
            assert_eq!(target.uuid, None);
        }
        other => panic!("unix-device should unlock, got {other:?}"),
    }
    match classify_command_line(Some("6e5d75a7e4e24c7d9c1c8e5a5e5d75a7"), &[], false, false) {
        CommandLineAction::Unlock(target) => {
            assert_eq!(target.unix_device, None);
            assert_eq!(
                target.uuid.as_deref(),
                Some("6e5d75a7-e4e2-4c7d-9c1c-8e5a5e5d75a7")
            );
        }
        other => panic!("compact UUID should unlock, got {other:?}"),
    }
    match classify_command_line(Some("not-a-valid-uuid"), &[], false, false) {
        CommandLineAction::Usage(_) => {}
        other => panic!("invalid operand should be usage, got {other:?}"),
    }
    let file = gio::File::for_path("/tmp/Documents");
    match classify_command_line(Some("/dev/sdb1"), std::slice::from_ref(&file), false, false) {
        CommandLineAction::Usage(_) => {}
        other => panic!("unlock with files should be usage, got {other:?}"),
    }
}

#[test]
fn version_line_is_the_package_name_and_installed_version() {
    let line = version_line();
    assert!(
        line.starts_with("strata "),
        "the --version line should start with the package name"
    );
    assert!(
        line.contains(&crate::build_info::installed_version().to_string()),
        "the --version line should include the installed version"
    );
    assert_eq!(
        line.ends_with("+debug"),
        cfg!(debug_assertions),
        "only a debug build should mark its version"
    );
    assert_eq!(
        line.lines().count(),
        1,
        "the --version line should be a single line"
    );
}

#[test]
fn preview_helper_rejects_non_utf8_instead_of_changing_paths() {
    let arguments = [
        "thumbnail-image".into(),
        OsString::from_vec(b"/tmp/\xff".to_vec()),
        "/tmp/result.png".into(),
        "128".into(),
        "software".into(),
    ];
    assert_eq!(
        run_preview_helper(&arguments),
        Err("Invalid UTF-8 in preview helper arguments".to_owned())
    );
}

fn fake_proc(label: &str, processes: &[(&str, &str)]) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "strata-gvfs-proc-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock should be set")
            .as_nanos()
    ));
    for (pid, comm) in processes {
        let dir = root.join(pid);
        std::fs::create_dir_all(&dir).expect("the fake pid dir should exist");
        std::fs::write(dir.join("comm"), comm).expect("the fake comm should exist");
    }
    root
}

#[test]
fn daemon_identity_lists_gvfs_processes_sorted() {
    let root = fake_proc(
        "identity",
        &[
            ("9", "gvfsd-fuse\n"),
            ("2200", "gvfsd\n"),
            ("31", "bash\n"),
            ("400", "gvfsd-trash\n"),
            ("self", "test\n"),
        ],
    );
    assert_eq!(gvfs_daemon_pids(&root), vec![9, 400, 2200]);
    assert_eq!(encode_daemon_pids(&[9, 2200]), "9,2200");
}

#[test]
fn daemon_restart_changes_the_identity() {
    let before = fake_proc("restart-before", &[("100", "gvfsd\n")]);
    let after = fake_proc("restart-after", &[("8400", "gvfsd\n")]);
    assert_ne!(
        encode_daemon_pids(&gvfs_daemon_pids(&before)),
        encode_daemon_pids(&gvfs_daemon_pids(&after))
    );
}

#[test]
fn missing_proc_root_is_an_empty_identity() {
    let missing = std::env::temp_dir().join("strata-gvfs-proc-definitely-missing");
    assert_eq!(gvfs_daemon_pids(&missing), Vec::<u32>::new());
}

#[test]
fn marker_path_needs_a_runtime_dir() {
    assert_eq!(gvfs_probe_marker_path_in(None), None);
    assert_eq!(gvfs_probe_marker_path_in(Some(OsString::from(""))), None);
    assert_eq!(
        gvfs_probe_marker_path_in(Some(OsString::from("/run/user/1000"))),
        Some(std::path::PathBuf::from(
            "/run/user/1000/strata-gvfs-probe-ok"
        ))
    );
}

#[test]
fn only_a_readable_matching_marker_is_fresh() {
    let proc_root = fake_proc("marker", &[("31", "bash\n")]);
    let marker = proc_root.join("marker");
    assert!(!gvfs_probe_marker_is_fresh_at(&marker, &proc_root));

    std::fs::write(&marker, "").expect("the empty identity marker should be written");
    assert!(gvfs_probe_marker_is_fresh_at(&marker, &proc_root));

    std::fs::write(&marker, [0xff]).expect("the unreadable marker should be written");
    assert!(!gvfs_probe_marker_is_fresh_at(&marker, &proc_root));
}

/// Loading preferences creates GIO's default VFS (issue #2006), so the probe's
/// guard must reject a probe that runs after it. Needs a process nothing else
/// has loaded GIO in.
#[test]
fn a_gvfs_probe_after_preferences_created_the_default_vfs_is_rejected() {
    const NAME: &str = "tests::a_gvfs_probe_after_preferences_created_the_default_vfs_is_rejected";
    const CHILD: &str = "STRATA_GVFS_PROBE_ORDER_CHILD";
    if std::env::var_os(CHILD).is_some() {
        restart_with_local_vfs_if_gvfs_is_unresponsive();
        let _renderer = PreferenceManager::shared().interface_renderer();
        assert!(
            gio_modules_loaded(),
            "preferences no longer create GIO's default VFS; the probe ordering constraint may be obsolete"
        );
        assert_eq!(
            std::panic::catch_unwind(restart_with_local_vfs_if_gvfs_is_unresponsive).is_err(),
            cfg!(debug_assertions)
        );
        return;
    }
    let sandbox = tempfile::tempdir().expect("disposable preferences");
    let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", NAME, "--nocapture", "--include-ignored"])
        .env(CHILD, "1")
        // Keeps the probe from starting a subprocess or restarting the test.
        .env("GIO_USE_VFS", "local")
        .env("HOME", sandbox.path().join("home"))
        .env("XDG_STATE_HOME", sandbox.path().join("state"))
        .env("XDG_CONFIG_HOME", sandbox.path().join("config"))
        .env("XDG_CACHE_HOME", sandbox.path().join("cache"))
        .env("XDG_DATA_HOME", sandbox.path().join("data"))
        .output()
        .expect("the isolated launch starts");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // A stale NAME selects no test, and libtest still exits successfully.
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed"),
        "the isolated launch must run exactly {NAME}\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
}
