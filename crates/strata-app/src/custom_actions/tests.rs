// SPDX-License-Identifier: MIT

use std::{cell::Cell, collections::BTreeSet, path::Path, rc::Rc};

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
use strata_fs::services::{ActionWriteRequest, InvocationSource};
use strata_kit::{
    icons::{IconName, catppuccin, lucide},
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
    std::fs::create_dir_all(&dir).expect("action dir");
    std::fs::write(dir.join("action.toml"), body).expect("action.toml");
}

fn open_folder(host: &mut Offscreen, path: &Path) {
    host.app().open(Location::local(path));
    let listed = |h: &Offscreen| h.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, listed), "folder listed");
    while host.turn() {}
    host.runtime().update(|app, tx| {
        if let Some(view) = shell::view_focus(app) {
            tx.focus(view.to_owned(), true);
        }
    });
    while host.turn() {}
}

fn entry_id(host: &Offscreen, folder: &Path, name: &str) -> EntryId {
    shell::id_of(host.app(), &Location::local(folder.join(name)))
}

fn catalog_len(host: &Offscreen) -> usize {
    host.app()
        .custom_actions
        .services
        .as_ref()
        .map_or(0, |s| s.registry.catalog().actions().len())
}

fn section_labels(model: &MenuModel) -> Vec<Vec<String>> {
    model
        .sections
        .iter()
        .filter(|s| !s.items.is_empty())
        .map(|s| s.items.iter().map(|i| i.label.clone()).collect())
        .collect()
}

#[test]
fn menu_places_top_and_submenu_actions_before_edit_rows_and_keeps_them_while_open() {
    hosted(
        MODULE,
        "menu_places_top_and_submenu_actions_before_edit_rows_and_keeps_them_while_open",
        |mut host| {
            write_action(
                "alpha-top",
                "schema_version = 1\nid = \"alpha-top\"\nname = \"Alpha top\"\nmenu = \"top\"\n[when]\nextensions = [\"txt\"]\n[run]\nruntime = \"command\"\nprogram = \"/bin/true\"\nargs = [\"{paths}\"]\n",
            );
            write_action(
                "beta-sub",
                "schema_version = 1\nid = \"beta-sub\"\nname = \"Beta sub\"\nmenu = \"submenu\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"/bin/true\"\nargs = [\"{paths}\"]\n",
            );
            let folder = folder_of(&["todo.txt"]);
            open_folder(&mut host, folder.path());
            assert!(
                host.run_until(PATIENCE, |h| catalog_len(h) == 2),
                "initial catalog reload"
            );

            let id = entry_id(&host, folder.path(), "todo.txt");
            open_entry_menu(&mut host, id);
            assert_initial_menu_sections(&host);

            write_action(
                "gamma-sub",
                "schema_version = 1\nid = \"gamma-sub\"\nname = \"Gamma sub\"\nmenu = \"submenu\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"/bin/true\"\nargs = [\"{paths}\"]\n",
            );
            host.runtime().update(|app, _| {
                let _ = super::shared_registry(app);
            });
            assert!(
                host.run_until(PATIENCE, |h| catalog_len(h) == 3),
                "the reload adopts Gamma sub"
            );
            while host.turn() {}
            assert_eq!(
                submenu_item_count(&host),
                Some(1),
                "the open menu is unchanged"
            );

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            assert!(!host.app().menu.state.is_open());
            open_entry_menu(&mut host, id);
            assert_eq!(
                submenu_item_count(&host),
                Some(2),
                "the next menu shows Gamma sub"
            );
        },
    );
}

fn open_entry_menu(host: &mut Offscreen, id: EntryId) {
    host.runtime().update(|app, tx| {
        menus::open(
            app,
            Request {
                depth: 0,
                entry: Some(id),
                anchor: Rect::new(20.0, 20.0, 80.0, 24.0),
            },
            tx,
        );
    });
    while host.turn() {}
}

fn assert_initial_menu_sections(host: &Offscreen) {
    let model = host
        .app()
        .menu
        .state
        .model()
        .expect("open menu model")
        .clone();
    let sections = section_labels(&model);
    let custom_idx = sections
        .iter()
        .position(|s| s.iter().any(|l| l == "Alpha top"))
        .expect("custom section present");
    assert_eq!(sections[custom_idx], ["Alpha top", "Actions"]);
    assert_eq!(sections[custom_idx + 1][0], "Cut");
    let submenu = custom_section(&model).expect("custom section").items[1]
        .submenu
        .as_ref()
        .expect("Actions submenu");
    assert_eq!(submenu[0].items[0].label, "Beta sub");
}

fn custom_section(model: &MenuModel) -> Option<&strata_components::context_menu::Section> {
    model.sections.iter().find(|section| {
        section
            .items
            .iter()
            .any(|item| super::is_menu_action(&item.action))
    })
}

fn submenu_item_count(host: &Offscreen) -> Option<usize> {
    let model = host.app().menu.state.model()?;
    let submenu = custom_section(model)?.items.last()?.submenu.as_ref()?;
    Some(submenu[0].items.len())
}

#[test]
fn confirmed_action_runs_job_opens_dashboard_and_clears_finished_history() {
    hosted(
        MODULE,
        "confirmed_action_runs_job_opens_dashboard_and_clears_finished_history",
        |mut host| {
            let folder = folder_of(&["todo.txt"]);
            let log_path = folder.path().join("recorded.log");
            let manifest = format!(
                "schema_version = 1\nid = \"record\"\nname = \"Record item\"\nmenu = \"top\"\n[when]\nextensions = [\"txt\"]\n[run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nconfirm = true\nargs = [\"-c\", \"printf '%s\\\\n' \\\"$1\\\" >> '{}'\", \"sh\", \"{{paths}}\"]\n",
                log_path.display()
            );
            write_action("record", &manifest);
            open_folder(&mut host, folder.path());
            assert!(host.run_until(PATIENCE, |h| catalog_len(h) == 1));

            let id = entry_id(&host, folder.path(), "todo.txt");
            open_and_pick_first_custom(&mut host, id);
            assert!(
                host.run_until(PATIENCE, |h| h.app().custom_actions.confirm_open),
                "confirmation dialog opens"
            );

            // Cancel leaves disk untouched and starts no job.
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            assert!(!host.app().custom_actions.confirm_open);
            assert!(!log_path.exists());

            // Re-open, confirm with Enter on focused Run button, and wait for completion.
            open_and_pick_first_custom(&mut host, id);
            assert!(host.run_until(PATIENCE, |h| focused(&h.tree(), "Run")));
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            assert!(
                host.run_until(PATIENCE, |h| h.app().custom_actions.jobs_state.is_open()),
                "confirming opens the Jobs dashboard"
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .custom_actions
                        .job_rows
                        .first()
                        .is_some_and(|r| r.status == JobStatus::Succeeded)
                }),
                "job completes with Succeeded"
            );
            let logged = std::fs::read_to_string(&log_path).expect("recorded.log");
            assert_eq!(
                logged,
                format!("{}\n", folder.path().join("todo.txt").display())
            );

            assert_clear_finished_closes_jobs(&mut host);
        },
    );
}

fn assert_clear_finished_closes_jobs(host: &mut Offscreen) {
    press_element(host, "jobs-clear");
    assert!(host.app().custom_actions.job_rows.is_empty());
    assert!(!host.app().custom_actions.jobs_state.is_open());
    assert!(
        !mounted(host, "jobs"),
        "the Jobs button goes with the last job"
    );
    let view = shell::view_focus(host.app()).expect("a shown view");
    assert_eq!(focused_key(host).as_deref(), Some(view));
}

fn mounted(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|element| !element.exiting && element.key.as_deref() == Some(key))
}

fn focused_key(host: &Offscreen) -> Option<String> {
    host.elements()
        .into_iter()
        .find(|element| element.focused && !element.exiting)
        .and_then(|element| element.key)
}

fn press_element(host: &mut Offscreen, key: &str) {
    assert!(
        host.run_until(PATIENCE, |h| mounted(h, key)),
        "{key} is mounted"
    );
    let elements = host.elements();
    let element = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .expect("the element");
    let [x, y, w, h] = element.visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    while host.turn() {}
}

fn focused(node: &serde_json::Value, name: &str) -> bool {
    let has_it = node["name"] == name
        && node["states"]
            .as_array()
            .is_some_and(|states| states.iter().any(|state| state == "focused"));
    has_it
        || node["children"]
            .as_array()
            .is_some_and(|children| children.iter().any(|child| focused(child, name)))
}

fn open_and_pick_first_custom(host: &mut Offscreen, id: EntryId) {
    host.runtime().update(|app, tx| {
        menus::open(
            app,
            Request {
                depth: 0,
                entry: Some(id),
                anchor: Rect::new(20.0, 20.0, 80.0, 24.0),
            },
            tx,
        );
        app.menu.state.close();
        super::activate_menu_action(app, "custom-action:run:0");
    });
    while host.turn() {}
}

#[test]
fn default_map_slots_and_numbered_helpers_report_vacant_mismatch_and_run_matches() {
    hosted(
        MODULE,
        "default_map_slots_and_numbered_helpers_report_vacant_mismatch_and_run_matches",
        |mut host| {
            let folder = folder_of(&["readme.md", "todo.txt"]);
            let ran_path = folder.path().join("slot-ran.txt");
            let manifest = format!(
                "schema_version = 1\nid = \"txt-only\"\nname = \"Txt only\"\nmenu = \"top\"\n[when]\nextensions = [\"txt\"]\n[run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", \"printf '%s' \\\"$1\\\" > '{}'\", \"sh\", \"{{paths}}\"]\n",
                ran_path.display()
            );
            write_action("txt-only", &manifest);

            let keymap = Keymap::defaults()
                .with(
                    Map::Default,
                    CUSTOM_ACTION_1,
                    vec![Binding::alt(CatalogKey::_1)],
                )
                .with(
                    Map::Default,
                    CUSTOM_ACTION_2,
                    vec![Binding::alt(CatalogKey::_2)],
                );
            let _keymap = use_keymap(keymap);

            open_folder(&mut host, folder.path());
            assert!(host.run_until(PATIENCE, |h| catalog_len(h) == 1));
            assert_vacant_and_mismatched_slots(&mut host);
            assert_numbered_and_slot_runs(&mut host, &ran_path);
        },
    );
}

fn assert_vacant_and_mismatched_slots(host: &mut Offscreen) {
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    send_key(
        host,
        KeyEvent {
            key: Key::Text("2".to_owned()),
            mods: alt,
        },
    );
    while host.turn() {}
    assert_eq!(host.app().tenxer.flash.text(), Some("No action 2"));

    send_key(
        host,
        KeyEvent {
            key: Key::Text("1".to_owned()),
            mods: alt,
        },
    );
    while host.turn() {}
    assert_eq!(host.app().tenxer.flash.text(), Some("No matching actions"));
}

fn assert_numbered_and_slot_runs(host: &mut Offscreen, ran_path: &Path) {
    send_key(
        host,
        KeyEvent {
            key: Key::Down,
            mods: Mods::default(),
        },
    );
    while host.turn() {}
    let mut numbered_opt: Option<NumberedActions> = None;
    host.runtime().update(|app, _| {
        let bg = super::numbered_actions(app, InvocationSource::Background);
        assert!(bg.targets.len() == 1 && bg.actions.is_empty());
        let sel = super::numbered_actions(app, InvocationSource::Selection);
        assert_eq!(sel.actions.len(), 1);
        numbered_opt = Some(sel);
    });
    let sel = numbered_opt.expect("selection numbered actions");
    let first = sel.actions[0].clone();
    host.runtime()
        .update(|app, _| super::run_numbered(app, sel, first));
    assert!(
        host.run_until(PATIENCE, |_| ran_path.exists()),
        "numbered_actions + run_numbered executes on todo.txt"
    );

    std::fs::remove_file(ran_path).expect("clean ran_path");
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    while host.turn() {}
    assert!(!host.app().custom_actions.jobs_state.is_open());
    let view = shell::view_focus(host.app()).expect("a shown view");
    assert_eq!(
        focused_key(host).as_deref(),
        Some(view),
        "Escape from action-opened Jobs must return focus directly to the active file listing"
    );
    send_key(
        host,
        KeyEvent {
            key: Key::Text("1".to_owned()),
            mods: Mods {
                alt: true,
                ..Mods::default()
            },
        },
    );
    assert!(
        host.run_until(PATIENCE, |_| ran_path.exists()),
        "Alt+1 runs slot 1 on todo.txt"
    );
}

fn write_recording_action(id: &str, name: &str, when: &str, log_path: &Path) {
    let manifest = format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\nmenu = \"top\"\n\
         [when]\n{when}\n\
         [run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nworking_directory = \"parent\"\n\
         args = [\"-c\", \"printf '%s|%s|%s' \\\"$1\\\" \\\"$2\\\" \\\"$(pwd)\\\" > '{}'\", \"sh\", \"{{parent}}\", \"{{paths}}\"]\n",
        log_path.display()
    );
    write_action(id, &manifest);
}

fn open_hovered_root_focused_child(
    host: &mut Offscreen,
    tenxer: bool,
) -> (tempfile::TempDir, std::path::PathBuf) {
    host.runtime().update(|app, _| {
        shell::saved(app).change(|s| s.tenxer_mode = tenxer);
    });
    let root = folder_of(&["root.txt"]);
    let child = root.path().join("sub");
    std::fs::create_dir(&child).expect("child dir");
    std::fs::write(child.join("nested.md"), "nested").expect("nested file");

    open_folder(host, root.path());
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|counts| counts.total == 2)
    }));
    while host.turn() {}

    if tenxer {
        send_key(
            host,
            KeyEvent {
                key: Key::Text("l".to_owned()),
                mods: Mods::default(),
            },
        );
    } else {
        host.app().browser().select(0, 0);
        while host.turn() {}
        send_key(
            host,
            KeyEvent {
                key: Key::Right,
                mods: Mods::default(),
            },
        );
    }
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(1)
            .is_some_and(|counts| counts.total == 1)
            && h.app().columns.active_depth() == 1
    }));
    while host.turn() {}
    if !tenxer {
        host.app().browser().select(1, 0);
        while host.turn() {}
    }
    host.runtime().update(|app, _| {
        app.columns.hold_header(Some(0));
    });
    while host.turn() {}
    assert_eq!(host.app().columns.targeted(), 0);
    assert_eq!(host.app().columns.active_depth(), 1);
    (root, child)
}

fn refocus_view(host: &mut Offscreen) {
    host.runtime().update(|app, tx| {
        if let Some(view) = shell::view_focus(app) {
            tx.focus(view.to_owned(), true);
        }
    });
    while host.turn() {}
}

fn assert_tenxer_chord_and_run_use_child(host: &mut Offscreen, child: &Path, selection_log: &Path) {
    let nested = child.join("nested.md");
    host.runtime().update(|app, _| {
        let sel = super::numbered_actions(app, InvocationSource::Selection);
        assert_eq!(sel.targets, vec![Location::local(&nested)]);
        assert_eq!(sel.paths, vec![nested.clone()]);
        assert_eq!(sel.parent, Some(child.to_path_buf()));
        let names: Vec<&str> = sel.actions.iter().map(|a| a.name()).collect();
        assert_eq!(names, vec!["Md only"]);
    });

    send_key(
        host,
        KeyEvent {
            key: Key::Text(";".to_owned()),
            mods: Mods::default(),
        },
    );
    while host.turn() {}
    let labels: Vec<&str> = host
        .app()
        .tenxer
        .chord
        .armed()
        .expect("action chord armed")
        .options
        .iter()
        .map(|opt| opt.label.as_str())
        .collect();
    assert!(
        labels.contains(&"Md only"),
        "chord lists Md only: {labels:?}"
    );
    assert!(
        !labels.contains(&"Folder only"),
        "chord does not list hovered column 0 action: {labels:?}"
    );

    send_key(
        host,
        KeyEvent {
            key: Key::Text("1".to_owned()),
            mods: Mods::default(),
        },
    );
    assert!(
        host.run_until(PATIENCE, |_| selection_log.exists()),
        "; 1 executes depth 1 action"
    );
    let expected = format!(
        "{}|{}|{}",
        child.display(),
        nested.display(),
        child.display()
    );
    assert_eq!(
        std::fs::read_to_string(selection_log).expect("selection log"),
        expected
    );
}

#[test]
fn tenxer_columns_custom_actions_target_focused_column_over_hovered_column() {
    hosted(
        MODULE,
        "tenxer_columns_custom_actions_target_focused_column_over_hovered_column",
        |mut host| {
            let log_dir = tempfile::tempdir().expect("log dir");
            let selection_log = log_dir.path().join("selection.log");
            let folder_log = log_dir.path().join("folder.log");
            write_recording_action(
                "md-only",
                "Md only",
                "extensions = [\"md\"]",
                &selection_log,
            );
            write_recording_action(
                "folder-only",
                "Folder only",
                "kinds = [\"folder\"]",
                &folder_log,
            );

            let (root, child) = open_hovered_root_focused_child(&mut host, true);
            assert!(host.run_until(PATIENCE, |h| catalog_len(h) == 2));

            assert_tenxer_chord_and_run_use_child(&mut host, &child, &selection_log);

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            while host.turn() {}
            refocus_view(&mut host);
            host.runtime().update(|app, _| {
                app.columns.hold_header(Some(0));
            });
            while host.turn() {}
            assert_eq!(host.app().columns.targeted(), 0);
            assert_eq!(host.app().columns.active_depth(), 1);

            for key in [";", ".", "1"] {
                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Text(key.to_owned()),
                        mods: Mods::default(),
                    },
                );
                while host.turn() {}
            }
            assert!(
                host.run_until(PATIENCE, |_| folder_log.exists()),
                "; . 1 executes folder action on focused depth 1"
            );
            let expected_folder = format!(
                "{}|{}|{}",
                child.display(),
                child.display(),
                child.display()
            );
            assert_eq!(
                std::fs::read_to_string(&folder_log).expect("folder log"),
                expected_folder
            );

            // Context menu on column 0 still targets column 0's clicked entry.
            let sub_id = entry_id(&host, root.path(), "sub");
            open_entry_menu(&mut host, sub_id);
            let model = host
                .app()
                .menu
                .state
                .model()
                .expect("open menu model")
                .clone();
            let labels: Vec<String> = section_labels(&model).into_iter().flatten().collect();
            assert!(labels.iter().any(|l| l == "Folder only"));
            assert!(!labels.iter().any(|l| l == "Md only"));
        },
    );
}

#[test]
fn default_mode_columns_slot_shortcut_targets_focused_column_over_hovered_column() {
    hosted(
        MODULE,
        "default_mode_columns_slot_shortcut_targets_focused_column_over_hovered_column",
        |mut host| {
            let log_dir = tempfile::tempdir().expect("log dir");
            let slot_log = log_dir.path().join("slot.log");
            write_recording_action("md-only", "Md only", "extensions = [\"md\"]", &slot_log);
            let keymap = Keymap::defaults().with(
                Map::Default,
                CUSTOM_ACTION_1,
                vec![Binding::alt(CatalogKey::_1)],
            );
            let _keymap = use_keymap(keymap);

            let (_root, child) = open_hovered_root_focused_child(&mut host, false);
            assert!(host.run_until(PATIENCE, |h| catalog_len(h) == 1));

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("1".to_owned()),
                    mods: Mods {
                        alt: true,
                        ..Mods::default()
                    },
                },
            );
            assert!(
                host.run_until(PATIENCE, |_| slot_log.exists()),
                "Alt+1 runs depth 1 action"
            );
            let expected = format!(
                "{}|{}|{}",
                child.display(),
                child.join("nested.md").display(),
                child.display()
            );
            assert_eq!(
                std::fs::read_to_string(&slot_log).expect("slot log"),
                expected
            );
        },
    );
}

#[test]
fn every_action_icon_slug_resolves_to_its_exact_lucide_asset() {
    let sets = [lucide::SET, catppuccin::MOCHA, catppuccin::LATTE];
    let mut distinct_names = BTreeSet::new();

    for &slug in ACTION_ICON_SLUGS {
        assert!(is_known_action_icon(slug), "{slug} should be known");
        let semantic = action_icon(Some(slug));
        assert!(
            distinct_names.insert(semantic),
            "{slug} collapsed onto duplicate IconName::{semantic:?}"
        );
        let expected_asset = format!("strata-{slug}");
        for set in sets {
            let mut look = Look::fallback(true);
            look.icons = set;
            let from_semantic = look.icon(semantic);
            let from_glyph = action_icon_glyph(&look, Some(slug));
            let from_named = look
                .icon_named(&expected_asset)
                .unwrap_or_else(|| panic!("{}: missing {expected_asset}", set.name));
            assert_eq!(
                from_semantic.name, expected_asset,
                "{}: action_icon({slug:?}) resolved to {}",
                set.name, from_semantic.name
            );
            assert!(
                std::ptr::eq(from_semantic, from_glyph),
                "{}: action_icon and action_icon_glyph diverge for {slug:?}",
                set.name
            );
            assert!(
                std::ptr::eq(from_semantic, from_named),
                "{}: {slug:?} did not resolve to {expected_asset}",
                set.name
            );
        }
    }

    assert_eq!(action_icon(None), IconName::Play);
    assert_eq!(action_icon(Some("not-bundled")), IconName::Play);
    let mut look = Look::fallback(true);
    look.icons = lucide::SET;
    assert_eq!(action_icon_glyph(&look, None).name, "strata-play");
    assert_eq!(
        action_icon_glyph(&look, Some("not-bundled")).name,
        "strata-play"
    );
}

fn icon_atlas_uv(host: &mut Offscreen, glyph: &'static Icon, size: f32) -> ([f32; 2], f32) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "icon sizes are small positive point values"
    )]
    let canvas = (size - 1.0 / 64.0).ceil().max(1.0) as u32;
    let quad = host
        .runtime()
        .text
        .icon_quad_sized(glyph, (canvas, size), [0.0, 0.0], Facing::Upright)
        .expect("icon rasterizes into glyph atlas");
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "atlas UV y coordinate is non-negative"
    )]
    let page = (quad.uv[1] as u32) / rune::text::ATLAS_SIZE;
    #[expect(
        clippy::cast_precision_loss,
        reason = "atlas page offset fits exactly in f32"
    )]
    let uv = [
        quad.uv[0],
        quad.uv[1] - (page * rune::text::ATLAS_SIZE) as f32,
    ];
    #[expect(clippy::cast_precision_loss, reason = "atlas page index fits in f32")]
    (uv, page as f32)
}

fn dialog_header_icon_rect(host: &Offscreen, dialog_key: &str) -> [f32; 4] {
    let elements = host.elements();
    let title_key = format!("{dialog_key}-title");
    let title_el = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(title_key.as_str()))
        .unwrap_or_else(|| panic!("missing dialog title {title_key:?}"));
    let heading_id = title_el.parent.expect("title sits in dialog heading");
    let header_id = elements
        .get(heading_id)
        .and_then(|el| el.parent)
        .expect("heading sits in dialog header");
    let icon_boxes: Vec<usize> = elements
        .iter()
        .enumerate()
        .filter(|&(idx, el)| !el.exiting && el.parent == Some(header_id) && idx != heading_id)
        .map(|(idx, _)| idx)
        .collect();
    let header_icons: Vec<_> = elements
        .iter()
        .filter(|el| {
            !el.exiting
                && el.role == "icon"
                && el.parent.is_some_and(|parent| icon_boxes.contains(&parent))
        })
        .collect();
    assert_eq!(
        header_icons.len(),
        1,
        "{dialog_key}: expected one header icon"
    );
    header_icons[0].rect
}

pub(crate) fn assert_dialog_header_icon(
    host: &mut Offscreen,
    dialog_key: &str,
    expected_asset: &str,
    wrong_asset: &str,
) {
    let icon_rect = dialog_header_icon_rect(host, dialog_key);
    let size = icon_rect[2].min(icon_rect[3]);
    let expected = host
        .app()
        .look
        .icon_named(expected_asset)
        .unwrap_or_else(|| panic!("missing {expected_asset}"));
    let wrong = host
        .app()
        .look
        .icon_named(wrong_asset)
        .unwrap_or_else(|| panic!("missing {wrong_asset}"));
    let want_uv = icon_atlas_uv(host, expected, size);
    let wrong_uv = icon_atlas_uv(host, wrong, size);
    assert_ne!(
        want_uv, wrong_uv,
        "{expected_asset} and {wrong_asset} must occupy distinct atlas slots"
    );

    let matches_uv = |uv: [f32; 4], page: f32, target: ([f32; 2], f32)| -> bool {
        (uv[0] - target.0[0]).abs() < 0.5
            && (uv[1] - target.0[1]).abs() < 0.5
            && (page - target.1).abs() < 0.5
    };
    let in_icon_box = |rect: [f32; 4]| -> bool {
        (rect[0] - icon_rect[0]).abs() <= 1.5 && (rect[1] - icon_rect[1]).abs() <= 1.5
    };
    let instances = &host.runtime().instances;
    let painted_expected = instances
        .iter()
        .any(|inst| in_icon_box(inst.rect) && matches_uv(inst.uv, inst.params[0], want_uv));
    let painted_wrong = instances
        .iter()
        .any(|inst| in_icon_box(inst.rect) && matches_uv(inst.uv, inst.params[0], wrong_uv));
    assert!(
        painted_expected && !painted_wrong,
        "{dialog_key}: expected header icon {expected_asset}, not {wrong_asset} (expected={painted_expected}, wrong={painted_wrong})"
    );
}

#[test]
fn action_icons_render_exact_glyph_in_menu_confirm_dialog_and_jobs() {
    hosted(
        MODULE,
        "action_icons_render_exact_glyph_in_menu_confirm_dialog_and_jobs",
        |mut host| {
            let cases = [
                ("act-printer", "Printer Mark", "printer", true),
                ("act-scale", "Scale Check", "scale", false),
                ("act-bug", "Bug Hunt", "bug", false),
                ("act-key", "Key Sign", "key", false),
                ("act-code-xml", "Xml Lint", "code-xml", false),
                ("act-globe", "Globe Fetch", "globe", false),
                ("act-monitor", "Monitor Preview", "monitor", false),
            ];
            for (id, name, slug, confirm) in cases {
                let manifest = format!(
                    "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\nicon = \"{slug}\"\nmenu = \"top\"\n\
                     [when]\nextensions = [\"txt\"]\n\
                     [run]\nruntime = \"command\"\nprogram = \"/bin/true\"\nconfirm = {confirm}\nargs = [\"{{paths}}\"]\n"
                );
                write_action(id, &manifest);
            }

            let folder = folder_of(&["todo.txt"]);
            open_folder(&mut host, folder.path());
            assert!(
                host.run_until(PATIENCE, |h| catalog_len(h) == cases.len()),
                "all custom actions loaded"
            );

            let id = entry_id(&host, folder.path(), "todo.txt");
            open_entry_menu(&mut host, id);
            let model = host
                .app()
                .menu
                .state
                .model()
                .expect("open menu model")
                .clone();
            let section = custom_section(&model).expect("custom section present");
            for (_, name, slug, _) in cases {
                let item = section
                    .items
                    .iter()
                    .find(|item| item.label == name)
                    .unwrap_or_else(|| panic!("menu missing {name}"));
                let Some(MenuIcon::Named(icon_name)) = item.icon else {
                    panic!("{name} menu item missing named icon");
                };
                assert_eq!(
                    host.app().look.icon(icon_name).name,
                    format!("strata-{slug}"),
                    "context menu item {name} should render strata-{slug}"
                );
            }

            // Activate the printer action: confirm dialog header paints strata-printer, not strata-play.
            let printer_action = section
                .items
                .iter()
                .find(|item| item.label == "Printer Mark")
                .expect("Printer Mark menu item")
                .action
                .clone();
            host.runtime().update(|app, _| {
                app.menu.state.close();
                super::activate_menu_action(app, &printer_action);
            });
            while host.turn() {}
            assert!(
                host.run_until(PATIENCE, |h| h.app().custom_actions.confirm_open),
                "confirmation dialog opens"
            );
            while host.turn() {}
            let confirm_key = format!(
                "custom-action-confirm-{}",
                host.app().custom_actions.confirm_generation
            );
            assert_dialog_header_icon(&mut host, &confirm_key, "strata-printer", "strata-play");

            // Confirming the action populates a Jobs row with strata-printer.
            assert!(host.run_until(PATIENCE, |h| focused(&h.tree(), "Run")));
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            assert!(
                host.run_until(PATIENCE, |h| !h.app().custom_actions.job_rows.is_empty()),
                "Jobs row created"
            );
            let row = &host.app().custom_actions.job_rows[0];
            assert_eq!(
                host.app().look.icon(row.icon).name,
                "strata-printer",
                "Jobs row should resolve to strata-printer"
            );
        },
    );
}

fn sync_action_request(name: &str, log_path: &Path) -> ActionWriteRequest {
    let manifest = format!(
        "schema_version = 1\nid = \"sync-demo\"\nname = \"{name}\"\nmenu = \"top\"\n\
         [when]\nextensions = [\"txt\"]\n\
         [run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\n\
         args = [\"-c\", \"printf '%s' \\\"$1\\\" > '{}'\", \"sh\", \"{{paths}}\"]\n",
        log_path.display()
    );
    ActionWriteRequest {
        definition: ActionDefinition::parse(&manifest).expect("valid action definition"),
        script: None,
    }
}

fn tree_has_name(host: &Offscreen, expected: &str) -> bool {
    !view::all(&host.tree(), &|node| view::text(node, "name") == expected).is_empty()
}

fn tree_node_by_key(host: &Offscreen, key: &str) -> Option<serde_json::Value> {
    view::all(&host.tree(), &|node| node["key"] == key)
        .into_iter()
        .next()
        .cloned()
}

fn node_checked(node: &serde_json::Value) -> bool {
    node["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(|state| state == "checked"))
}

fn assert_menu_has_label(host: &mut Offscreen, id: EntryId, label: &str, expected: bool) {
    open_entry_menu(host, id);
    let model = host
        .app()
        .menu
        .state
        .model()
        .expect("open menu model")
        .clone();
    let labels: Vec<String> = section_labels(&model).into_iter().flatten().collect();
    assert_eq!(
        labels.iter().any(|entry| entry == label),
        expected,
        "context menu labels {labels:?} expected {label:?}={expected}"
    );
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    while host.turn() {}
}

fn assert_slot_key(host: &mut Offscreen) {
    send_key(
        host,
        KeyEvent {
            key: Key::Text("1".to_owned()),
            mods: Mods {
                alt: true,
                ..Mods::default()
            },
        },
    );
    while host.turn() {}
}

fn assert_window_two_create_and_rename(
    first: &mut Offscreen,
    second: &mut Offscreen,
    wakes: &Rc<Cell<usize>>,
    todo_id: EntryId,
    ran_path: &Path,
) {
    let before = wakes.get();
    let create_req = sync_action_request("Sync Demo", ran_path);
    first.runtime().update(|app, _| {
        let registry = super::shared_registry(app);
        glib::MainContext::default().spawn_local(async move {
            registry.create(create_req).await.expect("create action");
        });
    });
    assert!(
        first.run_until(PATIENCE, |h| {
            h.app()
                .custom_actions
                .catalog()
                .is_some_and(|c| c.actions().iter().any(|a| a.name() == "Sync Demo"))
        }),
        "window 1 adopts created action"
    );
    assert!(wakes.get() > before, "window 2 woke on create");
    while second.turn() {}
    assert!(
        tree_node_by_key(second, "settings-action-row-sync-demo").is_some(),
        "window 2 Settings -> Actions shows created action without manual reload"
    );
    assert!(tree_node_by_key(second, "settings-actions-empty").is_none());

    // Switch window 2 to Settings -> Keyboard, then rename from window 1.
    press_element(second, "settings-nav-keyboard");
    assert!(
        tree_has_name(second, "Sync Demo"),
        "window 2 Settings -> Keyboard slot 1 shows Sync Demo"
    );
    let before = wakes.get();
    let rename_req = sync_action_request("Sync Renamed", ran_path);
    first.runtime().update(|app, _| {
        let registry = super::shared_registry(app);
        glib::MainContext::default().spawn_local(async move {
            registry.write(rename_req).await.expect("rename action");
        });
    });
    assert!(
        first.run_until(PATIENCE, |h| {
            h.app()
                .custom_actions
                .catalog()
                .is_some_and(|c| c.actions().iter().any(|a| a.name() == "Sync Renamed"))
        }),
        "window 1 adopts renamed action"
    );
    assert!(wakes.get() > before, "window 2 woke on rename");
    while second.turn() {}
    assert!(
        tree_has_name(second, "Sync Renamed") && !tree_has_name(second, "Sync Demo"),
        "window 2 Settings -> Keyboard slot 1 updates live on rename"
    );

    // Close Settings on window 2: first context menu and Alt+1 immediately see Sync Renamed.
    press_element(second, "settings-close");
    assert_menu_has_label(second, todo_id, "Sync Renamed", true);
    refocus_view(second);
    assert_slot_key(second);
    assert!(
        second.run_until(PATIENCE, |_| ran_path.exists()),
        "window 2 Alt+1 runs renamed action immediately"
    );
    send_key(
        second,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    while second.turn() {}
}

fn assert_window_two_toggle_and_delete(
    first: &mut Offscreen,
    second: &mut Offscreen,
    wakes: &Rc<Cell<usize>>,
    todo_id: EntryId,
) {
    press_element(second, "header-settings");
    press_element(second, "settings-nav-actions");
    let switch = tree_node_by_key(second, "settings-action-enabled-sync-demo").expect("toggle");
    assert!(node_checked(&switch), "starts enabled in window 2");

    // Toggle disabled in window 1 and verify live sync in window 2.
    let before = wakes.get();
    first.runtime().update(|app, _| {
        let registry = super::shared_registry(app);
        glib::MainContext::default().spawn_local(async move {
            registry
                .set_enabled("sync-demo".to_owned(), false)
                .await
                .expect("disable action");
        });
    });
    assert!(
        first.run_until(PATIENCE, |h| {
            h.app()
                .custom_actions
                .catalog()
                .is_some_and(|c| c.actions().first().is_some_and(|a| !a.definition.enabled))
        }),
        "window 1 adopts disabled toggle"
    );
    assert!(wakes.get() > before, "window 2 woke on toggle");
    while second.turn() {}
    let switch = tree_node_by_key(second, "settings-action-enabled-sync-demo").expect("toggle");
    assert!(
        !node_checked(&switch),
        "window 2 Settings -> Actions reflects disabled toggle immediately"
    );

    press_element(second, "settings-close");
    assert_menu_has_label(second, todo_id, "Sync Renamed", false);
    refocus_view(second);
    assert_slot_key(second);
    assert_eq!(
        second.app().tenxer.flash.text(),
        Some("No matching actions"),
        "window 2 slot 1 immediately respects disabled state"
    );

    // Re-open Settings -> Keyboard in window 2, then delete in window 1.
    press_element(second, "header-settings");
    press_element(second, "settings-nav-keyboard");
    assert!(tree_has_name(second, "Sync Renamed"));
    let before = wakes.get();
    first.runtime().update(|app, _| {
        let registry = super::shared_registry(app);
        glib::MainContext::default().spawn_local(async move {
            registry
                .delete("sync-demo".to_owned())
                .await
                .expect("delete action");
        });
    });
    assert!(
        first.run_until(PATIENCE, |h| catalog_len(h) == 0),
        "window 1 adopts deletion"
    );
    assert!(wakes.get() > before, "window 2 woke on delete");
    while second.turn() {}
    assert!(
        !tree_has_name(second, "Sync Renamed"),
        "window 2 Settings -> Keyboard drops deleted slot label immediately"
    );
    press_element(second, "settings-nav-actions");
    assert!(
        tree_node_by_key(second, "settings-actions-empty").is_some(),
        "window 2 Settings -> Actions returns to empty state"
    );
    press_element(second, "settings-close");
    refocus_view(second);
    assert_slot_key(second);
    assert_eq!(
        second.app().tenxer.flash.text(),
        Some("No action 1"),
        "window 2 slot 1 immediately reports vacant after deletion"
    );
}

#[test]
fn shared_action_registry_propagates_mutations_live_across_windows() {
    in_own_process(
        &format!("{MODULE}::shared_action_registry_propagates_mutations_live_across_windows"),
        &[],
        || {
            let folder = folder_of(&["todo.txt"]);
            let ran_path = folder.path().join("sync-slot.txt");
            let keymap = Keymap::defaults().with(
                Map::Default,
                CUSTOM_ACTION_1,
                vec![Binding::alt(CatalogKey::_1)],
            );
            let _keymap = use_keymap(keymap);

            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            open_folder(&mut second, folder.path());
            while first.turn() {}
            while second.turn() {}

            let second_id = shell::window_id(second.app());
            let wakes = Rc::new(Cell::new(0usize));
            queues::follow_with(second_id, shell::window_later(second.app()).downgrade(), {
                let wakes = Rc::clone(&wakes);
                move || wakes.set(wakes.get() + 1)
            });

            press_element(&mut second, "header-settings");
            press_element(&mut second, "settings-nav-actions");
            assert!(tree_node_by_key(&second, "settings-actions-empty").is_some());

            let first_reg = first
                .app()
                .custom_actions
                .services
                .as_ref()
                .expect("window 1 registry")
                .registry
                .clone();
            let second_reg = second
                .app()
                .custom_actions
                .services
                .as_ref()
                .expect("window 2 registry")
                .registry
                .clone();
            assert!(
                Rc::ptr_eq(&first_reg, &second_reg),
                "both windows share one ActionRegistry instance"
            );

            let todo_id = entry_id(&second, folder.path(), "todo.txt");
            assert_window_two_create_and_rename(
                &mut first,
                &mut second,
                &wakes,
                todo_id,
                &ran_path,
            );
            assert_window_two_toggle_and_delete(&mut first, &mut second, &wakes, todo_id);
            queues::forget(second_id);
        },
    );
}

#[test]
fn dropping_all_windows_releases_shared_action_registry() {
    in_own_process(
        &format!("{MODULE}::dropping_all_windows_releases_shared_action_registry"),
        &[],
        || {
            write_action(
                "probe",
                "schema_version = 1\nid = \"probe\"\nname = \"Probe\"\nmenu = \"top\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"/bin/true\"\nargs = [\"{paths}\"]\n",
            );
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            assert!(
                first.run_until(PATIENCE, |h| catalog_len(h) == 1),
                "initial reload settles before drop"
            );
            while second.turn() {}

            let first_reg = first
                .app()
                .custom_actions
                .services
                .as_ref()
                .expect("window 1 registry")
                .registry
                .clone();
            let second_reg = second
                .app()
                .custom_actions
                .services
                .as_ref()
                .expect("window 2 registry")
                .registry
                .clone();
            assert!(Rc::ptr_eq(&first_reg, &second_reg));
            let weak = Rc::downgrade(&first_reg);
            drop(first_reg);
            drop(second_reg);

            drop(first);
            assert!(
                weak.upgrade().is_some(),
                "shared registry stays alive while a second window holds it"
            );
            assert!(super::shared::loaded_catalog().is_some());

            drop(second);
            let deadline = std::time::Instant::now() + PATIENCE;
            while weak.upgrade().is_some() && std::time::Instant::now() < deadline {
                if !glib::MainContext::default().iteration(false) {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            assert!(
                weak.upgrade().is_none(),
                "dropping all windows releases the shared ActionRegistry"
            );
            assert!(
                super::shared::loaded_catalog().is_none(),
                "no stale catalog remains once all windows drop"
            );

            let mut third = Offscreen::new(ui, startup::load_settings());
            while third.turn() {}
            let third_reg = third
                .app()
                .custom_actions
                .services
                .as_ref()
                .expect("window 3 registry")
                .registry
                .clone();
            assert!(
                !std::rc::Weak::ptr_eq(&weak, &Rc::downgrade(&third_reg)),
                "a fresh window creates a new ActionRegistry after all prior windows dropped"
            );
        },
    );
}
