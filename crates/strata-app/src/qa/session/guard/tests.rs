// SPDX-License-Identifier: MIT

use std::{
    io::{Read as _, Write as _},
    os::unix::net::UnixListener,
    path::Path,
};

use serde_json::json;

use super::{admit, headless, private};

fn out(name: &str, active: bool) -> serde_json::Value {
    json!({ "name": name, "active": active, "rect": { "x": 0, "y": 0, "width": 1440, "height": 900 } })
}

fn answering(socket: &Path, outputs: serde_json::Value) -> std::thread::JoinHandle<()> {
    let listener = UnixListener::bind(socket).unwrap();
    std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut h = [0; 14];
        s.read_exact(&mut h).unwrap();
        let len = u32::from_ne_bytes(h[6..10].try_into().unwrap()) as usize;
        s.read_exact(&mut vec![0; len]).unwrap();
        let reply = outputs.to_string();
        let mut msg = b"i3-ipc".to_vec();
        msg.extend(u32::try_from(reply.len()).unwrap().to_ne_bytes());
        msg.extend(&h[10..14]);
        msg.extend(reply.as_bytes());
        s.write_all(&msg).unwrap();
    })
}

#[test]
fn guard_admits_only_private_headless_sway_sessions() {
    assert_eq!(headless(&json!([out("HEADLESS-1", true)])), Ok((1440, 900)));
    for bad in [
        json!([out("DP-1", true)]),
        json!([out("HEADLESS-1", true), out("eDP-1", false)]),
    ] {
        assert!(headless(&bad).unwrap_err().contains("not a headless one"));
    }
    assert!(headless(&json!([])).is_err());

    let env = |bus: &str| {
        [
            ("XDG_RUNTIME_DIR", Some("/tmp/s1".into())),
            ("WAYLAND_DISPLAY", Some("wayland-1".into())),
            ("DBUS_SESSION_BUS_ADDRESS", Some(bus.into())),
        ]
    };
    assert_eq!(private(&env("unix:path=/tmp/s1/bus")), Ok(()));
    assert_eq!(private(&[("DBUS_SESSION_BUS_ADDRESS", None)]), Ok(()));
    assert!(
        private(&env("unix:path=/run/user/1000/bus"))
            .unwrap_err()
            .starts_with("DBUS_SESSION_BUS_ADDRESS=")
    );

    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("sway-ipc.sock");
    let session = |n: &str| match n {
        "SWAYSOCK" => Some(sock.display().to_string()),
        "XDG_RUNTIME_DIR" => Some(dir.path().display().to_string()),
        _ => None,
    };

    let t = answering(&sock, json!([out("DP-1", true)]));
    assert!(admit(session).err().unwrap().contains("not a headless one"));
    t.join().unwrap();

    std::fs::remove_file(&sock).unwrap();
    let t = answering(&sock, json!([out("HEADLESS-1", true)]));
    assert_eq!(admit(session).ok().unwrap().screen, (1440, 900));
    t.join().unwrap();

    assert!(admit(|n| (n != "SWAYSOCK").then(|| "/tmp/strata".into())).is_err());
}
