// SPDX-License-Identifier: MIT

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc::unbounded_channel;
use zbus::OwnedVariant;

use super::event::{CommandLine, Event, Out, RevealMethod};
use super::forward::primary_gone;
use super::interfaces::{FileManager1, Pack, action};
use super::launch::{Activation, Launch, PlatformData};
use super::primary::Inbox;
use super::{AppId, Reveal};

fn launch() -> Launch {
    Launch {
        args: vec![
            "/usr/bin/demo".into(),
            OsString::from_vec(vec![b'n', 0xff, 0xfe]),
            OsString::new(),
        ],
        cwd: Some(PathBuf::from(OsString::from_vec(b"/tmp/caf\xe9".to_vec()))),
        activation: Activation {
            xdg_activation_token: Some("wl".into()),
            desktop_startup_id: Some("x11".into()),
        },
    }
}

#[test]
fn app_id_wire_launch_command_line_inbox_and_dbus_helpers() {
    let ok = AppId::new("org.example.my-app").map(|a| a.object_path());
    assert_eq!(ok.as_deref(), Ok("/org/example/my_app"));
    let long = format!("org.{}", "a".repeat(252));
    let bad = [
        "", "single", ".org.x", "org..x", "org.1x", "org.x y", "org.ä", &long,
    ];
    for s in bad {
        assert!(AppId::new(s).is_err(), "{s:?}");
    }

    let sent = launch();
    let wire = sent.wire_args();
    assert!(wire.iter().all(|a| a.last() == Some(&0)));
    assert_eq!(Launch::from_wire(wire, &sent.platform_data()), sent);
    let mut bad = PlatformData::new();
    bad.insert("activation-token".into(), OwnedVariant::from(7u32));
    bad.insert(
        "desktop-startup-id".into(),
        OwnedVariant::from(zbus::Str::from("")),
    );
    bad.insert("cwd".into(), OwnedVariant::from(true));
    let got = Launch::from_wire(vec![b"demo".to_vec()], &bad);
    assert!(got.args == ["demo"] && got.activation.is_empty() && got.cwd.is_none());

    assert_eq!(sent.activation.token_for(true), Some("wl"));
    assert_eq!(sent.activation.token_for(false), Some("x11"));
    let x11 = Activation {
        xdg_activation_token: None,
        desktop_startup_id: Some("x11".into()),
    };
    assert_eq!(
        (x11.token_for(true), Activation::default().token_for(false)),
        (Some("x11"), None)
    );

    let (tx, mut rx) = unbounded_channel();
    let mut cmd = CommandLine::remote(launch(), tx.clone());
    assert!(cmd.is_remote());
    cmd.print("o");
    cmd.print_err("e");
    cmd.set_exit_status(2);
    drop(cmd);
    CommandLine::remote(launch(), tx.clone()).exit(3);
    drop(CommandLine::remote(launch(), tx));
    let mut seen = Vec::new();
    while let Ok(out) = rx.try_recv() {
        seen.push(match out {
            Out::Print(t) => format!("o:{t}"),
            Out::PrintErr(t) => format!("e:{t}"),
            Out::Exit(s) => format!("x:{s}"),
        });
    }
    assert_eq!(seen, ["o:o", "e:e", "x:2", "x:3", "x:0"]);
    let (tx, rx) = unbounded_channel();
    drop(rx);
    let dead = CommandLine::remote(launch(), tx);
    dead.print("x");
    dead.exit(1);
    let st = Arc::new(AtomicI32::new(0));
    let local = CommandLine::local(launch(), st.clone());
    assert!(!local.is_remote());
    local.exit(4);
    assert_eq!(st.load(Ordering::Relaxed), 4);

    let inbox = Arc::new(Inbox::default());
    inbox.deliver(Event::Activate(Activation::default()));
    let fm = FileManager1 {
        inbox: inbox.clone(),
    };
    let uris = || vec!["file:///b/2".to_owned(), "file:///a/1".to_owned()];
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(async {
        fm.show_folders(uris(), String::new()).await;
        fm.show_items(uris(), "tok".into()).await;
        fm.show_item_properties(uris(), String::new()).await;
    });
    let (ev, rev) = (
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(Mutex::new(Vec::new())),
    );
    let (e_out, r_out) = (ev.clone(), rev.clone());
    inbox.attach(Box::new(move |e| match e {
        Event::Activate(_) => e_out.lock().unwrap().push("act".into()),
        Event::Action { name, .. } => e_out.lock().unwrap().push(name),
        Event::Reveal(r) => r_out.lock().unwrap().push(r),
        _ => {}
    }));
    let act = Event::Action {
        name: "quit".into(),
        parameter: None,
        activation: Activation::default(),
    };
    inbox.deliver(act);
    assert_eq!(*ev.lock().unwrap(), ["act", "quit"]);
    let mk = |method, sid: &str| Reveal {
        method,
        uris: uris(),
        startup_id: sid.into(),
    };
    assert_eq!(
        *rev.lock().unwrap(),
        [
            mk(RevealMethod::Folders, ""),
            mk(RevealMethod::Items, "tok"),
            mk(RevealMethod::ItemProperties, "")
        ]
    );

    const E: &str = "org.freedesktop.DBus.Error.";
    for (suffix, text, gone) in [
        ("ServiceUnknown", "", true),
        ("NameHasNoOwner", "", true),
        ("UnknownObject", "", true),
        ("NoReply", "Remote peer disconnected", true),
        ("NoReply", "Did not receive a reply", false),
        ("Failed", "disconnected", false),
    ] {
        assert_eq!(
            primary_gone(&format!("{E}{suffix}"), text),
            gone,
            "{suffix}"
        );
    }

    let (accepted, data) = (["go".to_owned()], PlatformData::new());
    let err = action(&accepted, "quit".into(), Vec::new(), &data, Pack::Tuple);
    assert!(matches!(err, Err(zbus::fdo::Error::InvalidArgs(m)) if m.contains("quit")));
    let sig = |vals, pack| match action(&accepted, "go".into(), vals, &data, pack).unwrap() {
        Event::Action { parameter, .. } => parameter.map(|p| p.value_signature().to_string()),
        other => panic!("{other:?}"),
    };
    let s = || OwnedVariant::from(zbus::Str::from("s".to_owned()));
    let two = || vec![s(), OwnedVariant::from(7u32)];
    assert_eq!(sig(Vec::new(), Pack::Tuple), None);
    assert_eq!(sig(vec![s()], Pack::Tuple).as_deref(), Some("s"));
    assert_eq!(sig(two(), Pack::Tuple).as_deref(), Some("(su)"));
    assert_eq!(sig(two(), Pack::First).as_deref(), Some("s"));
}
