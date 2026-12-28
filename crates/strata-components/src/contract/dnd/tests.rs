// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use rune::{Cx, DragOperation, El, Env, Runtime, col, el, row};

use super::binder::drag_item;
use super::*;

const COPY: DropActions = DropActions::COPY;
const MOVE: DropActions = DropActions::MOVE;
const BOTH: DropActions = DropActions::COPY.union(DropActions::MOVE);
const PLAIN: (bool, bool) = (false, false);
const CTRL: (bool, bool) = (true, false);
const SHIFT: (bool, bool) = (false, true);
const CS: (bool, bool) = (true, true);

fn mods((ctrl, shift): (bool, bool)) -> Mods {
    Mods {
        ctrl,
        cmd: ctrl,
        shift,
        ..Mods::default()
    }
}

fn choose(
    m: (bool, bool),
    a: DropActions,
    v: VolumeRelation,
    x: CrossDevice,
) -> Option<DropAction> {
    choose_action(ActionInput::new(mods(m), a, v, x))
}

#[test]
fn action_selection_zone_matching_uris_and_drag_item() {
    use CrossDevice as X;
    use DropAction as A;
    use VolumeRelation as V;

    for x in [X::Copy, X::Move, X::Ask] {
        assert_eq!(choose(PLAIN, BOTH, V::Same, x), Some(A::Move));
        for v in [V::Same, V::Different, V::Unknown] {
            assert_eq!(choose(CTRL, BOTH, v, x), Some(A::Copy));
            assert_eq!(choose(SHIFT, BOTH, v, x), Some(A::Move));
            assert_eq!(choose(CS, BOTH, v, x), Some(A::Copy));
        }
    }
    for (m, offered, vol, cross, want) in [
        (PLAIN, COPY, V::Same, X::Ask, Some(A::Copy)),
        (CTRL, MOVE, V::Same, X::Ask, Some(A::Move)),
        (SHIFT, COPY, V::Same, X::Ask, Some(A::Copy)),
        (CS, MOVE, V::Different, X::Copy, Some(A::Move)),
        (PLAIN, BOTH, V::Different, X::Copy, Some(A::Copy)),
        (PLAIN, MOVE, V::Different, X::Copy, Some(A::Move)),
        (PLAIN, BOTH, V::Unknown, X::Move, Some(A::Move)),
        (PLAIN, COPY, V::Unknown, X::Move, Some(A::Copy)),
        (PLAIN, BOTH, V::Different, X::Ask, Some(A::Ask)),
        (PLAIN, DropActions::NONE, V::Same, X::Ask, None),
        (CTRL, DropActions::LINK, V::Same, X::Ask, None),
    ] {
        assert_eq!(choose(m, offered, vol, cross), want);
    }

    // DropZone default action hook, local drags, MIME types, and parameter matching.
    let zone: DropZone<()> = DropZone::new(|_, _, _| {});
    let files_offer = DropOffer::new(vec![URI_LIST.into()], BOTH);
    assert_eq!(zone.choose(&(), &files_offer, mods(PLAIN)), Some(A::Ask));
    assert_eq!(zone.choose(&(), &files_offer, mods(SHIFT)), Some(A::Move));
    let txt = DropOffer::new(vec!["text/plain".into()], BOTH);
    assert_eq!(zone.choose(&(), &txt, mods(PLAIN)), None);
    let linked = zone.clone().action(|_, _, _| Some(A::Link));
    assert_eq!(linked.choose(&(), &files_offer, mods(PLAIN)), Some(A::Link));

    let local = DropOffer::new(Vec::new(), BOTH).local(true);
    let png = DropOffer::new(vec!["text/html".into(), "image/png".into()], COPY);
    assert!(zone.accepts(&local) && !zone.clone().local(false).accepts(&local));
    assert!(!zone.accepts(&png) && zone.mime_types(&["image/png", URI_LIST]).accepts(&png));

    for (listed, offered, want) in [
        (
            "application/octet-stream",
            "application/octet-stream;name=\"a.jpg\"",
            true,
        ),
        ("text/plain", "text/plain;charset=utf-8", true),
        ("text/plain;charset=utf-8", "text/plain", false),
        (
            "text/plain;charset=utf-8",
            "text/plain;charset=latin1",
            false,
        ),
        ("text/plain", "text/plainer", false),
    ] {
        assert_eq!(names(listed, offered), want);
    }

    // URI list round-tripping, comments/CRLF, query/fragment, invalid URIs, and non-UTF-8 paths.
    let paths = [
        PathBuf::from("/home/me/a b.txt"),
        PathBuf::from("/srv/100%/Café déjà vu.md"),
        PathBuf::from("/tmp/#hash?q.txt"),
        PathBuf::from("relative/x.png"),
    ];
    let data = DropData::files(&paths);
    assert_eq!(
        data.uris(),
        [
            "file:///home/me/a%20b.txt",
            "file:///srv/100%25/Caf%C3%A9%20d%C3%A9j%C3%A0%20vu.md",
            "file:///tmp/%23hash%3Fq.txt",
            "file:relative/x.png",
        ]
    );
    assert_eq!(data.file_paths(), paths);

    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let raw = std::path::Path::new(std::ffi::OsStr::from_bytes(b"/tmp/\xff\xfe.bin"));
        let uri = file_uri(raw);
        assert_eq!(uri, "file:///tmp/%FF%FE.bin");
        assert_eq!(uri_to_path(&uri).as_deref(), Some(raw));
    }

    let list = b"# comment\r\nfile:///a\r\n\r\nhttps://example.com/x\nFILE://localhost/b%2Fc\n";
    assert_eq!(
        parse_uri_list(list),
        [
            "file:///a",
            "https://example.com/x",
            "FILE://localhost/b%2Fc"
        ]
    );
    let raw_data = DropData::new(vec![DropItem::new(URI_LIST, list.to_vec())]);
    assert_eq!(
        raw_data.file_paths(),
        [PathBuf::from("/a"), PathBuf::from("/b/c")]
    );
    for (u, want) in [
        ("file:/etc/hosts", "/etc/hosts"),
        ("file:///a/b.txt?x=1", "/a/b.txt"),
        ("file:///a/b.txt#top", "/a/b.txt"),
        ("file:///a/%3F%23.txt", "/a/?#.txt"),
    ] {
        assert_eq!(uri_to_path(u), Some(PathBuf::from(want)));
    }
    for bad in [
        "https://example.com/a",
        "file://server/share/a",
        "file:///bad%zzescape",
        "file:///cut%2",
        "file:///sign%+1",
        "file:///nul%00byte",
        "file://",
        "file:?query",
    ] {
        assert_eq!(uri_to_path(bad), None, "{bad}");
    }

    // DragPayload -> rune DragItem conversion.
    let payload = DragPayload::new(
        vec![EntryId::new(1), EntryId::new(2)],
        vec!["file:///a/b.txt".into(), "https://example.com/".into()],
    );
    let item = drag_item(payload.clone()).unwrap();
    assert_eq!(item.paths(), [PathBuf::from("/a/b.txt")]);
    assert_eq!(item.plain_text(), Some("https://example.com/"));
    assert!(
        item.offers(DragOperation::Copy) && item.allows_move() && !item.offers(DragOperation::Link)
    );
    assert!(
        drag_item(payload.clone().actions(DropActions::LINK))
            .unwrap()
            .offers(DragOperation::Link)
    );
    assert!(drag_item(payload.actions(DropActions::NONE)).is_none());
    assert!(drag_item(DragPayload::new(vec![EntryId::new(1)], Vec::new())).is_none());
}

#[test]
fn native_drag_replays_complete_uri_list_for_hover_and_drop() {
    let uris = [
        "sftp://host/a%20b",
        "file:///tmp/c",
        "smb://host/share/d",
        "trash:///e",
    ];
    let payload = DragPayload::new(Vec::new(), uris.map(String::from).into());
    let item = drag_item(payload).expect("mixed selection");
    let producer = item.lazy_data_for(URI_LIST).expect("lazy URI offer");
    for _ in 0..2 {
        let mut bytes = Vec::new();
        producer.write_to(&mut bytes).expect("read URI list");
        assert_eq!(parse_uri_list(&bytes), uris);
    }
    for invalid in [
        "sftp://host/a\nfile:///injected",
        "smb://host/\0",
        "#comment",
        "",
    ] {
        let payload = DragPayload::new(Vec::new(), vec!["file:///tmp/c".into(), invalid.into()]);
        assert!(drag_item(payload).is_none());
    }
}

#[derive(Default)]
struct Pane {
    log: Vec<String>,
    dropped: Vec<Dropped>,
    offers: Vec<(&'static str, u64, bool)>,
}

fn logging(key: &'static str) -> DropZone<Pane> {
    DropZone::new(move |s: &mut Pane, d: Dropped, _| {
        s.log.push(format!("{key} drop"));
        s.offers.push((key, d.offer.serial, d.offer.uris.is_some()));
        s.dropped.push(d);
    })
    .on_hover(move |s: &mut Pane, h, offer: &DropOffer, _| {
        s.log.push(format!("{key} {h:?}"));
        s.offers.push((key, offer.serial, offer.uris.is_some()));
    })
}

fn pane_view(_: &Pane, _: &mut Cx<Pane>) -> El {
    let dnd = Dnd::<Pane>::rune();
    let cell = |k: &'static str| el().key(k).size(100.0, 100.0);
    let r_zone = logging("row")
        .on_move(|s: &mut Pane, p, _| s.log.push(format!("row move {},{}", p.x, p.y)));
    let ref_zone = logging("refuse")
        .mime_types(&["image/png"])
        .on_reject(|s: &mut Pane, o, _| s.log.push(format!("refuse rejected {:?}", o.mime_types)));
    let pass_zone = logging("pass").mime_types(&["image/png"]);
    let veto_zone = logging("veto")
        .action(|_, _, _| None)
        .on_reject(|s: &mut Pane, o, _| s.log.push(format!("veto rejected {:?}", o.uris)));
    let qveto = logging("quiet-veto").action(|_, _, _| None);
    let cells = row()
        .child(dnd.drop_zone(cell("row"), r_zone))
        .child(dnd.drop_zone(cell("refuse"), ref_zone))
        .child(dnd.drop_zone(cell("pass"), pass_zone))
        .child(Dnd::none().drop_zone(cell("none"), logging("none")));
    let vetoes = row()
        .child(dnd.drop_zone(cell("veto"), veto_zone))
        .child(dnd.drop_zone(cell("quiet-veto"), qveto));
    let outer = el()
        .key("outer")
        .size(400.0, 300.0)
        .child(col().child(cells).child(vetoes));
    dnd.drop_zone(outer, logging("outer"))
}

fn files(names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(PathBuf::from).collect()
}

fn step(rt: &mut Runtime<Pane>, f: &mut u32) {
    *f += 1;
    rt.frame(f64::from(*f) / 60.0);
}

fn drop_at(rt: &mut Runtime<Pane>, f: &mut u32, names: &[&str], at: (f32, f32)) {
    rt.drag_files(files(names), Some(at));
    step(rt, f);
    rt.drop_files(files(names), Some(at));
    step(rt, f);
}

#[test]
fn rune_and_keyed_binders_routing_veto_and_serials() {
    let mk = || {
        let mut rt = Runtime::new(
            Pane::default(),
            pane_view,
            (400.0, 300.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt
    };

    // 1. Innermost hover/move/transition/drop & Delivered offer payload.
    let (mut rt, mut f) = (mk(), 0);
    rt.drag_files(files(&["/home/me/a b.txt"]), Some((10.0, 10.0)));
    step(&mut rt, &mut f);
    assert!(rt.drag_files_to(Some((60.0, 70.0))));
    step(&mut rt, &mut f);
    rt.drag_files_to(Some((50.0, 250.0)));
    step(&mut rt, &mut f);
    rt.drop_files(files(&["/home/me/a b.txt", "rel.png"]), Some((50.0, 250.0)));
    step(&mut rt, &mut f);
    assert_eq!(
        rt.state.log,
        [
            "row Accepting",
            "row move 10,10",
            "row move 60,70",
            "row Left",
            "outer Accepting",
            "outer Left",
            "outer drop"
        ]
    );
    let d = &rt.state.dropped[0];
    assert_eq!(d.data.uris(), ["file:///home/me/a%20b.txt", "file:rel.png"]);
    assert_eq!(d.offer.mime_types.as_ref(), [URI_LIST]);
    assert!(d.offer.actions == BOTH && !d.offer.local && d.data.local.is_none());
    assert_eq!(d.offer.uris.as_deref(), Some(d.data.uris().as_slice()));
    assert_eq!(d.point.map(|p| (p.x, p.y)), Some((50.0, 250.0)));

    // 2. Reject hook stops drag; quiet refusal & Dnd::none pass through; action veto & quiet veto never deliver.
    let outer_log = &["outer Accepting", "outer Left", "outer drop"][..];
    for (pt, want, dropped) in [
        (
            (150.0, 50.0),
            &[
                "refuse Rejecting",
                "refuse Left",
                r#"refuse rejected ["text/uri-list"]"#,
            ][..],
            0,
        ),
        ((250.0, 50.0), outer_log, 1),
        ((350.0, 50.0), outer_log, 1),
        (
            (50.0, 150.0),
            &[
                "veto Accepting",
                "veto Left",
                r#"veto rejected Some(["file:///a.txt"])"#,
            ][..],
            0,
        ),
        (
            (150.0, 150.0),
            &["quiet-veto Accepting", "quiet-veto Left"][..],
            0,
        ),
    ] {
        let (mut rt, mut f) = (mk(), 0);
        drop_at(&mut rt, &mut f, &["/a.txt"], pt);
        assert_eq!(rt.state.log, want);
        assert_eq!(rt.state.dropped.len(), dropped);
    }

    // 3. Serial uniqueness per drag, shared across hover/drop, fresh for hoverless drop & transition.
    let (mut rt, mut f) = (mk(), 0);
    drop_at(&mut rt, &mut f, &["/a"], (50.0, 50.0));
    drop_at(&mut rt, &mut f, &["/b"], (50.0, 50.0));
    let &[a0, a1, a2, b0, b1, b2] = rt.state.offers.as_slice() else {
        panic!()
    };
    assert!(a0.1 == a1.1 && a0.1 == a2.1 && b0.1 == b1.1 && b0.1 == b2.1 && a0.1 != b0.1);
    assert_eq!([a0.2, a1.2, a2.2], [false, false, true]);
    rt.drop_files(files(&["/c"]), Some((50.0, 50.0)));
    step(&mut rt, &mut f);
    let cs = rt.state.offers.last().unwrap().1;
    assert!(cs != a0.1 && cs != b0.1);
    rt.drag_files(files(&["/d"]), Some((50.0, 50.0)));
    step(&mut rt, &mut f);
    rt.drag_files_to(Some((50.0, 250.0)));
    step(&mut rt, &mut f);
    assert!(
        rt.state
            .offers
            .iter()
            .any(|(k, s, _)| *k == "outer" && *s != a0.1)
    );

    // 4. Keyed custom binder, rune keyed binder, and unkeyed custom binder.
    thread_local! {
        static HEARD: std::cell::RefCell<Vec<(&'static str, String, Option<String>)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    HEARD.with(|h| h.borrow_mut().clear());
    fn keyed_view(_: &Pane, _: &mut Cx<Pane>) -> El {
        let note = |w: &'static str, k: &ElementKey| {
            HEARD.with(|h| {
                h.borrow_mut()
                    .push((w, k.key().into(), k.scope().map(str::to_owned)))
            });
        };
        let dnd = Dnd::<Pane>::custom_keyed(
            move |el, k, _| {
                note("zone", k);
                el
            },
            move |el, k, _| {
                note("source", k);
                el
            },
        );
        let cell = || el().size(100.0, 100.0);
        let src = || DragSource::new(|_: &Pane| None);
        let scoped = ElementKey::new("row-7").within("list");
        col().child(
            row()
                .key("list")
                .child(dnd.drop_zone_keyed(cell(), "list-bg", logging("bg")))
                .child(dnd.drop_zone_keyed(cell(), scoped, logging("row")))
                .child(dnd.drag_source_keyed(cell(), "handle", src()))
                .child(dnd.drop_zone(cell().key("plain"), logging("plain")))
                .child(dnd.drag_source(cell().key("plain-source"), src())),
        )
    }
    let mut rt = Runtime::new(
        Pane::default(),
        keyed_view,
        (500.0, 100.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    let all = HEARD.with(|h| h.borrow().clone());
    let want = [
        ("zone", "list-bg".into(), None),
        ("zone", "row-7".into(), Some("list".into())),
        ("source", "handle".into(), None),
    ];
    assert!(!all.is_empty() && all.chunks(3).all(|c| c == want));
    let row7 = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("row-7"))
        .unwrap();
    assert!(row7.path.contains("list/"));

    let mut krt = Runtime::new(
        Pane::default(),
        |_, _| {
            let dnd = Dnd::<Pane>::rune();
            let row_z = logging("row")
                .on_move(|s: &mut Pane, p, _| s.log.push(format!("row move {},{}", p.x, p.y)));
            let inner = dnd.drop_zone_keyed(
                el().size(100.0, 100.0),
                ElementKey::new("row").within("outer"),
                row_z,
            );
            dnd.drop_zone_keyed(
                el().size(400.0, 300.0).child(inner),
                "outer",
                logging("outer"),
            )
        },
        (400.0, 300.0),
        Env::new(true, 1.0),
    );
    krt.frame(0.0);
    let mut f = 0;
    drop_at(&mut krt, &mut f, &["/a"], (50.0, 50.0));
    drop_at(&mut krt, &mut f, &["/b"], (50.0, 250.0));
    assert_eq!(
        krt.state.log,
        [
            "row Accepting",
            "row move 50,50",
            "row Left",
            "row drop",
            "outer Accepting",
            "outer Left",
            "outer drop"
        ]
    );

    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    let (c, d) = (count.clone(), count.clone());
    let custom = Dnd::<Pane>::custom(
        move |el, _| {
            c.set(c.get() + 1);
            el
        },
        move |el, _| {
            d.set(d.get() + 10);
            el
        },
    );
    let _ = custom.drop_zone_keyed(el(), "z", logging("z"));
    let _ = custom.drag_source_keyed(el(), "s", DragSource::new(|_: &Pane| None));
    assert_eq!(count.get(), 11);
}
