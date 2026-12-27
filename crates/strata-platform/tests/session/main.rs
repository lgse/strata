// SPDX-License-Identifier: MIT
#![allow(
    dead_code,
    clippy::unwrap_used,
    reason = "session test helpers are shared across feature-gated modules and panic on failure"
)]

#[path = "../support/mod.rs"]
mod support;

mod w3;
mod wake;

#[cfg(feature = "_transfer")]
mod p0;
#[cfg(feature = "dnd")]
mod p1;
#[cfg(feature = "clipboard")]
mod p2;
#[cfg(feature = "foreign-parent")]
mod p4;
#[cfg(feature = "single-instance")]
mod p8;

use serde_json::{Value, json};
use strata_test_peer::protocol::{Event, Offer, Selection, Via, fnv1a64};

use support::{Display, Peer, Proc, Session, Window};

pub(crate) const CLIP: Selection = Selection::Clipboard;
pub(crate) const PRIM: Selection = Selection::Primary;
pub(crate) const DC: Via = Via::DataControl;
pub(crate) const DD: Via = Via::DataDevice;
pub(crate) const X11: Via = Via::X11;
pub(crate) const UTF8: &str = "text/plain;charset=utf-8";
pub(crate) const PNG: &str = "image/png";

pub(crate) fn wait_until(what: &str, mut pred: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + support::timeout();
    while !pred() {
        assert!(std::time::Instant::now() < end, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

pub(crate) fn wait_layout(app: &Proc, w: &Window) {
    let (cw, ch) = (w.content.width, w.content.height);
    app.wait_json("layout", |v| {
        v["ev"] == "layout"
            && (v["w"].as_f64().unwrap_or(0.0) - cw).abs() < 1.0
            && (v["h"].as_f64().unwrap_or(0.0) - ch).abs() < 1.0
    });
}

pub(crate) fn threads_named(pid: u32, name: &str) -> usize {
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|t| {
            std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim_end() == name)
        })
        .count()
}

pub(crate) fn fnv(o: &Offer) -> String {
    fnv1a64(&o.data.bytes().unwrap())
}

pub(crate) fn mimes_owned(o: &[Offer]) -> Vec<String> {
    o.iter().map(|x| x.mime.clone()).collect()
}

pub(crate) fn wait_targets(peer: &Peer, sel: Selection, via: Via, want: Option<&[String]>) {
    wait_until("targets", || {
        peer.sync();
        match (want, peer.targets(sel, via)) {
            (Some(w), Some(g)) => w.iter().all(|m| g.contains(m)),
            (None, None) => true,
            (None, Some(g)) => g.is_empty(),
            (Some(_), None) => false,
        }
    });
}

pub(crate) fn focus_peer(s: &Session, peer: &Peer, w: &Window) {
    s.focus(w);
    peer.wait_event("focus", |e| matches!(e, Event::Focus { focused: true }));
}

pub(crate) struct JsonApp {
    pub(crate) proc: Proc,
    pub(crate) win: Window,
    pub(crate) att: Value,
}

impl JsonApp {
    pub(crate) fn start(
        s: &Session,
        bin: &str,
        title: &str,
        disp: Display,
        args: &[&str],
        also: &[Display],
    ) -> Self {
        let mut cmd = s.command(support::example(bin), disp);
        for d in also {
            cmd.envs(s.env(*d));
        }
        cmd.args(["--title", title]).args(args);
        Self::spawn(s, bin, cmd)
    }
    pub(crate) fn spawn(s: &Session, bin: &str, cmd: std::process::Command) -> Self {
        let proc = s.spawn(bin, cmd);
        let att = proc.wait_json("attach", |v| {
            v["ev"] == "attached" || v["ev"] == "attach-error"
        });
        assert_eq!(att["ev"], "attached", "{att}");
        proc.wait_json("frame", |v| v["ev"] == "frame");
        let win = s.wait_window(proc.pid());
        wait_layout(&proc, &win);
        Self { proc, win, att }
    }
    pub(crate) fn send(&self, cmd: Value) -> usize {
        let m = self.proc.line_count();
        self.proc.send_line(&cmd.to_string());
        m
    }
    pub(crate) fn wait(&self, at: usize, pred: impl Fn(&Value) -> bool) -> Value {
        self.proc.wait_json_from(at, "ev", pred).1
    }
    pub(crate) fn ev(&self, at: usize, name: &str) -> Value {
        self.wait(at, |v| v["ev"] == name)
    }
    pub(crate) fn runs(&self, mime: &str) -> usize {
        self.proc
            .lines()
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["ev"] == "writer" && v["mime"] == mime)
            .count()
    }
    pub(crate) fn assert_runs(&self, mime: &str, n: usize) {
        wait_until(mime, || self.runs(mime) >= n);
        assert_eq!(self.runs(mime), n, "{mime}");
    }
    pub(crate) fn no_errors(&self, bad: &[&str]) {
        assert!(
            !self
                .proc
                .lines()
                .iter()
                .any(|l| bad.iter().any(|e| l.contains(e)))
        );
    }
    pub(crate) fn quit(mut self, cmd: &str, bad: &[&str]) -> Value {
        let at = self.send(json!({ "cmd": cmd }));
        let down = self.ev(at, "shutdown");
        assert!(self.proc.wait_exit().success());
        self.no_errors(bad);
        down
    }
    pub(crate) fn peer_beside(&mut self, s: &Session, disp: Display) -> (Peer, Window) {
        let peer = s.peer(disp);
        peer.map("peer");
        let pid = peer.pid();
        let ws = s.wait_windows(&[self.proc.pid(), pid]);
        self.win = ws
            .iter()
            .find(|w| w.pid == self.proc.pid())
            .unwrap()
            .clone();
        wait_layout(&self.proc, &self.win);
        (peer, ws.into_iter().find(|w| w.pid == pid).unwrap())
    }
}
