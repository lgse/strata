// SPDX-License-Identifier: MIT

use std::{borrow::Cow, path::Path, rc::Rc};

use rune::{ElementInfo, Key, KeyEvent, Mods};
use strata_components::{
    contract::{
        EntryId,
        dnd::{
            DragPayload, DropAction, DropActions, DropData, DropHover, DropItem, DropOffer,
            DropZone, Dropped, URI_LIST, file_uri,
        },
    },
    motion::LAYER as MOTION_LAYER,
    sidebar::{DropSite as SidebarDropSite, ItemId},
    tabs::{TabId, tab_key},
};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{CrossVolumeDropStrategy, VolumeRelation as FsVolumeRelation};
use strata_platform::dnd::{
    Actions as P1Actions, Dnd as P1Dnd, DragAction as P1Action, DropData as P1Data,
    DropOffer as P1Offer,
};

use crate::{
    App,
    commands::{On, Outcome, run},
    drop_dialog,
    error_dialog::{self, Error as DialogError},
    host::offscreen::Offscreen,
    shell::{
        self,
        tabs::{shown_tab, tab_browser},
    },
    test_support::{PATIENCE, fixture, hosted, send_key, view::idle},
};

const MODULE: &str = "dnd::tests";

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn open_listed(host: &mut Offscreen, folder: &Path) {
    host.app().open(Location::local(folder));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(host);
}

fn visible(host: &mut Offscreen, what: &str, pred: impl Fn(&ElementInfo) -> bool) -> [f32; 4] {
    host.runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && pred(el))
        .unwrap_or_else(|| panic!("missing {what}"))
        .visible
}

fn label_xy(host: &mut Offscreen, text: &str) -> (f32, f32) {
    let [x, y, w, h] = visible(host, text, |el| el.text.as_deref() == Some(text));
    (x + w.min(24.0) / 2.0, y + h / 2.0)
}

fn key_xy(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, h] = visible(host, key, |el| el.key.as_deref() == Some(key));
    (x + w / 2.0, y + h / 2.0)
}

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    host.turn();
}

fn esc_release(host: &mut Offscreen, at: (f32, f32)) {
    press(host, Key::Escape, Mods::default());
    host.runtime().pointer_up(at.0, at.1);
    host.turn();
    idle(host);
}

fn drag(host: &mut Offscreen, from: (f32, f32), to: (f32, f32), release: bool) {
    host.runtime().pointer_move(from.0, from.1);
    host.turn();
    host.runtime().pointer_down(from.0, from.1);
    host.turn();
    for s in 1..=6 {
        let t = s as f32 / 6.0;
        host.runtime()
            .pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        host.turn();
    }
    if release {
        host.runtime().pointer_up(to.0, to.1);
        host.turn();
    }
    idle(host);
}

fn drag_mods(host: &mut Offscreen, src: &str, dst: &str, start: Mods, drop: Mods) {
    host.modifiers(start);
    let (from, to) = (label_xy(host, src), label_xy(host, dst));
    drag(host, from, to, false);
    assert!(super::is_dragging(host.app()));
    if drop != start {
        host.modifiers(drop);
        host.turn();
    }
    host.runtime().pointer_up(to.0, to.1);
    host.turn();
    idle(host);
    host.modifiers(Mods::default());
}

fn wait_path(host: &mut Offscreen, path: &Path, exists: bool) {
    assert!(
        host.run_until(PATIENCE, |_| path.exists() == exists),
        "{} exists={exists}",
        path.display()
    );
    idle(host);
}

fn wait_loc(host: &mut Offscreen, expected: &Location) {
    assert!(
        host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            == Some(expected))
    );
    idle(host);
}

fn set_rel(host: &mut Offscreen, rel: Option<FsVolumeRelation>) {
    host.runtime()
        .update(move |app, _| app.dnd.volumes.set_test_relation(rel));
}

fn set_strategy(host: &mut Offscreen, strategy: CrossVolumeDropStrategy) {
    let val = strategy.as_str();
    host.runtime().update(move |app, _| {
        shell::saved(app).change(move |s| s.cross_volume_drop_strategy = val.into())
    });
    assert!(host.run_until(
        PATIENCE,
        |h| shell::preferences(h.app()).cross_volume_drop_strategy == val
    ));
    idle(host);
}

fn bind_p1(host: &mut Offscreen) -> P1Dnd<App> {
    let p1 = P1Dnd::new();
    let b = p1.clone();
    host.runtime().update(move |app, _| super::bind(app, b));
    idle(host);
    p1
}

fn ext_offer(path: &Path, actions: P1Actions, serial: u64) -> P1Offer {
    let uri = file_uri(path);
    let mut o = P1Offer::for_test(vec![URI_LIST.into()], actions, Some(Mods::default()));
    o.serial = serial;
    o.peeked
        .push((URI_LIST.into(), super::adapter::encode_uri_list(&[uri])));
    o
}

fn dwell(host: &mut Offscreen, secs: f64) {
    host.runtime().frame(secs);
    host.turn();
}

struct DragGuard;
impl DragGuard {
    fn set(p: DragPayload) -> Self {
        super::adapter::set_running(Some(p));
        Self
    }
}
impl Drop for DragGuard {
    fn drop(&mut self) {
        super::adapter::set_running(None);
    }
}

fn enter_offer(host: &mut Offscreen, p1: &P1Dnd<App>, offer: P1Offer, at: (f32, f32)) {
    let e = p1.clone();
    host.runtime().update(move |app, tx| {
        let _ = e.enter_for_test(offer, at, app, tx);
    });
    host.turn();
}

fn leave_offer(host: &mut Offscreen, p1: &P1Dnd<App>) {
    let l = p1.clone();
    host.runtime().update(move |app, tx| {
        l.leave_for_test(app, tx);
    });
    host.turn();
}

fn hover(
    host: &mut Offscreen,
    p1: &P1Dnd<App>,
    offer: P1Offer,
    at: (f32, f32),
    expect: Option<&Location>,
) {
    enter_offer(host, p1, offer, at);
    dwell(host, 0.9);
    match expect {
        Some(target) => wait_loc(host, target),
        None => idle(host),
    }
    leave_offer(host, p1);
    idle(host);
}

#[test]
fn in_app_drag_modifiers_narrowed_offers_cross_volume_and_live_fallback() {
    hosted(
        MODULE,
        "in_app_drag_modifiers_narrowed_offers_cross_volume_and_live_fallback",
        run_drag_actions,
    );
}

fn run_drag_actions(mut host: Offscreen) {
    let dir = fixture();
    let root = dir.path();
    let (archive, docs) = (root.join("archive"), root.join("documents"));
    open_listed(&mut host, root);

    // 1. Escape cancels drag; Ctrl copies; Ctrl released moves; cross-volume Shift obeys Ask/Copy/Move.
    let (from, dest) = (
        label_xy(&mut host, "todo.txt"),
        label_xy(&mut host, "archive"),
    );
    drag(&mut host, from, dest, false);
    assert!(super::is_dragging(host.app()));
    esc_release(&mut host, dest);
    assert!(
        !super::is_dragging(host.app())
            && root.join("todo.txt").exists()
            && !archive.join("todo.txt").exists()
    );

    drag_mods(&mut host, "todo.txt", "archive", ctrl(), ctrl());
    wait_path(&mut host, &archive.join("todo.txt"), true);
    assert!(root.join("todo.txt").exists());

    drag_mods(&mut host, "todo.txt", "documents", ctrl(), Mods::default());
    wait_path(&mut host, &docs.join("todo.txt"), true);
    wait_path(&mut host, &root.join("todo.txt"), false);

    set_rel(&mut host, Some(FsVolumeRelation::Different));
    set_strategy(&mut host, CrossVolumeDropStrategy::Ask);
    drag_mods(&mut host, "readme.md", "archive", shift(), Mods::default());
    assert!(drop_dialog::is_open(host.app()) && root.join("readme.md").exists());
    press(&mut host, Key::Escape, Mods::default());
    idle(&mut host);

    drag_mods(&mut host, "readme.md", "documents", shift(), shift());
    wait_path(&mut host, &docs.join("readme.md"), true);
    wait_path(&mut host, &root.join("readme.md"), false);

    // 2. Narrowed COPY platform offer: in-app COPY|MOVE moves; Ctrl & external copy.
    set_rel(&mut host, Some(FsVolumeRelation::Same));
    let (f1, f2) = (root.join("n1.txt"), root.join("n2.txt"));
    std::fs::write(&f1, "1").expect("1");
    std::fs::write(&f2, "2").expect("2");
    let both = Some(DropActions::COPY | DropActions::MOVE);
    for (src, dst, local, mods, keep) in [
        (
            f1.as_path(),
            archive.as_path(),
            both,
            Mods::default(),
            false,
        ),
        (f2.as_path(), archive.as_path(), both, ctrl(), true),
        (
            &archive.join("n1.txt"),
            docs.as_path(),
            None,
            Mods::default(),
            true,
        ),
    ] {
        let uri = file_uri(src);
        let offer = DropOffer::new(vec![URI_LIST.into()], DropActions::COPY)
            .local(local.is_some())
            .uris(vec![uri.clone()]);
        let mut data = DropData::files(&[src.to_path_buf()]);
        if let Some(a) = local {
            data = data.local(DragPayload::new(vec![EntryId::new(1)], vec![uri]).actions(a));
        }
        let dropped = Dropped::new(offer, data, mods);
        let dl = Location::local(dst);
        host.runtime()
            .update(move |app, tx| assert!(super::commit_file_drop(app, dl, &dropped, tx)));
        host.turn();
        wait_path(&mut host, &dst.join(src.file_name().expect("name")), true);
        wait_path(&mut host, src, keep);
    }

    // 3. Non-movable sources drop MOVE; external offer.mods=None falls back to live held modifiers.
    let mk_fe = |name: &str, loc: Location| FileEntry {
        location: loc,
        thumbnail_path: None,
        display_name: name.into(),
        native_name: name.into(),
        kind: EntryKind::File,
        is_hidden: false,
        listable: MetadataValue::Known(false),
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        size: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        mode: MetadataValue::Unknown,
    };
    let movable = mk_fe("n2.txt", Location::local(&f2));
    let ro = mk_fe("nested.txt", Location::uri("trash:///folder/nested.txt"));
    let (mp, _) =
        super::build_entries_payload(host.app(), std::slice::from_ref(&movable)).expect("m");
    let (rp, _) = super::build_entries_payload(host.app(), &[movable, ro]).expect("x");
    assert_eq!(
        (mp.actions, rp.actions),
        (DropActions::COPY | DropActions::MOVE, DropActions::COPY)
    );

    let uri_bytes = super::adapter::encode_uri_list(&[file_uri(&f2)]);
    let mut offer_none = P1Offer::for_test(
        vec![URI_LIST.into()],
        P1Actions::COPY | P1Actions::MOVE,
        None,
    );
    offer_none.peeked.push((URI_LIST.into(), uri_bytes.clone()));
    let loc = Location::local(&docs);
    let (c, m) = (loc.clone(), loc);
    let target = super::adapter::target_of(
        DropZone::new(move |app: &mut App, dropped, tx| {
            super::commit_file_drop(app, m.clone(), &dropped, tx);
        })
        .mime_types(&[URI_LIST])
        .action(move |app: &App, offer, mods| super::drop_action(app, &c, offer, mods)),
    );
    host.modifiers(Mods::default());
    assert_eq!(
        target.choose_action_for_test(host.app(), &offer_none, None, None),
        Some(P1Action::Move)
    );
    host.modifiers(ctrl());
    assert_eq!(
        target.choose_action_for_test(host.app(), &offer_none, None, None),
        Some(P1Action::Copy)
    );
    let d_copy = P1Data::for_test(
        offer_none,
        vec![(URI_LIST.into(), uri_bytes)],
        P1Action::Copy,
    );
    host.runtime()
        .update(move |app, tx| target.deliver_for_test(app, d_copy, tx));
    host.turn();
    host.modifiers(Mods::default());
    assert!(f2.exists());
}

#[test]
fn in_app_and_external_spring_loading_tabs_and_blocks() {
    hosted(
        MODULE,
        "in_app_and_external_spring_loading_tabs_and_blocks",
        run_spring_loading,
    );
}

fn run_spring_loading(mut host: Offscreen) {
    let dir = fixture();
    let root = dir.path();
    let (root_loc, arch_path) = (Location::local(root), root.join("archive"));
    let arch_loc = Location::local(&arch_path);
    let p1 = bind_p1(&mut host);
    open_listed(&mut host, root);
    let first = shown_tab(host.app());

    // 1. In-app folder spring-loading: self blocked, sibling springs.
    let (docs, todo, arch) = (
        label_xy(&mut host, "documents"),
        label_xy(&mut host, "todo.txt"),
        label_xy(&mut host, "archive"),
    );
    drag(&mut host, docs, todo, false);
    host.runtime().pointer_move(docs.0, docs.1);
    host.turn();
    dwell(&mut host, 0.9);
    idle(&mut host);
    assert_eq!(
        host.app().browser().active_location(),
        Some(root_loc.clone())
    );
    host.runtime().pointer_move(arch.0, arch.1);
    host.turn();
    dwell(&mut host, 0.9);
    wait_loc(&mut host, &arch_loc);
    esc_release(&mut host, arch);

    // 2. Inactive tab springs on hover, cancels on Escape, drops on second run; dragging onto tabs-new does not spring.
    open_listed(&mut host, root);
    host.runtime()
        .update(|app, tx| assert_eq!(run(app, "tab-new", On::Focus, tx), Outcome::Ran));
    idle(&mut host);
    let second = shown_tab(host.app());
    host.app().open(arch_loc.clone());
    wait_loc(&mut host, &arch_loc);
    host.runtime()
        .update(move |app, tx| assert!(crate::tab_strip::select(app, first, tx)));
    idle(&mut host);

    let from = label_xy(&mut host, "todo.txt");
    let tab2_xy = key_xy(&mut host, &tab_key("tabs", TabId(second.0)));
    for cancel in [true, false] {
        drag(&mut host, from, tab2_xy, false);
        assert!(
            host.run_until(PATIENCE, |h| shown_tab(h.app()) == second)
                && super::is_dragging(host.app())
        );
        if !cancel {
            break;
        }
        esc_release(&mut host, tab2_xy);
        host.runtime()
            .update(move |app, tx| assert!(crate::tab_strip::select(app, first, tx)));
        idle(&mut host);
    }
    host.runtime().pointer_move(400.0, 220.0);
    host.turn();
    host.runtime().pointer_up(400.0, 220.0);
    host.turn();
    idle(&mut host);
    wait_path(&mut host, &arch_path.join("todo.txt"), true);
    wait_path(&mut host, &root.join("todo.txt"), false);
    assert_eq!(
        tab_browser(host.app(), second).and_then(|b| b.active_location()),
        Some(arch_loc.clone())
    );

    host.runtime()
        .update(move |app, tx| assert!(crate::tab_strip::select(app, first, tx)));
    idle(&mut host);
    let (docs_xy, new_xy) = (
        label_xy(&mut host, "documents"),
        key_xy(&mut host, "tabs-new"),
    );
    drag(&mut host, docs_xy, new_xy, false);
    dwell(&mut host, 0.8);
    idle(&mut host);
    assert_eq!(shown_tab(host.app()), first);
    esc_release(&mut host, new_xy);

    // 3. External leave-before-750ms disarms; springs on folder/image/URL; cross-window & refused blocks.
    let outside = tempfile::tempdir().expect("out");
    let ext = outside.path().join("note.txt");
    std::fs::write(&ext, "hello").expect("ext");
    let home_loc = host
        .app()
        .sidebar
        .item_location(&ItemId::Place("home".into()))
        .cloned()
        .expect("home");
    let home_path = home_loc.native_path().expect("home").to_path_buf();

    open_listed(&mut host, root);
    let arch_xy = label_xy(&mut host, "archive");
    enter_offer(
        &mut host,
        &p1,
        ext_offer(&ext, P1Actions::COPY | P1Actions::MOVE, 10),
        arch_xy,
    );
    assert!(!super::is_dragging(host.app()) && super::has_incoming_drag(host.app()));
    dwell(&mut host, 0.4);
    leave_offer(&mut host, &p1);
    dwell(&mut host, 0.9);
    idle(&mut host);
    assert_eq!(
        host.app().browser().active_location(),
        Some(root_loc.clone())
    );

    hover(
        &mut host,
        &p1,
        ext_offer(&ext, P1Actions::COPY | P1Actions::MOVE, 20),
        arch_xy,
        Some(&arch_loc),
    );

    let mut url_o = P1Offer::for_test(
        vec![URI_LIST.into()],
        P1Actions::COPY,
        Some(Mods::default()),
    );
    url_o.peeked.push((
        URI_LIST.into(),
        super::adapter::encode_uri_list(&["https://example.com/a.png".into()]),
    ));
    open_listed(&mut host, root);
    let pos = label_xy(&mut host, "Home");
    hover(&mut host, &p1, url_o, pos, Some(&home_loc));

    // Cross-window: same-parent sidebar rejects drop yet springs; self/ancestor blocked.
    let local_o = |serial| {
        let mut o = P1Offer::for_test(
            vec![URI_LIST.into()],
            P1Actions::COPY | P1Actions::MOVE,
            Some(Mods::default()),
        );
        o.local = true;
        o.serial = serial;
        o
    };
    open_listed(&mut host, root);
    {
        let hf = home_path.join("in-home.txt");
        std::fs::write(&hf, "x").expect("hf");
        let _g = DragGuard::set(DragPayload::new(vec![EntryId::new(2)], vec![file_uri(&hf)]));
        let pos = label_xy(&mut host, "Home");
        enter_offer(&mut host, &p1, local_o(201), pos);
        assert_eq!(
            host.app().sidebar.drop_over(),
            Some(&(
                SidebarDropSite::Item(ItemId::Place("home".into())),
                DropHover::Rejecting
            ))
        );
        dwell(&mut host, 0.9);
        wait_loc(&mut host, &home_loc);
        leave_offer(&mut host, &p1);
    }
    open_listed(&mut host, root);
    {
        let _g = DragGuard::set(DragPayload::new(
            vec![EntryId::new(3)],
            vec![file_uri(&arch_path)],
        ));
        let pos = label_xy(&mut host, "archive");
        hover(&mut host, &p1, local_o(210), pos, None);
        assert_eq!(
            host.app().browser().active_location(),
            Some(root_loc.clone())
        );
    }

    let (arch_xy, trash_xy) = (label_xy(&mut host, "archive"), label_xy(&mut host, "Trash"));
    let bad = P1Offer::for_test(
        vec!["application/x-strata-unsupported".into()],
        P1Actions::COPY,
        Some(Mods::default()),
    );
    for (i, (mut o, pos)) in [
        (
            ext_offer(&ext, P1Actions::COPY | P1Actions::MOVE, 300),
            trash_xy,
        ),
        (bad, arch_xy),
        (ext_offer(&ext, P1Actions::NONE, 320), arch_xy),
    ]
    .into_iter()
    .enumerate()
    {
        o.serial += i as u64 + 1;
        hover(&mut host, &p1, o, pos, None);
        assert_eq!(
            host.app().browser().active_location(),
            Some(root_loc.clone())
        );
    }
    host.runtime()
        .update(|app, _| error_dialog::show(app, DialogError::new("Blocked", "modal")));
    host.turn();
    hover(
        &mut host,
        &p1,
        ext_offer(&ext, P1Actions::COPY | P1Actions::MOVE, 340),
        arch_xy,
        None,
    );
    assert_eq!(host.app().browser().active_location(), Some(root_loc));
}

#[test]
fn repick_content_policies_and_motion_layer_hit_testing() {
    hosted(
        MODULE,
        "repick_content_policies_and_motion_layer_hit_testing",
        run_repick_policies_and_motion,
    );
}

fn run_repick_policies_and_motion(mut host: Offscreen) {
    let dir = fixture();
    let root = dir.path();
    std::fs::write(root.join("ephemeral.txt"), "gone").expect("e");
    let archive = Location::local(root.join("archive"));
    let remote = Location::uri("sftp://host.example/share");
    let trash = Location::uri("trash:///");
    let todo_uri = file_uri(&root.join("todo.txt"));
    open_listed(&mut host, root);
    set_strategy(&mut host, CrossVolumeDropStrategy::Copy);

    // 1. Repick updates windowed external action & in-window hover without pointer motion.
    let p1 = bind_p1(&mut host);
    set_rel(&mut host, Some(FsVolumeRelation::Different));
    let outside = tempfile::tempdir().expect("out");
    let ext = outside.path().join("note.txt");
    std::fs::write(&ext, "hi").expect("ext");
    let target = label_xy(&mut host, "archive");
    let offer = ext_offer(&ext, P1Actions::COPY | P1Actions::MOVE, 1);
    let mut statuses = None;
    host.runtime()
        .update(|app, tx| statuses = Some(p1.enter_for_test(offer, target, app, tx)));
    host.turn();
    let statuses = statuses.expect("statuses");
    let last = || {
        statuses
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last()
            .and_then(|(_, a)| *a)
    };
    assert_eq!(last(), Some(P1Action::Copy));
    host.runtime().update(|app, tx| {
        app.dnd
            .volumes
            .set_test_relation(Some(FsVolumeRelation::Same));
        super::repick(app, tx);
    });
    host.turn();
    assert_eq!(last(), Some(P1Action::Move));
    host.runtime().update(move |app, tx| {
        p1.leave_for_test(app, tx);
    });
    idle(&mut host);

    let (from, trash_xy) = (
        label_xy(&mut host, "todo.txt"),
        label_xy(&mut host, "Trash"),
    );
    let trash_site = SidebarDropSite::Item(ItemId::Place("trash".into()));
    drag(&mut host, from, trash_xy, false);
    assert_eq!(
        host.app().sidebar.drop_over(),
        Some(&(trash_site.clone(), DropHover::Accepting))
    );
    host.runtime().update(|app, tx| {
        error_dialog::show(app, DialogError::new("Blocked", "modal"));
        super::repick(app, tx);
    });
    host.turn();
    assert_eq!(
        host.app().sidebar.drop_over(),
        Some(&(trash_site, DropHover::Rejecting))
    );
    esc_release(&mut host, trash_xy);
    press(&mut host, Key::Escape, Mods::default());
    idle(&mut host);

    // 2. Content hover & modal tab drop policies.
    let mk = |mimes: &[&str], uris: &[&str]| {
        let m: Vec<Cow<'static, str>> = mimes.iter().map(|&s| s.to_owned().into()).collect();
        let mut o = DropOffer::new(m, DropActions::COPY | DropActions::MOVE);
        if !uris.is_empty() {
            o = o.uris(uris.iter().map(|&u| u.into()).collect());
        }
        o
    };
    let (data_u, web_u) = (
        "data:image/png;base64,iVBORw0KGgo=",
        "https://example.com/pic.png",
    );
    let (cp, mv) = (Some(DropAction::Copy), Some(DropAction::Move));
    for (dst, o, want) in [
        (&archive, mk(&[URI_LIST, "image/png"], &[data_u]), cp),
        (
            &archive,
            mk(&[URI_LIST, "image/png"], &[web_u, &todo_uri]),
            None,
        ),
        (&remote, mk(&[URI_LIST, "image/png"], &[data_u]), None),
        (
            &archive,
            mk(&[URI_LIST, "image/png"], &[data_u]).local(true),
            None,
        ),
        (&archive, mk(&[URI_LIST, "image/png"], &[&todo_uri]), mv),
        (&archive, mk(&[URI_LIST], &[web_u]), cp),
    ] {
        assert_eq!(
            super::drop_action(host.app(), dst, &o, Mods::default()),
            want
        );
    }

    host.runtime()
        .update(|app, _| error_dialog::show(app, DialogError::new("Blocked", "modal")));
    idle(&mut host);
    for (dst, o, want) in [
        (&archive, mk(&["image/png"], &[]), cp),
        (&archive, mk(&[URI_LIST, "image/png"], &[web_u]), cp),
        (&archive, mk(&[URI_LIST, "image/png"], &[&todo_uri]), None),
        (&archive, mk(&["text/plain"], &[]), None),
        (&archive, mk(&["image/png"], &[]).local(true), None),
        (&remote, mk(&["image/png"], &[]), None),
        (&trash, mk(&["image/png"], &[]), None),
    ] {
        assert_eq!(
            super::tab_drop_action(host.app(), dst, &o, Mods::default()),
            want
        );
        assert_eq!(
            super::drop_action(host.app(), dst, &o, Mods::default()),
            None
        );
    }

    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(2, 2, image::Rgb([10, 200, 90]))
        .write_to(&mut png, image::ImageFormat::Png)
        .expect("png");
    let dropped = Dropped::new(
        mk(&["image/png"], &[]),
        DropData::new(vec![DropItem::new("image/png", png.into_inner())]),
        Mods::default(),
    );
    let (mut non_tab, mut tab_ran) = (false, false);
    host.runtime().update(|app, tx| {
        non_tab = super::commit_file_drop(app, archive.clone(), &dropped, tx);
        tab_ran = super::commit(
            app,
            super::FileDrop::to(archive.clone()).allow_modal_image(),
            &dropped,
            tx,
        );
    });
    assert!(!non_tab && tab_ran);
    press(&mut host, Key::Escape, Mods::default());
    for _ in 0..30 {
        let _ = host.step_virtual(1.0 / 60.0);
    }

    // 3. Permanent-delete dissolve mounts MOTION_LAYER, yet in-window DnD still succeeds.
    let eph = Location::local(root.join("ephemeral.txt"));
    let held = Rc::new(strata_fs::test_support::operations::HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());
    let eph_sel = eph.clone();
    host.runtime().update(move |app, tx| {
        let id = shell::id_of(app, &eph_sel);
        (shell::shown_view(app).expect("view").rows.select_only)(app, (0, id), tx);
        if let Some(f) = shell::view_focus(app).map(str::to_owned) {
            tx.focus(f, true);
        }
    });
    idle(&mut host);
    send_key(
        &mut host,
        KeyEvent {
            key: Key::Delete,
            mods: shift(),
        },
    );
    assert!(host.run_until(PATIENCE, |h| h.elements().iter().any(|e| {
        !e.exiting
            && e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("delete-confirm-"))
    })));
    send_key(&mut host, KeyEvent::from(Key::Enter));
    for _ in 0..2 {
        host.runtime().frame(1.0 / 60.0);
    }
    let req = host.app().browser().last_started_operation().expect("del");
    held.emit(
        req,
        strata_fs::services::OperationEvent::Deleted {
            request_id: req,
            locations: vec![eph],
        },
    );
    for _ in 0..19 {
        host.runtime().frame(1.0 / 60.0);
    }
    assert!(
        host.app().motion.is_dissolving()
            && host
                .runtime_ref()
                .elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some(MOTION_LAYER))
    );

    host.app()
        .browser()
        .set_operation_provider(Rc::new(strata_fs::adapters::LocalOperationProvider));
    let (from, dest) = (
        label_xy(&mut host, "todo.txt"),
        label_xy(&mut host, "archive"),
    );
    host.runtime().pointer_move(from.0, from.1);
    host.runtime().frame(1.0 / 60.0);
    host.runtime().pointer_down(from.0, from.1);
    host.runtime().frame(1.0 / 60.0);
    for s in 1..=6 {
        let t = s as f32 / 6.0;
        host.runtime().pointer_move(
            from.0 + (dest.0 - from.0) * t,
            from.1 + (dest.1 - from.1) * t,
        );
        host.runtime().frame(1.0 / 60.0);
    }
    assert!(host.app().motion.is_dissolving());
    host.runtime().pointer_up(dest.0, dest.1);
    host.runtime().frame(1.0 / 60.0);
    wait_path(&mut host, &root.join("archive/todo.txt"), true);
    wait_path(&mut host, &root.join("todo.txt"), false);
}
