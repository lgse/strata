// SPDX-License-Identifier: MIT

use std::{cell::Cell, collections::BTreeSet, future::Future, path::Path, rc::Rc};

use rune::{Icon, Key, KeyEvent, Mods, text::Facing};
use strata_components::{
    context_menu::{MenuIcon, MenuModel},
    contract::{EntryId, Rect},
    progress_dock::jobs::JobStatus,
};
use strata_core::{
    model::{ActionDefinition, Location},
    storage::config_directory,
};
use strata_desktop::keys::{Binding, Key as CatalogKey, Keymap, Map, bindings::*, use_keymap};
use strata_fs::services::{
    ActionRegistry, ActionWriteRequest, InvocationSource, JobId, JobRequest,
};
use strata_kit::{
    icons::{IconName, lucide},
    look::Look,
};

use super::{
    ACTION_ICON_SLUGS, NumberedActions, action_icon, action_icon_glyph, is_known_action_icon,
};
use crate::{
    host::{offscreen::Offscreen, queues},
    menus::{self, Request},
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, folder_of, hosted, in_own_process, send_key, view},
};

const MODULE: &str = "custom_actions::tests";

fn write_action(id: &str, body: &str) {
    let dir = config_directory().join("actions").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("action.toml"), body).unwrap();
}
fn write_rec_action(id: &str, name: &str, when: &str, log: &Path) {
    write_action(
        id,
        &format!(
            "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\nmenu = \"top\"\n[when]\n{when}\n\
         [run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nworking_directory = \"parent\"\n\
         args = [\"-c\", \"printf '%s|%s|%s' \\\"$1\\\" \\\"$2\\\" \\\"$(pwd)\\\" > '{}'\", \"sh\", \"{{parent}}\", \"{{paths}}\"]\n",
            log.display()
        ),
    );
}
fn refocus(h: &mut Offscreen) {
    h.runtime().update(|app, tx| {
        if let Some(v) = shell::view_focus(app) {
            tx.focus(v.to_owned(), true);
        }
    });
    while h.turn() {}
}
fn open_folder(h: &mut Offscreen, path: &Path) {
    h.app().open(Location::local(path));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while h.turn() {}
    refocus(h);
}
fn cat_len(h: &Offscreen) -> usize {
    h.app()
        .custom_actions
        .services
        .as_ref()
        .map_or(0, |s| s.registry.catalog().actions().len())
}
fn sec_labels(m: &MenuModel) -> Vec<Vec<String>> {
    m.sections
        .iter()
        .filter(|s| !s.items.is_empty())
        .map(|s| s.items.iter().map(|i| i.label.clone()).collect())
        .collect()
}
fn custom_sec(m: &MenuModel) -> Option<&strata_components::context_menu::Section> {
    m.sections
        .iter()
        .find(|s| s.items.iter().any(|i| super::is_menu_action(&i.action)))
}
fn open_menu(h: &mut Offscreen, id: EntryId) {
    h.runtime().update(|app, tx| {
        menus::open(
            app,
            Request {
                depth: 0,
                entry: Some(id),
                anchor: Rect::new(20.0, 20.0, 80.0, 24.0),
            },
            tx,
        )
    });
    while h.turn() {}
}
fn key(h: &mut Offscreen, k: Key, mods: Mods) {
    send_key(h, KeyEvent { key: k, mods });
    while h.turn() {}
}
fn press_el(h: &mut Offscreen, k: &str) {
    assert!(
        h.run_until(PATIENCE, |h| h
            .elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(k))),
        "{k}"
    );
    let [x, y, w, bh] = h
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .unwrap()
        .visible;
    h.runtime().pointer_move(x + w / 2.0, y + bh / 2.0);
    h.runtime().pointer_down(x + w / 2.0, y + bh / 2.0);
    h.turn();
    h.runtime().pointer_up(x + w / 2.0, y + bh / 2.0);
    while h.turn() {}
}

fn icon_uv(h: &mut Offscreen, glyph: &'static Icon, size: f32) -> ([f32; 2], f32) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "positive size"
    )]
    let canvas = (size - 1.0 / 64.0).ceil().max(1.0) as u32;
    let q = h
        .runtime()
        .text
        .icon_quad_sized(glyph, (canvas, size), [0.0, 0.0], Facing::Upright)
        .unwrap();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "non-negative UV"
    )]
    let page = (q.uv[1] as u32) / rune::text::ATLAS_SIZE;
    #[expect(clippy::cast_precision_loss, reason = "atlas page fits in f32")]
    (
        [q.uv[0], q.uv[1] - (page * rune::text::ATLAS_SIZE) as f32],
        page as f32,
    )
}

pub(crate) fn assert_dialog_header_icon(
    host: &mut Offscreen,
    dialog_key: &str,
    expected_asset: &str,
    wrong_asset: &str,
) {
    let els = host.elements();
    let tk = format!("{dialog_key}-title");
    let hid = els
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(tk.as_str()))
        .unwrap()
        .parent
        .unwrap();
    let hdr = els[hid].parent.unwrap();
    let boxes: Vec<usize> = els
        .iter()
        .enumerate()
        .filter(|&(i, e)| !e.exiting && e.parent == Some(hdr) && i != hid)
        .map(|(i, _)| i)
        .collect();
    let icons: Vec<_> = els
        .iter()
        .filter(|e| !e.exiting && e.role == "icon" && e.parent.is_some_and(|p| boxes.contains(&p)))
        .collect();
    assert_eq!(icons.len(), 1);
    let r = icons[0].rect;
    let sz = r[2].min(r[3]);
    let (exp, bad) = (
        host.app().look.icon_named(expected_asset).unwrap(),
        host.app().look.icon_named(wrong_asset).unwrap(),
    );
    let (wuv, buv) = (icon_uv(host, exp, sz), icon_uv(host, bad, sz));
    assert_ne!(wuv, buv);
    let hit = |rect: [f32; 4], uv: [f32; 4], page: f32, t: ([f32; 2], f32)| {
        (rect[0] - r[0]).abs() <= 1.5
            && (rect[1] - r[1]).abs() <= 1.5
            && (uv[0] - t.0[0]).abs() < 0.5
            && (uv[1] - t.0[1]).abs() < 0.5
            && (page - t.1).abs() < 0.5
    };
    let insts = &host.runtime().instances;
    assert!(
        insts.iter().any(|i| hit(i.rect, i.uv, i.params[0], wuv))
            && !insts.iter().any(|i| hit(i.rect, i.uv, i.params[0], buv))
    );
}

#[test]
fn every_action_icon_slug_resolves_to_its_exact_lucide_asset() {
    let (mut distinct, mut look) = (BTreeSet::new(), Look::fallback(true));
    look.icons = lucide::SET;
    for &slug in ACTION_ICON_SLUGS {
        let sem = action_icon(Some(slug));
        assert!(
            is_known_action_icon(slug)
                && distinct.insert(sem)
                && look.icon(sem).name == format!("strata-{slug}")
                && std::ptr::eq(look.icon(sem), action_icon_glyph(&look, Some(slug)))
        );
    }
    assert_eq!(
        (
            action_icon(None),
            action_icon_glyph(&look, Some("not-bundled")).name
        ),
        (IconName::Play, "strata-play")
    );
}

#[test]
fn menu_placement_icons_reload_stability_confirmation_and_jobs_lifecycle() {
    hosted(
        MODULE,
        "menu_placement_icons_reload_stability_confirmation_and_jobs_lifecycle",
        |mut host| {
            let folder = folder_of(&["todo.txt"]);
            let log = folder.path().join("rec.log");
            write_action(
                "alpha-printer",
                &format!(
                    "schema_version = 1\nid = \"alpha-printer\"\nname = \"Alpha Printer\"\nicon = \"printer\"\nmenu = \"top\"\n\
             [when]\nextensions = [\"txt\"]\n[run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nconfirm = true\n\
             args = [\"-c\", \"printf '%s\\\\n' \\\"$1\\\" >> '{}'\", \"sh\", \"{{paths}}\"]\n",
                    log.display()
                ),
            );
            write_action(
                "beta-sub",
                "schema_version = 1\nid = \"beta-sub\"\nname = \"Beta sub\"\nicon = \"code-xml\"\nmenu = \"submenu\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"/bin/true\"\nargs = [\"{paths}\"]\n",
            );
            for (id, name, group) in [
                ("gif-small", "Small", "Video to GIF"),
                ("compress", "Balanced", "compress video"),
                ("gif-clear", "Clear", "Video to GIF"),
            ] {
                write_action(
                    id,
                    &format!(
                        "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\nsubmenu = \"{group}\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"true\"\nargs = [\"{{paths}}\"]\n"
                    ),
                );
            }
            open_folder(&mut host, folder.path());
            assert!(host.run_until(PATIENCE, |h| cat_len(h) == 5));

            let id = shell::id_of(host.app(), &Location::local(folder.path().join("todo.txt")));
            open_menu(&mut host, id);
            let model = host.app().menu.state.model().unwrap().clone();
            let secs = sec_labels(&model);
            let ci = secs
                .iter()
                .position(|s| s.iter().any(|l| l == "Alpha Printer"))
                .unwrap();
            assert_eq!(
                (&secs[ci][..], secs[ci + 1][0].as_str()),
                (
                    &[
                        "Alpha Printer".into(),
                        "Actions".into(),
                        "compress video".into(),
                        "Video to GIF".into()
                    ][..],
                    "Cut"
                )
            );
            let cs = custom_sec(&model).unwrap();
            let children = |index: usize| {
                cs.items[index].submenu.as_ref().unwrap()[0]
                    .items
                    .iter()
                    .map(|item| item.label.as_str())
                    .collect::<Vec<_>>()
            };
            assert_eq!(children(2), ["Balanced"]);
            assert_eq!(children(3), ["Clear", "Small"]);
            let (Some(MenuIcon::Named(pi)), Some(MenuIcon::Named(si))) = (
                &cs.items[0].icon,
                &cs.items[1].submenu.as_ref().unwrap()[0].items[0].icon,
            ) else {
                panic!()
            };
            assert_eq!(
                (
                    host.app().look.icon(*pi).name,
                    host.app().look.icon(*si).name
                ),
                ("strata-printer", "strata-code-xml")
            );

            write_action(
                "gamma-sub",
                "schema_version = 1\nid = \"gamma-sub\"\nname = \"Gamma sub\"\nmenu = \"submenu\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"/bin/true\"\nargs = [\"{paths}\"]\n",
            );
            host.runtime().update(|app, _| {
                let _ = super::shared_registry(app);
            });
            assert!(host.run_until(PATIENCE, |h| cat_len(h) == 6));
            while host.turn() {}
            let sub_len = |h: &Offscreen| {
                custom_sec(h.app().menu.state.model()?)?
                    .items
                    .iter()
                    .find(|item| item.label == "Actions")?
                    .submenu
                    .as_ref()
                    .map(|s| s[0].items.len())
            };
            assert_eq!(sub_len(&host), Some(1));
            key(&mut host, Key::Escape, Mods::default());
            open_menu(&mut host, id);
            assert_eq!(sub_len(&host), Some(2));

            let act = custom_sec(host.app().menu.state.model().unwrap())
                .unwrap()
                .items[0]
                .action
                .clone();
            let trigger = |h: &mut Offscreen| {
                let a = act.clone();
                h.runtime().update(move |app, _| {
                    app.menu.state.close();
                    super::activate_menu_action(app, &a);
                });
                assert!(h.run_until(PATIENCE, |h| h.app().custom_actions.confirm_open));
                while h.turn() {}
            };
            trigger(&mut host);
            key(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().custom_actions.confirm_open && !log.exists());

            open_menu(&mut host, id);
            trigger(&mut host);
            let ck = format!(
                "custom-action-confirm-{}",
                host.app().custom_actions.confirm_generation
            );
            assert_dialog_header_icon(&mut host, &ck, "strata-printer", "strata-play");
            key(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().custom_actions.jobs_state.is_open()
                    && h.app()
                        .custom_actions
                        .job_rows
                        .first()
                        .is_some_and(|r| r.status == JobStatus::Succeeded)
            }));
            assert!(
                host.app()
                    .look
                    .icon(host.app().custom_actions.job_rows[0].icon)
                    .name
                    == "strata-printer"
                    && std::fs::read_to_string(&log).unwrap()
                        == format!("{}\n", folder.path().join("todo.txt").display())
            );
            press_el(&mut host, "jobs-clear");
            assert!(
                host.app().custom_actions.job_rows.is_empty()
                    && !host.app().custom_actions.jobs_state.is_open()
            );
        },
    );
}

fn enqueue_quiet_action(host: &mut Offscreen, folder: &Path, name: &'static str, cancel: bool) {
    let parent = folder.to_owned();
    host.runtime().update(move |app, tx| {
        let catalog = app.custom_actions.catalog().expect("actions loaded");
        let action = catalog.get(name).expect("test action registered").clone();
        let request = JobRequest {
            action,
            inputs: vec![parent.join("todo.txt")],
            parent,
            source: InvocationSource::Selection,
        };
        super::jobs::enqueue_and_present(app, request, tx);
        assert!(!app.custom_actions.jobs_state.is_open());
        assert_eq!(app.custom_actions.job_rows[0].name, name);
        if cancel {
            let id = app.custom_actions.job_rows[0].id;
            assert!(super::shared_jobs(app).cancel(JobId(id)));
        }
    });
}

#[test]
fn jobs_panel_opens_once_for_failures_in_the_launching_window() {
    in_own_process(
        &format!("{MODULE}::jobs_panel_opens_once_for_failures_in_the_launching_window"),
        &[],
        || {
            let folder = folder_of(&["todo.txt"]);
            let cases = [
                ("error", "on-error", "false", JobStatus::Failed),
                ("silent", "never", "false", JobStatus::Failed),
                ("success", "on-error", "true", JobStatus::Succeeded),
                ("cancel", "on-error", "false", JobStatus::Cancelled),
            ];
            for (id, policy, program, _) in cases {
                write_action(
                    id,
                    &format!(
                        "schema_version = 1\nid = \"{id}\"\nname = \"{id}\"\n[when]\n[run]\n\
                     runtime = \"command\"\nprogram = \"/bin/{program}\"\njobs_panel = \"{policy}\"\n"
                    ),
                );
            }
            let ui = UiThread::claim().expect("UI thread");
            let mut host = Offscreen::new(ui, startup::load_settings());
            let mut other = Offscreen::new(ui, shell::share_settings(host.app()));
            open_folder(&mut host, folder.path());
            while other.turn() {}
            assert!(host.run_until(PATIENCE, |h| cat_len(h) == cases.len()));
            for (name, policy, _, expected) in cases {
                enqueue_quiet_action(
                    &mut host,
                    folder.path(),
                    name,
                    expected == JobStatus::Cancelled,
                );
                let finished = |h: &Offscreen| {
                    h.app()
                        .custom_actions
                        .job_rows
                        .iter()
                        .any(|row| row.name == name && row.status == expected)
                };
                assert!(host.run_until(PATIENCE, finished), "{name}");
                assert!(other.run_until(PATIENCE, finished), "{name}");
                assert!(!other.app().custom_actions.jobs_state.is_open());
                let should_open = policy == "on-error" && expected == JobStatus::Failed;
                assert_eq!(host.app().custom_actions.jobs_state.is_open(), should_open);
                if should_open {
                    key(&mut host, Key::Escape, Mods::default());
                    assert!(!host.app().custom_actions.jobs_state.is_open());
                }
            }

            let mut late = Offscreen::new(ui, shell::share_settings(host.app()));
            assert!(
                late.run_until(PATIENCE, |h| h.app().custom_actions.job_rows.len()
                    == cases.len())
            );
            press_el(&mut host, "jobs");
            assert!(host.app().custom_actions.jobs_state.is_open());
            press_el(&mut late, "jobs");
            press_el(&mut late, "jobs-clear");
            assert!(host.run_until(PATIENCE, |h| h.app().custom_actions.job_rows.is_empty()));
            assert!(!host.app().custom_actions.jobs_state.is_open());
        },
    );
}

#[test]
fn slots_numbered_helpers_and_focused_column_targeting() {
    hosted(
        MODULE,
        "slots_numbered_helpers_and_focused_column_targeting",
        |mut host| {
            let ld = tempfile::tempdir().unwrap();
            let (md_log, dir_log) = (ld.path().join("md.log"), ld.path().join("dir.log"));
            write_rec_action("alpha-md", "Alpha md", "extensions = [\"md\"]", &md_log);
            write_rec_action(
                "folder-only",
                "Folder only",
                "kinds = [\"folder\"]",
                &dir_log,
            );
            let _km = use_keymap(
                Keymap::defaults()
                    .with(
                        Map::Default,
                        CUSTOM_ACTION_1,
                        vec![Binding::alt(CatalogKey::_1)],
                    )
                    .with(
                        Map::Default,
                        CUSTOM_ACTION_3,
                        vec![Binding::alt(CatalogKey::_3)],
                    ),
            );
            let root = folder_of(&["root.txt"]);
            let (child, nested) = (root.path().join("sub"), root.path().join("sub/nested.md"));
            std::fs::create_dir(&child).unwrap();
            std::fs::write(&nested, "nested").unwrap();
            open_folder(&mut host, root.path());
            assert!(host.run_until(PATIENCE, |h| cat_len(h) == 2));

            let alt = Mods {
                alt: true,
                ..Mods::default()
            };
            assert!(
                host.app()
                    .browser()
                    .select_entries_by_name_at(0, &["root.txt".into()])
            );
            while host.turn() {}
            key(&mut host, Key::Text("3".into()), alt);
            assert_eq!(host.app().tenxer.flash.text(), Some("No action 3"));
            key(&mut host, Key::Text("1".into()), alt);
            assert_eq!(host.app().tenxer.flash.text(), Some("No matching actions"));

            host.app().browser().select(0, 0);
            while host.turn() {}
            key(&mut host, Key::Right, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(1)
                    .is_some_and(|c| c.total == 1)
                    && h.app().columns.active_depth() == 1
            }));
            host.app().browser().select(1, 0);
            while host.turn() {}
            host.runtime().update(|app, _| {
                app.columns.hold_header(Some(0));
                let sel: NumberedActions =
                    super::numbered_actions(app, InvocationSource::Selection);
                assert_eq!(sel.targets, vec![Location::local(&nested)]);
            });
            while host.turn() {}

            let exp_md = format!(
                "{}|{}|{}",
                child.display(),
                nested.display(),
                child.display()
            );
            key(&mut host, Key::Text("1".into()), alt);
            assert!(
                host.run_until(PATIENCE, |_| md_log.exists())
                    && std::fs::read_to_string(&md_log).unwrap() == exp_md
            );
            std::fs::remove_file(&md_log).unwrap();
            key(&mut host, Key::Escape, Mods::default());

            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
                app.columns.hold_header(Some(0));
            });
            while host.turn() {}
            refocus(&mut host);
            for k in [";", "1"] {
                key(&mut host, Key::Text(k.into()), Mods::default());
            }
            assert!(
                host.run_until(PATIENCE, |_| md_log.exists())
                    && std::fs::read_to_string(&md_log).unwrap() == exp_md
            );
            key(&mut host, Key::Escape, Mods::default());
            refocus(&mut host);
            for k in [";", ".", "1"] {
                key(&mut host, Key::Text(k.into()), Mods::default());
            }
            assert!(
                host.run_until(PATIENCE, |_| dir_log.exists())
                    && std::fs::read_to_string(&dir_log).unwrap()
                        == format!("{p}|{p}|{p}", p = child.display())
            );
        },
    );
}

fn spawn_reg<F: Future<Output = ()> + 'static>(
    h: &mut Offscreen,
    f: impl FnOnce(Rc<ActionRegistry>) -> F + 'static,
) {
    h.runtime().update(move |app, _| {
        let reg = super::shared_registry(app);
        glib::MainContext::default().spawn_local(f(reg));
    });
}

#[test]
fn shared_action_registry_live_sync_and_release_across_windows() {
    in_own_process(
        &format!("{MODULE}::shared_action_registry_live_sync_and_release_across_windows"),
        &[],
        || {
            let folder = folder_of(&["todo.txt"]);
            let ran = folder.path().join("sync.txt");
            let _km = use_keymap(Keymap::defaults().with(
                Map::Default,
                CUSTOM_ACTION_1,
                vec![Binding::alt(CatalogKey::_1)],
            ));
            let ui = UiThread::claim().unwrap();
            let mut w1 = Offscreen::new(ui, startup::load_settings());
            let mut w2 = Offscreen::new(ui, shell::share_settings(w1.app()));
            open_folder(&mut w2, folder.path());
            while w1.turn() {}

            let reg = |h: &Offscreen| {
                h.app()
                    .custom_actions
                    .services
                    .as_ref()
                    .unwrap()
                    .registry
                    .clone()
            };
            let weak = Rc::downgrade(&reg(&w1));
            assert!(Rc::ptr_eq(&reg(&w1), &reg(&w2)));
            let (w2_id, wakes) = (shell::window_id(w2.app()), Rc::new(Cell::new(0usize)));
            queues::follow_with(w2_id, shell::window_later(w2.app()).downgrade(), {
                let w = Rc::clone(&wakes);
                move || w.set(w.get() + 1)
            });

            let req = |name: &str| {
                ActionWriteRequest {
                definition: ActionDefinition::parse(&format!(
                    "schema_version = 1\nid = \"sync-demo\"\nname = \"{name}\"\nmenu = \"top\"\n\
                     [when]\nextensions = [\"txt\"]\n[run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\n\
                     args = [\"-c\", \"printf '%s' \\\"$1\\\" > '{}'\", \"sh\", \"{{paths}}\"]\n",
                    ran.display()
                ))
                .unwrap(),
                script: None,
            }
            };
            let has_name = |h: &Offscreen, n: &str| {
                !view::all(&h.tree(), &|node| view::text(node, "name") == n).is_empty()
            };
            let alt1 = |h: &mut Offscreen| {
                refocus(h);
                key(
                    h,
                    Key::Text("1".into()),
                    Mods {
                        alt: true,
                        ..Mods::default()
                    },
                );
            };
            let todo_id = shell::id_of(w2.app(), &Location::local(folder.path().join("todo.txt")));

            press_el(&mut w2, "header-settings");
            press_el(&mut w2, "settings-nav-keyboard");
            for (name, create) in [("Sync Demo", true), ("Sync Renamed", false)] {
                let (b, r) = (wakes.get(), req(name));
                spawn_reg(&mut w1, move |reg| async move {
                    if create {
                        reg.create(r).await.unwrap();
                    } else {
                        reg.write(r).await.unwrap();
                    }
                });
                assert!(
                    w1.run_until(PATIENCE, |h| h
                        .app()
                        .custom_actions
                        .catalog()
                        .is_some_and(|c| c.actions().iter().any(|a| a.name() == name)))
                        && wakes.get() > b
                );
                while w2.turn() {}
                assert!(has_name(&w2, name));
            }
            assert!(!has_name(&w2, "Sync Demo"));
            press_el(&mut w2, "settings-close");
            open_menu(&mut w2, todo_id);
            assert!(
                sec_labels(w2.app().menu.state.model().unwrap())
                    .into_iter()
                    .flatten()
                    .any(|l| l == "Sync Renamed")
            );
            key(&mut w2, Key::Escape, Mods::default());
            alt1(&mut w2);
            assert!(w2.run_until(PATIENCE, |_| ran.exists()));
            key(&mut w2, Key::Escape, Mods::default());

            spawn_reg(&mut w1, |reg| async move {
                reg.set_enabled("sync-demo".into(), false).await.unwrap();
            });
            assert!(w1.run_until(PATIENCE, |h| {
                h.app()
                    .custom_actions
                    .catalog()
                    .is_some_and(|c| c.actions().first().is_some_and(|a| !a.definition.enabled))
            }));
            while w2.turn() {}
            alt1(&mut w2);
            assert_eq!(w2.app().tenxer.flash.text(), Some("No matching actions"));

            spawn_reg(&mut w1, |reg| async move {
                reg.delete("sync-demo".into()).await.unwrap();
            });
            assert!(w1.run_until(PATIENCE, |h| cat_len(h) == 0));
            while w2.turn() {}
            alt1(&mut w2);
            assert_eq!(w2.app().tenxer.flash.text(), Some("No action 1"));
            queues::forget(w2_id);

            drop(w1);
            assert!(weak.upgrade().is_some() && super::shared::loaded_catalog().is_some());
            drop(w2);
            let dl = std::time::Instant::now() + PATIENCE;
            while weak.upgrade().is_some() && std::time::Instant::now() < dl {
                if !glib::MainContext::default().iteration(false) {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            assert!(weak.upgrade().is_none() && super::shared::loaded_catalog().is_none());
        },
    );
}
