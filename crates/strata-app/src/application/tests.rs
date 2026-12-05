// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    ffi::OsString,
    os::unix::{ffi::OsStringExt, fs::PermissionsExt},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;
use strata_fs::{
    adapters::RevealRequest,
    app::{Browser, BrowserEvent},
};
use strata_platform::single_instance::{
    Activation, CommandLine, Event, Launch, Reveal, RevealMethod,
};
use strata_test_support::{capture_logs, captured_event};

use super::{
    Asked, Opening, heard, openings, queue_first, queue_with, revealed, take, take_asked,
    unlock_target,
};
use crate::{
    host::offscreen::Offscreen,
    launch::Initial,
    properties,
    sidebar::unlock_argument::UnlockTarget,
    test_support::{PATIENCE, folder_of, hosted, send_key},
};

const MODULE: &str = "application::tests";

fn argv(list: &[&[u8]]) -> Vec<OsString> {
    std::iter::once(&b"strata"[..])
        .chain(list.iter().copied())
        .map(|a| OsString::from_vec(a.to_vec()))
        .collect()
}
fn arg(path: impl Into<PathBuf>) -> Opening {
    Opening::Argument(Location::local(path.into()))
}
fn sel(host: &Offscreen) -> Vec<Location> {
    host.app()
        .browser()
        .selected_entries()
        .into_iter()
        .map(|e| e.location)
        .collect()
}

fn reload_and_settle(host: &mut Offscreen, listed: &Rc<Cell<usize>>) {
    let before = listed.get();
    let b = host.app().browser.clone();
    host.runtime().update(move |_, _| b.reload_active());
    assert!(host.run_until(PATIENCE, |_| listed.get() > before));
    host.run_until(Duration::from_millis(200), |_| false);
}

fn close_props(host: &mut Offscreen) {
    while host.turn() {}
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    assert!(host.run_until(PATIENCE, |h| properties::shown_location(h.app()).is_none()));
}

fn open_dir(host: &mut Offscreen, dir: &Location) {
    host.app().open(dir.clone());
    assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(dir)));
}

#[test]
fn cli_openings_unlock_targets_and_reveal_grouping() {
    let cwd = Path::new("/srv/launch");
    let sdb1 = || Opening::Unlock(UnlockTarget::parse("/dev/sdb1").unwrap());
    let non_utf8 = PathBuf::from(OsString::from_vec(b"/srv/launch/caf\xe9".to_vec()));
    type Case<'a> = (&'a [&'a [u8]], bool, Vec<Opening>);
    let cases: &[Case<'_>] = &[
        (&[], false, vec![Opening::Plain]),
        (&[], true, vec![Opening::Present]),
        (
            &[b"first", b"/srv/second"],
            true,
            vec![arg("/srv/launch/first"), arg("/srv/second")],
        ),
        (&[b"caf\xe9"], true, vec![arg(non_utf8)]),
        (&[b"file:///srv/third"], false, vec![arg("/srv/third")]),
        (
            &[b"--unknown", b"--", b"-dashed", b"--"],
            true,
            vec![arg("/srv/launch/-dashed"), arg("/srv/launch/--")],
        ),
        (&[b"--unknown"], false, vec![Opening::Plain]),
        (&[b"--unlock-volume", b"/dev/sdb1"], true, vec![sdb1()]),
        (&[b"--unlock-volume=/dev/sdb1"], true, vec![sdb1()]),
        (
            &[
                b"--unlock-volume",
                b"/dev/sda1",
                b"--unlock-volume=/dev/sdb1",
            ],
            true,
            vec![sdb1()],
        ),
        (
            &[b"--", b"--unlock-volume=/dev/sdb1"],
            true,
            vec![arg("/srv/launch/--unlock-volume=/dev/sdb1")],
        ),
    ];
    for (args, handed, exp) in cases {
        assert_eq!(openings(&argv(args), Some(cwd), *handed), *exp, "{args:?}");
    }
    for bad in [
        &[
            &b"--unlock-volume"[..],
            &b"/dev/sda1"[..],
            &b"--unlock-volume=/dev/sdb\xff"[..],
        ][..],
        &[
            b"--unlock-volume",
            b"/dev/sda1",
            b"--unlock-volume",
            b"/dev/sdb\xff",
        ],
    ] {
        assert_eq!(unlock_target(&argv(bad)), None);
    }

    let rev = |dir: &str, items: &[&str], properties| {
        Opening::Reveal(RevealRequest {
            directory: Location::local(dir),
            selection: items.iter().map(Location::local).collect(),
            properties,
        })
    };
    let call = |method, uris: &[&str]| Reveal {
        method,
        uris: uris.iter().map(|u| (*u).to_owned()).collect(),
        startup_id: String::new(),
    };
    assert_eq!(
        revealed(&call(
            RevealMethod::Folders,
            &["file:///srv/a", "file:///srv/b"]
        )),
        vec![rev("/srv/a", &[], false), rev("/srv/b", &[], false)]
    );
    assert_eq!(
        revealed(&call(
            RevealMethod::Items,
            &["file:///srv/a/1", "file:///srv/b/2", "file:///srv/a/3"]
        )),
        vec![
            rev("/srv/a", &["/srv/a/1", "/srv/a/3"], false),
            rev("/srv/b", &["/srv/b/2"], false)
        ]
    );
    assert_eq!(
        revealed(&call(RevealMethod::ItemProperties, &["file:///srv/a/1"])),
        vec![rev("/srv/a", &["/srv/a/1"], true)]
    );
}

#[test]
fn request_queue_ordering_and_activation_token_propagation() {
    let asked = |opening, token: Option<&str>| Asked {
        opening,
        token: token.map(str::to_owned),
    };
    let _ = take_asked();
    queue_with([arg("/srv/later")], Some("later-token"));
    queue_first([
        asked(Opening::Plain, Some("first-token")),
        asked(arg("/srv/own"), None),
    ]);
    assert_eq!(
        take_asked(),
        vec![
            asked(Opening::Plain, Some("first-token")),
            asked(arg("/srv/own"), None),
            asked(arg("/srv/later"), Some("later-token"))
        ]
    );
    queue_with([arg("/srv/offscreen")], Some("ignored"));
    assert!(take() == vec![arg("/srv/offscreen")] && take().is_empty());

    let tok = |t: &str| Activation {
        xdg_activation_token: Some(t.to_owned()),
        desktop_startup_id: None,
    };
    let rev_ev = |sid: &str| {
        Event::Reveal(Reveal {
            method: RevealMethod::Folders,
            uris: vec!["file:///srv/a".into()],
            startup_id: sid.into(),
        })
    };
    let cmd_ev = |args: Vec<OsString>, activation| {
        Event::CommandLine(CommandLine::unanswered(Launch {
            args,
            cwd: Some(PathBuf::from("/")),
            activation,
        }))
    };
    let (fa, fb) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let both = vec![OsString::from("strata"), fa.path().into(), fb.path().into()];
    let folder_rev = Opening::Reveal(RevealRequest {
        directory: Location::local("/srv/a"),
        selection: Vec::new(),
        properties: false,
    });

    for ev in [
        cmd_ev(both, tok("term")),
        cmd_ev(vec![OsString::from("strata")], Activation::default()),
        Event::Open {
            uris: vec![format!("file://{}", fa.path().display())],
            hint: String::new(),
            activation: tok("menu"),
        },
        Event::Activate(tok("launcher")),
        Event::Activate(Activation::default()),
        rev_ev("browser"),
        rev_ev(""),
    ] {
        heard(ev);
    }
    assert_eq!(
        take_asked(),
        vec![
            asked(arg(fa.path()), Some("term")),
            asked(arg(fb.path()), Some("term")),
            asked(Opening::Plain, None),
            asked(arg(fa.path()), Some("menu")),
            asked(Opening::Present, Some("launcher")),
            asked(Opening::Present, None),
            asked(folder_rev.clone(), Some("browser")),
            asked(folder_rev, None),
        ]
    );
}

#[test]
fn unresolvable_launch_targets_queue_redacted_unavailable_openings() {
    let cwd = Path::new("/srv/launch");
    let unavail = |target: &str| Opening::Unavailable(target.into());
    type Case<'a> = (&'a [&'a [u8]], bool, Vec<Opening>);
    let cases: &[Case<'_>] = &[
        (
            &[b"smb://[usb:001,002]/"],
            false,
            vec![unavail("smb://[usb:001,002]/")],
        ),
        (
            &[b"smb://[usb:001,002]/"],
            true,
            vec![unavail("smb://[usb:001,002]/")],
        ),
        (&[b"mtp://[]/"], false, vec![unavail("mtp://[]/")]),
        (
            &[b"gphoto2://u:p@[usb:001,004]/"],
            true,
            vec![unavail("gphoto2://[usb:001,004]/")],
        ),
        (
            &[
                b"/srv/valid",
                b"smb://user:secret@[usb:001,002]/My Share?tok=1#f",
            ],
            false,
            vec![arg("/srv/valid"), unavail("smb://[usb:001,002]/My Share")],
        ),
    ];
    for (args, handed, exp) in cases {
        assert_eq!(openings(&argv(args), Some(cwd), *handed), *exp, "{args:?}");
    }

    let logs = capture_logs(|| {
        let _ = take_asked();
        heard(Event::Open {
            uris: vec!["smb://alice:s3cret@[usb:001,002]/My Share?tok=1#frag".into()],
            hint: String::new(),
            activation: Activation {
                xdg_activation_token: Some("menu".to_owned()),
                desktop_startup_id: None,
            },
        });
        assert_eq!(
            take_asked(),
            vec![Asked {
                opening: unavail("smb://[usb:001,002]/My Share"),
                token: Some("menu".to_owned()),
            }]
        );
    });
    let warn = captured_event(&logs, "unresolvable launch target");
    assert!(
        warn.split_whitespace().next() == Some("WARN")
            && warn.contains("smb://[usb:001,002]/My Share")
            && ["alice", "s3cret", "tok", "frag"]
                .iter()
                .all(|secret| !logs.contains(secret)),
        "{logs}"
    );
}

#[test]
fn argument_and_reveal_properties_lifecycle() {
    hosted(
        MODULE,
        "argument_and_reveal_properties_lifecycle",
        |mut host| {
            let (folder, elsewhere, locked) = (
                folder_of(&["file.txt", "other.txt"]),
                folder_of(&["elsewhere.txt"]),
                folder_of(&["locked.txt"]),
            );
            let root = folder.path();
            std::fs::create_dir(root.join("inner")).unwrap();
            std::os::unix::fs::symlink(root.join("gone.txt"), root.join("dangling.txt")).unwrap();
            let alike =
                |b: u8| root.join(OsString::from_vec([b"alike-", &[b][..], b".txt"].concat()));
            for b in [0xe8, 0xe9] {
                std::fs::write(alike(b), "alike").unwrap();
            }
            let (here, away) = (Location::local(root), Location::local(elsewhere.path()));
            let (file, other) = (
                Location::local(root.join("file.txt")),
                Location::local(root.join("other.txt")),
            );

            let (listed, failed) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new(false)));
            let (hl, hf) = (listed.clone(), failed.clone());
            host.app().browser.observe(move |e| match e {
                BrowserEvent::LoadFinished { .. } => hl.set(hl.get() + 1),
                BrowserEvent::LoadFailed { .. } => hf.set(true),
                _ => {}
            });

            // 1. Initial::Argument opens folder or selects regular/dangling/non-UTF-8 file in parent.
            for (path, shown, chosen) in [
                (
                    root.join("inner"),
                    Location::local(root.join("inner")),
                    None,
                ),
                (
                    root.join("file.txt"),
                    here.clone(),
                    Some(root.join("file.txt")),
                ),
                (
                    root.join("dangling.txt"),
                    here.clone(),
                    Some(root.join("dangling.txt")),
                ),
                (alike(0xe9), here.clone(), Some(alike(0xe9))),
            ] {
                let want: Vec<_> = chosen.into_iter().map(Location::local).collect();
                host.app().open(away.clone());
                host.start(Initial::Argument(Location::local(&path)));
                assert!(
                    host.run_until(PATIENCE, |h| h.app().location() == Some(&shown)
                        && (want.is_empty() || sel(h) == want))
                );
            }

            // 2. Async reveal with properties=false vs true; in-place reveal avoids reload and stays closed on reload.
            let req = |item: &Location, props| RevealRequest {
                directory: here.clone(),
                selection: vec![item.clone()],
                properties: props,
            };
            for props in [false, true] {
                open_dir(&mut host, &away);
                host.start(Initial::Reveal(req(&file, props)));
                assert!(
                    host.run_until(PATIENCE, |h| h.app().location() == Some(&here)
                        && sel(h) == vec![file.clone()]
                        && (!props || properties::shown_location(h.app()) == Some(&file)))
                );
                assert_eq!(
                    properties::shown_location(host.app()).cloned(),
                    props.then(|| file.clone())
                );
                if props {
                    close_props(&mut host);
                }
            }
            let before = listed.get();
            host.start(Initial::Reveal(req(&file, true)));
            assert!(
                host.run_until(PATIENCE, |h| properties::shown_location(h.app())
                    == Some(&file))
            );
            assert_eq!((sel(&host), listed.get()), (vec![file.clone()], before));
            close_props(&mut host);
            reload_and_settle(&mut host, &listed);
            assert_eq!(properties::shown_location(host.app()), None);

            // 3. Leaving reveal before listing cancels pending Properties; ShowItems disarms ShowItemProperties.
            open_dir(&mut host, &away);
            let (r, gone) = (req(&file, true), away.clone());
            host.runtime().update(move |app, _| {
                app.start(Initial::Reveal(r));
                app.browser.navigate_location(gone, true);
            });
            assert!(host.run_until(PATIENCE, |h| h.app().location() == Some(&away)));
            open_dir(&mut host, &here);
            host.run_until(Duration::from_millis(200), |_| false);
            assert_eq!(properties::shown_location(host.app()), None);

            open_dir(&mut host, &away);
            let (r1, r2) = (req(&file, true), req(&other, false));
            host.runtime().update(move |app, _| {
                app.start(Initial::Reveal(r1));
                app.start(Initial::Reveal(r2));
            });
            assert!(
                host.run_until(PATIENCE, |h| h.app().location() == Some(&here)
                    && sel(h) == vec![other.clone()])
            );
            host.run_until(Duration::from_millis(200), |_| false);
            assert_eq!(properties::shown_location(host.app()), None);

            // 4. Unreadable reveal consumes pending Properties on failed load.
            let (ldir, lfile) = (
                Location::local(locked.path()),
                Location::local(locked.path().join("locked.txt")),
            );
            std::fs::set_permissions(locked.path(), std::fs::Permissions::from_mode(0o000))
                .unwrap();
            host.start(Initial::Reveal(RevealRequest {
                directory: ldir.clone(),
                selection: vec![lfile],
                properties: true,
            }));
            let unreadable = host.run_until(PATIENCE, |_| failed.get());
            std::fs::set_permissions(locked.path(), std::fs::Permissions::from_mode(0o755))
                .unwrap();
            assert!(unreadable && host.app().location() == Some(&ldir));
            reload_and_settle(&mut host, &listed);
            assert!(
                Browser::focused_item(&host.app().browser).is_none()
                    && properties::shown_location(host.app()).is_none()
            );
        },
    );
}
