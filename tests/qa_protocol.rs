// SPDX-License-Identifier: MIT

#![cfg(feature = "qa")]

use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
};

use serde_json::{Value, json};

fn binary(home: &Path) -> Command {
    let exe = std::env::var_os("CARGO_BIN_EXE_strata")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_strata").into());
    let mut cmd = Command::new(exe);
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .envs([
            ("GIO_USE_VFS", "local"),
            ("GIO_USE_VOLUME_MONITOR", "unix"),
            (
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/strata-test-no-bus",
            ),
        ]);
    for (k, d) in [
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_STATE_HOME", "state"),
        ("XDG_RUNTIME_DIR", "runtime"),
    ] {
        cmd.env(k, home.join(d));
    }
    cmd
}

fn read_reply(r: &mut BufReader<ChildStdout>) -> Value {
    let mut line = String::new();
    r.read_line(&mut line).expect("reply");
    serde_json::from_str(&line).unwrap_or_else(|e| panic!("{line:?}: {e}"))
}

fn send(c: &mut Child, r: &mut BufReader<ChildStdout>, raw: &str) -> Value {
    let stdin = c.stdin.as_mut().expect("stdin");
    writeln!(stdin, "{raw}").expect("write");
    stdin.flush().expect("flush");
    read_reply(r)
}

fn ok(c: &mut Child, r: &mut BufReader<ChildStdout>, raw: &str) -> Value {
    let reply = send(c, r, raw);
    assert_eq!(reply["ok"], true, "{raw}: {reply}");
    reply
}

#[test]
fn qa_protocol_lifecycle_snapshot_keys_and_settings_guard() {
    let home = tempfile::tempdir().expect("home");
    let dir = tempfile::tempdir().expect("dir");
    for n in ["alpha.txt", "beta.txt"] {
        std::fs::write(dir.path().join(n), n).expect("file");
    }
    let mut c = binary(home.path())
        .args(["--qa"])
        .arg(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn");
    let mut r = BufReader::new(c.stdout.take().expect("stdout"));

    let ready = read_reply(&mut r);
    assert_eq!(ready["ok"], true, "{ready}");
    assert_eq!(ready["result"], json!({ "ready": true }));
    assert_eq!(ready["app"]["view_mode"], "Columns");
    let keys: Vec<&str> = ready["app"]
        .as_object()
        .expect("obj")
        .keys()
        .map(String::as_str)
        .collect();
    let expected = [
        "dialog",
        "directory",
        "field",
        "focused",
        "focused_pane",
        "matches",
        "menu",
        "panes",
        "preview",
        "toplevels",
        "view_mode",
        "window_focused",
    ];
    assert_eq!(keys, expected);

    std::thread::sleep(std::time::Duration::from_millis(300));
    let listed = ok(
        &mut c,
        &mut r,
        r#"{"expect":{"entries":["alpha.txt","beta.txt"]}}"#,
    );
    assert_eq!(listed["criticals"], json!([]));
    let sel = ok(&mut c, &mut r, r#"{"select":{"entry":"beta.txt"}}"#);
    assert_eq!(sel["app"]["focused"], "beta.txt");
    assert!(
        sel["changed"]
            .as_array()
            .is_some_and(|v| v.contains(&json!("focused")))
    );
    assert_eq!(
        send(&mut c, &mut r, r#"{"no_such_step":true}"#)["ok"],
        false
    );

    let opened = ok(&mut c, &mut r, r#"{"key":"ctrl+comma"}"#);
    assert_eq!(opened["app"]["dialog"], "Settings");
    ok(
        &mut c,
        &mut r,
        r#"{"wait":{"present":{"role":"button","name":"Updates"}}}"#,
    );
    let upd = ok(
        &mut c,
        &mut r,
        r#"{"click":{"role":"button","name":"Updates"}}"#,
    );
    assert_eq!(upd["app"]["dialog"], "Settings");
    assert_eq!(upd["criticals"], json!([]));

    drop(c.stdin.take());
    assert!(c.wait().expect("exit").success());
}

#[test]
fn wrong_command_line_prints_usage_on_stderr_only() {
    let home = tempfile::tempdir().expect("home");
    let out = binary(home.path()).arg("--qa").output().expect("run");
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("usage: strata --qa "));
    assert!(out.stdout.is_empty());
}
