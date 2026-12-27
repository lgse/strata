// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Value, json};
use strata_test_peer::protocol::{Action, Event, Offer, Payload, fnv1a64};

use crate::support::{Display, Peer, Proc, Session, Window, example};
use crate::{PNG, UTF8, fnv, wait_until};

const URI: &str = "text/uri-list";
const BAD: &[&str] = &[
    "\"diagnostic\"",
    "\"drag-error\"",
    "\"attach-error\"",
    "\"exit-error\"",
    "\"bad-command\"",
];

fn mimes(o: &[Offer]) -> Vec<&str> {
    o.iter().map(|x| x.mime.as_str()).collect()
}

fn wait_fin(peer: &Peer, act: Action) {
    let ev = peer.wait_event("fin", |e| matches!(e, Event::DragFinished { .. }));
    assert_eq!(ev, Event::DragFinished { action: Some(act) });
}

struct Demo {
    app: Proc,
    keys: Vec<&'static str>,
}

impl Demo {
    fn start(s: &Session, disp: Display, two: bool) -> Self {
        let mut cmd = s.command(example("dnd"), disp);
        cmd.args(["--title", "p1 dnd"]);
        if two {
            cmd.arg("--two-windows");
        }
        let keys = if two {
            vec!["main", "second"]
        } else {
            vec!["main"]
        };
        let d = Self {
            app: s.spawn("dnd", cmd),
            keys,
        };
        for k in &d.keys {
            let v = d.wait(0, |v| {
                (v["ev"] == "attached" || v["ev"] == "attach-error") && v["window"] == *k
            });
            assert!(
                v["ev"] == "attached" && v["drag_in"] == true && v["drag_out"] == true,
                "{v}"
            );
        }
        d.ev(0, "frame");
        d
    }
    fn win(&self, s: &Session, k: &str) -> Window {
        let t = if k == "main" {
            "p1 dnd".into()
        } else {
            format!("p1 dnd {k}")
        };
        s.wait_window_where(k, |w| {
            w.pid == self.app.pid() && w.title == t && w.content.width > 0.0
        })
    }
    fn send(&self, cmd: Value) -> usize {
        let m = self.app.line_count();
        self.app.send_line(&cmd.to_string());
        m
    }
    fn cmd(&self, cmd: Value, ack: &str) {
        let only = cmd["window"].as_str().map(str::to_owned);
        let at = self.send(cmd);
        for k in &self.keys {
            if only.as_ref().is_none_or(|o| o == k) {
                self.wait(at, |v| v["ev"] == ack && v["window"] == *k);
            }
        }
    }
    fn wait(&self, at: usize, pred: impl Fn(&Value) -> bool) -> Value {
        self.app.wait_json_from(at, "ev", pred).1
    }
    fn ev(&self, at: usize, name: &str) -> Value {
        self.wait(at, |v| v["ev"] == name)
    }
    fn lines(&self) -> Vec<Value> {
        self.app
            .lines()
            .iter()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
    fn rects(&self, k: &str) -> HashMap<String, [f64; 4]> {
        let mut out = HashMap::new();
        for v in self.lines() {
            if v["ev"] == "rect"
                && v["window"] == k
                && let (Some(key), Some(a)) = (v["key"].as_str(), v["r"].as_array())
            {
                let r: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
                if let [x, y, w, h] = r.as_slice() {
                    out.insert(key.into(), [*x, *y, *w, *h]);
                }
            }
        }
        out
    }
    fn settle(&self, s: &Session, k: &str) -> Window {
        let mut out = None;
        wait_until(k, || {
            let (w, r) = (self.win(s, k), self.rects(k));
            let ok = ["tile", "manual", "plain", "zone"]
                .iter()
                .all(|n| r.contains_key(*n))
                && (r["zone"][2] - w.content.width).abs() < 1.0;
            if ok {
                out = Some(w);
            }
            ok
        });
        out.unwrap()
    }
    fn at(&self, s: &Session, k: &str, el: &str, fx: f64, fy: f64) -> (f64, f64) {
        let (w, r) = (self.settle(s, k), self.rects(k)[el]);
        (
            w.content.x + r[0] + r[2] * fx,
            w.content.y + r[1] + r[3] * fy,
        )
    }
    fn press(&self, s: &Session, el: &str) -> usize {
        let w = self.win(s, "main");
        if !w.focused {
            s.focus(&w);
        }
        let last = || {
            self.lines()
                .iter()
                .enumerate()
                .rev()
                .find(|(_, v)| v["ev"] == "focus" && v["window"] == "main")
                .map(|(i, v)| (i, v["focused"] == true))
        };
        wait_until("focus", || {
            let b = last();
            std::thread::sleep(Duration::from_millis(250));
            let a = last();
            b == a && a.is_some_and(|(_, f)| f)
        });
        let plain = self.at(s, "main", "plain", 0.5, 0.5);
        let m = self.app.line_count();
        s.point_until(plain, || {
            self.lines()
                .iter()
                .skip(m)
                .any(|v| v["ev"] == "plain-hover" && v["over"] == true)
        });
        s.input().pointer_move(self.at(s, "main", el, 0.5, 0.5));
        let m = self.app.line_count();
        s.input().button(true);
        let ev = if el == "manual" {
            "manual-phase"
        } else {
            "tile-phase"
        };
        self.wait(m, |v| v["ev"] == ev && v["phase"] == "Down");
        m
    }
    fn offer(&self, offers: &[Offer], acts: &[&str], local: Option<&str>, icon: Option<&str>) {
        let j = json!({"cmd": "offer", "offers": offers, "actions": acts, "local": local, "icon": icon});
        self.cmd(j, "offered");
    }
    fn zone(&self, win: Option<&str>, mut z: Value) {
        z["cmd"] = json!("zone");
        if let Some(w) = win {
            z["window"] = json!(w);
        }
        self.cmd(z, "zoned");
    }
    fn quit(mut self) {
        let at = self.send(json!({"cmd": "quit", "window": "main"}));
        self.ev(at, "shutdown");
        assert!(self.app.wait_exit().success());
        assert!(
            !self
                .app
                .lines()
                .iter()
                .any(|l| BAD.iter().any(|e| l.contains(e)))
        );
    }
}

fn peer_beside(s: &Session, disp: Display, d: &Demo) -> (Peer, Window) {
    let p = s.peer(disp);
    p.map("p1 peer");
    let pid = p.pid();
    let ws = s.wait_windows(&[pid, d.app.pid()]);
    p.sync();
    (p, ws.into_iter().find(|w| w.pid == pid).unwrap())
}

fn press_peer(s: &Session, p: &Peer, win: &Window) {
    let w = s.wait_window_where("peer", |w| w.id == win.id);
    if !w.focused {
        s.focus(&w);
    }
    wait_until("peer focus", || {
        let m = p.line_count();
        std::thread::sleep(Duration::from_millis(250));
        p.sync();
        !p.saw_since(m, Duration::ZERO, |e| matches!(e, Event::Focus { .. }))
            && s.wait_window_where("peer", |w| w.id == win.id).focused
    });
    s.point_at(p, win.at(0.5, 0.5));
    s.input().button(true);
    p.wait_event("p", |e| matches!(e, Event::PointerButton { pressed: true }));
}

fn three() -> Vec<Offer> {
    vec![
        Offer::text(
            URI,
            "file:///tmp/p1/alpha.txt\r\nfile:///tmp/p1/b%20c.txt\r\n",
        ),
        Offer::text(UTF8, "hello from p1"),
        Offer {
            mime: PNG.into(),
            data: Payload::Pattern {
                len: 1 << 20,
                seed: 7,
            },
        },
    ]
}

fn five(s: &Session) -> Vec<Offer> {
    let moz: Vec<u8> = "https://example.com/\nEx"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let p = s.runtime_dir().join("moz-url");
    std::fs::write(&p, moz).unwrap();
    vec![
        Offer::text(URI, "file:///tmp/p1/alpha.txt\r\n"),
        Offer::text(UTF8, "dropped text"),
        Offer {
            mime: "text/x-moz-url".into(),
            data: Payload::File(p),
        },
        Offer {
            mime: PNG.into(),
            data: Payload::Pattern {
                len: 64 << 10,
                seed: 3,
            },
        },
        Offer::text("text/html", "<a href=\"https://example.com/\">Ex</a>"),
    ]
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn drag_out_in_actions_cancel_refuse_and_flicks() {
    for disp in [Display::Wayland, Display::X11] {
        let s = Session::start();
        let d = Demo::start(&s, disp, false);
        let (peer, pw) = peer_beside(&s, disp, &d);

        // 1. Drag out 3 types with snapshot icon; lazy writers run once.
        let o3 = three();
        d.offer(&o3, &["copy", "move"], None, Some("snapshot"));
        peer.accept_drops_with(
            &mimes(&o3),
            &[Action::Copy, Action::Move],
            Action::Copy,
            true,
            None,
        );
        let m = d.press(&s, "tile");
        s.input().path(pw.at(0.5, 0.5));
        d.ev(m, "drag-start");
        let ev = peer.wait_event("en", |e| matches!(e, Event::DropEnter { .. }));
        let Event::DropEnter { mimes: listed, .. } = ev else {
            unreachable!()
        };
        let tok = |x: &String| x.starts_with("application/x-local-drag;id=");
        assert_eq!(
            listed.iter().filter(|x| !tok(x)).collect::<Vec<_>>(),
            mimes(&o3)
        );
        assert_eq!(
            listed.iter().filter(|x| tok(x)).count(),
            usize::from(disp != Display::X11)
        );
        let pm = peer.line_count();
        s.input().button(false);
        for o in &o3 {
            let ev = peer.event_since(
                pm,
                &o.mime,
                |e| matches!(e, Event::Dropped { mime, .. } if *mime == o.mime),
            );
            let Event::Dropped { data, action, .. } = ev else {
                unreachable!()
            };
            assert_eq!((data.fnv1a64, action), (fnv(o), Some(Action::Copy)));
        }
        assert_eq!(d.ev(m, "drag-end")["outcome"], "copied");
        let ls = d.lines();
        for o in &o3 {
            assert_eq!(
                ls.iter()
                    .filter(|v| v["ev"] == "writer" && v["mime"] == o.mime)
                    .count(),
                1
            );
        }
        assert!(
            !ls.iter()
                .skip_while(|v| v["ev"] != "drag-start")
                .any(|v| v["ev"] == "tile-phase")
        );

        // 2. Drop in 5 types; zone-local motion + read_all integrity.
        let o5 = five(&s);
        d.zone(None, json!({"mimes": mimes(&o5), "read_all": true}));
        press_peer(&s, &peer, &pw);
        let m = d.app.line_count();
        peer.drag_start(&o5, &[Action::Copy, Action::Move]);
        s.input().path(d.at(&s, "main", "zone", 0.5, 0.5));
        let hov = d.wait(m, |v| {
            v["ev"] == "hover"
                && v["state"]
                    .as_str()
                    .is_some_and(|x| x.starts_with("accepting"))
        });
        assert_eq!(hov["mimes"], json!(mimes(&o5)));
        let mv = d.ev(m, "move");
        let zx = d.rects("main")["zone"][0];
        assert!((mv["x"].as_f64().unwrap() - (mv["wx"].as_f64().unwrap() - zx)).abs() < 0.01);
        s.input().button(false);
        let dr = d.ev(m, "drop");
        for o in &o5 {
            let items = dr["items"].as_array().unwrap();
            assert_eq!(
                items.iter().find(|i| i["mime"] == o.mime).unwrap()["fnv1a64"],
                fnv(o)
            );
        }
        assert!(dr["failed"] == json!([]) && dr["action"] == "copy");
        d.wait(m, |v| v["ev"] == "hover" && v["state"] == "left");
        wait_fin(&peer, Action::Copy);

        // 3. Drag-out & drop-in modifier actions + Ask settlement.
        d.offer(
            &[Offer::text(UTF8, "a")],
            &["copy", "move", "link"],
            None,
            Some("image"),
        );
        peer.accept_drops(
            &[UTF8],
            &[Action::Copy, Action::Move, Action::Link],
            Action::Move,
        );
        let out_act = |held: Option<&str>, mid: Option<&str>| -> String {
            if let Some(k) = held {
                s.input().key_down(k);
            }
            let m = d.press(&s, "tile");
            let (t, p) = (d.at(&s, "main", "tile", 0.5, 0.5), pw.at(0.5, 0.5));
            s.input().path(((p.0 + t.0) / 2.0, p.1));
            d.ev(m, "drag-start");
            if let Some(k) = mid {
                s.input().key_down(k);
            }
            s.input().path(p);
            std::thread::sleep(Duration::from_millis(150));
            s.input().button(false);
            for k in held.into_iter().chain(mid) {
                s.input().key_up(k);
            }
            d.ev(m, "drag-end")["outcome"].as_str().unwrap().into()
        };
        if disp == Display::Wayland {
            assert_eq!(
                [out_act(None, None), out_act(Some("ctrl"), None)],
                ["moved", "moved"]
            );
        } else {
            let got = [
                out_act(None, None),
                out_act(None, Some("shift")),
                out_act(Some("ctrl+shift"), None),
            ];
            assert_eq!(got, ["copied", "moved", "linked"]);
        }

        let drop_in = |acts: &[Action], held: Option<&str>, want: Action| -> Value {
            press_peer(&s, &peer, &pw);
            let m = d.app.line_count();
            peer.drag_start(&[Offer::text(URI, "file:///tmp/p1/x\r\n")], acts);
            if let Some(k) = held {
                s.input().key_down(k);
            }
            s.input().path(d.at(&s, "main", "zone", 0.5, 0.5));
            d.wait(m, |v| v["ev"] == "hover" && v["state"] != "left");
            std::thread::sleep(Duration::from_millis(150));
            s.input().button(false);
            if let Some(k) = held {
                s.input().key_up(k);
            }
            let dr = d.ev(m, "drop");
            wait_fin(&peer, want);
            dr
        };
        d.zone(None, json!({"mimes": [URI]}));
        if disp == Display::X11 {
            let dr = drop_in(&[Action::Copy, Action::Move], Some("shift"), Action::Move);
            assert!(dr["action"] == "move" && dr["mods"]["shift"] == true);
            assert_eq!(
                drop_in(
                    &[Action::Copy, Action::Move, Action::Link],
                    Some("ctrl+shift"),
                    Action::Link
                )["action"],
                "link"
            );
        } else {
            let dr = drop_in(&[Action::Copy, Action::Move], Some("shift"), Action::Copy);
            assert!(dr["mods"].is_null() && dr["action"] == "copy");
        }
        d.zone(
            None,
            json!({"mimes": [URI], "action": "ask", "ask_answer": "move"}),
        );
        let m = d.app.line_count();
        let dr = drop_in(
            &[Action::Copy, Action::Move, Action::Ask],
            None,
            Action::Move,
        );
        d.ev(m, "ask");
        assert_eq!(dr["action"], "move");

        // 4. Cancel (nowhere, app cancel, X11 Escape), refusing target motion, and fast flick.
        d.offer(&[Offer::text(UTF8, "x")], &["copy"], None, None);
        peer.accept_drops(&[UTF8], &[Action::Copy], Action::Copy);
        let cancel_drag = |to, mode: &str| {
            let m = d.press(&s, "tile");
            s.input().path(to);
            d.ev(m, "drag-start");
            let pm = peer.line_count();
            match mode {
                "cmd" => {
                    peer.wait_event("en", |e| matches!(e, Event::DropEnter { .. }));
                    d.cmd(json!({"cmd": "cancel", "window": "main"}), "cancel-sent");
                }
                "esc" => s.input().key("Escape"),
                _ => s.input().button(false),
            }
            assert_eq!(d.ev(m, "drag-end")["outcome"], "cancelled");
            if mode != "drop" {
                s.input().button(false);
                assert!(
                    !peer.saw_since(pm, Duration::from_millis(300), |e| matches!(
                        e,
                        Event::Dropped { .. }
                    ))
                );
            }
        };
        cancel_drag(d.at(&s, "main", "zone", 0.5, 0.5), "drop");
        cancel_drag(pw.at(0.5, 0.5), "cmd");
        if disp == Display::X11 {
            cancel_drag(pw.at(0.5, 0.5), "esc");
        }

        d.zone(None, json!({"mimes": [URI], "action": "refuse"}));
        press_peer(&s, &peer, &pw);
        let m = d.app.line_count();
        peer.drag_start(&[Offer::text(URI, "file:///tmp/p1/x\r\n")], &[Action::Copy]);
        s.input().path(d.at(&s, "main", "zone", 0.3, 0.5));
        let (hov, _) = d
            .app
            .wait_json_from(m, "rej", |v| v["state"] == "rejecting");
        s.input().path(d.at(&s, "main", "zone", 0.7, 0.5));
        assert!(
            (0.0..=d.rects("main")["zone"][2]).contains(&d.ev(hov, "move")["x"].as_f64().unwrap())
        );
        s.input().button(false);
        d.wait(hov, |v| v["ev"] == "hover" && v["state"] == "left");
        peer.wait_event("end", |e| {
            matches!(e, Event::DragFinished { .. } | Event::DragCancelled)
        });
        assert!(!d.lines().iter().skip(m).any(|v| v["ev"] == "drop"));

        d.offer(&[Offer::text(UTF8, "flick")], &["copy", "move"], None, None);
        peer.accept_drops(&[UTF8], &[Action::Copy, Action::Move], Action::Move);
        for _ in 0..3 {
            let fm = d.press(&s, "tile");
            let (tx, ty) = d.at(&s, "main", "tile", 0.5, 0.5);
            s.input().pointer_move((tx + 30.0, ty));
            s.input().button(false);
            d.ev(fm, "drag-start");
            assert!(d.ev(fm, "drag-end")["outcome"].is_string());
            let pm = peer.line_count();
            s.point_at(&peer, pw.at(0.5, 0.5));
            s.input().button(true);
            s.input().button(false);
            assert!(
                !peer.saw_since(pm, Duration::from_millis(500), |e| matches!(
                    e,
                    Event::Dropped { .. } | Event::DropEnter { .. }
                ))
            );
        }

        if disp == Display::Wayland {
            assert!(
                !d.lines()
                    .iter()
                    .any(|v| v["ev"] == "key" && v["key"] == "Escape")
            );
        }
        d.quit();
    }
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn in_process_payload_window_detach_capture_release_and_x11_icon() {
    for disp in [Display::Wayland, Display::X11] {
        let s = Session::start();
        let d = Demo::start(&s, disp, true);
        wait_until("apart", || {
            !d.win(&s, "main")
                .content
                .overlaps(&d.win(&s, "second").content)
        });
        d.offer(
            &[Offer::text(URI, "file:///tmp/p1/loc\r\n")],
            &["copy", "move"],
            Some("payload-42"),
            None,
        );
        d.zone(Some("second"), json!({"mimes": [URI], "local": true}));
        let m = d.press(&s, "tile");
        s.input().path(d.at(&s, "second", "zone", 0.5, 0.5));
        d.ev(m, "drag-start");
        let h = d.wait(m, |v| {
            v["ev"] == "hover" && v["window"] == "second" && v["state"] != "left"
        });
        assert_eq!(h["local"], true);
        s.input().button(false);
        let dr = d.wait(m, |v| v["ev"] == "drop" && v["window"] == "second");
        assert!(dr["local"] == "payload-42" && dr["items"] == json!([]));
        assert_eq!(
            d.wait(m, |v| v["ev"] == "drag-end" && v["window"] == "main")["outcome"],
            "copied"
        );
        assert!(!d.lines().iter().skip(m).any(|v| v["ev"] == "writer"));

        let c = d.ev(d.send(json!({"cmd": "counts", "window": "main"})), "counts");
        assert!(c["dnd_windows"] == 2 && c["p0_windows"] == 2);
        let m = d.app.line_count();
        s.sway_command(&format!("[con_id={}] kill", d.win(&s, "second").id));
        let cl = d.wait(m, |v| v["ev"] == "closed" && v["window"] == "second");
        assert!(cl["detached"] == true && cl["dnd_windows"] == 1 && cl["p0_windows"] == 1);

        let (peer, from) = peer_beside(&s, disp, &d);
        d.zone(Some("main"), json!({"mimes": [URI]}));
        press_peer(&s, &peer, &from);
        let dm = d.app.line_count();
        peer.drag_start(
            &[Offer::text(URI, "file:///tmp/p1/after\r\n")],
            &[Action::Copy],
        );
        s.input().path(d.at(&s, "main", "zone", 0.5, 0.5));
        d.wait(dm, |v| {
            v["ev"] == "hover" && v["window"] == "main" && v["state"] != "left"
        });
        s.input().button(false);
        let dr = d.wait(dm, |v| v["ev"] == "drop" && v["window"] == "main");
        assert_eq!(
            dr["items"][0]["fnv1a64"],
            fnv1a64(b"file:///tmp/p1/after\r\n")
        );
        d.quit();
    }

    // Wayland capture release (jump to peer + bare desktop) + unsupported route.
    let s = Session::start();
    let d = Demo::start(&s, Display::Wayland, false);
    let (peer, pw) = peer_beside(&s, Display::Wayland, &d);
    d.offer(&[Offer::text(UTF8, "cap")], &["copy"], None, None);
    peer.accept_drops(&[UTF8], &[Action::Copy], Action::Copy);
    let m = d.press(&s, "manual");
    s.input().pointer_move(pw.at(0.5, 0.5));
    d.ev(m, "drag-start");
    peer.wait_event("en", |e| matches!(e, Event::DropEnter { .. }));
    let (up_at, up) = d
        .app
        .wait_json_from(m, "up", |v| v["ev"] == "manual-phase" && v["phase"] == "Up");
    assert!(up["cancelled"] == true && up["owned"] == true);
    assert!(!d.lines().iter().skip(m).any(|v| v["ev"] == "hover"));
    s.input().button(false);
    peer.wait_event("d", |e| matches!(e, Event::Dropped { .. }));
    d.ev(m, "drag-end");
    let plain = d.at(&s, "main", "plain", 0.5, 0.5);
    let hm = d.app.line_count();
    s.point_until(plain, || {
        d.lines()
            .iter()
            .skip(hm)
            .any(|v| v["ev"] == "plain-hover" && v["over"] == true)
    });
    s.input().path(d.at(&s, "main", "manual", 0.5, 0.5));
    assert!(
        !d.lines()
            .iter()
            .skip(up_at + 1)
            .any(|v| v["ev"] == "manual-phase")
    );

    drop(peer);
    let w0 = d.settle(&s, "main").content.width;
    s.sway_command("gaps outer current set 150");
    wait_until("gaps", || d.settle(&s, "main").content.width < w0 - 1.0);
    let m = d.press(&s, "manual");
    s.input().pointer_move((40.0, 40.0));
    d.ev(m, "drag-start");
    s.input().button(false);
    assert_eq!(d.ev(m, "drag-end")["outcome"], "cancelled");
    assert_eq!(
        d.wait(m, |v| v["ev"] == "manual-phase" && v["phase"] == "Up")["owned"],
        true
    );
    assert!(
        !d.lines()
            .iter()
            .any(|v| v["ev"] == "key" && v["key"] == "Escape")
    );
    d.quit();

    let mut cmd = s.command(example("dnd"), Display::Wayland);
    cmd.envs(s.env(Display::X11)).args([
        "--title",
        "p1",
        "--as-if-no-shared-display",
        "--as-if-no-data-control",
    ]);
    let sp = s.spawn("unsup", cmd);
    let v = sp.wait_json("att", |v| {
        v["ev"] == "attached" || v["ev"] == "attach-error"
    });
    assert!(
        v["ev"] == "attach-error"
            && v["error"]
                .as_str()
                .is_some_and(|e| e.contains("unsupported"))
    );

    // X11 drag icon window lives only for the drag's duration. Only without a compositing manager
    // is it clipped to its opaque pixels.
    const DND: &str = "_NET_WM_WINDOW_TYPE_DND";
    let s = Session::start();
    let d = Demo::start(&s, Display::X11, false);
    let (peer, to) = peer_beside(&s, Display::X11, &d);
    d.offer(&[Offer::text(UTF8, "icon")], &["copy"], None, Some("image"));
    peer.accept_drops(&[UTF8], &[Action::Copy], Action::Copy);
    for composited in [true, false] {
        if !composited {
            peer.disown("_NET_WM_CM_S0");
        }
        let m = d.press(&s, "tile");
        let (t, p) = (d.at(&s, "main", "tile", 0.5, 0.5), to.at(0.5, 0.5));
        s.input().path(((p.0 + t.0) / 2.0, p.1));
        d.ev(m, "drag-start");
        let mut icon = None;
        wait_until("icon", || {
            icon = peer.windows_of_type(DND).into_iter().find(|w| w.mapped);
            icon.is_some()
        });
        let icon = icon.unwrap();
        assert_eq!((icon.width, icon.height), (32, 24));
        assert_eq!(icon.shaped, !composited);
        s.input().path(p);
        s.input().button(false);
        d.ev(m, "drag-end");
        wait_until("gone", || {
            !peer.windows_of_type(DND).iter().any(|w| w.xid == icon.xid)
        });
    }
    d.quit();
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn x11_drag_survives_the_source_window_losing_focus() {
    let s = Session::start();
    let d = Demo::start(&s, Display::X11, false);
    let (peer, pw) = peer_beside(&s, Display::X11, &d);
    let o = vec![Offer::text(UTF8, "hello from p1")];
    d.offer(&o, &["copy"], None, None);
    peer.accept_drops(&[UTF8], &[Action::Copy], Action::Copy);
    let m = d.press(&s, "tile");
    s.input().path(pw.at(0.5, 0.5));
    d.ev(m, "drag-start");
    peer.wait_event("en", |e| matches!(e, Event::DropEnter { .. }));
    // A tag switch takes focus from the source while the button is still held.
    s.focus(&pw);
    d.wait(m, |v| {
        v["ev"] == "focus" && v["window"] == "main" && v["focused"] == false
    });
    let pm = peer.line_count();
    s.input().button(false);
    peer.event_since(pm, "dropped", |e| matches!(e, Event::Dropped { .. }));
    assert_eq!(d.ev(m, "drag-end")["outcome"], "copied");
    d.quit();
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn x11_drop_whose_finish_names_no_action_ends_copied_once() {
    let s = Session::start();
    let d = Demo::start(&s, Display::X11, false);
    let (peer, pw) = peer_beside(&s, Display::X11, &d);
    d.offer(
        &[Offer::text(UTF8, "a")],
        &["copy", "move"],
        None,
        Some("image"),
    );
    peer.accept_drops_naming_no_action(UTF8, &[Action::Copy, Action::Move]);

    let m = d.press(&s, "tile");
    let pm = peer.line_count();
    let (t, p) = (d.at(&s, "main", "tile", 0.5, 0.5), pw.at(0.5, 0.5));
    s.input().path(((p.0 + t.0) / 2.0, p.1));
    d.ev(m, "drag-start");
    // Shift asks for a move and the target's status agrees to one, as in a drop that ends moved.
    s.input().key_down("shift");
    s.input().path(p);
    std::thread::sleep(Duration::from_millis(150));
    s.input().button(false);
    s.input().key_up("shift");

    let dropped = |e: &Event| matches!(e, Event::Dropped { .. });
    let ev = peer.event_since(pm, "dropped", dropped);
    let Event::Dropped { action, .. } = ev else {
        unreachable!()
    };
    assert_eq!(action, Some(Action::Move));
    // The finish accepted the drop without saying what was done with it: never a move, which
    // would let the source delete what it dragged.
    assert_eq!(d.ev(m, "drag-end")["outcome"], "copied");
    peer.sync();
    assert_eq!(peer.count_since(pm, dropped), 1);
    let ends = d.lines().iter().filter(|v| v["ev"] == "drag-end").count();
    assert_eq!(ends, 1);
    d.quit();
}
