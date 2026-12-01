// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use strata_test_peer::protocol::{Action, Event, Offer, Payload, fnv1a64, pattern};

use crate::support::{
    Display, Options, Proc, Session, Shell, Window, alive, example, processes_of, report, timeout,
};
use crate::{CLIP, DC, UTF8, X11, wait_layout, wait_until};

const TEXT: &str = "héllo from the peer ✓";

fn harness(s: &Session, disp: Display, title: &str) -> (Proc, Window, String) {
    let mut cmd = s.command(example("harness-window"), disp);
    cmd.args(["--title", title]);
    let app = s.spawn("harness-window", cmd);
    let ready = app.wait_json("ready", |v| v["ev"] == "ready");
    app.wait_json("frame", |v| v["ev"] == "frame");
    let w = s.wait_window(app.pid());
    wait_layout(&app, &w);
    (app, w, ready["handle"].as_str().unwrap_or_default().into())
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn window_open_virtual_input_export_and_x11_proxy_drag() {
    let s = Session::start();
    for (disp, shell) in [
        (Display::Wayland, Shell::XdgShell),
        (Display::X11, Shell::Xwayland),
    ] {
        let (app, w, h) = harness(&s, disp, "w3 test");
        assert_eq!(w.shell, shell);
        assert_eq!(w.app_id.as_deref(), Some("strata-harness-window"));
        let ok = if disp == Display::Wayland {
            h == "wayland" && !w.floating
        } else {
            h == "xlib" || h == "xcb"
        };
        assert!(ok, "{disp:?} {h}");
        s.focus(&w);
        app.wait_json("focus", |v| v["ev"] == "focus" && v["focused"] == true);
        let inp = s.input();
        inp.click_at(w.at(0.5, 0.5));
        let (at, _) = app.wait_json_from(0, "p", |v| v["ev"] == "press" && v["n"] == 1);
        inp.right_click_at(w.at(0.5, 0.5));
        let (at, _) = app.wait_json_from(at + 1, "s", |v| v["ev"] == "secondary-press");
        inp.key("Return");
        let (at, _) = app.wait_json_from(at + 1, "r", |v| v["key"] == "Enter");
        inp.key("ctrl+a");
        let (at, _) = app.wait_json_from(at + 1, "c", |v| v["ctrl"] == true);
        inp.key_down("shift");
        inp.key("b");
        inp.key_up("shift");
        app.wait_json_from(at + 1, "b", |v| {
            v["shift"] == true && v["key"] == "Text(\"B\")"
        });
        assert!(!app.lines().iter().any(|l| l.contains("exit-error")));
    }

    // Export handles + X11 INCR + peer takeover + XdndProxy drag.
    let (wl, x11) = (s.peer(Display::Wayland), s.peer(Display::X11));
    wl.map("w3 wl");
    assert!(wl.export().starts_with("wayland:"));
    let xid = x11.map("w3 x11").xid.unwrap();
    assert_eq!(x11.export(), format!("x11:{xid:x}"));

    let (len, seed, mime) = (4 << 20, 7, "application/x-strata-w3");
    let big = Offer {
        mime: mime.into(),
        data: Payload::Pattern { len, seed },
    };
    x11.set_selection(CLIP, X11, &[big]);
    let g = x11.read(CLIP, X11, mime);
    assert_eq!((g.len, g.fnv1a64), (len, fnv1a64(&pattern(len, seed))));
    assert_eq!(std::fs::metadata(g.file.unwrap()).unwrap().len(), len);

    let wl2 = s.peer(Display::Wayland);
    wl.set_selection(CLIP, DC, &[Offer::text(UTF8, TEXT)]);
    wl2.sync();
    assert_eq!(wl2.read(CLIP, DC, UTF8).text.as_deref(), Some(TEXT));
    wl2.set_selection(CLIP, DC, &[Offer::text(UTF8, "b")]);
    wl.wait_event("cancel", |e| matches!(e, Event::SelectionCancelled { .. }));

    let s = Session::start();
    let (a, b) = (s.peer(Display::X11), s.peer(Display::X11));
    a.map("src");
    b.map("dst");
    let ws = s.wait_windows(&[a.pid(), b.pid()]);
    a.sync();
    b.sync();
    b.accept_drops(&["text/plain", UTF8], &[Action::Copy], Action::Copy);
    b.drop_proxy();
    s.point_at(&a, ws[0].at(0.5, 0.5));
    s.input().button(true);
    a.wait_event("p", |e| matches!(e, Event::PointerButton { pressed: true }));
    a.drag_start(&[Offer::text("text/plain", TEXT)], &[Action::Copy]);
    s.input().path(ws[1].at(0.5, 0.5));
    let ev = b.wait_event("e", |e| matches!(e, Event::DropEnter { .. }));
    assert!(matches!(ev, Event::DropEnter { proxied: true, .. }));
    s.input().button(false);
    let ev = b.wait_event("d", |e| matches!(e, Event::Dropped { .. }));
    assert!(matches!(ev, Event::Dropped { data, .. } if data.text.as_deref() == Some(TEXT)));
    a.wait_event("f", |e| matches!(e, Event::DragFinished { .. }));
}

fn leftovers(dir: &Path, xw: Option<(u32, u32)>) -> Vec<String> {
    let mut left: Vec<_> = processes_of(dir)
        .into_iter()
        .map(|p| format!("pid {p}"))
        .collect();
    let mut paths = vec![dir.to_owned()];
    if let Some((pid, n)) = xw {
        if alive(pid) {
            left.push(format!("Xwayland {pid}"));
        }
        paths.push(PathBuf::from(format!("/tmp/.X{n}-lock")));
        paths.push(PathBuf::from(format!("/tmp/.X11-unix/X{n}")));
    }
    for p in paths.into_iter().filter(|p| p.exists()) {
        left.push(p.display().to_string());
    }
    left
}

fn x_locks() -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir("/tmp").into_iter().flatten().flatten() {
        let p = e.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with(".X") && name.ends_with("-lock") {
            let v = std::fs::read_to_string(&p).unwrap_or_default();
            out.insert(p, v.trim().into());
        }
    }
    out
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn private_bus_and_clean_teardown() {
    let s = Session::with(Options {
        compositor: false,
        ..Options::default()
    });
    assert!(
        s.bus()
            .address()
            .contains(&*s.runtime_dir().to_string_lossy())
    );
    s.bus().add_service("org.strata.W3Probe", "/bin/false");
    let mut cmd = s.command("dbus-send", Display::None);
    cmd.args([
        "--session",
        "--print-reply",
        "--dest=org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus.ListActivatableNames",
    ]);
    let mut send = s.spawn("dbus-send", cmd);
    send.wait_line(0, "r", |l| l.trim_start().starts_with("array ["));
    assert!(send.wait_exit().success());
    let mut names: Vec<_> = send
        .lines()
        .iter()
        .filter_map(|l| l.trim().strip_prefix("string \"")?.strip_suffix('"'))
        .map(str::to_owned)
        .collect();
    names.sort();
    assert_eq!(names, ["org.freedesktop.DBus", "org.strata.W3Probe"]);

    let s = Session::start();
    let (app, _, _) = harness(&s, Display::X11, "w3 teardown");
    let peer = s.peer(Display::Wayland);
    let (xw, dir) = (s.xwayland().unwrap(), s.runtime_dir().to_owned());
    drop((peer, app, s));
    assert!(leftovers(&dir, Some(xw)).is_empty());
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn sigkill_child() {
    if std::env::var_os("STRATA_SESSION_REPORT").is_none() {
        return;
    }
    let s = Session::start();
    let _ = harness(&s, Display::X11, "w3 sigkill");
    if let Some((pid, d)) = s.xwayland() {
        report(&format!("xwayland {pid} {d}"));
    }
    report("window");
    std::thread::sleep(timeout() * 6);
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn killed_and_interrupted_children_leave_no_processes_or_files() {
    struct Guard(std::process::Child);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = (self.0.kill(), self.0.wait());
        }
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("session");
    std::fs::create_dir_all(&dir).unwrap();
    for (pt, delay, sig, decoy) in [
        ("sway-starting", 80, None, false),
        ("window", 0, None, true),
        ("window", 0, Some("INT"), false),
        ("window", 0, Some("TERM"), false),
    ] {
        let tag = format!("{pt}-{}", sig.unwrap_or("kill")).to_lowercase();
        let rep = dir.join(format!("child-{tag}.report"));
        let _ = std::fs::remove_file(&rep);
        let locks = x_locks();
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "w3::sigkill_child", "--ignored", "--nocapture"])
            .env("STRATA_SESSION_REPORT", &rep)
            .env("STRATA_SESSION_NAME", format!("w3-{tag}"))
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = Guard(c.spawn().unwrap());
        let read = || std::fs::read_to_string(&rep).unwrap_or_default();
        wait_until(&tag, || read().lines().any(|l| l == pt));
        std::thread::sleep(Duration::from_millis(delay));
        let txt = read();
        let sdir = PathBuf::from(txt.lines().find_map(|l| l.strip_prefix("dir ")).unwrap());
        let mut dec = decoy.then(|| {
            let mut sc = Command::new("sleep");
            sc.arg("300")
                .env_clear()
                .env("XDG_RUNTIME_DIR", "/run/user/other");
            let p = sc.spawn().unwrap();
            let mut f = std::fs::File::options()
                .append(true)
                .open(sdir.join("pids"))
                .unwrap();
            writeln!(f, "{}", p.id()).unwrap();
            p
        });
        match sig {
            None => child.0.kill().unwrap(),
            Some(s) => {
                let mut kc = Command::new("kill");
                kc.args([&format!("-{s}"), "--", &format!("-{}", child.0.id())]);
                assert!(kc.status().unwrap().success());
            }
        }
        child.0.wait().unwrap();
        let xw = read().lines().find_map(|l| {
            let (a, b) = l.strip_prefix("xwayland ")?.split_once(' ')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        });
        wait_until(&tag, || {
            let leaked = x_locks().into_iter().any(|(p, o)| {
                locks.get(&p) != Some(&o) && o.parse::<u32>().is_ok_and(|pid| !alive(pid))
            });
            leftovers(&sdir, xw).is_empty() && !leaked
        });
        if let Some(mut d) = dec.take() {
            let ok = alive(d.id());
            let _ = (d.kill(), d.wait());
            assert!(ok, "watchdog killed decoy");
        }
    }
}
