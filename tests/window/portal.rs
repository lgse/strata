// SPDX-License-Identifier: MIT

use super::{Display, Proc, Session, suppress_prompts};

const PORTAL: &str = "org.freedesktop.impl.portal.desktop.strata";

fn request(s: &Session, token: &str, parent: &str) -> Proc {
    let mut call = s.command("gdbus", Display::None);
    call.args([
        "call",
        "--session",
        "--dest",
        PORTAL,
        "--object-path",
        "/org/freedesktop/portal/desktop",
        "--method",
        "org.freedesktop.impl.portal.FileChooser.OpenFile",
        &format!("/org/freedesktop/portal/desktop/request/test/{token}"),
        "org.example.Test",
        parent,
        token,
        "{}",
    ]);
    s.spawn(token, call)
}

fn cancelled(mut call: Proc) {
    assert!(call.wait_exit().success(), "OpenFile call failed");
    let lines = call.lines();
    assert!(
        matches!(&lines[..], [reply] if reply.starts_with("(uint32 1,")),
        "{lines:?}"
    );
}

#[test]
#[ignore = "needs a private session: mise run test-platform window::portal"]
fn losing_a_mapped_parent_cancels_only_its_chooser() {
    let s = Session::start();
    suppress_prompts(&s);
    let mut cmd = s.command(env!("CARGO_BIN_EXE_strata"), Display::Wayland);
    cmd.arg("--portal");
    let daemon = s.spawn("portal", cmd);
    let mut wait = s.command("gdbus", Display::None);
    wait.args(["wait", "--session", "--timeout", "10", PORTAL]);
    assert!(
        s.spawn("ready", wait).wait_exit().success(),
        "portal not ready"
    );

    let first = s.peer(Display::Wayland);
    first.map("First parent");
    let export = first.export();
    let open = request(&s, "First", &export);
    let child = s.wait_window_where("first chooser", |w| {
        w.pid == daemon.pid() && w.title == "First" && w.focused
    });
    let second = s.peer(Display::Wayland);
    second.map("Second parent");
    let other = request(&s, "Second", &second.export());
    let sibling = s.wait_window_where("second chooser", |w| {
        w.pid == daemon.pid() && w.id != child.id && w.title == "Second" && w.focused
    });
    drop(first);
    cancelled(open);
    s.focus(&sibling);
    s.input().key("Escape");
    cancelled(other);
    drop(second);

    // Initial rejection is not loss of a successfully attached parent.
    for (token, parent) in [
        ("Stale", export.as_str()),
        ("Malformed", "wayland:"),
        ("None", ""),
    ] {
        let call = request(&s, token, parent);
        s.wait_window_where(token, |w| {
            w.pid == daemon.pid() && w.title == token && w.focused
        });
        s.input().key("Escape");
        cancelled(call);
    }
}
