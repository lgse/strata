// SPDX-License-Identifier: MIT

use serde_json::{Value, json};
#[cfg(feature = "x11")]
use x11rb::connection::Connection as _;
#[cfg(feature = "x11")]
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
#[cfg(feature = "x11")]
use x11rb::rust_connection::RustConnection;

use crate::support::{Display, Proc, Session, Window, example};
use crate::wait_until;

fn probe(s: &Session, disp: Display, args: &[&str]) -> Proc {
    let mut cmd = s.command(example("foreign-parent"), disp);
    cmd.args(args);
    let p = s.spawn("foreign-parent", cmd);
    p.wait_json("host", |v| v["ev"] == "host-ready");
    p
}

fn apply(p: &Proc, cmd: &str, key: &str, parent: &str, modal: bool) -> Value {
    let at = p.line_count();
    let j = json!({"cmd": cmd, "key": key, "parent": parent, "modal": modal});
    p.send_line(&j.to_string());
    p.wait_json_from(at, key, |v| v["ev"] == "applied" && v["key"] == key)
        .1
}

fn chooser(s: &Session, p: &Proc, key: &str, float: bool) -> Window {
    let t = format!("chooser {key}");
    s.wait_window_where(&t, |w| {
        w.pid == p.pid() && w.title == t && w.content.width > 0.0 && (!float || w.floating)
    })
}

fn node(tree: &Value, id: i64) -> Option<Value> {
    if tree["id"].as_i64() == Some(id) {
        return Some(tree.clone());
    }
    ["nodes", "floating_nodes"]
        .iter()
        .flat_map(|k| tree[*k].as_array().into_iter().flatten())
        .find_map(|n| node(n, id))
}

fn close(s: &Session, p: &Proc, key: &str, release: bool) -> Value {
    let id = chooser(s, p, key, false).id;
    let at = p.line_count();
    let j = json!({"cmd": "close", "key": key, "release": release});
    p.send_line(&j.to_string());
    let cl = p
        .wait_json_from(at, key, |v| v["ev"] == "closed" && v["key"] == key)
        .1;
    wait_until(key, || node(&s.tree(), id).is_none());
    cl
}

/// Quits the probe and returns everything it reported in its lifetime.
fn quit(mut p: Proc, shutdown: bool) -> Vec<Value> {
    let at = p.line_count();
    p.send_line(&json!({"cmd": "quit", "shutdown": shutdown}).to_string());
    assert!(p.wait_exit().success());
    p.wait_json_from(at, "exit", |v| v["ev"] == "exit");
    let lines = p.lines();
    let said = lines
        .iter()
        .filter_map(|line| serde_json::from_str(line).ok());
    said.collect()
}

fn ok(v: &Value) {
    assert!(v["parented"] == true && v["late"] == false, "{v}");
}

fn no(v: &Value, reason: &str, fb: &str) {
    assert_eq!(
        (&v["parented"], &v["reason"], &v["fallback"]),
        (&json!(false), &json!(reason), &json!(fb)),
        "{v}"
    );
}

#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn wayland_parenting_fallbacks_parent_exit_and_quit() {
    let s = Session::start();
    let (peer, x11) = (s.peer(Display::Wayland), s.peer(Display::X11));
    peer.map("p4 parent");
    x11.map("p4 x11");
    let (handle, xh) = (peer.export(), x11.export());
    let p = probe(&s, Display::Wayland, &[]);

    let v = apply(&p, "open", "c2", &handle, true);
    ok(&v);
    assert_eq!(v["system"], "Wayland");
    let _ = chooser(&s, &p, "c2", true);
    assert_eq!(close(&s, &p, "c2", true)["released"], true);

    for (k, par, why) in [
        ("c1", "", "NoParent"),
        ("r1", "wayland:bad", "Destroyed"),
        ("r2", xh.as_str(), "Mismatch"),
        ("r3", "x11:0x0x1", "NoParent"),
    ] {
        let at = p.line_count();
        no(&apply(&p, "open", k, par, true), why, "Compositor");
        assert!(!chooser(&s, &p, k, false).floating);
        if k == "r3" {
            p.wait_json_from(at, "bad-parent", |v| v["ev"] == "bad-parent");
        }
        close(&s, &p, k, true);
    }

    for i in 0..2 {
        let k = format!("s{i}");
        let a = apply(&p, "open", &k, &handle, true);
        ok(&a);
        assert_eq!(a["p0_windows"], 1);
        assert_eq!(close(&s, &p, &k, true)["p0_windows"], 0);
    }

    let pw = s.wait_window(peer.pid());
    s.sway_command(&format!("[con_id={}] fullscreen enable", pw.id));
    wait_until("fs", || {
        node(&s.tree(), pw.id).is_some_and(|n| n["fullscreen_mode"] == 1)
    });
    no(&apply(&p, "open", "f1", "", true), "NoParent", "Compositor");
    // Sway may leave the hidden window unallocated while its sibling is fullscreen.
    let alone = s.wait_window_where("chooser f1", |w| {
        w.pid == p.pid() && w.title == "chooser f1"
    });
    ok(&apply(&p, "open", "f2", &handle, true));
    let over = chooser(&s, &p, "f2", false);
    wait_until("vis", || {
        node(&s.tree(), over.id).is_some_and(|n| n["visible"] == true)
    });
    assert_eq!(node(&s.tree(), alone.id).unwrap()["visible"], false);
    quit(p, true);
    s.sway_command(&format!("[con_id={}] fullscreen disable", pw.id));

    let p = probe(&s, Display::Wayland, &["--as-if-no-shared-display"]);
    no(
        &apply(&p, "open", "plain", &handle, true),
        "NoDisplay",
        "Compositor",
    );
    assert!(!chooser(&s, &p, "plain", false).floating);
    quit(p, true);

    for rel in [true, false] {
        let peer = s.peer(Display::Wayland);
        peer.map("p4 exit");
        let h = peer.export();
        let p = probe(&s, Display::Wayland, &[]);
        ok(&apply(&p, "open", "c1", &h, true));
        assert_eq!(close(&s, &p, "c1", rel)["released"], rel);
        ok(&apply(&p, "open", "c2", &h, true));
        let c2 = chooser(&s, &p, "c2", true);
        let at = p.line_count();
        drop(peer);
        p.wait_json_from(at, "lost", |v| v["ev"] == "lost" && v["key"] == "c2");
        assert!(node(&s.tree(), c2.id).is_some());
        assert_eq!(close(&s, &p, "c2", true)["released"], false);
        // Once for the window that was open, and nothing for the one closed before, whether
        // or not its parent was released.
        let said = quit(p, rel);
        let lost: Vec<_> = said.iter().filter(|v| v["ev"] == "lost").collect();
        assert!(matches!(lost[..], [v] if v["key"] == "c2"), "{lost:?}");
    }
}

#[cfg(feature = "x11")]
struct X(RustConnection);
#[cfg(feature = "x11")]
impl X {
    fn new(s: &Session) -> Self {
        let d = s.xwayland().unwrap().1;
        Self(x11rb::connect(Some(&format!(":{d}"))).unwrap().0)
    }
    fn atom(&self, n: &str) -> u32 {
        self.0
            .intern_atom(false, n.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom
    }
    fn prop(&self, w: u32, name: u32, ty: u32) -> Vec<u32> {
        let r = self
            .0
            .get_property(false, w, name, ty, 0, 64)
            .unwrap()
            .reply()
            .unwrap();
        r.value32().into_iter().flatten().collect()
    }
    fn tr(&self, w: u32) -> Vec<u32> {
        self.prop(
            w,
            AtomEnum::WM_TRANSIENT_FOR.into(),
            AtomEnum::WINDOW.into(),
        )
    }
    fn atoms(&self, w: u32, n: &str) -> Vec<u32> {
        self.prop(w, self.atom(n), AtomEnum::ATOM.into())
    }
    fn wait_modal(&self, w: u32, on: bool) {
        let m = self.atom("_NET_WM_STATE_MODAL");
        wait_until("modal", || {
            self.atoms(w, "_NET_WM_STATE").contains(&m) == on
        });
    }
}

#[cfg(feature = "x11")]
fn xid_of(s: &Session, id: i64) -> u32 {
    u32::try_from(node(&s.tree(), id).unwrap()["window"].as_u64().unwrap()).unwrap()
}

#[cfg(feature = "x11")]
#[test]
#[ignore = "needs a private session: mise run test-platform"]
fn x11_transient_modal_late_reapply_and_invalid_parents() {
    let s = Session::start();
    let (peer, gone, wl) = (
        s.peer(Display::X11),
        s.peer(Display::X11),
        s.peer(Display::Wayland),
    );
    let par = peer.map("p4 x11").xid.unwrap();
    let handle = peer.export();
    gone.map("p4 gone");
    let stale = gone.export();
    drop(gone);
    wl.map("p4 wl");
    let wh = wl.export();

    let p = probe(&s, Display::X11, &[]);
    let x = X::new(&s);
    let dlg = x.atom("_NET_WM_WINDOW_TYPE_DIALOG");
    let modal = x.atom("_NET_WM_STATE_MODAL");

    for (k, is_m) in [("c1", true), ("c2", false)] {
        let v = apply(&p, "open", k, &handle, is_m);
        ok(&v);
        assert_eq!(v["system"], "X11");
        let w = chooser(&s, &p, k, true);
        wait_until("tr", || {
            node(&s.tree(), w.id).is_some_and(|n| {
                n["window_properties"]["transient_for"].as_u64() == Some(par.into())
            })
        });
        let xid = xid_of(&s, w.id);
        assert_eq!(
            (x.tr(xid), x.atoms(xid, "_NET_WM_WINDOW_TYPE")),
            (vec![par], vec![dlg])
        );
        x.wait_modal(xid, is_m);
    }

    let scr = &x.0.setup().roots[0];
    let pix = x.0.generate_id().unwrap();
    x.0.create_pixmap(scr.root_depth, pix, scr.root, 1, 1)
        .unwrap()
        .check()
        .unwrap();
    let (ph, rh) = (format!("x11:{pix:x}"), format!("x11:{:x}", scr.root));
    for (k, src, why, fb) in [
        ("b1", stale.as_str(), "BadXid", "Centred"),
        ("b2", wh.as_str(), "Mismatch", "Compositor"),
        ("b3", "", "NoParent", "Compositor"),
        ("b4", ph.as_str(), "BadXid", "Centred"),
        ("b5", rh.as_str(), "BadXid", "Centred"),
    ] {
        no(&apply(&p, "open", k, src, true), why, fb);
        let xid = xid_of(&s, chooser(&s, &p, k, true).id);
        assert!(x.tr(xid).is_empty() && x.atoms(xid, "_NET_WM_WINDOW_TYPE") == [dlg]);
        assert!(!x.atoms(xid, "_NET_WM_STATE").contains(&modal));
    }

    let xid = xid_of(&s, chooser(&s, &p, "b3", true).id);
    let v = apply(&p, "reapply", "b3", &handle, true);
    assert!(v["parented"] == true && v["late"] == true && x.tr(xid) == [par]);
    x.wait_modal(xid, true);
    assert_eq!(apply(&p, "reapply", "b3", &handle, false)["late"], true);
    x.wait_modal(xid, false);
    assert_eq!(apply(&p, "reapply", "b3", "", true)["parented"], false);
    assert!(x.tr(xid).is_empty());
    x.wait_modal(xid, false);
    quit(p, true);
}
