// SPDX-License-Identifier: MIT

#[path = "../../strata-platform/tests/support/mod.rs"]
#[expect(dead_code, reason = "shared session harness")]
#[expect(
    unexpected_cfgs,
    unused_imports,
    reason = "strata-platform feature gates"
)]
mod support;

mod x3 {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};
    use strata_platform::clipboard::files::file_uri;
    use strata_test_peer::protocol::{Offer, Payload, Selection, Via, fnv1a64};

    use crate::support::{Display, Peer, Proc, Session, Window, example, timeout};

    const GNOME: &str = "x-special/gnome-copied-files";
    const URIS: &str = "text/uri-list";
    const KDE: &str = "application/x-kde-cutselection";
    const TEXT: &str = "text/plain;charset=utf-8";

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum B {
        W,
        D,
        X,
    }

    fn gnome(op: &str, p: &Path) -> Offer {
        Offer::text(GNOME, &format!("{op}\n{}", file_uri(p)))
    }
    fn uri_list(p: &Path) -> Offer {
        Offer::text(URIS, &format!("{}\r\n", file_uri(p)))
    }

    struct Env {
        s: Session,
        b: B,
        app: Proc,
        win: Window,
        peer: Peer,
        root: PathBuf,
    }

    impl Env {
        fn via(&self) -> Via {
            if self.b == B::X {
                Via::X11
            } else {
                Via::DataControl
            }
        }

        fn start(b: B) -> Self {
            let s = Session::start();
            let root = s.runtime_dir().join("root");
            for d in ["src", "dest", "Music"] {
                std::fs::create_dir_all(root.join(d)).expect("dir");
            }
            for (f, body) in [
                ("a b.txt", "a b"),
                ("notes.txt", "n"),
                ("todo.txt", "t"),
                ("Music/notes.txt", "m"),
            ] {
                std::fs::write(root.join(f), body).expect("file");
            }
            let root = root.canonicalize().expect("canonical");
            let disp = if b == B::X {
                Display::X11
            } else {
                Display::Wayland
            };
            let mut cmd = s.command(example("clipboard_wiring"), disp);
            cmd.arg("--root")
                .arg(&root)
                .args(["--apply", "--title", "x3 clipboard"]);
            if b == B::D {
                cmd.arg("--as-if-no-data-control");
            }
            let app = s.spawn("clipboard_wiring", cmd);
            let att = app.wait_json("attach", |v| {
                v["ev"] == "attached" || v["ev"] == "attach-error"
            });
            let route = match b {
                B::W => "DataControl",
                B::D => "DataDevice",
                B::X => "X11",
            };
            assert_eq!(
                (&att["ev"], &att["route"]),
                (&json!("attached"), &json!(route))
            );
            app.wait_json("frame", |v| v["ev"] == "frame");
            let win = s.wait_window(app.pid());
            let peer = s.peer(disp);
            Self {
                s,
                b,
                app,
                win,
                peer,
                root,
            }
        }

        fn send(&self, cmd: Value, ack: &str) -> Value {
            let at = self.app.line_count();
            self.app.send_line(&cmd.to_string());
            self.app.wait_json_from(at, ack, |v| v["ev"] == ack).1
        }

        fn key(&self, chord: &str) -> usize {
            let focused = self
                .app
                .lines()
                .iter()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .rfind(|v| v["ev"] == "focus")
                .is_some_and(|v| v["focused"] == true);
            if !focused {
                let at = self.app.line_count();
                self.s.focus(&self.win);
                self.app
                    .wait_json_from(at, "focus", |v| v["ev"] == "focus" && v["focused"] == true);
            }
            let at = self.app.line_count();
            self.s.input().key(chord);
            at
        }

        fn copy(&self, names: &[&str], cut: bool) {
            self.send(json!({ "cmd": "select", "names": names }), "selected");
            let at = self.key(if cut { "ctrl+x" } else { "ctrl+c" });
            assert_eq!(
                self.app
                    .wait_json_from(at, "copy", |v| v["ev"] == "copied"
                        || v["ev"] == "copy-error")
                    .1["ev"],
                "copied"
            );
        }

        fn paste(&self) -> Value {
            let at = self.key("ctrl+v");
            let evs = ["paste", "paste-refused", "paste-nothing", "paste-error"];
            self.app
                .wait_json_from(at, "paste", |v| {
                    evs.contains(&v["ev"].as_str().unwrap_or_default())
                })
                .1
        }

        fn poll_peer<T>(&self, mut check: impl FnMut() -> Option<T>) -> T {
            let deadline = Instant::now() + timeout();
            loop {
                if let Some(v) = check() {
                    return v;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        fn wait_targets(&self, want: Option<&[&str]>) -> Vec<String> {
            self.poll_peer(|| {
                self.peer.sync();
                let got = self
                    .peer
                    .targets(Selection::Clipboard, self.via())
                    .unwrap_or_default();
                let ok = match want {
                    Some(w) => w.iter().all(|m| got.iter().any(|g| g == m)),
                    None => got.is_empty(),
                };
                ok.then_some(got)
            })
        }

        fn wait_read(&self, mime: &str, want: &str) {
            self.poll_peer(|| {
                (self
                    .peer
                    .read(Selection::Clipboard, self.via(), mime)
                    .text
                    .as_deref()
                    == Some(want))
                .then_some(())
            });
        }

        fn set_foreign(&self, offers: &[Offer], badge: bool) {
            let at = self.app.line_count();
            self.peer
                .set_selection(Selection::Clipboard, self.via(), offers);
            self.app
                .wait_json_from(at, "badge", |v| v["ev"] == "badge" && v["on"] == badge);
        }
    }

    fn copy_cut_and_paste(b: B, full_paste: bool) {
        let e = Env::start(b);
        let (ab, notes) = (e.root.join("a b.txt"), e.root.join("notes.txt"));
        e.copy(&["a b.txt", "notes.txt"], false);
        assert!(
            !e.wait_targets(Some(&[GNOME, URIS, KDE]))
                .iter()
                .any(|m| m == TEXT)
        );
        e.wait_read(
            GNOME,
            &format!("copy\n{}\n{}", file_uri(&ab), file_uri(&notes)),
        );
        e.wait_read(KDE, "0");
        assert_eq!(
            e.send(json!({ "cmd": "state" }), "state")["marks"],
            json!({ "a b.txt": "copied", "notes.txt": "copied" })
        );

        e.copy(&["notes.txt"], true);
        e.wait_read(GNOME, &format!("cut\n{}", file_uri(&notes)));
        e.wait_read(KDE, "1");
        e.set_foreign(&[Offer::text(TEXT, "x")], false);
        assert_eq!(
            e.send(json!({ "cmd": "state" }), "state")["marks"],
            json!({})
        );
        if !full_paste {
            return;
        }

        let src_f = e.root.join("src/cut.txt");
        std::fs::write(&src_f, "cut").expect("cut");
        e.send(json!({ "cmd": "open", "path": "dest" }), "opened");
        e.set_foreign(&[gnome("cut", &src_f), uri_list(&src_f)], true);
        let v = e.paste();
        assert!(v["ev"] == "paste" && v["moving"] == true && !src_f.exists());

        let outside = e.s.runtime_dir().join("outside.txt");
        std::fs::write(&outside, "out").expect("out");
        e.peer
            .set_selection(Selection::Clipboard, e.via(), &[uri_list(&outside)]);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(e.paste()["ev"], "paste-refused");

        e.send(json!({ "cmd": "open", "path": "" }), "opened");
        e.copy(&["todo.txt"], true);
        e.wait_targets(Some(&[GNOME]));
        e.send(json!({ "cmd": "open", "path": "Music" }), "opened");
        assert_eq!(e.paste()["written"], json!(["todo.txt"]));
        assert!(e.root.join("Music/todo.txt").exists() && !e.root.join("todo.txt").exists());
        e.wait_targets(None);

        e.send(json!({ "cmd": "open", "path": "" }), "opened");
        e.copy(&["notes.txt"], false);
        e.send(json!({ "cmd": "open", "path": "Music" }), "opened");
        assert_eq!(e.paste()["written"], json!(["notes (1).txt"]));

        if b == B::W {
            let png = Payload::Pattern {
                len: 300_000,
                seed: 7,
            };
            let want = fnv1a64(&png.bytes().expect("png"));
            e.set_foreign(
                &[Offer {
                    mime: "image/png".into(),
                    data: png,
                }],
                false,
            );
            assert_eq!(e.paste()["written"], json!(["image.png"]));
            assert_eq!(
                fnv1a64(&std::fs::read(e.root.join("Music/image.png")).expect("read")),
                want
            );
        }
    }

    #[test]
    #[ignore = "needs a private session: mise run test-platform"]
    fn wayland_data_control_clipboard_lifecycle() {
        copy_cut_and_paste(B::W, true);
    }
    #[test]
    #[ignore = "needs a private session: mise run test-platform"]
    fn wayland_data_device_clipboard_ownership() {
        copy_cut_and_paste(B::D, false);
    }
    #[test]
    #[ignore = "needs a private session: mise run test-platform"]
    fn x11_clipboard_lifecycle() {
        copy_cut_and_paste(B::X, true);
    }
}
