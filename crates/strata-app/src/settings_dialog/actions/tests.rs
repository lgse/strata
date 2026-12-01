// SPDX-License-Identifier: MIT

use std::{fs, path::PathBuf, rc::Rc};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::{
    i18n::tr,
    model::{
        ActionDefinition, ActionRuntime, ErrorPolicy, ExecutionMode, InputKind, MenuPlacement,
        WorkingDirectory, action::examples::ACTION_EXAMPLES,
    },
    storage::config_directory,
};
use strata_desktop::keys::{
    Binding, Key as DesktopKey, Map,
    bindings::{ENTER, ESCAPE, LEFT},
};
use strata_fs::services::{ActionAvailability, ActionHandle};

use super::{
    editor::{
        BEHAVIOR_TAB, EDITOR_ARGUMENTS_KEY, EDITOR_NAME_KEY, EditorDraft, EditorMode,
        EditorSession, GENERAL_TAB, SCRIPT_TAB, draft_definition,
    },
    examples, icon_chooser, readiness,
    view::{IMPORT_ACTION_KEY, NEW_ACTION_KEY},
};
use crate::{
    custom_actions, error_dialog,
    host::offscreen::Offscreen,
    preview,
    settings_dialog::{
        PageId,
        tests::{click, click_at, element_help, has_state, node_bounds, press, type_text},
    },
    test_support::{
        PATIENCE, hosted,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::actions::tests";

fn run(name: &str, f: impl FnOnce(Offscreen)) {
    hosted(MODULE, name, f);
}

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn open_actions(h: &mut Offscreen) {
    click(h, "header-settings");
    click(h, "settings-nav-actions");
}

fn find<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|n| n["key"] == key).into_iter().next()
}

fn has(h: &Offscreen, key: &str) -> bool {
    find(&h.tree(), key).is_some()
}

fn disabled(h: &Offscreen, key: &str) -> bool {
    has_state(find(&h.tree(), key).unwrap(), "disabled")
}

fn ed(h: &Offscreen) -> &EditorSession {
    h.app()
        .settings_dialog
        .actions
        .editor
        .as_ref()
        .expect("editor open")
}

fn write_action(root: &std::path::Path, id: &str, name: &str, enabled: bool) {
    let dir = root.join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("action.toml"),
        format!("schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\nenabled = {enabled}\nmenu = \"submenu\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", \"true\"]\n"),
    )
    .unwrap();
}

fn set_search(h: &mut Offscreen, q: &str) {
    h.runtime()
        .update(|a, _| a.settings_dialog.search.edit_mut().replace_text(""));
    idle(h);
    click(h, "settings-search-field");
    if !q.is_empty() {
        type_text(h, q);
    }
    h.runtime().frame(0.2);
    idle(h);
}

fn click_backdrop(h: &mut Offscreen) {
    let panel = node_bounds(
        &h.tree(),
        &format!("settings-action-editor-{}-dialog", ed(h).generation),
    )
    .unwrap();
    assert!(5.0 < panel[0] || 5.0 < panel[1]);
    click_at(h, 5.0, 5.0);
}

#[test]
fn live_observer_toggle_problems_search_and_a11y_names() {
    run(
        "live_observer_toggle_problems_search_and_a11y_names",
        |mut host| {
            let dir = config_directory().join("actions");
            open_actions(&mut host);
            assert!(
                host.app().settings_dialog.actions.is_observing()
                    && has(&host, "settings-actions-empty")
            );

            write_action(&dir, "alpha-task", "Alpha Task", true);
            write_action(&dir, "beta-task", "Beta Task", false);
            fs::create_dir_all(dir.join("broken")).unwrap();
            fs::write(dir.join("broken/action.toml"), "not valid = [").unwrap();
            host.runtime().update(|a, _| {
                glib::MainContext::default()
                    .spawn_local(custom_actions::shared_registry(a).reload());
            });
            wait(&mut host, |h| {
                has(h, "settings-action-row-alpha-task") && has(h, "settings-action-problem-broken")
            });

            // Contextual a11y names and tooltips stay unique per row.
            let tree = host.tree();
            assert_eq!(
                view::text(
                    find(&tree, "settings-action-enabled-alpha-task").unwrap(),
                    "name"
                ),
                rust_i18n::t!("Enable %{name}", name = "Alpha Task")
            );
            assert_eq!(
                view::text(
                    find(&tree, "settings-action-delete-alpha-task").unwrap(),
                    "name"
                ),
                rust_i18n::t!("Delete %{name}", name = "Alpha Task")
            );
            assert_eq!(
                element_help(&host, "settings-action-delete-alpha-task").as_deref(),
                Some(tr("Delete").as_str())
            );

            // Toggle persists to disk; Settings search highlights row and updates on live delete.
            click(&mut host, "settings-action-enabled-alpha-task");
            wait(&mut host, |h| {
                find(&h.tree(), "settings-action-enabled-alpha-task")
                    .is_some_and(|n| !has_state(n, "checked"))
            });
            assert!(
                fs::read_to_string(dir.join("alpha-task/action.toml"))
                    .unwrap()
                    .contains("enabled = false")
            );

            click(&mut host, "settings-nav-general");
            set_search(&mut host, "Alpha Task");
            assert_eq!(host.app().settings_dialog.page, PageId::Actions);
            assert!(
                has(&host, "settings-action-row-alpha-task")
                    && !has(&host, "settings-action-row-beta-task")
            );
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                host.app().settings_dialog.search.highlighted(),
                Some(super::action_target_id("alpha-task").as_str())
            );

            click(&mut host, "settings-action-delete-alpha-task");
            let dg = host
                .app()
                .settings_dialog
                .actions
                .delete_confirm
                .as_ref()
                .unwrap()
                .generation;
            click(
                &mut host,
                &format!("settings-action-delete-confirm-{dg}-primary"),
            );
            wait(&mut host, |h| h.app().settings_dialog.search.no_results());

            click(&mut host, "settings-search-clear");
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !host.app().settings_dialog.is_open()
                    && !host.app().settings_dialog.actions.is_observing()
            );
        },
    );
}

#[test]
fn create_edit_duplicate_delete_and_examples_library_workflow() {
    run(
        "create_edit_duplicate_delete_and_examples_library_workflow",
        |mut host| {
            open_actions(&mut host);
            click(&mut host, NEW_ACTION_KEY);
            let g = ed(&host).generation;

            // Empty name validation + Examples library apply / confirm Keep / Replace / Undo.
            click(&mut host, &format!("settings-action-editor-{g}-primary"));
            assert_eq!(
                view::text(
                    find(&host.tree(), "settings-action-editor-error").unwrap(),
                    "name"
                ),
                tr("Enter a name")
            );

            click(&mut host, "settings-action-editor-tabs-tab-1");
            click(&mut host, examples::EXAMPLES_BTN_KEY);
            press(&mut host, Key::Escape, Mods::default());
            assert!(!ed(&host).examples_open);

            click(&mut host, examples::EXAMPLES_BTN_KEY);
            host.runtime().update(|a, _| {
                a.settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .unwrap()
                    .examples_query
                    .replace_text("webp")
            });
            idle(&mut host);
            click(
                &mut host,
                "settings-action-library-item-convert-images-to-webp",
            );
            assert_eq!(
                (ed(&host).name.text.as_str(), ed(&host).mode_choice),
                (
                    tr("Convert images to WebP").as_str(),
                    ExecutionMode::PerItem
                )
            );

            host.runtime().update(|a, _| {
                a.settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .unwrap()
                    .python_editor
                    .set_text("print('custom')\n")
            });
            idle(&mut host);
            click(&mut host, examples::EXAMPLES_BTN_KEY);
            click(
                &mut host,
                "settings-action-library-item-convert-images-to-webp",
            );
            click(&mut host, "settings-action-library-keep");
            assert_eq!(ed(&host).python_editor.text(), "print('custom')\n");
            click(
                &mut host,
                "settings-action-library-item-convert-images-to-webp",
            );
            click(&mut host, "settings-action-library-replace");
            assert_ne!(ed(&host).python_editor.text(), "print('custom')\n");
            host.runtime().update(|a, _| {
                a.settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .unwrap()
                    .python_editor
                    .edit
                    .undo()
            });
            assert_eq!(ed(&host).python_editor.text(), "print('custom')\n");
            press(&mut host, Key::Escape, Mods::default());

            // Create with custom icon + PerItem failure policy -> Edit -> Duplicate -> Delete.
            click(&mut host, NEW_ACTION_KEY);
            let g = ed(&host).generation;
            host.runtime().update(|a, _| {
                let e = a.settings_dialog.actions.editor.as_mut().unwrap();
                e.name.replace_text("Convert Images");
                e.description.replace_text("Converts images");
            });
            idle(&mut host);
            click(&mut host, icon_chooser::MORE_ICONS_BTN_KEY);
            click(&mut host, "settings-action-icon-printer");
            custom_actions::tests::assert_dialog_header_icon(
                &mut host,
                &format!("settings-action-editor-{g}"),
                "strata-printer",
                "strata-play",
            );

            click(&mut host, "settings-action-editor-tabs-tab-2");
            assert!(disabled(&host, "settings-action-editor-policy-1"));
            click(&mut host, "settings-action-editor-mode-1");
            assert!(!disabled(&host, "settings-action-editor-policy-1"));
            click(&mut host, &format!("settings-action-editor-{g}-primary"));
            wait(&mut host, |h| {
                h.app().settings_dialog.actions.editor.is_none()
                    && has(h, "settings-action-row-convert-images")
            });

            click(&mut host, "settings-action-edit-convert-images");
            wait(&mut host, |h| {
                h.app().settings_dialog.actions.editor.is_some()
            });
            assert!(disabled(&host, "settings-action-editor-id"));
            let eg = ed(&host).generation;
            host.runtime().update(|a, _| {
                a.settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .unwrap()
                    .description
                    .replace_text("Updated desc")
            });
            idle(&mut host);
            click(&mut host, &format!("settings-action-editor-{eg}-primary"));
            wait(&mut host, |h| {
                h.app().settings_dialog.actions.editor.is_none()
            });
            assert!(
                fs::read_to_string(config_directory().join("actions/convert-images/action.toml"))
                    .unwrap()
                    .contains("Updated desc")
            );

            click(&mut host, "settings-action-duplicate-convert-images");
            wait(&mut host, |h| {
                has(h, "settings-action-row-convert-images-copy")
            });
            click(&mut host, "settings-action-delete-convert-images-copy");
            let dg = host
                .app()
                .settings_dialog
                .actions
                .delete_confirm
                .as_ref()
                .unwrap()
                .generation;
            click(
                &mut host,
                &format!("settings-action-delete-confirm-{dg}-primary"),
            );
            wait(&mut host, |h| {
                !has(h, "settings-action-row-convert-images-copy")
            });
        },
    );
}

#[test]
fn import_export_notices_invalid_import_and_close_discards_in_flight_work() {
    run(
        "import_export_notices_invalid_import_and_close_discards_in_flight_work",
        |mut host| {
            let dir = config_directory().join("actions");
            open_actions(&mut host);
            let src_root = tempfile::tempdir().unwrap();
            write_action(src_root.path(), "shared-tool", "Shared Tool", true);
            let set_picker = |h: &mut Offscreen, p: PathBuf| {
                h.app_mut().settings_dialog.actions.folder_picker =
                    Some(Rc::new(move |_| Ok(Some(p.clone()))));
            };

            set_picker(&mut host, src_root.path().join("shared-tool"));
            click(&mut host, IMPORT_ACTION_KEY);
            wait(&mut host, |h| {
                h.app().settings_dialog.actions.notice.is_some()
            });
            let ng = host
                .app()
                .settings_dialog
                .actions
                .notice
                .as_ref()
                .unwrap()
                .generation;
            click(&mut host, &format!("settings-action-notice-{ng}-primary"));
            assert!(!has_state(
                find(&host.tree(), "settings-action-enabled-shared-tool").unwrap(),
                "checked"
            ));

            let exp = tempfile::tempdir().unwrap();
            set_picker(&mut host, exp.path().to_path_buf());
            click(&mut host, "settings-action-export-shared-tool");
            wait(&mut host, |h| {
                h.app().settings_dialog.actions.notice.is_some()
            });
            let ng = host
                .app()
                .settings_dialog
                .actions
                .notice
                .as_ref()
                .unwrap()
                .generation;
            assert!(exp.path().join("shared-tool/action.toml").exists());
            click(&mut host, &format!("settings-action-notice-{ng}-primary"));

            let bad = tempfile::tempdir().unwrap();
            set_picker(&mut host, bad.path().to_path_buf());
            click(&mut host, IMPORT_ACTION_KEY);
            wait(&mut host, |h| {
                error_dialog::shown_details(h.app()).is_some()
            });
            assert_eq!(
                error_dialog::shown_details(host.app()).unwrap().2,
                tr("Unable to import the action")
            );
            press(&mut host, Key::Escape, Mods::default());

            // Closing Settings mid-flight discards pending edit open and stranded import notice.
            host.runtime().update(|a, _| {
                super::start_edit(a, "shared-tool".into());
                crate::settings_dialog::close_settings(a);
            });
            host.wait(std::time::Duration::from_millis(80));
            idle(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_none());

            write_action(src_root.path(), "bg-import", "BG Import", true);
            let bg_src = src_root.path().join("bg-import");
            open_actions(&mut host);
            host.runtime().update(move |a, tx| {
                a.settings_dialog.actions.folder_picker =
                    Some(Rc::new(move |_| Ok(Some(bg_src.clone()))));
                super::start_import(a, tx);
                crate::settings_dialog::close_settings(a);
            });
            wait(&mut host, |_| dir.join("bg-import/action.toml").exists());
            idle(&mut host);
            assert!(host.app().settings_dialog.actions.notice.is_none());
        },
    );
}

#[test]
fn editor_validation_runtime_preservation_examples_and_readiness() {
    run(
        "editor_validation_runtime_preservation_examples_and_readiness",
        |mut host| {
            let later = host.app().settings_dialog.actions.later.downgrade();
            let hl = preview::highlighter(host.app_mut());
            let handle = |definition: ActionDefinition| ActionHandle {
                directory: PathBuf::from("/tmp/actions/test"),
                definition,
                availability: ActionAvailability::Unavailable {
                    reason: "not saved".into(),
                },
            };

            let h = handle(draft_definition(
                ActionRuntime::Python,
                ExecutionMode::WholeSelection,
            ));
            let mut form = EditorSession::new(
                EditorDraft {
                    mode: EditorMode::Create,
                    generation: 1,
                    action: &h,
                    script: None,
                },
                &hl,
                later.clone(),
            );
            assert_eq!(form.read().unwrap_err().tab, GENERAL_TAB);
            form.name.replace_text("Convert to WebP");
            form.max_items.replace_text("lots");
            assert_eq!(form.read().unwrap_err().tab, BEHAVIOR_TAB);
            form.max_items.replace_text("");
            form.entrypoint.replace_text("../escape.py");
            assert_eq!(form.read().unwrap_err().tab, SCRIPT_TAB);
            form.entrypoint.replace_text("main.py");
            form.files = false;
            form.folders = false;
            assert_eq!(form.read().unwrap_err().tab, BEHAVIOR_TAB);
            form.files = true;
            form.extensions.replace_text(" .PNG , jpg ,, ");
            form.selected_icon = Some("not-bundled".into());
            let (def, script) = form.read().unwrap();
            assert_eq!(
                (def.id.as_str(), def.when.extensions, def.icon),
                ("convert-to-webp", vec!["png".into(), "jpg".into()], None)
            );
            assert_eq!(script.unwrap().file_name, "main.py");

            form.python_editor.set_text("print('py')\n");
            form.set_runtime(ActionRuntime::Bash, later.clone());
            assert_eq!(form.entrypoint.text, "run.sh");
            form.set_runtime(ActionRuntime::Command, later.clone());
            assert_eq!(form.read().unwrap_err().tab, SCRIPT_TAB);
            form.program.replace_text("sha256sum");
            form.arguments.replace_text("{path}");
            assert_eq!(form.read().unwrap_err().tab, SCRIPT_TAB);
            form.arguments.replace_text("{paths}");
            let (cdef, cscript) = form.read().unwrap();
            assert!(cdef.run.args == vec!["{paths}"] && cscript.is_none());
            form.set_runtime(ActionRuntime::Python, later.clone());
            assert_eq!(form.python_editor.text(), "print('py')\n");

            for ex in ACTION_EXAMPLES {
                form.apply_example(ex, later.clone());
                let (d, s) = form.read().unwrap();
                assert_eq!(
                    (d.run.runtime, d.run.mode, s.unwrap().contents.as_str()),
                    (ex.runtime(), ex.mode, ex.script().as_str())
                );
            }

            // Unedited multiline argv & hidden conditions round-trip unchanged.
            let mut p = draft_definition(ActionRuntime::Command, ExecutionMode::PerItem);
            p.id = "multi".into();
            p.name = "Multi".into();
            p.run.program = Some("printf".into());
            p.run.args = vec!["a\nb".into(), "{path}".into()];
            p.when.min_items = 2;
            p.when.mime_types = vec!["image/*".into()];
            p.run.working_directory = WorkingDirectory::Home;
            p.menu = MenuPlacement::Top;
            p.run.on_error = ErrorPolicy::Stop;
            let ph = handle(p.clone());
            let (out, _) = EditorSession::new(
                EditorDraft {
                    mode: EditorMode::Edit,
                    generation: 2,
                    action: &ph,
                    script: None,
                },
                &hl,
                later,
            )
            .read()
            .unwrap();
            assert_eq!(out.run.args, p.run.args);
            assert_eq!(
                (out.when.min_items, out.when.mime_types, out.when.kinds),
                (
                    2,
                    vec!["image/*".into()],
                    vec![InputKind::File, InputKind::Folder]
                )
            );
            assert_eq!(
                (out.run.working_directory, out.menu, out.run.on_error),
                (
                    WorkingDirectory::Home,
                    MenuPlacement::Top,
                    ErrorPolicy::Stop
                )
            );

            assert_eq!(
                readiness::executable(ActionRuntime::Python, "#!/usr/bin/env python3\n"),
                Ok("python3".into())
            );
            assert!(readiness::executable(ActionRuntime::Bash, "#!/bin/sh\n").is_ok());
            assert!(
                examples::matches(&ACTION_EXAMPLES[0], "python", "All")
                    && !examples::matches(&ACTION_EXAMPLES[0], "nonexistent-xyz", "All")
            );
        },
    );
}

#[test]
fn editor_backdrop_dirty_guard_popovers_and_structural_aliases() {
    run(
        "editor_backdrop_dirty_guard_popovers_and_structural_aliases",
        |mut host| {
            open_actions(&mut host);

            // Clean dismisses on backdrop; dirty blocks (reverting restores clean); saving blocks.
            click(&mut host, NEW_ACTION_KEY);
            click_backdrop(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_none());

            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, EDITOR_NAME_KEY);
            type_text(&mut host, "Draft");
            click_backdrop(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_some());
            press(&mut host, Key::Escape, Mods::default());

            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, "settings-action-icon-terminal");
            click_backdrop(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_some());
            click(&mut host, "settings-action-icon-play");
            click_backdrop(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_none());

            click(&mut host, NEW_ACTION_KEY);
            host.runtime()
                .update(|a, _| a.settings_dialog.actions.editor.as_mut().unwrap().saving = true);
            idle(&mut host);
            click_backdrop(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_some());
            host.runtime()
                .update(|a, _| a.settings_dialog.actions.editor.as_mut().unwrap().saving = false);

            // Unmodified Down opens More icons & Library popovers; Ctrl+Down does not.
            host.runtime()
                .update(|_, tx| tx.focus(icon_chooser::MORE_ICONS_BTN_KEY, true));
            idle(&mut host);
            press(&mut host, Key::Down, ctrl());
            assert!(!ed(&host).more_icons_open);
            press(&mut host, Key::Down, Mods::default());
            assert!(ed(&host).more_icons_open);
            press(&mut host, Key::Escape, Mods::default());

            click(&mut host, "settings-action-editor-tabs-tab-1");
            host.runtime()
                .update(|_, tx| tx.focus(examples::EXAMPLES_BTN_KEY, true));
            idle(&mut host);
            press(&mut host, Key::Down, ctrl());
            assert!(!ed(&host).examples_open);
            press(&mut host, Key::Down, Mods::default());
            assert!(ed(&host).examples_query.focused);
            press(&mut host, Key::Escape, Mods::default());

            // Structural aliases respect multiline arguments text area and held-repeat Escape guard.
            click(&mut host, "settings-action-editor-runtime-2");
            host.runtime().update(|a: &mut crate::App, tx| {
                crate::shell::saved(a).change(|s| {
                    s.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                    s.keymap.set_bindings(
                        Map::Default,
                        ENTER,
                        vec![
                            Binding::plain(DesktopKey::Return),
                            Binding::ctrl(DesktopKey::m),
                            Binding::plain(DesktopKey::o),
                        ],
                    );
                    s.keymap.set_bindings(
                        Map::Default,
                        LEFT,
                        vec![
                            Binding::plain(DesktopKey::Left),
                            Binding::plain(DesktopKey::h),
                            Binding::ctrl(DesktopKey::b),
                        ],
                    );
                });
                a.settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .unwrap()
                    .arguments
                    .replace_text("");
                tx.focus(EDITOR_ARGUMENTS_KEY, true);
            });
            idle(&mut host);
            for (k, m) in [
                (Key::Text("o".into()), Mods::default()),
                (Key::Text("h".into()), Mods::default()),
                (Key::Command('m'), ctrl()),
                (Key::Text("x".into()), Mods::default()),
                (Key::Command('b'), ctrl()),
                (Key::Text("y".into()), Mods::default()),
            ] {
                press(&mut host, k, m);
            }
            assert_eq!(ed(&host).arguments.text, "oh\nyx");

            press(&mut host, Key::Command('['), ctrl());
            host.runtime().repeat_key(rune::KeyEvent {
                key: Key::Command('['),
                mods: ctrl(),
            });
            idle(&mut host);
            assert!(
                host.app().settings_dialog.actions.editor.is_none()
                    && host.app().settings_dialog.is_open()
            );
            press(&mut host, Key::Command('['), ctrl());
            assert!(!host.app().settings_dialog.is_open());
        },
    );
}
