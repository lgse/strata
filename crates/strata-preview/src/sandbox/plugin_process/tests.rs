// SPDX-License-Identifier: MIT

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use super::*;

fn args_of(command: &Command) -> Vec<String> {
    command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

fn has_triple(args: &[String], triple: [&str; 3]) -> bool {
    args.windows(3).any(|window| window == triple)
}

fn live_bwrap_available() -> bool {
    let probe = PluginProcessRequest::new("true", Vec::new());
    matches!(
        run_sandboxed(&probe, &Cancellation::default()),
        Ok(output) if output.status == 0
    )
}

#[test]
fn bwrap_argv_enforces_isolation_binds_rewrites_paths_and_sanitizes_env() {
    let dir = tempfile::tempdir().expect("tempdir");
    let host_file = dir.path().join("My Font (2026).ttf");
    fs::write(&host_file, b"font-bytes").expect("write input");
    let bound = resolve_input_file(&host_file).expect("resolve input");
    assert_eq!(
        bound.sandbox_path,
        PathBuf::from("/input/My_Font__2026_.ttf")
    );

    let mut req = PluginProcessRequest::new(
        "fc-query",
        vec![
            "--format=%{family}".to_owned(),
            host_file.to_string_lossy().into_owned(),
            "{file}".to_owned(),
            "file:{file}?mode=ro".to_owned(),
        ],
    );
    req.mount_scope = ProcessMountScope::ActiveFile(host_file.clone());
    req.env.insert("LD_PRELOAD".into(), "/evil.so".into());
    req.env.insert("LD_LIBRARY_PATH".into(), "/evil/lib".into());
    req.env.insert("PATH".into(), "/tmp/hijack".into());
    req.env.insert("HOME".into(), "/root".into());
    req.env.insert("GIT_DIR".into(), "/tmp/evil-git".into());
    req.env
        .insert("GIT_EXEC_PATH".into(), "/tmp/evil-bin".into());
    req.env.insert(
        "GLIBC_TUNABLES".into(),
        "glibc.malloc.tcache_count=0".into(),
    );
    req.env.insert("BASH_ENV".into(), "/tmp/pwn.sh".into());
    req.env.insert("NO_COLOR".into(), "1".into());
    req.env.insert("TZ".into(), "UTC".into());
    req.env.insert("BAD=KEY".into(), "x".into());
    req.env.insert("NUL_VAL".into(), "a\0b".into());

    let rt = runtime::current();
    let scope = ResolvedMountScope::ActiveFile(bound);
    let command = build_bwrap_command(Path::new("/usr/bin/bwrap"), rt, &req, &scope)
        .expect("build bwrap command");
    let ResolvedMountScope::ActiveFile(bound) = scope else {
        unreachable!();
    };
    assert_eq!(command.get_program(), Path::new("/usr/bin/bwrap"));
    let args = args_of(&command);

    for flag in [
        "--die-with-parent",
        "--unshare-all",
        "--new-session",
        "--clearenv",
    ] {
        assert!(
            args.iter().any(|arg| arg == flag),
            "missing {flag}: {args:?}"
        );
    }
    assert!(!args.iter().any(|arg| arg == "--share-net"));
    assert!(has_triple(&args, ["--setenv", "PATH", &rt.path]));
    assert!(has_triple(&args, ["--setenv", "LC_ALL", "C"]));
    assert!(has_triple(&args, ["--ro-bind", &rt.root, &rt.root]));
    assert!(has_triple(
        &args,
        [
            "--ro-bind",
            bound.canonical.to_string_lossy().as_ref(),
            "/input/My_Font__2026_.ttf",
        ]
    ));
    for bind in ["/lib", "/lib64", "/bin", "/etc/fonts", "/etc/ssl"] {
        assert!(
            has_triple(&args, ["--ro-bind-try", bind, bind]),
            "missing system bind {bind}"
        );
    }
    assert!(args.windows(2).any(|w| w == ["--proc", "/proc"]));
    assert!(args.windows(2).any(|w| w == ["--dev", "/dev"]));
    assert!(args.windows(2).any(|w| w == ["--tmpfs", "/tmp"]));
    assert!(args.windows(2).any(|w| w == ["--dir", "/input"]));

    // Safe env vars forwarded; dangerous ones stripped completely.
    assert!(has_triple(&args, ["--setenv", "NO_COLOR", "1"]));
    assert!(has_triple(&args, ["--setenv", "TZ", "UTC"]));
    for blocked in [
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "/tmp/hijack",
        "GIT_DIR",
        "GIT_EXEC_PATH",
        "GLIBC_TUNABLES",
        "BASH_ENV",
        "BAD=KEY",
        "NUL_VAL",
    ] {
        assert!(
            !args.iter().any(|arg| arg == blocked),
            "blocked value `{blocked}` leaked into argv: {args:?}"
        );
    }

    // Rewritten command args use the sandbox path, never the host path.
    let prog_pos = args
        .iter()
        .rposition(|arg| arg == "fc-query")
        .expect("program in argv");
    assert_eq!(
        &args[prog_pos..],
        &[
            "fc-query",
            "--format=%{family}",
            "/input/My_Font__2026_.ttf",
            "/input/My_Font__2026_.ttf",
            "file:/input/My_Font__2026_.ttf?mode=ro",
        ]
    );
}

#[test]
fn validates_programs_input_paths_and_safe_filenames() {
    let rt = runtime::current();
    for valid in ["cat", "sqlite3", "/usr/bin/cat", "/bin/sh"] {
        assert!(
            validate_program(valid, &rt.root).is_ok(),
            "expected valid program: {valid}"
        );
    }
    for invalid in [
        "",
        "   ",
        "cat\0evil",
        "..",
        ".",
        "./cat",
        "sub/cat",
        "/usr/bin/../bin/cat",
        "/tmp/evil",
        "/home/user/bin/tool",
        "/input/script.sh",
    ] {
        assert!(
            matches!(
                validate_program(invalid, &rt.root),
                Err(PluginProcessError::InvalidProgram(_))
            ),
            "expected invalid program: {invalid:?}"
        );
    }

    assert_eq!(
        sandbox_input_path(Path::new("/tmp/sample.sqlite3")),
        PathBuf::from("/input/sample.sqlite3")
    );
    assert_eq!(
        sandbox_input_path(Path::new("/tmp/.hidden")),
        PathBuf::from("/input/hidden")
    );
    assert_eq!(
        sandbox_input_path(Path::new("/tmp/..")),
        PathBuf::from("/input/file")
    );
    let long_name = format!("/tmp/{}.ttf", "a".repeat(200));
    let safe_long = sandbox_input_path(Path::new(&long_name));
    let name_len = safe_long
        .file_name()
        .expect("filename")
        .to_string_lossy()
        .len();
    assert!(name_len <= MAX_SAFE_FILENAME_LEN);
    assert_eq!(safe_long.extension().and_then(|e| e.to_str()), Some("ttf"));

    // Directory and missing paths rejected as active_file.
    let dir = tempfile::tempdir().expect("tempdir");
    assert!(matches!(
        resolve_input_file(dir.path()),
        Err(PluginProcessError::InvalidInputFile(_))
    ));
    assert!(matches!(
        resolve_input_file(&dir.path().join("does-not-exist")),
        Err(PluginProcessError::InvalidInputFile(_))
    ));
}

#[test]
fn fails_closed_when_bwrap_or_runtime_root_is_missing_or_cancelled() {
    let rt = runtime::current();
    let req = PluginProcessRequest::new("true", Vec::new());
    let cancel = Cancellation::default();

    assert!(matches!(
        run_sandboxed_with_bwrap(None, rt, &req, &cancel),
        Err(PluginProcessError::SandboxUnavailable(_))
    ));
    assert!(matches!(
        run_sandboxed_with_bwrap(Some(Path::new("/nonexistent/bwrap")), rt, &req, &cancel),
        Err(PluginProcessError::SandboxUnavailable(_))
    ));

    let missing_root = Runtime {
        path: rt.path.clone(),
        root: "/nonexistent-strata-sandbox-root".to_owned(),
        prlimit: rt.prlimit.clone(),
        gdk_pixbuf_module_file: None,
    };
    assert!(matches!(
        run_sandboxed_with_bwrap(Some(Path::new("/bin/sh")), &missing_root, &req, &cancel),
        Err(PluginProcessError::SandboxUnavailable(_))
    ));

    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(matches!(
        run_sandboxed_with_bwrap(None, rt, &req, &cancelled),
        Err(PluginProcessError::Cancelled)
    ));
}

#[test]
fn live_bwrap_reads_input_blocks_writes_hides_host_caps_output_and_enforces_timeout() {
    if !live_bwrap_available() {
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let secret_sibling = dir.path().join("host-secret.txt");
    fs::write(&secret_sibling, b"top-secret").expect("write sibling");
    let input_file = dir.path().join("sample.txt");
    fs::write(&input_file, b"hello from sandboxed input\n").expect("write input");

    // 1. Reading the active file via rewritten host path succeeds; sibling host file is invisible.
    let mut read_req = PluginProcessRequest::new(
        "sh",
        vec![
            "-c".into(),
            "cat \"$1\" && test ! -e \"$2\"".into(),
            "sh".into(),
            input_file.to_string_lossy().into_owned(),
            secret_sibling.to_string_lossy().into_owned(),
        ],
    );
    read_req.mount_scope = ProcessMountScope::ActiveFile(input_file.clone());
    let out = run_sandboxed(&read_req, &Cancellation::default()).expect("read active file");
    assert_eq!(out.status, 0);
    assert_eq!(out.stdout, b"hello from sandboxed input\n");
    assert!(!out.truncated);
    assert!(!out.timed_out);

    // 2. Writing to /input/<file> fails because the bind mount is read-only.
    let mut write_req = PluginProcessRequest::new(
        "sh",
        vec![
            "-c".into(),
            "echo mutated > \"$1\"".into(),
            "sh".into(),
            "{file}".into(),
        ],
    );
    write_req.mount_scope = ProcessMountScope::ActiveFile(input_file.clone());
    let write_out = run_sandboxed(&write_req, &Cancellation::default()).expect("write attempt");
    assert_ne!(write_out.status, 0);
    assert_eq!(
        fs::read(&input_file).expect("unchanged on host"),
        b"hello from sandboxed input\n"
    );

    // 3. Host HOME directory is invisible and network routes are empty inside --unshare-all.
    let host_home = std::env::var("HOME").unwrap_or_else(|_| "/root".to_owned());
    let iso_req = PluginProcessRequest::new(
        "sh",
        vec![
            "-c".into(),
            "test ! -d \"$1\" && echo \"$HOME\"".into(),
            "sh".into(),
            host_home,
        ],
    );
    let iso_out = run_sandboxed(&iso_req, &Cancellation::default()).expect("isolation check");
    assert_eq!(iso_out.status, 0);
    assert_eq!(iso_out.stdout, b"/nonexistent\n");

    // 4. Stdin forwarding works cleanly.
    let mut stdin_req = PluginProcessRequest::new("cat", Vec::new());
    stdin_req.stdin = Some(b"piped-stdin-data".to_vec());
    let stdin_out = run_sandboxed(&stdin_req, &Cancellation::default()).expect("stdin echo");
    assert_eq!(stdin_out.status, 0);
    assert_eq!(stdin_out.stdout, b"piped-stdin-data");

    // 5. Output cap truncates stdout cleanly without pipe deadlock.
    let mut cap_req = PluginProcessRequest::new(
        "sh",
        vec!["-c".into(), "head -c 4096 /dev/zero | tr '\\0' 'A'".into()],
    );
    cap_req.max_output_bytes = 256;
    let cap_out = run_sandboxed(&cap_req, &Cancellation::default()).expect("capped output");
    assert_eq!(cap_out.status, 0);
    assert_eq!(cap_out.stdout.len(), 256);
    assert!(cap_out.stdout.iter().all(|&byte| byte == b'A'));
    assert!(cap_out.truncated);

    // 6. Timeout kills slow subprocesses promptly.
    let mut slow_req = PluginProcessRequest::new("sleep", vec!["10".into()]);
    slow_req.timeout = Duration::from_millis(120);
    let started = Instant::now();
    let err = run_sandboxed(&slow_req, &Cancellation::default()).expect_err("must time out");
    assert!(matches!(err, PluginProcessError::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(3));

    // 7. Cancellation kills a running subprocess promptly.
    let cancel = Cancellation::default();
    let trigger = cancel.clone();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        trigger.cancel();
    });
    let cancel_req = PluginProcessRequest {
        program: "sleep".into(),
        args: vec!["10".into()],
        mount_scope: ProcessMountScope::None,
        stdin: None,
        timeout: Duration::from_secs(5),
        max_output_bytes: DEFAULT_PLUGIN_OUTPUT_BYTES,
        env: BTreeMap::new(),
        host_env: Vec::new(),
    };
    let cancel_started = Instant::now();
    let cancel_err = run_sandboxed(&cancel_req, &cancel).expect_err("must cancel");
    stopper.join().expect("join stopper");
    assert!(matches!(cancel_err, PluginProcessError::Cancelled));
    assert!(cancel_started.elapsed() < Duration::from_secs(3));
}

#[test]
fn workspace_dir_scope_binds_chdir_rewrites_args_and_applies_host_env_after_filtering() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo_root = tmp.path().join("repo");
    let sub_dir = repo_root.join("crates/app");
    let git_common = tmp.path().join("git-common");
    fs::create_dir_all(&sub_dir).expect("sub dir");
    fs::create_dir_all(&git_common).expect("git common");

    let mut req = PluginProcessRequest::new(
        "git",
        vec![
            "status".into(),
            "{root}".into(),
            "{dir}".into(),
            repo_root.to_string_lossy().into_owned(),
            sub_dir.to_string_lossy().into_owned(),
            "dir={dir},root={root}".into(),
        ],
    );
    req.mount_scope = ProcessMountScope::WorkspaceDir {
        root: repo_root.clone(),
        cwd_rel: PathBuf::from("crates/app"),
        extra_ro_binds: vec![(git_common.clone(), PathBuf::from("/git-common"))],
    };
    // Untrusted GIT_* env must be stripped, while host_env overrides after filtering.
    req.env.insert("GIT_OPTIONAL_LOCKS".into(), "1".into());
    req.env.insert("GIT_DIR".into(), "/evil".into());
    req.env.insert("NO_COLOR".into(), "0".into());
    req.host_env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
    req.host_env
        .push(("GIT_DIR".into(), "/git-common/worktrees/w1".into()));
    req.host_env.push(("NO_COLOR".into(), "1".into()));

    let resolved = resolve_mount_scope(&req.mount_scope).expect("resolve workspace");
    let rt = runtime::current();
    let cmd =
        build_bwrap_command(Path::new("/usr/bin/bwrap"), rt, &req, &resolved).expect("build cmd");
    let args = args_of(&cmd);

    let canon_root = fs::canonicalize(&repo_root).expect("canon root");
    let canon_common = fs::canonicalize(&git_common).expect("canon common");
    assert!(has_triple(
        &args,
        [
            "--ro-bind",
            canon_root.to_string_lossy().as_ref(),
            SANDBOX_WORKSPACE_DIR,
        ]
    ));
    assert!(has_triple(
        &args,
        [
            "--ro-bind",
            canon_common.to_string_lossy().as_ref(),
            "/git-common",
        ]
    ));
    assert!(
        args.windows(2)
            .any(|w| w == ["--chdir", "/workspace/crates/app"])
    );

    // Host env appears and wins over any untrusted env.
    assert!(has_triple(&args, ["--setenv", "GIT_OPTIONAL_LOCKS", "0"]));
    assert!(has_triple(
        &args,
        ["--setenv", "GIT_DIR", "/git-common/worktrees/w1"]
    ));
    assert!(!args.iter().any(|a| a == "/evil"));
    let untrusted_no_color = args
        .windows(3)
        .position(|w| w == ["--setenv", "NO_COLOR", "0"])
        .expect("untrusted NO_COLOR");
    let host_no_color = args
        .windows(3)
        .position(|w| w == ["--setenv", "NO_COLOR", "1"])
        .expect("host NO_COLOR");
    assert!(host_no_color > untrusted_no_color);

    let prog_pos = args.iter().rposition(|a| a == "git").expect("git in argv");
    assert_eq!(
        &args[prog_pos..],
        &[
            "git",
            "status",
            "/workspace",
            "/workspace/crates/app",
            "/workspace",
            "/workspace/crates/app",
            "dir=/workspace/crates/app,root=/workspace",
        ]
    );
}

#[test]
fn workspace_arg_rewriting_preserves_literal_root_subdir_and_sibling_prefix_args() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo_root = tmp.path().join("repo");
    let literal_root_sub = repo_root.join("{root}");
    let normal_sub = repo_root.join("crates/app");
    fs::create_dir_all(&literal_root_sub).expect("create {root} subdir");
    fs::create_dir_all(&normal_sub).expect("create normal subdir");

    let literal_scope = ProcessMountScope::WorkspaceDir {
        root: repo_root.clone(),
        cwd_rel: PathBuf::from("{root}"),
        extra_ro_binds: Vec::new(),
    };
    let resolved_literal = resolve_mount_scope(&literal_scope).expect("resolve {root} workspace");
    let rewritten_literal = rewrite_args(
        &[
            "dir={dir},root={root}".into(),
            "{dir}".into(),
            "{root}".into(),
            literal_root_sub.to_string_lossy().into_owned(),
        ],
        &resolved_literal,
    )
    .expect("rewrite literal {root} args");
    assert_eq!(
        rewritten_literal,
        vec![
            "dir=/workspace/{root},root=/workspace",
            "/workspace/{root}",
            "/workspace",
            "/workspace/{root}",
        ]
    );

    let root_sibling = format!("{}-sibling", repo_root.display());
    let dir_sibling = format!("{}-sibling", normal_sub.display());
    let normal_scope = ProcessMountScope::WorkspaceDir {
        root: repo_root,
        cwd_rel: PathBuf::from("crates/app"),
        extra_ro_binds: Vec::new(),
    };
    let resolved_normal = resolve_mount_scope(&normal_scope).expect("resolve normal workspace");
    let rewritten_normal = rewrite_args(
        &[root_sibling.clone(), dir_sibling.clone()],
        &resolved_normal,
    )
    .expect("rewrite sibling prefix args");
    assert_eq!(rewritten_normal, vec![root_sibling, dir_sibling]);
}

#[test]
fn rejects_unsafe_workspace_cwd_and_extra_ro_binds() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("repo");
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&root).expect("root");
    fs::create_dir_all(&outside).expect("outside");

    let bad_scopes = [
        ProcessMountScope::WorkspaceDir {
            root: root.clone(),
            cwd_rel: PathBuf::from("../outside"),
            extra_ro_binds: Vec::new(),
        },
        ProcessMountScope::WorkspaceDir {
            root: root.clone(),
            cwd_rel: PathBuf::from("/etc"),
            extra_ro_binds: Vec::new(),
        },
        ProcessMountScope::WorkspaceDir {
            root: root.clone(),
            cwd_rel: PathBuf::new(),
            extra_ro_binds: vec![(outside.clone(), PathBuf::from("relative/mount"))],
        },
        ProcessMountScope::WorkspaceDir {
            root: root.clone(),
            cwd_rel: PathBuf::new(),
            extra_ro_binds: vec![(outside.clone(), PathBuf::from("/etc/override"))],
        },
        ProcessMountScope::WorkspaceDir {
            root,
            cwd_rel: PathBuf::new(),
            extra_ro_binds: vec![(outside, PathBuf::from("/workspace/nested"))],
        },
    ];
    for scope in &bad_scopes {
        assert!(
            matches!(
                resolve_mount_scope(scope),
                Err(PluginProcessError::InvalidInputFile(_))
            ),
            "expected InvalidInputFile for {scope:?}"
        );
    }
}

#[test]
fn live_bwrap_workspace_dir_sets_chdir_binds_extra_ro_and_passes_host_env() {
    if !live_bwrap_available() {
        return;
    }
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path().join("ws");
    let sub = root.join("sub");
    let extra = tmp.path().join("git-common");
    fs::create_dir_all(&sub).expect("sub");
    fs::create_dir_all(&extra).expect("extra");
    fs::write(sub.join("note.txt"), b"workspace-ok").expect("note");
    fs::write(extra.join("HEAD"), b"ref: refs/heads/main\n").expect("head");

    let mut req = PluginProcessRequest::new(
        "sh",
        vec![
            "-c".into(),
            "pwd && cat note.txt && echo && cat /git-common/HEAD && echo \"$GIT_OPTIONAL_LOCKS\""
                .into(),
        ],
    );
    req.mount_scope = ProcessMountScope::WorkspaceDir {
        root: root.clone(),
        cwd_rel: PathBuf::from("sub"),
        extra_ro_binds: vec![(extra, PathBuf::from("/git-common"))],
    };
    req.env.insert("GIT_OPTIONAL_LOCKS".into(), "999".into());
    req.host_env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));

    let out = run_sandboxed(&req, &Cancellation::default()).expect("run workspace");
    assert_eq!(out.status, 0);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "/workspace/sub\nworkspace-ok\nref: refs/heads/main\n0\n"
    );
}
