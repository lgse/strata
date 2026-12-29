// SPDX-License-Identifier: MIT

use std::{borrow::Cow, path::Path, rc::Rc};

use rune::{ElementInfo, Key, KeyEvent, Mods, Tx};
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
use strata_core::model::Location;
use strata_fs::services::{CrossVolumeDropStrategy, VolumeRelation as FsVolumeRelation};
use strata_platform::dnd::{
    Actions as P1Actions, Dnd as P1Dnd, DragAction as P1Action, DropOffer as P1Offer,
};

use crate::{
    App,
    commands::{On, Outcome, run},
    drop_dialog,
    error_dialog::{self, Error as DialogError},
    host::offscreen::Offscreen,
    shell::{self, tabs::shown_tab},
    test_support::{PATIENCE, fixture, hosted, send_key, view::idle},
};

const MODULE: &str = "dnd::tests";

fn both_p1() -> P1Actions {
    P1Actions::COPY | P1Actions::MOVE
}
fn mods(ctrl: bool, shift: bool) -> Mods {
    Mods {
        ctrl,
        shift,
        ..Mods::default()
    }
}
fn upd(h: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx)) {
    h.runtime().update(f);
    h.turn();
}
fn frame_n(h: &mut Offscreen, n: usize) {
    for _ in 0..n {
        h.runtime().frame(1.0 / 60.0);
    }
}
fn open_listed(h: &mut Offscreen, folder: &Path) {
    h.app().open(Location::local(folder));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(h);
}
fn visible(h: &mut Offscreen, pred: impl Fn(&ElementInfo) -> bool) -> [f32; 4] {
    h.runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && pred(el))
        .unwrap()
        .visible
}
fn label_xy(h: &mut Offscreen, text: &str) -> (f32, f32) {
    let [x, y, w, hh] = visible(h, |el| el.text.as_deref() == Some(text));
    (x + w.min(24.0) / 2.0, y + hh / 2.0)
}
fn key_xy(h: &mut Offscreen, key: &str) -> (f32, f32) {
    let [x, y, w, hh] = visible(h, |el| el.key.as_deref() == Some(key));
    (x + w / 2.0, y + hh / 2.0)
}
fn press(h: &mut Offscreen, key: Key, mods: Mods) {
    send_key(h, KeyEvent { key, mods });
    h.turn();
}
fn esc_release(h: &mut Offscreen, at: (f32, f32)) {
    press(h, Key::Escape, Mods::default());
    h.runtime().pointer_up(at.0, at.1);
    h.turn();
    idle(h);
}
fn drag(h: &mut Offscreen, from: (f32, f32), to: (f32, f32), timed: bool, release: bool) {
    let step = |h: &mut Offscreen| {
        if timed {
            let _ = h.runtime().frame(1.0 / 60.0);
        } else {
            let _ = h.turn();
        }
    };
    h.runtime().pointer_move(from.0, from.1);
    step(h);
    h.runtime().pointer_down(from.0, from.1);
    step(h);
    for s in 1..=6 {
        let t = s as f32 / 6.0;
        h.runtime()
            .pointer_move(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        step(h);
    }
    if release {
        h.runtime().pointer_up(to.0, to.1);
        step(h);
    }
    if !timed {
        idle(h);
    }
}
fn drag_mods(h: &mut Offscreen, src: &str, dst: &str, start: Mods, drop: Mods) {
    h.modifiers(start);
    let (from, to) = (label_xy(h, src), label_xy(h, dst));
    drag(h, from, to, false, false);
    assert!(super::is_dragging(h.app()));
    if drop != start {
        h.modifiers(drop);
        h.turn();
    }
    h.runtime().pointer_up(to.0, to.1);
    h.turn();
    idle(h);
    h.modifiers(Mods::default());
}
fn wait_path(h: &mut Offscreen, path: &Path, exists: bool) {
    assert!(
        h.run_until(PATIENCE, |_| path.exists() == exists),
        "{} exists={exists}",
        path.display()
    );
    idle(h);
}
fn wait_loc(h: &mut Offscreen, expected: &Location) {
    assert!(
        h.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            == Some(expected))
    );
    idle(h);
}
fn set_rel(h: &mut Offscreen, rel: Option<FsVolumeRelation>) {
    h.runtime()
        .update(move |app, _| app.dnd.volumes.set_test_relation(rel));
}
fn set_strategy(h: &mut Offscreen, strategy: CrossVolumeDropStrategy) {
    let val = strategy.as_str();
    h.runtime().update(move |app, _| {
        shell::saved(app).change(move |s| s.cross_volume_drop_strategy = val.into())
    });
    assert!(h.run_until(
        PATIENCE,
        |h| shell::preferences(h.app()).cross_volume_drop_strategy == val
    ));
    idle(h);
}
fn bind_p1(h: &mut Offscreen) -> P1Dnd<App> {
    let p1 = P1Dnd::new();
    let b = p1.clone();
    h.runtime().update(move |app, _| super::bind(app, b));
    idle(h);
    p1
}
fn ext_offer(path: &Path, serial: u64) -> P1Offer {
    let mut o = P1Offer::for_test(vec![URI_LIST.into()], both_p1(), Some(Mods::default()));
    o.serial = serial;
    o.peeked.push((
        URI_LIST.into(),
        super::adapter::encode_uri_list(&[file_uri(path)]),
    ));
    o
}
fn dwell(h: &mut Offscreen, secs: f64) {
    // A wall-clock turn here can push a short hover past the spring deadline.
    h.step_virtual(secs);
    h.step_virtual(0.0);
}
struct DragGuard;
impl Drop for DragGuard {
    fn drop(&mut self) {
        super::adapter::set_running(None);
    }
}
fn enter_offer(h: &mut Offscreen, p1: &P1Dnd<App>, offer: P1Offer, at: (f32, f32)) {
    let e = p1.clone();
    upd(h, move |app, tx| _ = e.enter_for_test(offer, at, app, tx));
}
fn leave_offer(h: &mut Offscreen, p1: &P1Dnd<App>) {
    let l = p1.clone();
    upd(h, move |app, tx| _ = l.leave_for_test(app, tx));
}

#[test]
fn in_app_drag_modifiers_policies_repick_and_motion_layer_hit_testing() {
    hosted(
        MODULE,
        "in_app_drag_modifiers_policies_repick_and_motion_layer_hit_testing",
        run_drag_policies_and_motion,
    );
}
fn run_drag_policies_and_motion(mut host: Offscreen) {
    let dir = fixture();
    let root = dir.path();
    std::fs::write(root.join("ephemeral.txt"), "gone").unwrap();
    std::fs::write(root.join("dragme.txt"), "ok").unwrap();
    let (archive, docs) = (root.join("archive"), root.join("documents"));
    let (arch_loc, trash) = (Location::local(&archive), Location::uri("trash:///"));
    open_listed(&mut host, root);

    let (from, dest) = (
        label_xy(&mut host, "todo.txt"),
        label_xy(&mut host, "archive"),
    );
    drag(&mut host, from, dest, false, false);
    assert!(super::is_dragging(host.app()));
    esc_release(&mut host, dest);
    assert!(
        !super::is_dragging(host.app())
            && root.join("todo.txt").exists()
            && !archive.join("todo.txt").exists()
    );

    drag_mods(
        &mut host,
        "todo.txt",
        "archive",
        mods(true, false),
        mods(true, false),
    );
    wait_path(&mut host, &archive.join("todo.txt"), true);
    assert!(root.join("todo.txt").exists());

    drag_mods(
        &mut host,
        "todo.txt",
        "documents",
        mods(true, false),
        Mods::default(),
    );
    wait_path(&mut host, &docs.join("todo.txt"), true);
    wait_path(&mut host, &root.join("todo.txt"), false);

    set_rel(&mut host, Some(FsVolumeRelation::Different));
    set_strategy(&mut host, CrossVolumeDropStrategy::Ask);
    drag_mods(
        &mut host,
        "readme.md",
        "archive",
        mods(false, true),
        Mods::default(),
    );
    assert!(drop_dialog::is_open(host.app()) && root.join("readme.md").exists());
    press(&mut host, Key::Escape, Mods::default());
    idle(&mut host);

    set_rel(&mut host, Some(FsVolumeRelation::Same));
    let copied = archive.join("todo.txt");
    let uri_bytes = super::adapter::encode_uri_list(&[file_uri(&copied)]);
    let mut offer_none = P1Offer::for_test(vec![URI_LIST.into()], both_p1(), None);
    offer_none.peeked.push((URI_LIST.into(), uri_bytes));
    let c = Location::local(&docs);
    let target = super::adapter::target_of(
        DropZone::new(|_: &mut App, _, _| {})
            .mime_types(&[URI_LIST])
            .action(move |app: &App, offer, mods| super::drop_action(app, &c, offer, mods)),
    );
    host.modifiers(Mods::default());
    assert_eq!(
        target.choose_action_for_test(host.app(), &offer_none, None, None),
        Some(P1Action::Move)
    );
    host.modifiers(mods(true, false));
    assert_eq!(
        target.choose_action_for_test(host.app(), &offer_none, None, None),
        Some(P1Action::Copy)
    );
    host.modifiers(Mods::default());

    set_strategy(&mut host, CrossVolumeDropStrategy::Copy);
    let p1 = bind_p1(&mut host);
    set_rel(&mut host, Some(FsVolumeRelation::Different));
    let outside = tempfile::tempdir().unwrap();
    let ext = outside.path().join("note.txt");
    std::fs::write(&ext, "hi").unwrap();
    let mut statuses = None;
    let t_xy = label_xy(&mut host, "archive");
    let offer = ext_offer(&ext, 1);
    upd(&mut host, |app, tx| {
        statuses = Some(p1.enter_for_test(offer, t_xy, app, tx))
    });
    let statuses = statuses.unwrap();
    let last = || {
        statuses
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last()
            .and_then(|(_, a)| *a)
    };
    assert_eq!(last(), Some(P1Action::Copy));
    upd(&mut host, |app, tx| {
        app.dnd
            .volumes
            .set_test_relation(Some(FsVolumeRelation::Same));
        super::repick(app, tx);
    });
    assert_eq!(last(), Some(P1Action::Move));
    leave_offer(&mut host, &p1);
    idle(&mut host);

    let todo_uri = file_uri(&docs.join("todo.txt"));
    let mk = |mimes: &[&str], uris: &[&str]| {
        let m: Vec<Cow<'static, str>> = mimes.iter().map(|&s| s.to_owned().into()).collect();
        let o = DropOffer::new(m, DropActions::COPY | DropActions::MOVE);
        if uris.is_empty() {
            o
        } else {
            o.uris(uris.iter().map(|&u| u.into()).collect())
        }
    };
    let (data_u, web_u) = (
        "data:image/png;base64,iVBORw0KGgo=",
        "https://example.com/pic.png",
    );
    let (cp, mv) = (Some(DropAction::Copy), Some(DropAction::Move));
    for (o, want) in [
        (mk(&[URI_LIST, "image/png"], &[data_u]), cp),
        (mk(&[URI_LIST, "image/png"], &[web_u, &todo_uri]), None),
        (mk(&[URI_LIST, "image/png"], &[&todo_uri]), mv),
    ] {
        assert_eq!(
            super::drop_action(host.app(), &arch_loc, &o, Mods::default()),
            want
        );
    }

    upd(&mut host, |app, _| {
        error_dialog::show(app, DialogError::new("Blocked", "modal"))
    });
    for (dst, o, tab_w) in [
        (&arch_loc, mk(&["image/png"], &[]), cp),
        (&arch_loc, mk(&[URI_LIST, "image/png"], &[&todo_uri]), None),
        (&trash, mk(&["image/png"], &[]), None),
    ] {
        assert_eq!(
            super::tab_drop_action(host.app(), dst, &o, Mods::default()),
            tab_w
        );
        assert_eq!(
            super::drop_action(host.app(), dst, &o, Mods::default()),
            None
        );
    }

    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(2, 2, image::Rgb([10, 200, 90]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let dropped = Dropped::new(
        mk(&["image/png"], &[]),
        DropData::new(vec![DropItem::new("image/png", png.into_inner())]),
        Mods::default(),
    );
    let (mut non_tab, mut tab_ran) = (false, false);
    upd(&mut host, |app, tx| {
        non_tab = super::commit_file_drop(app, arch_loc.clone(), &dropped, tx);
        tab_ran = super::commit(
            app,
            super::FileDrop::to(arch_loc.clone()).allow_modal_image(),
            &dropped,
            tx,
        );
    });
    assert!(!non_tab && tab_ran);
    press(&mut host, Key::Escape, Mods::default());
    for _ in 0..30 {
        let _ = host.step_virtual(1.0 / 60.0);
    }

    let eph = Location::local(root.join("ephemeral.txt"));
    let held = Rc::new(strata_fs::test_support::operations::HeldOperations::default());
    host.app().browser().set_operation_provider(held.clone());
    let eph_sel = eph.clone();
    upd(&mut host, move |app, tx| {
        let id = shell::id_of(app, &eph_sel);
        (shell::shown_view(app).unwrap().rows.select_only)(app, (0, id), tx);
        if let Some(f) = shell::view_focus(app).map(str::to_owned) {
            tx.focus(f, true);
        }
    });
    idle(&mut host);
    send_key(
        &mut host,
        KeyEvent {
            key: Key::Delete,
            mods: mods(false, true),
        },
    );
    assert!(host.run_until(PATIENCE, |h| {
        h.elements().iter().any(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("delete-confirm-"))
        })
    }));
    send_key(&mut host, KeyEvent::from(Key::Enter));
    frame_n(&mut host, 2);
    let req = host.app().browser().last_started_operation().unwrap();
    held.emit(
        req,
        strata_fs::services::OperationEvent::Deleted {
            request_id: req,
            locations: vec![eph],
        },
    );
    frame_n(&mut host, 19);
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
        label_xy(&mut host, "dragme.txt"),
        label_xy(&mut host, "archive"),
    );
    drag(&mut host, from, dest, true, false);
    assert!(host.app().motion.is_dissolving());
    host.runtime().pointer_up(dest.0, dest.1);
    frame_n(&mut host, 1);
    wait_path(&mut host, &archive.join("dragme.txt"), true);
    wait_path(&mut host, &root.join("dragme.txt"), false);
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
    upd(&mut host, |app, tx| {
        assert_eq!(run(app, "tab-new", On::Focus, tx), Outcome::Ran)
    });
    idle(&mut host);
    let second = shown_tab(host.app());
    host.app().open(arch_loc.clone());
    wait_loc(&mut host, &arch_loc);
    upd(&mut host, move |app, tx| {
        assert!(crate::tab_strip::select(app, first, tx))
    });
    idle(&mut host);

    let from = label_xy(&mut host, "todo.txt");
    let tab2_xy = key_xy(&mut host, &tab_key("tabs", TabId(second.0)));
    let hover = |host: &mut Offscreen, enabled| {
        upd(host, |app, _| {
            shell::saved(app).change(|s| s.drag_hover_navigation = enabled)
        });
        assert!(host.run_until(
            PATIENCE,
            |h| shell::preferences(h.app()).drag_hover_navigation == enabled
        ));
    };
    hover(&mut host, false);
    drag(&mut host, from, tab2_xy, false, false);
    dwell(&mut host, 0.9);
    assert_eq!(shown_tab(host.app()), first);
    esc_release(&mut host, tab2_xy);
    hover(&mut host, true);
    drag(&mut host, from, tab2_xy, false, false);
    assert!(
        host.run_until(PATIENCE, |h| shown_tab(h.app()) == second)
            && super::is_dragging(host.app())
    );
    host.runtime().pointer_move(400.0, 220.0);
    host.turn();
    host.runtime().pointer_up(400.0, 220.0);
    idle(&mut host);
    wait_path(&mut host, &arch_path.join("todo.txt"), true);
    wait_path(&mut host, &root.join("todo.txt"), false);

    upd(&mut host, move |app, tx| {
        assert!(crate::tab_strip::select(app, first, tx))
    });
    idle(&mut host);
    let (docs_xy, new_xy) = (
        label_xy(&mut host, "documents"),
        key_xy(&mut host, "tabs-new"),
    );
    drag(&mut host, docs_xy, new_xy, false, false);
    dwell(&mut host, 0.8);
    idle(&mut host);
    assert_eq!(shown_tab(host.app()), first);
    esc_release(&mut host, new_xy);

    let outside = tempfile::tempdir().unwrap();
    let ext = outside.path().join("note.txt");
    std::fs::write(&ext, "hello").unwrap();
    let home_loc = host
        .app()
        .sidebar
        .item_location(&ItemId::Place("home".into()))
        .cloned()
        .unwrap();
    let home_path = home_loc.native_path().unwrap().to_path_buf();

    open_listed(&mut host, root);
    let arch_xy = label_xy(&mut host, "archive");
    hover(&mut host, false);
    enter_offer(&mut host, &p1, ext_offer(&ext, 5), arch_xy);
    dwell(&mut host, 0.9);
    assert_eq!(
        host.app().browser().active_location(),
        Some(root_loc.clone())
    );
    leave_offer(&mut host, &p1);
    hover(&mut host, true);
    enter_offer(&mut host, &p1, ext_offer(&ext, 10), arch_xy);
    assert!(!super::is_dragging(host.app()) && super::has_incoming_drag(host.app()));
    dwell(&mut host, 0.4);
    leave_offer(&mut host, &p1);
    dwell(&mut host, 0.9);
    assert_eq!(
        host.app().browser().active_location(),
        Some(root_loc.clone())
    );
    enter_offer(&mut host, &p1, ext_offer(&ext, 20), arch_xy);
    dwell(&mut host, 0.9);
    wait_loc(&mut host, &arch_loc);
    leave_offer(&mut host, &p1);

    open_listed(&mut host, root);
    let hf = home_path.join("in-home.txt");
    std::fs::write(&hf, "x").unwrap();
    super::adapter::set_running(Some(DragPayload::new(
        vec![EntryId::new(2)],
        vec![file_uri(&hf)],
    )));
    let _g = DragGuard;
    let mut lo = P1Offer::for_test(vec![URI_LIST.into()], both_p1(), Some(Mods::default()));
    (lo.local, lo.serial) = (true, 201);
    let home_xy = label_xy(&mut host, "Home");
    enter_offer(&mut host, &p1, lo, home_xy);
    let site = SidebarDropSite::Item(ItemId::Place("home".into()));
    assert_eq!(
        host.app().sidebar.drop_over(),
        Some(&(site, DropHover::Rejecting))
    );
    dwell(&mut host, 0.9);
    wait_loc(&mut host, &home_loc);
    leave_offer(&mut host, &p1);
    drop(_g);

    open_listed(&mut host, root);
    let arch_xy = label_xy(&mut host, "archive");
    upd(&mut host, |app, _| {
        error_dialog::show(app, DialogError::new("Blocked", "modal"))
    });
    enter_offer(&mut host, &p1, ext_offer(&ext, 340), arch_xy);
    dwell(&mut host, 0.9);
    leave_offer(&mut host, &p1);
    assert_eq!(host.app().browser().active_location(), Some(root_loc));
}

#[test]
fn failed_windowed_moves_never_confirm_success() {
    crate::test_support::view::hosted_in(
        MODULE,
        "list",
        "failed_windowed_moves_never_confirm_success",
        |mut host| {
            let dir = fixture();
            let p1 = bind_p1(&mut host);
            open_listed(&mut host, dir.path());
            let at = label_xy(&mut host, "archive");
            for (serial, failure) in [(301, "read"), (302, "missing"), (303, "blocked")] {
                let source = dir.path().join("todo.txt");
                let mut offer = ext_offer(&source, serial);
                offer.mods = Some(mods(false, true));
                if failure == "read" {
                    offer.peeked.clear();
                }
                enter_offer(&mut host, &p1, offer, at);
                let mut result = None;
                host.runtime().update(|app, tx| {
                    let reply = p1.drop_for_test(app, tx);
                    assert_eq!(reply.get(), None, "drop must reach the read stage");
                    match failure {
                        "missing" => std::fs::remove_file(&source).unwrap(),
                        "blocked" => error_dialog::show(app, DialogError::new("Blocked", "modal")),
                        _ => {}
                    }
                    p1.deliver_for_test(app, tx);
                    result = Some(reply);
                });
                let result = result.unwrap();
                assert!(
                    host.run_until(PATIENCE, |_| result.get().is_some()),
                    "{failure}"
                );
                assert_eq!(result.get(), Some(None), "{failure}");
                assert!(!dir.path().join("archive/todo.txt").exists());
                if failure == "missing" {
                    std::fs::write(&source, b"todo").unwrap();
                    press(&mut host, Key::Escape, Mods::default());
                    idle(&mut host);
                } else {
                    assert!(source.exists());
                }
            }
        },
    );
}

#[test]
fn own_windowed_drag_ends_at_the_drop() {
    crate::test_support::view::hosted_in(
        MODULE,
        "list",
        "own_windowed_drag_ends_at_the_drop",
        |mut host| {
            let dir = fixture();
            let p1 = bind_p1(&mut host);
            open_listed(&mut host, dir.path());
            let at = label_xy(&mut host, "archive");
            let source = dir.path().join("todo.txt");
            let mut offer = ext_offer(&source, 351);
            offer.local = true;
            offer.mods = Some(mods(false, true));
            let payload = Rc::new(DragPayload::new(Vec::new(), vec![file_uri(&source)]));
            let entered = p1.clone();
            upd(&mut host, move |app, tx| {
                _ = entered.enter_with_payload_for_test(offer, Some(payload), at, app, tx)
            });
            let moved = dir.path().join("archive/todo.txt");
            let mut result = None;
            host.runtime().update(|app, tx| {
                let reply = p1.drop_for_test(app, tx);
                p1.deliver_for_test(app, tx);
                result = Some(reply.get());
            });
            assert_eq!(result, Some(Some(Some(P1Action::Move))));
            assert!(!moved.exists(), "the reply must not wait for the transfer");
            wait_path(&mut host, &moved, true);
        },
    );
}

#[test]
fn stationary_windowed_drop_list() {
    crate::test_support::view::hosted_in(MODULE, "list", "stationary_windowed_drop_list", |host| {
        stationary_drop(host, false)
    });
}

#[test]
fn stationary_windowed_drop_icons() {
    crate::test_support::view::hosted_in(
        MODULE,
        "icons",
        "stationary_windowed_drop_icons",
        |host| stationary_drop(host, true),
    );
}

fn stationary_drop(mut host: Offscreen, icons: bool) {
    let dir = fixture();
    let root = dir.path();
    let archive = root.join("archive");
    let p1 = bind_p1(&mut host);
    open_listed(&mut host, root);
    let at = label_xy(&mut host, "archive");
    let source = root.join("todo.txt");
    let mut offer = ext_offer(&source, 401);
    offer.mods = None;
    enter_offer(&mut host, &p1, offer, at);
    dwell(&mut host, 0.9);
    wait_loc(&mut host, &Location::local(&archive));
    let mut result = None;
    host.runtime().update(|app, tx| {
        shell::modifiers(app, mods(icons, !icons), tx);
        result = Some(p1.drop_for_test(app, tx));
        shell::modifiers(app, mods(!icons, icons), tx);
        p1.deliver_for_test(app, tx);
    });
    let result = result.unwrap();
    assert_eq!(result.get(), None, "acknowledged before transfer");
    assert!(host.run_until(PATIENCE, |_| result.get().is_some()));
    assert_eq!(
        result.get(),
        Some(Some(if icons {
            P1Action::Copy
        } else {
            P1Action::Move
        }))
    );
    assert!(archive.join("todo.txt").exists());
    assert_eq!(source.exists(), icons);

    for i in 0..250 {
        std::fs::write(root.join(format!("item-{i:03}")), b"x").unwrap();
    }
    open_listed(&mut host, root);
    let listing = |app: &App| {
        let pane = if icons {
            &app.icons.single.pane
        } else {
            &app.list.single.pane
        };
        (
            pane.collection().viewport(),
            pane.collection().scroll_offset(),
        )
    };
    let rect = listing(host.app()).0;
    let at = (rect.center().x, rect.y + rect.h - 8.0);
    enter_offer(
        &mut host,
        &p1,
        ext_offer(&archive.join("todo.txt"), 402),
        at,
    );
    let offset = |h: &Offscreen| listing(h.app()).1;
    let start = offset(&host);
    for _ in 0..20 {
        host.step_virtual(0.02);
    }
    let held = offset(&host);
    assert!(held > start, "stationary drag did not scroll");
    for _ in 0..20 {
        host.runtime().update(|_, tx| p1.repick(tx));
        host.step_virtual(0.02);
    }
    let end = offset(&host);
    let ratio = (end - held) / (held - start);
    assert!(
        (0.85..1.15).contains(&ratio),
        "motion changed speed: {ratio}"
    );
    leave_offer(&mut host, &p1);
    dwell(&mut host, 0.2);
    assert_eq!(offset(&host), end);
}

#[test]
fn drop_uses_the_volume_lookup_of_the_current_offer() {
    crate::test_support::view::hosted_with(
        MODULE,
        "list",
        "open_folder_after_drop = false\n".to_owned(),
        "drop_uses_the_volume_lookup_of_the_current_offer",
        |mut host| {
            let p1 = bind_p1(&mut host);
            set_strategy(&mut host, CrossVolumeDropStrategy::Ask);
            let root = tempfile::tempdir().expect("drop fixture");
            let dir = root.path().join("listing");
            let parent = root.path().join("sources");
            let source = parent.join("outside.txt");
            let dest = dir.join("outside.txt");
            std::fs::create_dir(&dir).expect("create listing");
            std::fs::write(dir.join("item.txt"), b"x").expect("populate listing");
            open_listed(&mut host, &dir);
            let center = host.app().list.single.pane.collection().viewport().center();
            let at = (center.x, center.y);
            enter_offer(&mut host, &p1, ext_offer(&source, 201), at);
            assert!(
                host.run_until(PATIENCE, |h| h.app().dnd.volumes.resolved(201)),
                "first offer did not resolve"
            );
            leave_offer(&mut host, &p1);
            std::fs::create_dir(parent).expect("create source directory");
            std::fs::write(&source, b"original").expect("write source file");

            let offer = ext_offer(&source, 202);
            let dropped = Dropped::new(
                super::adapter::offer_of_p1(&offer),
                DropData::new(vec![DropItem::new(URI_LIST, offer.peeked[0].1.clone())]),
                Mods::default(),
            );
            let mut statuses = None;
            upd(&mut host, |app, tx| {
                statuses = Some(p1.enter_for_test(offer, at, app, tx))
            });
            let statuses = statuses.expect("offer entered");
            assert!(host.run_until(PATIENCE, |_| {
                statuses
                    .lock()
                    .expect("offer status lock")
                    .last()
                    .and_then(|(_, a)| *a)
                    == Some(P1Action::Move)
            }));
            upd(&mut host, |app, tx| {
                p1.leave_for_test(app, tx);
                assert!(super::commit_file_drop(
                    app,
                    Location::local(&dir),
                    &dropped,
                    tx
                ));
            });
            assert!(host.run_until(PATIENCE, |h| {
                drop_dialog::is_open(h.app()) || (dest.exists() && !source.exists())
            }));
            assert!(
                !drop_dialog::is_open(host.app()),
                "unexpected volume prompt"
            );
            assert_eq!(std::fs::read(dest).expect("read moved file"), b"original");
            assert!(!source.exists());
        },
    );
}
