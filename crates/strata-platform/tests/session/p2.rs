// SPDX-License-Identifier: MIT

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use strata_platform::transfer::mime;
use strata_test_peer::protocol::{Command, Event, Offer, Payload, Selection, Via};

use crate::support::{Display, Session, example, timeout};
use crate::{
    CLIP, DC, DD, JsonApp, PNG, PRIM, UTF8, X11, fnv, focus_peer, mimes_owned, threads_named,
    wait_targets, wait_until,
};

const GNOME: &str = mime::GNOME_COPIED_FILES;
const URIS: &str = mime::URI_LIST;
const KDE: &str = mime::KDE_CUT_SELECTION;
const BAD: &[&str] = &["exit-error", "copy-error", "attach-error", "bad-command"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum B {
    W,
    D,
    X,
}

impl B {
    fn disp(self) -> Display {
        if self == B::X {
            Display::X11
        } else {
            Display::Wayland
        }
    }
    fn via(self) -> Via {
        if self == B::X { X11 } else { DC }
    }
    fn route(self) -> &'static str {
        match self {
            B::W => "DataControl",
            B::D => "DataDevice",
            B::X => "X11",
        }
    }
}

fn five(png_len: u64) -> Vec<Offer> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    let uris = [
        mime::file_uri(Path::new(OsStr::from_bytes(b"/tmp/p2 \xff 100%.txt"))),
        mime::file_uri(Path::new("/tmp/café#2")),
    ];
    let s = |b: Vec<u8>| String::from_utf8(b).unwrap();
    vec![
        Offer::text(GNOME, &s(mime::encode_gnome_copied_files(true, &uris))),
        Offer::text(URIS, &s(mime::encode_uri_list(&uris))),
        Offer::text(KDE, "1"),
        Offer::text(UTF8, "héllo from P2 ✓"),
        Offer {
            mime: PNG.into(),
            data: Payload::Pattern {
                len: png_len,
                seed: 29,
            },
        },
    ]
}

fn demo(s: &Session, b: B) -> JsonApp {
    let args: &[&str] = if b == B::D {
        &["--as-if-no-data-control"]
    } else {
        &[]
    };
    let d = JsonApp::start(s, "clipboard", "p2 clipboard", b.disp(), args, &[]);
    assert_eq!(d.att["route"], b.route(), "{}", d.att);
    d
}

fn click(d: &JsonApp, s: &Session) {
    let at = d.proc.line_count();
    s.input().click_at(d.win.at(0.5, 0.5));
    d.ev(at, "press");
}

fn copy(d: &JsonApp, cmd: Value) -> u64 {
    let at = d.send(cmd);
    let v = d.wait(at, |v| v["ev"] == "copied" || v["ev"] == "copy-error");
    assert_eq!(v["ev"], "copied", "{v}");
    v["copy"].as_u64().unwrap()
}

fn copy_o(d: &JsonApp, sel: Selection, offers: &[Offer]) -> u64 {
    copy(
        d,
        json!({"cmd": "copy", "selection": sel, "offers": offers}),
    )
}

fn copy_txt(d: &JsonApp, sel: Selection, txt: &str) -> u64 {
    copy_o(d, sel, &[Offer::text(UTF8, txt)])
}

fn chg(d: &JsonApp, at: usize, kind: &str, c: Option<u64>) -> Value {
    d.wait(at, |v| {
        v["ev"] == "change" && v["kind"] == kind && c.is_none_or(|id| v["copy"] == id)
    })
}

fn read(d: &JsonApp, sel: Selection, mimes: &[&str], max: Option<u64>) -> Value {
    let at = d.send(json!({"cmd": "read", "selection": sel, "mimes": mimes, "max_bytes": max}));
    d.wait(at, |v| v["ev"] == "read" || v["ev"] == "read-error")
}

fn read_files(d: &JsonApp, sel: Selection) -> Value {
    let at = d.send(json!({"cmd": "read-files", "selection": sel}));
    d.wait(at, |v| v["ev"] == "files" || v["ev"] == "read-error")
}

fn state(d: &JsonApp, c: u64) -> String {
    let v = d.ev(d.send(json!({"cmd": "state", "copy": c})), "state");
    v["state"].as_str().unwrap_or_default().into()
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn clipboard_lifecycle_across_backends() {
    for b in [B::W, B::D, B::X] {
        let s = Session::start();
        let mut d = demo(&s, b);
        let (peer, pw) = d.peer_beside(&s, b.disp());
        let via = b.via();
        if b == B::D {
            click(&d, &s);
        }

        // 1. Copy 5 types (incl. 4 MiB INCR/pipe), lazy writers run once.
        let os = five(4 << 20);
        let at = d.proc.line_count();
        let c = copy_o(&d, CLIP, &os);
        wait_targets(&peer, CLIP, via, Some(&mimes_owned(&os)));
        chg(&d, at, "holding", Some(c));
        assert!(os.iter().all(|o| d.runs(&o.mime) == 0));
        for o in os.iter().chain(&os[..1]) {
            assert_eq!(peer.read(CLIP, via, &o.mime).fnv1a64, fnv(o));
        }
        for o in &os {
            d.assert_runs(&o.mime, 1);
        }
        assert_eq!(state(&d, c), "Some(Holding)");

        // 2. Peer offers 5 types; app reads each, decodes files, checks priority.
        let at = d.proc.line_count();
        peer.set_selection(CLIP, via, &os);
        let h = d.wait(at, |v| {
            v["kind"] == "offered" && v["mimes"].as_array().is_some_and(|m| m.len() == 5)
        });
        assert_eq!(h["mimes"], json!(mimes_owned(&os)));
        for o in &os {
            let g = read(&d, CLIP, &[&o.mime], None);
            assert!(g["ev"] == "read" && g["fnv1a64"] == fnv(o));
        }
        let f = read_files(&d, CLIP);
        assert!(f["ev"] == "files" && f["cut"] == true);
        assert_eq!(f["uris"].as_array().map(Vec::len), Some(2));
        let p = read(&d, CLIP, &["text/x-none", UTF8, PNG], None);
        assert!(p["mime"] == UTF8 && p["text"] == "héllo from P2 ✓");

        // 3. Clear held copy; ownership loss (incl. DataDevice focus gate) + clearing lost copy.
        if b == B::D {
            click(&d, &s);
        }
        let at = d.proc.line_count();
        let c1 = copy_txt(&d, CLIP, "ours");
        chg(&d, at, "holding", Some(c1));
        wait_targets(&peer, CLIP, via, Some(&[UTF8.into()]));
        let at = d.send(json!({"cmd": "clear", "copy": c1}));
        assert_eq!(d.ev(at, "cleared")["ok"], true);
        assert_eq!(chg(&d, at, "lost", Some(c1))["why"], "cleared");
        wait_targets(&peer, CLIP, via, None);

        let at = d.proc.line_count();
        let c2 = copy_txt(&d, CLIP, "ours-2");
        chg(&d, at, "holding", Some(c2));
        focus_peer(&s, &peer, &pw);
        let at = d.proc.line_count();
        peer.set_selection(
            CLIP,
            if b == B::D { DD } else { via },
            &[Offer::text(UTF8, "theirs")],
        );
        assert_eq!(chg(&d, at, "lost", Some(c2))["why"], "taken");
        assert_eq!(state(&d, c2), "Some(Lost(Taken))");
        if b == B::D {
            assert!(
                !d.proc.lines()[at..]
                    .iter()
                    .any(|l| l.contains("\"offered\""))
            );
            let at = d.proc.line_count();
            s.focus(&d.win);
            chg(&d, at, "offered", None);
        } else {
            chg(&d, at, "offered", None);
        }
        assert_eq!(read(&d, CLIP, &[UTF8], None)["text"], "theirs");
        let at = d.send(json!({"cmd": "clear", "copy": c2}));
        assert_eq!(d.ev(at, "cleared")["ok"], false);
        assert_eq!(peer.read(CLIP, via, UTF8).text.as_deref(), Some("theirs"));

        // 4. DataControl & X11: limits, copy-then-read, Rune Tx::copy, Primary.
        if b != B::D {
            let big = Offer {
                mime: PNG.into(),
                data: Payload::Pattern {
                    len: 2 << 20,
                    seed: 41,
                },
            };
            let at = d.proc.line_count();
            peer.set_selection(CLIP, via, &[big, Offer::text(UTF8, "t")]);
            chg(&d, at, "offered", None);
            assert_eq!(read(&d, CLIP, &[PNG], Some(1 << 20))["error"], "TooLarge");
            assert_eq!(
                read(&d, CLIP, &["text/x-none"], None)["error"],
                "NothingOffered"
            );
            let j = json!({"cmd": "copy-then-read", "selection": CLIP, "offers": [Offer::text(UTF8, "imm")], "mimes": [UTF8]});
            let at = d.send(j);
            let c = d.ev(at, "copied")["copy"].as_u64().unwrap();
            assert_eq!(
                d.wait(at, |v| v["ev"] == "read" || v["ev"] == "read-error")["text"],
                "imm"
            );
            chg(&d, at, "holding", Some(c));
            assert_eq!(
                d.ev(
                    d.send(json!({"cmd": "offered", "selection": CLIP})),
                    "offered"
                )["ours"],
                c
            );

            let at = d.send(json!({"cmd": "rune-copy", "text": "from Rune"}));
            assert_eq!(chg(&d, at, "lost", Some(c))["why"], "taken");
            chg(&d, at, "offered", None);
            let tm = if b == B::X { "UTF8_STRING" } else { UTF8 };
            wait_targets(&peer, CLIP, via, Some(&[tm.into()]));
            assert_eq!(peer.read(CLIP, via, tm).text.as_deref(), Some("from Rune"));
            assert_eq!(read(&d, CLIP, &[tm], None)["text"], "from Rune");

            let at = d.proc.line_count();
            let p = copy_txt(&d, PRIM, "prim");
            assert_eq!(chg(&d, at, "holding", Some(p))["selection"], "primary");
            wait_targets(&peer, PRIM, via, Some(&[UTF8.into()]));
            assert_eq!(peer.read(PRIM, via, UTF8).text.as_deref(), Some("prim"));
            let at = d.proc.line_count();
            peer.set_selection(PRIM, via, &[Offer::text(UTF8, "p2")]);
            chg(&d, at, "lost", Some(p));
            chg(&d, at, "offered", None);
            assert_eq!(read(&d, PRIM, &[UTF8], None)["text"], "p2");
        }

        // 5. Quit mid-read tears down cleanly.
        let at = d.proc.line_count();
        let huge = Offer {
            mime: PNG.into(),
            data: Payload::Pattern {
                len: 8 << 20,
                seed: 43,
            },
        };
        peer.set_selection(CLIP, via, &[huge]);
        chg(&d, at, "offered", None);
        d.send(json!({"cmd": "read", "selection": CLIP, "mimes": [PNG]}));
        assert_eq!(d.quit("quit", BAD)["bound"], true);
    }
}

/// `--as-if-no-data-control` keeps the shim's own device, so only a client that really has no
/// data control, as on GNOME, copies through Rune's.
#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn clearing_a_copy_made_through_rune_withdraws_only_that_copy() {
    let s = Session::start();
    let peer = s.peer(Display::Wayland);
    let socket = s.runtime_dir().join("sandboxed.sock");
    peer.sandbox(&socket);
    let mut cmd = s.command(example("clipboard"), Display::Wayland);
    cmd.env("WAYLAND_DISPLAY", &socket)
        .args(["--title", "p2 sandboxed"]);
    let d = JsonApp::spawn(&s, "clipboard", cmd);
    assert_eq!(d.att["route"], "DataDevice", "{}", d.att);

    click(&d, &s);
    let at = d.proc.line_count();
    let c = copy_txt(&d, CLIP, "ours");
    chg(&d, at, "holding", Some(c));
    wait_targets(&peer, CLIP, DC, Some(&[UTF8.into()]));
    let at = d.send(json!({"cmd": "clear", "copy": c}));
    assert_eq!(d.ev(at, "cleared")["ok"], true);
    assert_eq!(chg(&d, at, "lost", Some(c))["why"], "cleared");
    wait_targets(&peer, CLIP, DC, None);

    // Another app copies while the clear is on its way.
    click(&d, &s);
    let at = d.proc.line_count();
    let c = copy_txt(&d, CLIP, "ours-2");
    chg(&d, at, "holding", Some(c));
    let at = d.send(json!({"cmd": "clear-later", "copy": c, "ms": 1200}));
    peer.set_selection(CLIP, DC, &[Offer::text(UTF8, "theirs")]);
    assert_eq!(d.ev(at, "cleared")["ok"], true);
    chg(&d, at, "offered", None);
    assert_eq!(peer.read(CLIP, DC, UTF8).text.as_deref(), Some("theirs"));
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn wayland_edge_cases_xwayland_and_window_detach() {
    let s = Session::start();
    // 1. DataDevice: no primary, stale serial refused, ctrl+c holds, unfocused copy -> Taken.
    let mut d = demo(&s, B::D);
    assert_eq!(d.att["primary"], false);
    let (wl, pw) = d.peer_beside(&s, Display::Wayland);
    click(&d, &s);
    let at = d.send(json!({"cmd": "copy", "selection": PRIM, "offers": [Offer::text(UTF8, "x")]}));
    let v = d.wait(at, |v| v["ev"] == "copied" || v["ev"] == "copy-error");
    assert_eq!(v["ev"], "copy-error");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("refused")));

    let at = d.proc.line_count();
    wl.set_selection(CLIP, DC, &[Offer::text(UTF8, "newer")]);
    chg(&d, at, "offered", None);
    let at = d.proc.line_count();
    let stale = copy_txt(&d, CLIP, "stale");
    assert_eq!(chg(&d, at, "lost", Some(stale))["why"], "refused");
    assert_eq!(state(&d, stale), "Some(Lost(Refused))");

    d.ev(
        d.send(json!({"cmd": "arm", "offers": [Offer::text(UTF8, "ctrl+c")]})),
        "armed",
    );
    let at = d.proc.line_count();
    s.input().key("ctrl+c");
    let c = d.ev(at, "copied")["copy"].as_u64().unwrap();
    chg(&d, at, "holding", Some(c));
    assert_eq!(wl.read(CLIP, DC, UTF8).text.as_deref(), Some("ctrl+c"));

    focus_peer(&s, &wl, &pw);
    let at = d.proc.line_count();
    let unf = copy_txt(&d, CLIP, "unf");
    wait_targets(&wl, CLIP, DC, Some(&[UTF8.into()]));
    assert_eq!(wl.read(CLIP, DC, UTF8).text.as_deref(), Some("unf"));
    assert_eq!(state(&d, unf), "Some(Pending)");
    wl.set_selection(CLIP, DD, &[Offer::text(UTF8, "theirs")]);
    assert_eq!(chg(&d, at, "lost", Some(unf))["why"], "taken");

    // 2. DataControl: racing clear + large URI-list read.
    let d = demo(&s, B::W);
    let at = d.proc.line_count();
    let c = copy_txt(&d, CLIP, "ours");
    chg(&d, at, "holding", Some(c));
    let at = d.send(json!({"cmd": "clear-later", "copy": c, "ms": 1200}));
    wl.set_selection(CLIP, DC, &[Offer::text(UTF8, "theirs")]);
    assert_eq!(d.ev(at, "cleared")["ok"], true);
    wl.sync();
    assert_eq!(wl.read(CLIP, DC, UTF8).text.as_deref(), Some("theirs"));

    let at = d.proc.line_count();
    for i in 1..=5 {
        wl.set_selection(CLIP, DC, &[Offer::text(UTF8, &format!("burst-{i}"))]);
    }
    let big = format!(
        "{}file:///tmp/last\r\n",
        "file:///tmp/item\r\n".repeat(4500)
    );
    wl.set_selection(CLIP, DC, &[Offer::text(URIS, &big)]);
    d.wait(at, |v| {
        v["kind"] == "offered" && v["mimes"].to_string().contains(URIS)
    });
    assert_eq!(read(&d, CLIP, &[URIS], Some(64 << 10))["error"], "TooLarge");
    assert_eq!(read(&d, CLIP, &[URIS], None)["len"], big.len() as u64);
    d.quit("quit", BAD);

    // 3. Xwayland fallback bridges files and text across X11 & Wayland peers.
    let args = ["--as-if-no-shared-display", "--as-if-no-data-control"];
    let mut d = JsonApp::start(
        &s,
        "clipboard",
        "p2",
        Display::Wayland,
        &args,
        &[Display::X11],
    );
    assert!(d.att["route"] == "X11" && d.att["xwayland"] == true);
    let (xp, xw) = d.peer_beside(&s, Display::X11);
    focus_peer(&s, &xp, &xw);
    let at = d.proc.line_count();
    let j = json!({"cmd": "copy-files", "uris": ["file:///tmp/a", "file:///tmp/b"], "cut": true, "text": "/tmp/a\n/tmp/b"});
    let c = copy(&d, j);
    chg(&d, at, "holding", Some(c));
    let want: Vec<_> = [GNOME, URIS, KDE, UTF8].map(str::to_owned).into();
    for (p, v) in [(&xp, X11), (&wl, DC)] {
        wait_targets(p, CLIP, v, Some(&want));
        assert_eq!(
            p.read(CLIP, v, GNOME).text.as_deref(),
            Some("cut\nfile:///tmp/a\nfile:///tmp/b")
        );
        assert_eq!(
            p.read(CLIP, v, URIS).text.as_deref(),
            Some("file:///tmp/a\r\nfile:///tmp/b\r\n")
        );
        assert_eq!(p.read(CLIP, v, KDE).text.as_deref(), Some("1"));
    }
    let at = d.proc.line_count();
    wl.set_selection(
        CLIP,
        DC,
        &[
            Offer::text(GNOME, "copy\nfile:///tmp/c"),
            Offer::text(UTF8, "wl"),
        ],
    );
    chg(&d, at, "lost", Some(c));
    chg(&d, at, "offered", None);
    let f = read_files(&d, CLIP);
    let g = read(&d, CLIP, &[UTF8, "UTF8_STRING"], None);
    assert!(f["uris"] == json!(["file:///tmp/c"]) && f["cut"] == false);
    assert!(g["mime"] == "UTF8_STRING" && g["text"] == "wl");
    d.quit("quit", BAD);

    // 4. Closing second window detaches clipboard & Transfer on Wayland and X11.
    for b in [B::W, B::X] {
        let mut cmd = s.command(example("clipboard"), b.disp());
        cmd.args(["--title", "p2 two", "--two-windows"]);
        let app = s.spawn("clip-two", cmd);
        for k in ["main", "second"] {
            app.wait_json(k, |v| v["ev"] == "attached" && v["window"] == k);
        }
        app.wait_json("frame", |v| v["ev"] == "frame");
        let second =
            s.wait_window_where("2nd", |w| w.pid == app.pid() && w.title == "p2 two second");
        let at = app.line_count();
        app.send_line(r#"{"cmd":"counts"}"#);
        let c = app.wait_json_from(at, "c", |v| v["ev"] == "counts").1;
        assert!(c["clipboard_handles"] == 2 && c["p0_windows"] == 2);
        let at = app.line_count();
        s.sway_command(&format!("[con_id={}] kill", second.id));
        let cl = app
            .wait_json_from(at, "cl", |v| v["ev"] == "closed" && v["window"] == "second")
            .1;
        assert!(cl["detached"] == true && cl["clipboard_handles"] == 1 && cl["p0_windows"] == 1);
        let p = s.peer(b.disp());
        let mk = app.line_count();
        p.set_selection(CLIP, b.via(), &[Offer::text(UTF8, "after")]);
        app.wait_json_from(mk, "o", |v| v["kind"] == "offered" && v["window"] == "main");
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            !app.lines()[mk..]
                .iter()
                .any(|l| l.contains("\"change\"") && l.contains("\"second\""))
        );
        let q = app.line_count();
        app.send_line(r#"{"cmd":"quit"}"#);
        app.wait_json_from(q, "sd", |v| v["ev"] == "shutdown");
    }
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn x11_meta_multiple_failure_and_manager_handoff() {
    let s = Session::start();
    let d = demo(&s, B::X);
    let peer = s.peer(Display::X11);

    let mut offers: Vec<_> = [
        "SAVE_TARGETS",
        "DELETE",
        "INSERT_SELECTION",
        "INSERT_PROPERTY",
    ]
    .iter()
    .map(|m| Offer::text(m, ""))
    .collect();
    offers.push(Offer::text(UTF8, "data"));
    let at = d.proc.line_count();
    peer.set_selection(CLIP, X11, &offers);
    assert_eq!(chg(&d, at, "offered", None)["mimes"], json!([UTF8]));

    // An immediate clear can cancel the pending take before X11 grants ownership.
    // Start empty so the previous peer's offer cannot survive that race.
    peer.disown("CLIPBOARD");
    wait_targets(&peer, CLIP, X11, None);
    let j =
        json!({"cmd": "copy-then-clear", "selection": CLIP, "offers": [Offer::text(UTF8, "x")]});
    let at = d.send(j);
    assert_eq!(d.ev(at, "cleared")["ok"], true);
    let c = d.ev(at, "copied")["copy"].as_u64().unwrap();
    assert_eq!(chg(&d, at, "lost", Some(c))["why"], "cleared");
    wait_targets(&peer, CLIP, X11, None);
    assert!(
        !d.proc.lines()[at..]
            .iter()
            .any(|l| l.contains("\"holding\""))
    );

    let at = d.proc.line_count();
    let c = copy_txt(&d, CLIP, "t");
    chg(&d, at, "holding", Some(c));
    assert!(
        peer.read_multiple(CLIP, &[UTF8; 1024])
            .iter()
            .all(Option::is_some)
    );
    let over = peer.try_request(Command::SelectionReadMultiple {
        selection: CLIP,
        mimes: vec![UTF8.into(); 1025],
    });
    assert!(over.err().is_some_and(|e| e.contains("refused")));

    let stuck = "application/x-p2-stuck";
    let at = d.proc.line_count();
    let j = json!({"cmd": "copy", "selection": CLIP, "hang": [stuck], "offers": [Offer::text(stuck, "x"), Offer::text(UTF8, "ok")]});
    let c = copy(&d, j);
    chg(&d, at, "holding", Some(c));
    let mut req = vec![stuck; 50];
    req.push(UTF8);
    let t0 = Instant::now();
    let res = peer.read_multiple(CLIP, &req);
    assert!(res[..50].iter().all(Option::is_none));
    assert_eq!(res[50].as_ref().and_then(|r| r.text.as_deref()), Some("ok"));
    assert!(t0.elapsed() >= Duration::from_secs(4) && d.runs(stuck) == 1);
    assert!(threads_named(d.proc.pid(), "transfer-write") <= 1);

    let at = d.send(json!({"cmd": "break"}));
    assert_eq!(d.ev(at, "broke")["ok"], true);
    assert_eq!(chg(&d, at, "lost", Some(c))["why"], "failed");
    assert_eq!(d.ev(at, "diagnostic")["route"], "X11");
    assert_eq!(state(&d, c), "Some(Lost(Failed))");
    assert_eq!(d.quit("quit", BAD)["bound"], true);

    // Clipboard manager hand-off: NoManager, TimedOut, NotHeld, and Saved across quit paths.
    let hold_and_quit = |args: &[&str], cmd_v: Value, trig: &str| {
        let mut d = JsonApp::start(&s, "clipboard", "p2", Display::X11, args, &[]);
        assert_eq!(d.att["keeps_after_exit"], true);
        let at = d.proc.line_count();
        let c = copy(&d, cmd_v);
        chg(&d, at, "holding", Some(c));
        if trig == "kill" {
            s.sway_command(&format!("[con_id={}] kill", d.win.id));
            let dn = d.ev(at, "shutdown");
            assert!(d.proc.wait_exit().success());
            d.no_errors(BAD);
            dn
        } else {
            d.quit(trig, BAD)
        }
    };
    {
        let g = s.peer(Display::X11);
        g.clipboard_manager(false);
        g.sync();
    }
    let o = [Offer::text(UTF8, "a")];
    let dn = hold_and_quit(
        &[],
        json!({"cmd": "copy", "selection": CLIP, "offers": o}),
        "quit",
    );
    assert_eq!(dn["hand_off"], "NoManager");
    assert!(dn["ms"].as_f64().unwrap_or(f64::MAX) < 500.0);

    let silent = s.peer(Display::X11);
    silent.clipboard_manager(false);
    let j = json!({"cmd": "copy", "selection": CLIP, "offers": o, "keep_ms": 600});
    let dn = hold_and_quit(&[], j, "quit");
    assert_eq!(dn["hand_off"], "TimedOut");
    assert!((600.0..1600.0).contains(&dn["ms"].as_f64().unwrap()));
    drop(silent);

    let mgr = s.peer(Display::X11);
    mgr.clipboard_manager(true);
    let mk = mgr.line_count();
    let j = json!({"cmd": "copy", "selection": CLIP, "offers": o, "keep_ms": null});
    let dn = hold_and_quit(&[], j, "quit");
    assert_eq!(dn["hand_off"], "NotHeld");
    let saved = mgr.saw_since(mk, Duration::from_millis(300), |e| {
        matches!(e, Event::ManagerSaved { .. })
    });
    assert!(!saved);

    for (args, trig, why, os) in [
        (&[][..], "quit", None, five(4 << 20)),
        (
            &["--with-dnd"][..],
            "quit-dnd",
            None,
            vec![Offer::text(UTF8, "kept")],
        ),
        (
            &[][..],
            "kill",
            Some("close"),
            vec![Offer::text(UTF8, "kept")],
        ),
    ] {
        let j = json!({"cmd": "copy", "selection": CLIP, "offers": os});
        let dn = hold_and_quit(args, j, trig);
        if let Some(w) = why {
            assert!(dn["why"] == w && dn["hand_off"] == "Saved");
        }
        let ev = mgr.wait_event("sv", |e| matches!(e, Event::ManagerSaved { .. }));
        let Event::ManagerSaved { saved, refused } = ev else {
            unreachable!()
        };
        assert!(saved == mimes_owned(&os) && refused.is_empty());
        let rd = s.peer(Display::X11);
        for o in &os {
            assert_eq!(rd.read(CLIP, X11, &o.mime).fnv1a64, fnv(o));
        }
    }
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn nautilus_wayland_and_x11_round_trip() {
    if std::env::var_os("STRATA_TEST_NAUTILUS").is_none() {
        return;
    }
    for disp in [Display::Wayland, Display::X11] {
        let s = Session::start();
        let home = s.runtime_dir().join("home");
        let (src, dst, theirs) = (
            home.join("from-n"),
            home.join("into-n"),
            home.join("theirs.txt"),
        );
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("alpha.txt"), "alpha").unwrap();
        std::fs::write(&theirs, "theirs").unwrap();
        let d = JsonApp::start(&s, "clipboard", "p2", disp, &[], &[]);
        let spawn_n = |name, dir: &std::path::Path| {
            let mut c = s.command("nautilus", disp);
            let bk = if disp == Display::X11 {
                "x11"
            } else {
                "wayland"
            };
            c.envs([
                ("GSK_RENDERER", "cairo"),
                ("GTK_A11Y", "none"),
                ("GDK_BACKEND", bk),
            ]);
            c.arg("--new-window").arg(dir);
            s.spawn(name, c)
        };
        let n1 = spawn_n("nautilus", &src);
        let w = s.wait_window(n1.pid());
        let uri = mime::file_uri(&src.join("alpha.txt"));
        let end = Instant::now() + timeout() * 2;
        loop {
            s.focus(&w);
            std::thread::sleep(Duration::from_secs(1));
            s.input().pointer_move(w.at(0.5, 0.5));
            s.input().key("ctrl+a");
            std::thread::sleep(Duration::from_millis(500));
            let at = d.proc.line_count();
            s.input().key("ctrl+c");
            std::thread::sleep(Duration::from_millis(500));
            if d.proc.lines()[at..]
                .iter()
                .any(|l| l.contains("\"offered\""))
            {
                let f = read_files(&d, CLIP);
                if f["uris"] == json!([uri]) && f["cut"] == false {
                    break;
                }
            }
            assert!(Instant::now() < end, "Nautilus copy timeout");
        }
        let at = d.proc.line_count();
        let j = json!({"cmd": "copy-files", "uris": [mime::file_uri(&theirs)], "cut": true, "text": null});
        chg(&d, at, "holding", Some(copy(&d, j)));
        drop(n1);
        let n2 = spawn_n("nautilus-2", &dst);
        let w = s.wait_window_where("n2", |w| w.pid == n2.pid());
        s.focus(&w);
        std::thread::sleep(Duration::from_millis(1500));
        s.input().pointer_move(w.at(0.5, 0.5));
        s.input().key("ctrl+v");
        wait_until("move", || {
            dst.join("theirs.txt").exists() && !theirs.exists()
        });
    }
}
