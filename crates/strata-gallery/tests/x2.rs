// SPDX-License-Identifier: MIT

#[path = "../../strata-platform/tests/support/mod.rs"]
#[expect(dead_code, reason = "shared session harness")]
#[expect(
    unexpected_cfgs,
    unused_imports,
    reason = "strata-platform feature gates"
)]
mod support;

mod x2 {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};
    use strata_test_peer::protocol::{Action, Event, Offer};

    use crate::support::{Display, Peer, Proc, Session, Window, example, timeout};

    const URI_LIST: &str = "text/uri-list";
    const GNOME: &str = "x-special/gnome-copied-files";
    const KDE: &str = "application/x-kde-cutselection";
    const BOTH: [Action; 2] = [Action::Copy, Action::Move];

    macro_rules! dual_tests {
        ($(($w:ident, $x:ident) => $body:ident),* $(,)?) => {
            $(
                #[test] #[ignore = "needs a private session: mise run test-platform"]
                fn $w() { $body(Display::Wayland); }
                #[test] #[ignore = "needs a private session: mise run test-platform"]
                fn $x() { $body(Display::X11); }
            )*
        };
    }

    fn sleep_ms(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
    fn uri(p: &Path) -> String {
        format!("file://{}", p.display())
    }
    fn row(tab: u64, name: &str) -> Value {
        json!({ "tab": tab, "row": name })
    }
    fn files(root: &Path, names: &[&str]) -> Offer {
        Offer::text(
            URI_LIST,
            &names
                .iter()
                .map(|n| format!("{}\r\n", uri(&root.join(n))))
                .collect::<String>(),
        )
    }

    struct Demo {
        app: Proc,
        root: PathBuf,
    }

    impl Demo {
        fn start(s: &Session, display: Display, two: bool) -> Self {
            let root = s.runtime_dir().join("root");
            for d in ["Documents", "Music", "Pictures", "usb"] {
                std::fs::create_dir_all(root.join(d)).expect("dir");
            }
            for (f, b) in [
                ("notes.txt", "n"),
                ("usb/stick.txt", "s"),
                ("Music/track00.ogg", "x"),
            ] {
                std::fs::write(root.join(f), b).expect("file");
            }
            let root = root.canonicalize().expect("canonical");
            let mut cmd = s.command(example("dnd_wiring"), display);
            cmd.arg("--root").arg(&root).args(["--title", "x2 dnd"]);
            if two {
                cmd.arg("--two-windows");
            }
            let demo = Self {
                app: s.spawn("dnd_wiring", cmd),
                root,
            };
            for &k in if two {
                &["main", "second"][..]
            } else {
                &["main"][..]
            } {
                let (_, v) = demo.wait(0, k, |v| {
                    (v["ev"] == "attached" || v["ev"] == "attach-error") && v["window"] == k
                });
                assert_eq!(
                    (&v["ev"], &v["drag_in"], &v["drag_out"]),
                    (&json!("attached"), &json!(true), &json!(true))
                );
            }
            demo.wait(0, "frame", |v| v["ev"] == "frame");
            demo
        }

        fn window(&self, s: &Session, key: &str) -> Window {
            let title = if key == "main" {
                "x2 dnd".into()
            } else {
                format!("x2 dnd {key}")
            };
            let pid = self.app.pid();
            s.wait_window_where(key, |w| {
                w.pid == pid && w.title == title && w.content.width > 0.0
            })
        }

        fn send(&self, cmd: Value) -> usize {
            let m = self.app.line_count();
            self.app.send_line(&cmd.to_string());
            m
        }

        fn wait(&self, from: usize, what: &str, pred: impl Fn(&Value) -> bool) -> (usize, Value) {
            self.app.wait_json_from(from, what, pred)
        }

        fn lines_from(&self, from: usize) -> Vec<Value> {
            self.app
                .lines()
                .iter()
                .skip(from)
                .filter_map(|l| serde_json::from_str(l).ok())
                .collect()
        }

        fn tab(&self, key: &str, tab: u64) {
            let m = self.send(json!({ "cmd": "tab", "id": tab, "window": key }));
            self.send(json!({ "cmd": "state", "window": key }));
            assert_eq!(
                self.wait(m, "state", |v| v["ev"] == "state" && v["window"] == key)
                    .1["tab"],
                tab
            );
        }

        fn at(&self, s: &Session, key: &str, mut item: Value, fx: f64, fy: f64) -> (f64, f64) {
            let deadline = Instant::now() + timeout();
            item["name"] = json!("it");
            let mut last = None;
            loop {
                let w = self.window(s, key);
                let ready = self
                    .lines_from(0)
                    .iter()
                    .rev()
                    .find(|v| v["ev"] == "layout" && v["window"] == key)
                    .and_then(|v| v["w"].as_f64())
                    .is_some_and(|lw| (lw - w.content.width).abs() < 1.0);
                if ready {
                    let m = self.send(json!({ "cmd": "locate", "window": key, "what": [&item] }));
                    let (_, v) = self.wait(m, "rect", |v| {
                        v["ev"] == "rect" && v["window"] == key && v["name"] == "it"
                    });
                    if let Some(a) = v["r"].as_array() {
                        let r: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
                        if r.len() == 4 && r[2] > 0.0 && r[3] > 0.0 {
                            let rect = [w.content.x + r[0], w.content.y + r[1], r[2], r[3]];
                            if last == Some(rect) {
                                return (rect[0] + rect[2] * fx, rect[1] + rect[3] * fy);
                            }
                            last = Some(rect);
                        }
                    }
                }
                assert!(Instant::now() < deadline);
                sleep_ms(100);
            }
        }

        fn drag_out(&self, s: &Session, key: &str, item: Value, to: (f64, f64)) -> (usize, Value) {
            let from = self.at(s, key, item, 0.1, 0.5);
            let w = self.window(s, key);
            if !w.focused {
                s.focus(&w);
            }
            sleep_ms(200);
            s.input().pointer_move(from);
            sleep_ms(150);
            let m = self.app.line_count();
            s.input().button(true);
            self.wait(m, "press", |v| v["ev"] == "press" && v["window"] == key);
            s.input()
                .path(((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0));
            self.wait(m, "drag-start", |v| v["ev"] == "drag-start");
            s.input().path(to);
            sleep_ms(200);
            s.input().path((to.0 + 1.0, to.1));
            sleep_ms(250);
            s.input().button(false);
            (m, self.wait(m, "drag-end", |v| v["ev"] == "drag-end").1)
        }

        fn quit(mut self) {
            let m = self.send(json!({ "cmd": "quit", "window": "main" }));
            self.wait(m, "shutdown", |v| v["ev"] == "shutdown");
            assert!(self.app.wait_exit().success());
            let bad = [
                "diagnostic",
                "drag-error",
                "attach-error",
                "exit-error",
                "bad-command",
            ];
            assert!(
                !self
                    .app
                    .lines()
                    .iter()
                    .any(|l| bad.iter().any(|e| l.contains(&format!("\"{e}\""))))
            );
        }
    }

    fn drag_and_drop_with_peer(display: Display) {
        let s = Session::start();
        let demo = Demo::start(&s, display, false);
        let peer: Peer = s.peer(display);
        peer.map("x2 peer");
        let win = s
            .wait_windows(&[peer.pid(), demo.app.pid()])
            .into_iter()
            .find(|w| w.pid == peer.pid())
            .expect("peer window");
        peer.sync();
        demo.tab("main", 2);

        let notes = uri(&demo.root.join("notes.txt"));
        peer.accept_drops_with(&[URI_LIST, GNOME, KDE], &BOTH, Action::Copy, true, None);
        let (_, end) = demo.drag_out(&s, "main", row(2, "notes.txt"), win.at(0.5, 0.5));
        assert_eq!(end["outcome"], "copied");
        let got: HashMap<_, _> = (0..3)
            .filter_map(
                |_| match peer.wait_event("drop", |e| matches!(e, Event::Dropped { .. })) {
                    Event::Dropped { mime, data, .. } => Some((mime, data.text)),
                    _ => None,
                },
            )
            .collect();
        assert_eq!(
            got.get(URI_LIST).and_then(|t| t.as_deref()),
            Some(format!("{notes}\r\n").as_str())
        );
        assert_eq!(
            got.get(GNOME).and_then(|t| t.as_deref()),
            Some(format!("copy\n{notes}").as_str())
        );
        assert_eq!(got.get(KDE).and_then(|t| t.as_deref()), Some("0"));

        let drop_on = |names: &[&str], target: Value, held: Option<&str>| -> Option<Value> {
            let at = demo.at(&s, "main", target, 0.5, 0.5);
            let m = demo.app.line_count();
            s.focus(&win);
            sleep_ms(200);
            s.point_at(&peer, win.at(0.5, 0.5));
            s.input().button(true);
            peer.wait_event("press", |e| {
                matches!(e, Event::PointerButton { pressed: true })
            });
            peer.drag_start(&[files(&demo.root, names)], &BOTH);
            if let Some(k) = held {
                s.input().key_down(k);
            }
            s.input().path(at);
            sleep_ms(140);
            s.input().path((at.0 + 1.0, at.1));
            sleep_ms(240);
            s.input().button(false);
            if let Some(k) = held {
                s.input().key_up(k);
            }
            peer.wait_event("end", |e| {
                matches!(e, Event::DragFinished { .. } | Event::DragCancelled)
            });
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if let Some(v) = demo
                    .lines_from(m)
                    .into_iter()
                    .find(|v| v["ev"] == "transfer")
                {
                    return Some(v);
                }
                sleep_ms(20);
            }
            None
        };
        assert_eq!(
            drop_on(&["notes.txt"], row(2, "Documents"), Some("ctrl")).expect("ctrl")["action"],
            if display == Display::X11 {
                "copy"
            } else {
                "move"
            }
        );
        assert_eq!(
            drop_on(&["notes.txt"], row(2, "Music"), None).expect("music")["into"].as_str(),
            demo.root.join("Music").to_str()
        );
        assert!(drop_on(&["Music/track00.ogg"], row(2, "Music"), None).is_none());
        let trash = drop_on(&["notes.txt"], json!({ "trash": true }), None).expect("trash");
        assert_eq!(
            (&trash["into"], &trash["action"]),
            (&json!("trash"), &json!("trash"))
        );
        demo.quit();
    }

    fn between_two_windows(display: Display) {
        let s = Session::start();
        let demo = Demo::start(&s, display, true);
        let _ = s.wait_windows(&[demo.app.pid()]);
        for k in ["main", "second"] {
            demo.tab(k, 2);
        }
        let to = demo.at(&s, "second", row(2, "Music"), 0.5, 0.5);
        let (m, end) = demo.drag_out(&s, "main", row(2, "notes.txt"), to);
        assert_eq!(end["outcome"], "moved");
        let (_, got) = demo.wait(m, "transfer", |v| {
            v["ev"] == "transfer" && v["window"] == "second"
        });
        assert_eq!(
            (&got["local"], &got["sources"], &got["action"]),
            (&json!(true), &json!(["notes.txt"]), &json!("move"))
        );
        let to = demo.at(&s, "second", json!({ "new-tab": true }), 0.5, 0.5);
        let (m, end) = demo.drag_out(&s, "main", row(2, "Pictures"), to);
        assert_ne!(end["outcome"], "cancelled");
        let (_, opened) = demo.wait(m, "tab-open", |v| {
            v["ev"] == "tab-open" && v["window"] == "second"
        });
        assert_eq!(
            opened["folder"].as_str(),
            demo.root.join("Pictures").to_str()
        );
        demo.quit();
    }

    fn native_mixed_uri_offer(display: Display) {
        let s = Session::start();
        let mut cmd = s.command(example("dnd_wiring"), display);
        cmd.arg("--native-source");
        let mut app = s.spawn("native-source", cmd);
        app.wait_json("frame", |v| v["ev"] == "frame");
        let peer = s.peer(display);
        peer.map("x2 peer");
        s.wait_windows(&[peer.pid(), app.pid()]);
        // Wayland does not distinguish a refused drop from cancellation.
        let rejected = match display {
            Display::Wayland => "Cancelled",
            Display::X11 => "NotAccepted",
            Display::None => unreachable!("drag requires a display"),
        };
        for (mime, expected) in [("image/png", rejected), (URI_LIST, "Copied")] {
            peer.accept_drops_with(&[mime], &BOTH, Action::Copy, true, None);
            peer.sync();
            let start = app.line_count();
            let source = s.focus(&s.wait_window(app.pid()));
            let to = s.wait_window(peer.pid()).at(0.5, 0.5);
            s.input().pointer_move(source.at(0.5, 0.5));
            sleep_ms(150);
            s.input().button(true);
            s.input().path(source.at(0.65, 0.5));
            s.input().path(to);
            peer.wait_event("enter", |e| matches!(e, Event::DropEnter { .. }));
            s.input().path((to.0 + 1.0, to.1));
            sleep_ms(200);
            s.input().button(false);
            let (_, end) = app.wait_json_from(start, "end", |v| v["ev"] == "drag-end");
            assert_eq!(end["outcome"], expected);
        }
        let Event::Dropped { data, action, .. } = peer.wait_event(
            "URI list",
            |e| matches!(e, Event::Dropped { mime, .. } if mime == URI_LIST),
        ) else {
            unreachable!()
        };
        assert_eq!(
            data.text.as_deref(),
            Some("sftp://host/a%20b\r\nfile:///tmp/c\r\ntrash:///d\r\n")
        );
        assert_eq!(action, Some(Action::Copy));
        assert!(app.wait_exit().success());
    }

    dual_tests! {
        (wayland_native_mixed_uri_offer, x11_native_mixed_uri_offer) => native_mixed_uri_offer,
        (wayland_drag_and_drop_with_peer, x11_drag_and_drop_with_peer) => drag_and_drop_with_peer,
        (wayland_between_two_windows_takes_the_typed_payload, x11_between_two_windows_takes_the_typed_payload) => between_two_windows,
    }
}
