// SPDX-License-Identifier: MIT

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use strata_platform::transfer::mime;
use strata_test_peer::protocol::{Action, Event, Offer, Payload, Selection, Via};

use crate::support::{Display, Peer, Session, example};
use crate::{
    CLIP, DC, DD, JsonApp, PNG, PRIM, UTF8, X11, fnv, focus_peer, mimes_owned, threads_named,
    wait_layout, wait_targets, wait_until,
};

const TEXT: &str = "héllo from P0 ✓";
const BAD: &[&str] = &[
    "exit-error",
    "\"failed\"",
    "drag-error",
    "drop-error",
    "command-error",
];

fn three() -> Vec<Offer> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let uris = [
        mime::file_uri(Path::new(OsStr::from_bytes(b"/tmp/p0 \xff\xfe 100%.txt"))),
        mime::file_uri(Path::new("/tmp/café#2")),
    ];
    let list = String::from_utf8(mime::encode_uri_list(&uris)).unwrap();
    vec![
        Offer::text(mime::URI_LIST, &list),
        Offer::text(UTF8, TEXT),
        Offer {
            mime: PNG.into(),
            data: Payload::Pattern {
                len: 4 << 20,
                seed: 23,
            },
        },
    ]
}

fn via_name(v: Via) -> &'static str {
    match v {
        DD => "data-device",
        DC => "data-control",
        X11 => "x11",
    }
}

fn probe(s: &Session, disp: Display, args: &[&str]) -> JsonApp {
    JsonApp::start(s, "transfer-probe", "p0 probe", disp, args, &[])
}

fn own(p: &JsonApp, via: Via, sel: Selection, offers: &[Offer]) -> u64 {
    let at = p.send(json!({"cmd": "own", "via": via, "selection": sel, "offers": offers}));
    let v = p.wait(at, |v| v["ev"] == "owned" || v["ev"] == "own-error");
    assert_eq!(v["ev"], "owned", "{v}");
    v["source"].as_u64().unwrap()
}

fn owns(p: &JsonApp, src: u64) -> Option<bool> {
    p.ev(p.send(json!({"cmd": "owns", "source": src})), "owns")["owns"].as_bool()
}

fn read(p: &JsonApp, via: Via, sel: Selection, mime: &str) -> Value {
    let at = p.send(json!({"cmd": "read", "via": via, "selection": sel, "mime": mime}));
    let v = p.wait(at, |v| {
        (v["ev"] == "read" || v["ev"] == "read-error") && v["mime"] == mime
    });
    assert_eq!(v["ev"], "read", "{v}");
    v
}

fn rt_text(p: &JsonApp, peer: &Peer, ov: Via, pv: Via, sel: Selection, txt: &str) -> u64 {
    let src = own(p, ov, sel, &[Offer::text(UTF8, txt)]);
    wait_targets(peer, sel, pv, Some(&[UTF8.into()]));
    assert_eq!(peer.read(sel, pv, UTF8).text.as_deref(), Some(txt));
    src
}

fn wait_sel(p: &JsonApp, at: usize, via: Via, want: &[String]) {
    let vn = via_name(via);
    p.wait(at, |v| {
        v["ev"] == "selection"
            && v["via"] == vn
            && want.iter().all(|w| v["mimes"].to_string().contains(w))
    });
}

fn start_drag(s: &Session, p: &JsonApp, acts: &[Action]) -> (Peer, usize) {
    let a = s.peer(Display::Wayland);
    a.map("p0 src");
    let ws = s.wait_windows(&[a.pid(), p.proc.pid()]);
    a.sync();
    s.point_at(&a, ws[0].at(0.5, 0.5));
    s.input().button(true);
    a.wait_event("p", |e| matches!(e, Event::PointerButton { pressed: true }));
    let at = p.proc.line_count();
    a.drag_start(&three(), acts);
    s.input().path(ws[1].at(0.5, 0.5));
    (a, at)
}

fn has_field(n: &Value, k: &str, want: &Value) -> bool {
    match n {
        Value::Object(m) => m.get(k) == Some(want) || m.values().any(|v| has_field(v, k, want)),
        Value::Array(a) => a.iter().any(|v| has_field(v, k, want)),
        _ => false,
    }
}

fn verify_dead(p: &JsonApp, via: Via, cmd: &str, broke: &str, src: u64) -> usize {
    let at = p.send(json!({"cmd": cmd}));
    assert_eq!(p.ev(at, broke)["ok"], true);
    p.ev(at, "failed");
    assert_eq!(owns(p, src), Some(false));
    let o = [Offer::text(UTF8, TEXT)];
    let at2 = p.send(json!({"cmd": "own", "via": via, "selection": CLIP, "offers": o}));
    assert_eq!(
        p.wait(at2, |v| v["ev"] == "owned" || v["ev"] == "own-error")["ev"],
        "own-error"
    );
    at
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn wayland_data_control_data_device_and_fallbacks() {
    let s = Session::start();
    let wl = s.peer(Display::Wayland);
    for fam in ["ext", "wlr"] {
        let p = probe(
            &s,
            Display::Wayland,
            &["--own-data-control", "--data-control", fam],
        );
        assert!(p.att["own"] == true && p.att["data_control"] == fam);
        rt_text(&p, &wl, DC, DC, CLIP, fam);
    }

    // Shared data-control (0 reader threads, lazy writers, 4 MiB), primary, loss, DD serials, ws9.
    let p = probe(&s, Display::Wayland, &[]);
    assert!(p.att["shared"] == true && p.att["own"] == false);
    assert_eq!(threads_named(p.proc.pid(), "transfer-wl"), 0);
    let os = three();
    own(&p, DC, CLIP, &os);
    wait_targets(&wl, CLIP, DC, Some(&mimes_owned(&os)));
    assert!(os.iter().all(|o| p.runs(&o.mime) == 0));
    for _ in 0..2 {
        assert_eq!(wl.read(CLIP, DC, &os[0].mime).fnv1a64, fnv(&os[0]));
    }
    assert_eq!(wl.read(CLIP, DC, UTF8).text.as_deref(), Some(TEXT));
    p.assert_runs(&os[0].mime, 1);
    p.assert_runs(UTF8, 1);
    assert_eq!(p.runs(PNG), 0);
    let g = wl.read(CLIP, DC, PNG);
    assert_eq!((g.len, g.fnv1a64), (4 << 20, fnv(&os[2])));
    p.assert_runs(PNG, 1);
    rt_text(&p, &wl, DC, DC, PRIM, "prim");

    let at = p.proc.line_count();
    let src = rt_text(&p, &wl, DC, DC, CLIP, TEXT);
    wl.set_selection(CLIP, DC, &os);
    p.wait(at, |v| v["ev"] == "cancelled" && v["source"] == src);
    wait_sel(&p, at, DC, &mimes_owned(&os));
    for o in &os {
        assert_eq!(read(&p, DC, CLIP, &o.mime)["fnv1a64"], fnv(o));
    }

    let at = p.proc.line_count();
    s.input().click_at(p.win.at(0.5, 0.5));
    p.ev(at, "press");
    let at = p.proc.line_count();
    rt_text(&p, &wl, DD, DC, CLIP, "dd");
    wait_sel(&p, at, DD, &[]);

    wl.set_selection(CLIP, DC, &[Offer::text(UTF8, "theirs")]);
    wait_sel(&p, at, DD, &[UTF8.into()]);
    let at = p.proc.line_count();
    let drop_id = own(&p, DD, CLIP, &[Offer::text(UTF8, TEXT)]);
    p.wait(at, |v| v["ev"] == "cancelled" && v["source"] == drop_id);
    assert_eq!(owns(&p, drop_id), Some(false));
    assert_eq!(wl.read(CLIP, DC, UTF8).text.as_deref(), Some("theirs"));

    let at = p.proc.line_count();
    s.input().click_at(p.win.at(0.5, 0.5));
    p.ev(at, "press");
    let at = p.proc.line_count();
    let held = rt_text(&p, &wl, DD, DC, CLIP, TEXT);
    wait_sel(&p, at, DD, &[]);
    assert_eq!(owns(&p, held), Some(true));
    assert!(
        !p.proc.lines()[at..]
            .iter()
            .any(|l| l.contains("\"cancelled\""))
    );

    wl.map("p0 peer");
    let ws = s.wait_windows(&[p.proc.pid(), wl.pid()]);
    focus_peer(&s, &wl, &ws[1]);
    wl.set_selection(CLIP, DD, &[Offer::text(UTF8, "dd-peer")]);
    let at = p.proc.line_count();
    s.focus(&ws[0]);
    wait_sel(&p, at, DD, &[UTF8.into()]);
    assert_eq!(read(&p, DD, CLIP, UTF8)["text"], "dd-peer");

    s.sway_command(&format!(
        "[con_id={}] move container to workspace 9",
        p.win.id
    ));
    s.wait_window_where("ws9", |w| w.pid == p.proc.pid() && !w.focused);
    let at = p.proc.line_count();
    wl.set_selection(CLIP, DC, &[Offer::text(UTF8, TEXT)]);
    wait_sel(&p, at, DC, &[UTF8.into()]);
    assert_eq!(read(&p, DC, CLIP, UTF8)["text"], TEXT);
    p.quit("quit", BAD);

    // Fallbacks: no shared display -> own DC; no DC -> Xwayland X11; unreachable DISPLAY -> err.
    let p = probe(&s, Display::Wayland, &["--as-if-no-shared-display"]);
    assert!(p.att["shared"] == false && p.att["own"] == true);
    let at = p.send(json!({"cmd": "own", "via": DD, "selection": CLIP, "offers": os}));
    assert!(
        p.ev(at, "own-error")["error"]
            .as_str()
            .unwrap()
            .contains("data device")
    );
    rt_text(&p, &wl, DC, DC, CLIP, "own-fb");
    p.quit("quit", BAD);

    let args = [
        "--as-if-no-shared-display",
        "--as-if-no-data-control",
        "--x11-fallback",
    ];
    let mut p = JsonApp::start(
        &s,
        "transfer-probe",
        "p0",
        Display::Wayland,
        &args,
        &[Display::X11],
    );
    assert!(p.att["backend"] == "wayland" && p.att["x11"] == true);
    let (xp, xw) = p.peer_beside(&s, Display::X11);
    focus_peer(&s, &xp, &xw);
    rt_text(&p, &xp, X11, X11, CLIP, "x11-fb");
    wait_targets(&wl, CLIP, DC, Some(&[UTF8.into()]));
    assert_eq!(wl.read(CLIP, DC, UTF8).text.as_deref(), Some("x11-fb"));
    let at = p.proc.line_count();
    wl.set_selection(CLIP, DC, &[Offer::text(UTF8, "wl")]);
    wait_sel(&p, at, X11, &[]);
    assert_eq!(read(&p, X11, CLIP, "UTF8_STRING")["text"], "wl");
    p.quit("quit", BAD);

    let mut cmd = s.command(example("transfer-probe"), Display::Wayland);
    cmd.env("DISPLAY", ":250")
        .args(["--title", "p0"])
        .args(args);
    let sp = s.spawn("unsup", cmd);
    let v = sp.wait_json("att", |v| {
        v["ev"] == "attached" || v["ev"] == "attach-error"
    });
    assert_eq!(v["ev"], "attach-error");
    assert!(
        v["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("unsupported"))
    );
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn wayland_drags_dead_conn_lifecycle_and_x11_transfer() {
    let s = Session::start();

    let p = probe(&s, Display::Wayland, &["--answer-ask-with-move"]);
    let (a, at) = start_drag(&s, &p, &[Action::Copy, Action::Ask]);
    p.ev(at, "drag-enter");
    a.wait_event("a", |e| {
        matches!(
            e,
            Event::DragAction {
                action: Some(Action::Ask)
            }
        )
    });
    s.input().button(false);
    p.ev(at, "drop");
    assert_eq!(p.ev(at, "ask-answered")["ok"], false);
    let r = p.wait(at, |v| {
        v["ev"] == "drop-error" || v["ev"] == "drop-finished"
    });
    assert_eq!(r["ev"], "drop-error");
    assert!(r["error"].as_str().is_some_and(|e| e.contains("still ask")));
    p.quit("quit", &["exit-error", "\"failed\""]);

    let p = probe(&s, Display::Wayland, &["--clear-actions-after-drop"]);
    let (a, at) = start_drag(&s, &p, &[Action::Copy, Action::Move]);
    p.ev(at, "drag-enter");
    a.wait_event("c", |e| {
        matches!(
            e,
            Event::DragAction {
                action: Some(Action::Copy)
            }
        )
    });
    s.input().button(false);
    assert_eq!(p.ev(at, "actions-cleared")["ok"], false);
    p.ev(at, "drop-finished");
    a.wait_event("f", |e| {
        matches!(
            e,
            Event::DragFinished {
                action: Some(Action::Copy)
            }
        )
    });
    p.quit("quit", BAD);

    // Dead own-connection reports Failed once, exits reader thread, idles CPU.
    let p = probe(&s, Display::Wayland, &["--own-data-control"]);
    let pid = p.proc.pid();
    assert_eq!(threads_named(pid, "transfer-wl-own"), 1);
    let src = own(&p, DC, CLIP, &[Offer::text(UTF8, TEXT)]);
    assert_eq!(owns(&p, src), Some(true));
    let ticks = || {
        let st = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let f: Vec<&str> = st.rsplit_once(')').unwrap().1.split_whitespace().collect();
        f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
    };
    // Rune can still be compiling pipelines after the probe's first frame. Establish
    // idle CPU before disconnecting, so a spinning reader cannot extend the wait.
    wait_until("idle transfer probe before disconnect", || {
        let before = ticks();
        std::thread::sleep(Duration::from_millis(500));
        ticks() - before < 5
    });
    let at = verify_dead(&p, DC, "break-own", "broke-own", src);
    std::thread::sleep(Duration::from_millis(300));
    let t0 = ticks();
    std::thread::sleep(Duration::from_secs(1));
    let fails = p.proc.lines()[at..]
        .iter()
        .filter(|l| l.contains("\"failed\""))
        .count();
    assert!(ticks() - t0 < 50 && fails == 1 && threads_named(pid, "transfer-wl-own") == 0);
    p.quit("quit", &["exit-error"]);

    // Hide/show reuses binding + drag works; off-UI shutdown refused; WM close runs on_close.
    let mut p = probe(&s, Display::Wayland, &[]);
    let pid = p.proc.pid();
    for _ in 0..2 {
        p.send(json!({"cmd": "hide"}));
        wait_until("hidden", || !has_field(&s.tree(), "pid", &json!(pid)));
        let at = p.send(json!({"cmd": "show"}));
        assert_eq!(p.ev(at, "attached")["fresh"], false);
        p.win = s.wait_window(pid);
    }
    wait_layout(&p.proc, &p.win);
    let os = three();
    let (a, at) = start_drag(&s, &p, &[Action::Copy, Action::Move]);
    assert_eq!(p.ev(at, "drag-enter")["mimes"], json!(mimes_owned(&os)));
    p.wait(at, |v| {
        v["ev"] == "drag-actions" && v["source"] == "[Copy, Move]"
    });
    p.ev(at, "drag-motion");
    a.wait_event("c", |e| {
        matches!(
            e,
            Event::DragAction {
                action: Some(Action::Copy)
            }
        )
    });
    s.input().button(false);
    p.ev(at, "drop");
    for o in &os {
        assert_eq!(
            p.wait(at, |v| v["ev"] == "dropped" && v["mime"] == o.mime.as_str())["fnv1a64"],
            fnv(o)
        );
    }
    p.ev(at, "drop-finished");
    a.wait_event("f", |e| {
        matches!(
            e,
            Event::DragFinished {
                action: Some(Action::Copy)
            }
        )
    });
    let ew = p.ev(
        p.send(json!({"cmd": "shutdown-elsewhere"})),
        "shutdown-elsewhere",
    );
    assert!(ew["refused"] == true && ew["still_bound"] == true);
    assert_eq!(p.quit("quit", BAD)["bound"], true);

    let mut p = probe(&s, Display::Wayland, &[]);
    let at = p.proc.line_count();
    s.sway_command(&format!("[con_id={}] kill", p.win.id));
    assert_eq!(p.ev(at, "shutdown")["why"], "close");
    assert!(p.proc.wait_exit().success());

    // Host outlives window close/reopen without extra reader threads.
    let mut cmd = s.command(example("transfer-probe"), Display::Wayland);
    cmd.args(["--title", "p0 host", "--host"]);
    let mut app = s.spawn("host", cmd);
    app.wait_json("frame", |v| v["ev"] == "frame");
    let wl = s.peer(Display::Wayland);
    let open_w = |k: &str| {
        let at = app.line_count();
        app.send_line(&json!({"cmd": "open-window", "key": k}).to_string());
        app.wait_json_from(at, k, |v| v["ev"] == "attached" && v["key"] == k)
            .1
    };
    let sel_w = |n: &str| {
        let (m, at) = (format!("text/x-p0-{n}"), app.line_count());
        wl.set_selection(CLIP, DC, &[Offer::text(&m, n)]);
        app.wait_json_from(at, n, |v| {
            v["ev"] == "selection" && v["mimes"].to_string().contains(&m)
        });
    };
    let w1 = open_w("w1");
    assert!(
        w1["fresh"] == true && w1["shared"] == true && threads_named(app.pid(), "transfer-wl") == 0
    );
    sel_w("one");
    let at = app.line_count();
    app.send_line(r#"{"cmd":"close-window","key":"w1"}"#);
    app.wait_json_from(at, "c", |v| v["ev"] == "window-closed");
    wait_until("gone", || !has_field(&s.tree(), "name", &json!("p0 w1")));
    sel_w("two");
    assert_eq!(open_w("w2")["fresh"], false);
    sel_w("three");
    let at = app.line_count();
    app.send_line(r#"{"cmd":"quit"}"#);
    app.wait_json_from(at, "s", |v| v["ev"] == "shutdown");
    assert!(app.wait_exit().success());

    // X11 transfer: clipboard + primary + loss + break-x11 + shutdown.
    let p = probe(&s, Display::X11, &[]);
    assert_eq!(p.att["backend"], "x11");
    let xp = s.peer(Display::X11);
    rt_text(&p, &xp, X11, X11, PRIM, "prim");
    let at = p.proc.line_count();
    let src = rt_text(&p, &xp, X11, X11, CLIP, TEXT);
    xp.set_selection(CLIP, X11, &[Offer::text(UTF8, "x11-peer")]);
    p.wait(at, |v| v["ev"] == "cancelled" && v["source"] == src);
    wait_sel(&p, at, X11, &[UTF8.into()]);
    assert_eq!(read(&p, X11, CLIP, UTF8)["text"], "x11-peer");
    let src = own(&p, X11, CLIP, &[Offer::text(UTF8, TEXT)]);
    wait_until("held", || owns(&p, src) == Some(true));
    verify_dead(&p, X11, "break-x11", "broke-x11", src);
    assert_eq!(
        p.proc
            .lines()
            .iter()
            .filter(|l| l.contains("\"failed\""))
            .count(),
        1
    );
    assert_eq!(p.quit("quit", &["exit-error"])["bound"], true);
}
