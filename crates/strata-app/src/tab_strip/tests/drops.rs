// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use rune::{Key, Mods};
use strata_components::{
    contract::{
        Dnd,
        dnd::{
            DragPayload, DropAction, DropActions, DropData, DropItem, DropOffer, DropZone, Dropped,
            URI_LIST, file_uri,
        },
        entry::EntryId,
    },
    tabs::{HOVER_DELAY, TabId, TabOpen, tab_key},
};
use strata_core::model::Location;

use super::{
    act, click_key, ctrl, located, opened,
    reopen::{DelayedRemoteDirProbe, find_by_key, status_node},
    select,
};
use crate::{
    App,
    application::argument::{RETRY_KEY, set_window_probe},
    commands::{On, Outcome, run},
    error_dialog::{self, Error},
    host::offscreen::Offscreen,
    shell::tabs::{self as tabs_of, shown_tab, tabs},
    slots::TabKey,
    tab_strip::{set_dnd, set_open_drag},
    test_support::{
        PATIENCE, fixture, hosted, hosted_with_source,
        remote::{RemoteFileSource, remote_file_entry},
        view::{idle, press},
    },
};

const MODULE: &str = "tab_strip::tests::drops";

thread_local! {
    static ZONES: RefCell<HashMap<String, DropZone<App>>> = RefCell::new(HashMap::new());
}

fn recording_dnd() -> Dnd<App> {
    Dnd::custom_keyed(
        |el, key, zone| {
            ZONES.with(|z| z.borrow_mut().insert(key.key().to_owned(), zone));
            el
        },
        |el, _, _| el,
    )
}
fn zone_for(key: &str) -> DropZone<App> {
    ZONES.with(|z| {
        z.borrow()
            .get(key)
            .cloned()
            .unwrap_or_else(|| panic!("missing `{key}`"))
    })
}
fn tab_centre(host: &mut Offscreen, tab: TabKey) -> (f32, f32) {
    let key = tab_key("tabs", TabId(tab.0));
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
        .unwrap()
        .visible;
    (x + w / 2.0, y + h / 2.0)
}
fn drop_on_tab(host: &mut Offscreen, tab: TabKey, paths: &[PathBuf], mods: Mods) {
    let at = tab_centre(host, tab);
    host.modifiers(mods);
    host.runtime().drag_files(paths.to_vec(), Some(at));
    host.turn();
    host.runtime().drop_files(paths.to_vec(), Some(at));
    // Rune holds a drop for another frame when the tree just changed, so the keys stay down
    // until it lands.
    idle(host);
    host.modifiers(Mods::default());
    idle(host);
}
/// Waits for `path` to appear or go, and for the operation behind it to end: the files land
/// before the app takes the operation's completion, and undo declines until it has.
fn wait_exists(host: &mut Offscreen, path: &Path, exists: bool) {
    assert!(
        host.run_until(PATIENCE, |h| {
            path.exists() == exists && !h.app().browser().has_foreground_operation()
        }),
        "{}",
        path.display()
    );
    idle(host);
}
fn local_drag(uris: Vec<String>, paths: Option<&[PathBuf]>, serial: u64) -> (DropOffer, DropData) {
    let payload = DragPayload::new(
        (1..=uris.len() as u64).map(EntryId::new).collect(),
        uris.clone(),
    );
    let offer = DropOffer::new(vec![URI_LIST.into()], DropActions::COPY | DropActions::MOVE)
        .local(true)
        .uris(uris)
        .serial(serial);
    let data = paths
        .map_or_else(DropData::default, DropData::files)
        .local(payload);
    (offer, data)
}
fn deliver(
    host: &mut Offscreen,
    zone: &DropZone<App>,
    offer: DropOffer,
    data: DropData,
    open: Option<TabOpen>,
) {
    if open.is_some() {
        act(host, |app, _| set_open_drag(app, open));
    }
    act(host, |app, tx| {
        zone.deliver(app, Dropped::new(offer, data, Mods::default()), tx);
        if open.is_some() {
            set_open_drag(app, None);
        }
    });
}
fn dwell(host: &mut Offscreen, secs: f64) {
    host.step_virtual(0.0);
    host.step_virtual(secs);
    host.step_virtual(0.0);
}
fn open_trash_tab(app: &mut App, tx: &mut rune::Tx) {
    tabs_of::open(app, None, tabs(app).len(), tx);
    app.browser.navigate(Location::uri("trash:///"));
}

#[test]
fn tab_hover_spring_file_drops_undo_and_new_tab_return_keys() {
    hosted(
        MODULE,
        "tab_hover_spring_file_drops_undo_and_new_tab_return_keys",
        |mut host| {
            let folder = fixture();
            let (root, dest) = (folder.path(), folder.path().join("archive"));
            opened(&mut host, &dest);
            let dest_tab = shown_tab(host.app());

            act(&mut host, |_, tx| tx.focus("header-new-tab", true));
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(tabs(host.app()).len(), 2);
            let root_tab = tabs(host.app())[1];
            act(&mut host, |app, tx| {
                tabs_of::show(app, root_tab, tx);
                app.browser.navigate(Location::local(root));
                open_trash_tab(app, tx);
            });
            let _ = located(&mut host, 3);
            let trash_tab = tabs(host.app())[2];
            assert!(act(&mut host, |app, tx| select(app, root_tab, tx)));

            // Spring-loaded hover ignores trash tab, cancels on leave, springs on hold.
            let dragged = vec![root.join("todo.txt")];
            let trash_at = tab_centre(&mut host, trash_tab);
            host.runtime().drag_files(dragged.clone(), Some(trash_at));
            dwell(&mut host, HOVER_DELAY + 0.1);
            assert_eq!(shown_tab(host.app()), root_tab);

            let dest_at = tab_centre(&mut host, dest_tab);
            host.runtime().drag_files(dragged.clone(), Some(dest_at));
            dwell(&mut host, 0.12);
            host.runtime().drag_files_to(Some((720.0, 500.0)));
            dwell(&mut host, HOVER_DELAY);
            assert_eq!(shown_tab(host.app()), root_tab);
            host.runtime().drag_files(dragged, Some(dest_at));
            dwell(&mut host, HOVER_DELAY + 0.1);
            assert!(host.run_until(Duration::from_secs(2), |h| shown_tab(h.app()) == dest_tab));

            // Same-parent drop and modal dialog refuse drops; move + undo + Ctrl-copy work.
            drop_on_tab(
                &mut host,
                root_tab,
                &[root.join("todo.txt")],
                Mods::default(),
            );
            assert_eq!(shown_tab(host.app()), dest_tab);

            assert!(act(&mut host, |app, tx| select(app, root_tab, tx)));
            act(&mut host, |app, _| {
                error_dialog::show(app, Error::new("Blocked", "Modal"))
            });
            drop_on_tab(
                &mut host,
                dest_tab,
                &[root.join("todo.txt")],
                Mods::default(),
            );
            assert!(shown_tab(host.app()) == root_tab && !dest.join("todo.txt").exists());
            press(&mut host, Key::Escape, Mods::default());

            drop_on_tab(
                &mut host,
                dest_tab,
                &[root.join("todo.txt"), root.join("pictures")],
                Mods::default(),
            );
            assert_eq!(shown_tab(host.app()), dest_tab);
            wait_exists(&mut host, &dest.join("todo.txt"), true);
            wait_exists(&mut host, &dest.join("pictures/photo.txt"), true);
            assert!(!root.join("todo.txt").exists() && !root.join("pictures").exists());

            assert_eq!(
                act(&mut host, |app, tx| run(app, "undo", On::Focus, tx)),
                Outcome::Ran
            );
            wait_exists(&mut host, &root.join("todo.txt"), true);
            wait_exists(&mut host, &root.join("pictures/photo.txt"), true);

            assert!(act(&mut host, |app, tx| select(app, root_tab, tx)));
            drop_on_tab(&mut host, dest_tab, &[root.join("readme.md")], ctrl());
            wait_exists(&mut host, &dest.join("readme.md"), true);
            assert!(shown_tab(host.app()) == dest_tab && root.join("readme.md").exists());
        },
    );
}

#[test]
fn in_process_open_drags_and_modal_image_drop_policy() {
    hosted(
        MODULE,
        "in_process_open_drags_and_modal_image_drop_policy",
        |mut host| {
            ZONES.with(|z| z.borrow_mut().clear());
            let folder = fixture();
            let (root, dest, docs) = (
                folder.path(),
                folder.path().join("archive"),
                folder.path().join("documents"),
            );
            opened(&mut host, root);
            act(&mut host, |app, _| {
                set_dnd(app, recording_dnd());
                crate::shell::saved(app).change(|s| s.open_folder_after_drop = true);
            });

            let (offer, data) =
                local_drag(vec![file_uri(&docs)], Some(std::slice::from_ref(&docs)), 1);
            act(&mut host, |app, _| set_open_drag(app, Some(TabOpen::AtEnd)));
            let hdr = zone_for("header-new-tab");
            assert_eq!(
                hdr.choose(host.app(), &offer, Mods::default()),
                Some(DropAction::Copy)
            );
            deliver(&mut host, &hdr, offer, data, Some(TabOpen::AtEnd));
            assert_eq!(
                located(&mut host, 2),
                [Some(Location::local(root)), Some(Location::local(&docs))]
            );

            act(&mut host, open_trash_tab);
            let _ = located(&mut host, 3);
            let trash_z = zone_for(&tab_key("tabs", TabId(tabs(host.app())[2].0)));
            let dirs = [root.join("pictures"), root.join("archive")];
            let (offer, data) =
                local_drag(dirs.iter().map(|p| file_uri(p)).collect(), Some(&dirs), 2);
            act(&mut host, |app, _| set_open_drag(app, Some(TabOpen::AtEnd)));
            assert!(
                trash_z
                    .choose(host.app(), &offer, Mods::default())
                    .is_none()
                    && trash_z.rejects()
            );
            deliver(
                &mut host,
                &zone_for("tabs"),
                offer,
                data,
                Some(TabOpen::AtEnd),
            );
            assert_eq!(
                located(&mut host, 5)[3..],
                [
                    Some(Location::local(&dirs[0])),
                    Some(Location::local(&dirs[1]))
                ]
            );

            let pinned = tempfile::tempdir().unwrap();
            let p_buf = [pinned.path().to_path_buf()];
            let (offer, data) = local_drag(vec![file_uri(pinned.path())], Some(&p_buf), 3);
            let first_z = zone_for(&tab_key("tabs", TabId(tabs(host.app())[0].0)));
            deliver(&mut host, &first_z, offer, data, Some(TabOpen::AtGap));
            assert_eq!(
                located(&mut host, 6)[1],
                Some(Location::local(pinned.path()))
            );

            let (root_tab, dest_tab) = (tabs(host.app())[0], tabs(host.app())[5]);
            assert!(act(&mut host, |app, tx| select(app, root_tab, tx)));
            let dest_z = zone_for(&tab_key("tabs", TabId(dest_tab.0)));
            let png_count = |dir: &Path| {
                std::fs::read_dir(dir)
                    .unwrap()
                    .filter_map(Result::ok)
                    .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
                    .count()
            };
            let mut png = Cursor::new(Vec::new());
            image::RgbImage::from_pixel(2, 2, image::Rgb([40, 120, 220]))
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let png = png.into_inner();

            act(&mut host, |app, _| {
                error_dialog::show(app, Error::new("Notice", "Modal"))
            });
            let img_offer = DropOffer::new(vec!["image/png".into()], DropActions::COPY);
            assert_eq!(
                dest_z.choose(host.app(), &img_offer, Mods::default()),
                Some(DropAction::Copy)
            );
            deliver(
                &mut host,
                &dest_z,
                img_offer,
                DropData::new(vec![DropItem::new("image/png", png.clone())]),
                None,
            );
            assert!(host.run_until(PATIENCE, |_| png_count(&dest) == 1));
            assert_eq!(
                (
                    shown_tab(host.app()),
                    host.app().browser().active_location()
                ),
                (root_tab, Some(Location::local(root)))
            );

            let todo_uri = file_uri(&root.join("todo.txt"));
            for (offer, data) in [
                (
                    DropOffer::new(vec![URI_LIST.into()], DropActions::COPY | DropActions::MOVE)
                        .uris(vec![todo_uri.clone()]),
                    DropData::files(&[root.join("todo.txt")]),
                ),
                (
                    DropOffer::new(
                        vec![URI_LIST.into(), "image/png".into()],
                        DropActions::COPY | DropActions::MOVE,
                    )
                    .uris(vec![todo_uri.clone()]),
                    DropData::new(vec![
                        DropItem::new(URI_LIST, format!("{todo_uri}\r\n").into_bytes()),
                        DropItem::new("image/png", png.clone()),
                    ]),
                ),
            ] {
                assert_eq!(dest_z.choose(host.app(), &offer, Mods::default()), None);
                deliver(&mut host, &dest_z, offer, data, None);
            }
            assert!(png_count(&dest) == 1 && !dest.join("todo.txt").exists());

            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |h| !crate::shell::modal_open(h.app())));
            deliver(
                &mut host,
                &dest_z,
                DropOffer::new(vec!["image/png".into()], DropActions::COPY),
                DropData::new(vec![DropItem::new("image/png", png)]),
                None,
            );
            assert!(
                shown_tab(host.app()) == dest_tab
                    && host.run_until(PATIENCE, |_| png_count(&dest) == 2)
            );
        },
    );
}

#[test]
fn dragging_missing_and_unmounted_folders_onto_tab_strip_uses_open_argument_pipeline() {
    let source = RemoteFileSource::new();
    let (share_uri, share_loc) = (
        "sftp://files.example/drag-share",
        Location::uri("sftp://files.example/drag-share"),
    );
    source.set_listing(
        share_uri,
        vec![remote_file_entry(
            Location::uri("sftp://files.example/drag-share/notes.txt"),
            "notes.txt",
        )],
    );
    let probe_source = source.clone();

    hosted_with_source(
        MODULE,
        "dragging_missing_and_unmounted_folders_onto_tab_strip_uses_open_argument_pipeline",
        move || Rc::new(source),
        move |mut host| {
            ZONES.with(|z| z.borrow_mut().clear());
            let folder = fixture();
            let (missing_path, missing_loc) = (
                folder.path().join("missing-drop"),
                Location::local(folder.path().join("missing-drop")),
            );
            opened(&mut host, folder.path());
            let mount_calls = Rc::new(Cell::new(0));
            let probe = Rc::new(DelayedRemoteDirProbe {
                source: probe_source,
                target_uri: share_uri.into(),
                mounted: Rc::new(Cell::new(false)),
                mount_calls: Rc::clone(&mount_calls),
                mount_delay: Duration::ZERO,
            });
            act(&mut host, |app, _| {
                set_dnd(app, recording_dnd());
                set_window_probe(app, Some(probe));
            });

            let (offer, data) =
                local_drag(vec![file_uri(&missing_path), share_uri.into()], None, 1);
            deliver(
                &mut host,
                &zone_for("header-new-tab"),
                offer,
                data,
                Some(TabOpen::AtEnd),
            );

            let (missing_tab, remote_tab) = (tabs(host.app())[1], tabs(host.app())[2]);
            assert_eq!(shown_tab(host.app()), remote_tab);
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&share_loc)
                    && h.app()
                        .browser()
                        .entry_at(0, 0)
                        .is_some_and(|e| e.display_name == "notes.txt")
            }));
            assert!(mount_calls.get() == 1 && status_node(&host).is_none());

            assert!(act(&mut host, |app, tx| select(app, missing_tab, tx)));
            assert!(host.run_until(PATIENCE, |h| {
                status_node(h)
                    .as_ref()
                    .and_then(|n| find_by_key(n, RETRY_KEY))
                    .is_some()
            }));
            assert!(
                host.app().title() == "missing-drop — Strata"
                    && error_dialog::shown_details(host.app()).is_none()
            );

            std::fs::create_dir(&missing_path).unwrap();
            click_key(&mut host, RETRY_KEY);
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
                    == Some(&missing_loc)
                    && status_node(h).is_none())
            );
        },
    );
}
