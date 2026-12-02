// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use strata_test_peer::protocol::{Offer, Selection, Via};

use crate::support::{Display, Proc, Session};

fn sway_socket(s: &Session) -> PathBuf {
    std::fs::read_dir(s.runtime_dir())
        .expect("runtime")
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            n.starts_with("sway-ipc.") && n.ends_with(".sock")
        })
        .expect("sway socket")
}

fn serve(s: &Session, folder: &Path) -> Proc {
    let mut cmd = s.command(env!("CARGO_BIN_EXE_strata"), Display::Wayland);
    cmd.arg("--qa")
        .arg(folder)
        .env("STRATA_QA_WINDOW", "1")
        .env("SWAYSOCK", sway_socket(s));
    let app = s.spawn("strata-qa", cmd);
    let ready = app.wait_json("ready", |r| r.get("ok").is_some());
    assert_eq!(ready["ok"], true, "{ready}");
    assert_eq!(ready["result"], json!({ "ready": true }));
    app
}

fn send_raw(app: &Proc, raw: &str) -> Value {
    let before = app.line_count();
    app.send_line(raw);
    app.wait_json_from(before, raw, |r| r.get("ok").is_some()).1
}

fn passes(app: &Proc, raw: &str) -> Value {
    let reply = send_raw(app, raw);
    assert_eq!(reply["ok"], true, "{raw}: {reply}");
    reply
}

fn tree_nodes(tree: &Value) -> Vec<&Value> {
    let mut out = vec![tree];
    let mut i = 0;
    while i < out.len() {
        for k in ["nodes", "floating_nodes"] {
            if let Some(arr) = out[i][k].as_array() {
                out.extend(arr);
            }
        }
        i += 1;
    }
    out
}

fn ask_to_copy(app: &Proc) {
    for s in [
        r#"{"click":{"entry":"notes.txt"},"button":3}"#,
        r#"{"wait":{"menu_items":{}}}"#,
        r#"{"click":{"menu_item":"Copy to…"}}"#,
        r#"{"wait":{"menu_items":null}}"#,
    ] {
        passes(app, s);
    }
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn qa_session_window_input_clipboard_capture_and_floating_chooser() {
    let s = Session::start();
    let folder = s.runtime_dir().join("home/Projects");
    for d in ["alpha", "beta"] {
        std::fs::create_dir_all(folder.join(d)).expect("dir");
    }
    std::fs::write(folder.join("beta/inside.txt"), "inside").expect("file");
    std::fs::write(folder.join("notes.txt"), "notes").expect("file");
    let mut app = serve(&s, &folder);
    let pid = app.pid();
    let browser = s.wait_window_where("browser", |w| {
        w.pid == pid && w.title == "Projects — Strata"
    });
    assert_eq!(browser.app_id.as_deref(), Some("io.github.lgse.Strata"));

    for step in [
        r#"{"key":"Down"}"#,
        r#"{"wait":{"focused":"beta"}}"#,
        r#"{"wait":{"entry":"inside.txt"}}"#,
        r#"{"click":{"entry":"notes.txt"}}"#,
        r#"{"wait":{"focused":"notes.txt"}}"#,
        r#"{"key":"F2"}"#,
        r#"{"wait":{"field":{"name":"Rename","focused":true}}}"#,
    ] {
        passes(&app, step);
    }
    let source = s.peer(Display::Wayland);
    let offer = Offer::text("text/plain;charset=utf-8", "pasted.txt");
    source.set_selection(Selection::Clipboard, Via::DataControl, &[offer]);
    let copy = json!({"clipboard": format!("copy\nfile://{}/notes.txt", folder.display()), "mime": "x-special/gnome-copied-files"}).to_string();
    let cut = json!({"clipboard_set": {"offers": [{"mime": "x-special/gnome-copied-files", "text": format!("cut\nfile://{}/beta/inside.txt", folder.display())}]}}).to_string();
    for step in [
        r#"{"key":"ctrl+a"}"#,
        r#"{"key":"ctrl+v"}"#,
        r#"{"wait":{"field":{"text":"pasted.txt"}}}"#,
        r#"{"key":"Escape"}"#,
        r#"{"key":"ctrl+c"}"#,
        &copy,
        &cut,
        r#"{"expect":{"present":{"role":"status bar","name":"Files on clipboard"}}}"#,
        r#"{"key":"ctrl+v"}"#,
        r#"{"wait":{"entry":"inside.txt"}}"#,
    ] {
        passes(&app, step);
    }
    assert!(!folder.join("beta/inside.txt").exists());

    let el = passes(&app, r#"{"query":"elements"}"#);
    assert!(!el["result"]["elements"].as_array().expect("el").is_empty());
    assert!(el["result"]["viewport"].is_array());
    let shot = s.runtime_dir().join("shots/session.png");
    let snapped = passes(&app, &json!({"snap": shot}).to_string());
    let w = snapped["result"]["width"].as_u64().expect("w");
    let h = snapped["result"]["height"].as_u64().expect("h");
    let b = std::fs::read(&shot).expect("png");
    assert!(
        w > 0 && h > 0 && b.len() >= 24 && &b[..8] == b"\x89PNG\r\n\x1a\n" && &b[12..16] == b"IHDR"
    );
    let dim = |s: &[u8]| u64::from(u32::from_be_bytes(s.try_into().expect("4b")));
    assert_eq!((dim(&b[16..20]), dim(&b[20..24])), (w, h));
    let bad_snap =
        json!({"snap": {"path": s.runtime_dir().join("bad.png"), "scale": 3.0}}).to_string();
    for bad in [bad_snap.as_str(), r#"{"step_ms":16}"#] {
        assert_eq!(send_raw(&app, bad)["ok"], false, "{bad}");
    }

    ask_to_copy(&app);
    let chooser = s.wait_window_where("chooser", |w| {
        w.pid == pid && w.title == "Copy to" && w.focused
    });
    assert_eq!(
        chooser.app_id.as_deref(),
        Some("io.github.lgse.Strata.FileChooser")
    );
    // Keep the floating chooser out of the left file pane so pointer clicks hit the browser.
    if chooser.floating {
        s.sway_command(&format!(
            "[con_id={}] resize set width 640 px height 460 px, move position 640 340",
            chooser.id
        ));
    }
    s.focus(&browser);
    ask_to_copy(&app);
    let deadline = std::time::Instant::now() + crate::support::timeout();
    loop {
        let tree = s.tree();
        let nodes = tree_nodes(&tree);
        if nodes.iter().any(|n| {
            n["id"].as_i64() == Some(chooser.id) && (n["focused"] == true || n["urgent"] == true)
        }) {
            let count = nodes
                .iter()
                .filter(|n| n["pid"].as_u64() == Some(u64::from(pid)) && n["name"] == "Copy to")
                .count();
            assert_eq!(count, 1);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "chooser not focused/urgent"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    s.sway_command(&format!("[con_id={}] kill", browser.id));
    assert!(app.wait_exit().success());
}
