// SPDX-License-Identifier: MIT

use std::{collections::HashSet, fs, path::PathBuf, rc::Rc};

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
use strata_fs::services::{ActionAvailability, ActionHandle};

use super::{
    editor::{
        BEHAVIOR_TAB, EDITOR_ARGUMENTS_KEY, EDITOR_DESCRIPTION_KEY, EDITOR_ENTRYPOINT_KEY,
        EDITOR_NAME_KEY, EDITOR_PROGRAM_KEY, EditorDraft, EditorMode, EditorSession, GENERAL_TAB,
        SCRIPT_TAB, draft_definition,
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
        tests::{
            click, click_at, element_help, has_state, node_bounds, press, resize_window, type_text,
        },
    },
    test_support::{
        PATIENCE, hosted,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::actions::tests";

fn open_actions(host: &mut Offscreen) {
    click(host, "header-settings");
    click(host, "settings-nav-actions");
}

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|node| node["key"] == key)
        .into_iter()
        .next()
}

fn find_by_role_and_name<'a>(tree: &'a Value, role: &str, name: &str) -> Option<&'a Value> {
    view::all(tree, &|node| {
        node["role"] == role && view::text(node, "name") == name
    })
    .into_iter()
    .next()
}

fn write_sample_action(actions_root: &std::path::Path, id: &str, name: &str, enabled: bool) {
    let dir = actions_root.join(id);
    fs::create_dir_all(&dir).expect("create action dir");
    fs::write(
        dir.join("action.toml"),
        format!(
            "schema_version = 1\n\
             id = \"{id}\"\n\
             name = \"{name}\"\n\
             enabled = {enabled}\n\
             menu = \"submenu\"\n\n\
             [when]\n\n\
             [run]\n\
             runtime = \"command\"\n\
             program = \"/bin/sh\"\n\
             args = [\"-c\", \"true\"]\n"
        ),
    )
    .expect("write action.toml");
}

#[test]
fn empty_state_live_observer_toggle_enabled_and_problems_section() {
    hosted(
        MODULE,
        "empty_state_live_observer_toggle_enabled_and_problems_section",
        |mut host| {
            let actions_dir = config_directory().join("actions");
            open_actions(&mut host);

            assert!(host.app().settings_dialog.actions.is_observing());
            let tree = host.tree();
            assert!(
                find_by_key(&tree, "settings-actions-empty").is_some(),
                "empty message renders when no actions exist"
            );

            // Add a valid action and a broken action on disk, then trigger a registry reload.
            write_sample_action(&actions_dir, "demo", "Demo Action", true);
            let broken_dir = actions_dir.join("broken");
            fs::create_dir_all(&broken_dir).expect("broken dir");
            fs::write(broken_dir.join("action.toml"), "not valid toml = [").expect("broken toml");

            host.runtime().update(|app, _| {
                let registry = custom_actions::shared_registry(app);
                glib::MainContext::default().spawn_local(registry.reload());
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    let tree = h.tree();
                    find_by_key(&tree, "settings-action-row-demo").is_some()
                        && find_by_key(&tree, "settings-action-problem-broken").is_some()
                }),
                "live observer updates Actions list and PROBLEMS section"
            );

            let tree = host.tree();
            let toggle =
                find_by_key(&tree, "settings-action-enabled-demo").expect("enabled switch");
            assert!(has_state(toggle, "checked"));

            // Toggle enabled off and confirm disk + UI reflect disabled state.
            click(&mut host, "settings-action-enabled-demo");
            assert!(
                host.run_until(PATIENCE, |h| {
                    let tree = h.tree();
                    find_by_key(&tree, "settings-action-enabled-demo")
                        .is_some_and(|node| !has_state(node, "checked"))
                }),
                "toggling enabled switch updates UI state"
            );
            let saved = fs::read_to_string(actions_dir.join("demo/action.toml")).expect("read");
            assert!(saved.contains("enabled = false"), "saved toml:\n{saved}");

            // Closing Settings releases the live observer.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            assert!(!host.app().settings_dialog.actions.is_observing());
        },
    );
}

#[test]
fn create_edit_duplicate_and_delete_action_through_ui() {
    hosted(
        MODULE,
        "create_edit_duplicate_and_delete_action_through_ui",
        |mut host| {
            open_actions(&mut host);

            // Open New action modal.
            click(&mut host, NEW_ACTION_KEY);
            let editor_gen = host
                .app()
                .settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor open")
                .generation;
            let primary_key = format!("settings-action-editor-{editor_gen}-primary");

            // Submitting an empty name surfaces validation error on General tab.
            click(&mut host, &primary_key);
            let tree = host.tree();
            let err = find_by_key(&tree, "settings-action-editor-error").expect("validation error");
            assert_eq!(view::text(err, "name"), tr("Enter a name"));

            // Fill name, choose an icon from the More icons popover, and configure Behavior.
            host.runtime().update(|app, _| {
                let editor = app
                    .settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .expect("editor open");
                editor.name.replace_text("Convert Images");
                editor.description.replace_text("Converts images");
            });
            idle(&mut host);

            click(&mut host, icon_chooser::MORE_ICONS_BTN_KEY);
            click(&mut host, "settings-action-icon-printer");
            assert_eq!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .and_then(|e| e.selected_icon.as_deref()),
                Some("printer")
            );
            custom_actions::tests::assert_dialog_header_icon(
                &mut host,
                &format!("settings-action-editor-{editor_gen}"),
                "strata-printer",
                "strata-play",
            );

            // Switch to Behavior tab: On failure is disabled for Whole selection, enabled for Per item.
            click(&mut host, "settings-action-editor-tabs-tab-2");
            let tree = host.tree();
            let stop_btn = find_by_key(&tree, "settings-action-editor-policy-1").expect("stop btn");
            assert!(has_state(stop_btn, "disabled"));

            click(&mut host, "settings-action-editor-mode-1");
            let tree = host.tree();
            let stop_btn = find_by_key(&tree, "settings-action-editor-policy-1").expect("stop btn");
            assert!(!has_state(stop_btn, "disabled"));
            click(&mut host, "settings-action-editor-policy-1");

            // Create action and wait for it to appear in the list.
            click(&mut host, &primary_key);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().settings_dialog.actions.editor.is_none()
                        && find_by_key(&h.tree(), "settings-action-row-convert-images").is_some()
                }),
                "created action appears in list"
            );

            // Edit the created action: id is disabled, description saves.
            click(&mut host, "settings-action-edit-convert-images");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().settings_dialog.actions.editor.is_some()
                }),
                "edit modal opens after async read"
            );
            let tree = host.tree();
            let id_field = find_by_key(&tree, "settings-action-editor-id").expect("id field");
            assert!(has_state(id_field, "disabled"));
            let edit_gen = host
                .app()
                .settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor open")
                .generation;
            idle(&mut host);
            custom_actions::tests::assert_dialog_header_icon(
                &mut host,
                &format!("settings-action-editor-{edit_gen}"),
                "strata-printer",
                "strata-play",
            );
            host.runtime().update(|app, _| {
                app.settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .expect("editor open")
                    .description
                    .replace_text("Updated description");
            });
            idle(&mut host);
            click(
                &mut host,
                &format!("settings-action-editor-{edit_gen}-primary"),
            );
            assert!(
                host.run_until(PATIENCE, |h| h
                    .app()
                    .settings_dialog
                    .actions
                    .editor
                    .is_none()),
                "edit modal closes after save"
            );
            let saved =
                fs::read_to_string(config_directory().join("actions/convert-images/action.toml"))
                    .expect("saved manifest");
            assert!(saved.contains("Updated description"), "{saved}");

            // Duplicate creates convert-images-copy.
            click(&mut host, "settings-action-duplicate-convert-images");
            assert!(
                host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), "settings-action-row-convert-images-copy").is_some()
                }),
                "duplicated action appears in list"
            );

            // Delete with confirmation: Cancel keeps action, Delete removes it.
            click(&mut host, "settings-action-delete-convert-images-copy");
            let tree = host.tree();
            assert!(
                find_by_role_and_name(&tree, "dialog", &tr("Delete this action?")).is_some(),
                "delete confirmation dialog opens"
            );
            let del_gen = host
                .app()
                .settings_dialog
                .actions
                .delete_confirm
                .as_ref()
                .expect("confirm open")
                .generation;
            click(
                &mut host,
                &format!("settings-action-delete-confirm-{del_gen}-secondary"),
            );
            assert!(host.app().settings_dialog.actions.delete_confirm.is_none());
            assert!(
                find_by_key(&host.tree(), "settings-action-row-convert-images-copy").is_some(),
                "Cancel preserves the action"
            );

            click(&mut host, "settings-action-delete-convert-images-copy");
            let del_gen = host
                .app()
                .settings_dialog
                .actions
                .delete_confirm
                .as_ref()
                .expect("confirm open")
                .generation;
            click(
                &mut host,
                &format!("settings-action-delete-confirm-{del_gen}-primary"),
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), "settings-action-row-convert-images-copy").is_none()
                }),
                "confirmed delete removes action from list"
            );
        },
    );
}

#[test]
fn examples_library_applies_templates_and_confirms_before_replacing_draft() {
    hosted(
        MODULE,
        "examples_library_applies_templates_and_confirms_before_replacing_draft",
        |mut host| {
            open_actions(&mut host);
            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, "settings-action-editor-tabs-tab-1");
            click(&mut host, examples::EXAMPLES_BTN_KEY);

            let tree = host.tree();
            assert!(
                find_by_key(&tree, "settings-action-library-popover").is_some(),
                "library popover opens"
            );

            // Search narrows the library so Convert images to WebP is at the top.
            host.runtime().update(|app, _| {
                app.settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .expect("editor open")
                    .examples_query
                    .replace_text("webp");
            });
            idle(&mut host);

            // Untouched draft applies directly without confirmation.
            click(
                &mut host,
                "settings-action-library-item-convert-images-to-webp",
            );
            let editor = host
                .app()
                .settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor open");
            assert!(!editor.examples_open);
            assert_eq!(editor.name.text, tr("Convert images to WebP"));
            assert_eq!(editor.mode_choice, ExecutionMode::PerItem);
            assert_eq!(
                editor.extensions.text,
                "png, jpg, jpeg, webp, bmp, tif, tiff"
            );

            // Modify draft so applying another Python template asks for confirmation.
            host.runtime().update(|app, _| {
                app.settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .expect("editor open")
                    .python_editor
                    .set_text("print('custom draft')\n");
            });
            idle(&mut host);

            click(&mut host, examples::EXAMPLES_BTN_KEY);
            click(
                &mut host,
                "settings-action-library-item-convert-images-to-webp",
            );
            assert!(
                find_by_key(&host.tree(), "settings-action-library-confirm").is_some(),
                "replace confirmation shows for modified draft"
            );
            click(&mut host, "settings-action-library-keep");
            assert_eq!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor")
                    .python_editor
                    .text(),
                "print('custom draft')\n"
            );

            click(
                &mut host,
                "settings-action-library-item-convert-images-to-webp",
            );
            click(&mut host, "settings-action-library-replace");
            let editor = host
                .app()
                .settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor");
            assert!(!editor.examples_open);
            assert_ne!(editor.python_editor.text(), "print('custom draft')\n");
            // Replacement is a single undo step in CodeEditor.
            host.runtime().update(|app, _| {
                app.settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .expect("editor")
                    .python_editor
                    .edit
                    .undo();
            });
            assert_eq!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor")
                    .python_editor
                    .text(),
                "print('custom draft')\n"
            );
        },
    );
}

#[test]
fn import_and_export_show_notices_and_invalid_import_shows_error_dialog() {
    hosted(
        MODULE,
        "import_and_export_show_notices_and_invalid_import_shows_error_dialog",
        |mut host| {
            open_actions(&mut host);

            let source_root = tempfile::tempdir().expect("source tempdir");
            write_sample_action(source_root.path(), "shared-tool", "Shared Tool", true);
            let import_src = source_root.path().join("shared-tool");

            // Import valid folder -> imported disabled + Action imported notice.
            let src_clone = import_src.clone();
            host.app_mut().settings_dialog.actions.folder_picker =
                Some(Rc::new(move |_| Ok(Some(src_clone.clone()))));
            click(&mut host, IMPORT_ACTION_KEY);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().settings_dialog.actions.notice.is_some()
                }),
                "import notice opens"
            );
            let notice = host
                .app()
                .settings_dialog
                .actions
                .notice
                .as_ref()
                .expect("notice");
            assert_eq!(notice.title, tr("Action imported"));
            assert!(notice.detail.contains("shared-tool"), "{}", notice.detail);
            let notice_gen = notice.generation;
            click(
                &mut host,
                &format!("settings-action-notice-{notice_gen}-primary"),
            );
            assert!(host.app().settings_dialog.actions.notice.is_none());
            let tree = host.tree();
            let toggle = find_by_key(&tree, "settings-action-enabled-shared-tool")
                .expect("imported action row visible");
            assert!(
                !has_state(toggle, "checked"),
                "imported actions start disabled"
            );

            // Export the imported action to a fresh directory -> Action exported notice.
            let export_dest = tempfile::tempdir().expect("export tempdir");
            let dest_path = export_dest.path().to_path_buf();
            host.app_mut().settings_dialog.actions.folder_picker =
                Some(Rc::new(move |_| Ok(Some(dest_path.clone()))));
            click(&mut host, "settings-action-export-shared-tool");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app().settings_dialog.actions.notice.is_some()
                }),
                "export notice opens"
            );
            let notice = host
                .app()
                .settings_dialog
                .actions
                .notice
                .as_ref()
                .expect("notice");
            assert_eq!(notice.title, tr("Action exported"));
            assert!(export_dest.path().join("shared-tool/action.toml").exists());
            let notice_gen = notice.generation;
            click(
                &mut host,
                &format!("settings-action-notice-{notice_gen}-primary"),
            );

            // Importing a directory without action.toml surfaces error_dialog.
            let invalid_dir = tempfile::tempdir().expect("invalid tempdir");
            let invalid_path = invalid_dir.path().to_path_buf();
            host.app_mut().settings_dialog.actions.folder_picker =
                Some(Rc::new(move |_| Ok(Some(invalid_path.clone()))));
            click(&mut host, IMPORT_ACTION_KEY);
            assert!(
                host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()),
                "error dialog opens for invalid action folder"
            );
            let (_, _, title, _, _) =
                error_dialog::shown_details(host.app()).expect("error details");
            assert_eq!(title, tr("Unable to import the action"));
        },
    );
}

#[test]
fn settings_search_finds_custom_actions_new_and_import_targets() {
    hosted(
        MODULE,
        "settings_search_finds_custom_actions_new_and_import_targets",
        |mut host| {
            click(&mut host, "header-settings");
            for (query, expected_key) in [
                ("new custom action", NEW_ACTION_KEY),
                ("import custom action", IMPORT_ACTION_KEY),
            ] {
                host.runtime().update(|app, _| {
                    app.settings_dialog.search.edit_mut().replace_text("");
                });
                idle(&mut host);
                click(&mut host, "settings-search-field");
                for ch in query.chars() {
                    press(&mut host, Key::Text(ch.to_string()), Mods::default());
                }
                host.runtime().frame(0.2);
                idle(&mut host);
                assert!(
                    find_by_key(&host.tree(), expected_key).is_some(),
                    "query {query:?} reveals {expected_key}"
                );
            }
        },
    );
}

fn set_settings_search(host: &mut Offscreen, query: &str) {
    host.runtime().update(|app, _| {
        app.settings_dialog.search.edit_mut().replace_text("");
    });
    idle(host);
    click(host, "settings-search-field");
    if !query.is_empty() {
        type_text(host, query);
    }
    host.runtime().frame(0.2);
    idle(host);
}

fn has_flash(host: &Offscreen, target: &str) -> bool {
    let prefix = format!("settings-search-row-{target}-flash-");
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref().is_some_and(|k| k.starts_with(&prefix)))
}

#[test]
fn settings_search_finds_installed_actions_problems_and_live_mutations() {
    hosted(
        MODULE,
        "settings_search_finds_installed_actions_problems_and_live_mutations",
        |mut host| {
            let actions_dir = config_directory().join("actions");
            let printer_dir = actions_dir.join("printer-mark");
            fs::create_dir_all(&printer_dir).expect("printer dir");
            fs::write(
                printer_dir.join("action.toml"),
                "schema_version = 1\nid = \"printer-mark\"\nname = \"Printer Mark\"\ndescription = \"Stamp PDFs with crop marks\"\nenabled = true\nmenu = \"submenu\"\n\n[when]\n\n[run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", \"true\"]\n",
            )
            .expect("printer manifest");
            write_sample_action(&actions_dir, "backup-zip", "Backup Zip", true);
            let broken_dir = actions_dir.join("missing-tool");
            fs::create_dir_all(&broken_dir).expect("broken dir");
            fs::write(
                broken_dir.join("action.toml"),
                "schema_version = 1\nid = \"other-id\"\nname = \"Mismatch\"\nenabled = true\nmenu = \"submenu\"\n\n[when]\n\n[run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", \"true\"]\n",
            )
            .expect("broken manifest");

            // Open Settings on General without visiting Actions first.
            click(&mut host, "header-settings");
            assert_eq!(host.app().settings_dialog.page, PageId::General);

            // Wait for background reload triggered on Settings open to populate search index.
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .settings_dialog
                    .actions
                    .catalog(h.app())
                    .actions()
                    .iter()
                    .any(|a| a.id() == "printer-mark")
            }));

            let printer_target = super::action_target_id("printer-mark");
            for q in ["Printer Mark", "printer-mark", "crop marks"] {
                set_settings_search(&mut host, q);
                assert_eq!(host.app().settings_dialog.page, PageId::Actions, "{q:?}");
                let tree = host.tree();
                assert!(
                    find_by_key(&tree, "settings-action-row-printer-mark").is_some(),
                    "{q:?}"
                );
                assert!(
                    find_by_key(&tree, "settings-action-row-backup-zip").is_none(),
                    "{q:?}"
                );
                assert!(
                    find_by_key(&tree, "settings-action-problem-missing-tool").is_none(),
                    "{q:?}"
                );
            }
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                host.app().settings_dialog.search.highlighted(),
                Some(printer_target.as_str())
            );
            assert!(has_flash(&host, &printer_target));

            let problem_target = super::problem_target_id("missing-tool");
            for q in ["missing-tool", "must match"] {
                set_settings_search(&mut host, q);
                assert_eq!(host.app().settings_dialog.page, PageId::Actions, "{q:?}");
                let tree = host.tree();
                assert!(
                    find_by_key(&tree, "settings-action-problem-missing-tool").is_some(),
                    "{q:?}"
                );
                assert!(
                    find_by_key(&tree, "settings-action-row-printer-mark").is_none(),
                    "{q:?}"
                );
            }
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                host.app().settings_dialog.search.highlighted(),
                Some(problem_target.as_str())
            );
            assert!(has_flash(&host, &problem_target));

            // Creating a new custom action updates Settings search live.
            set_settings_search(&mut host, "");
            click(&mut host, NEW_ACTION_KEY);
            let editor_gen = host
                .app()
                .settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor open")
                .generation;
            host.runtime().update(|app, _| {
                app.settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .expect("editor open")
                    .name
                    .replace_text("Live Created Action");
            });
            idle(&mut host);
            click(
                &mut host,
                &format!("settings-action-editor-{editor_gen}-primary"),
            );
            assert!(host.run_until(PATIENCE, |h| {
                h.app().settings_dialog.actions.editor.is_none()
                    && find_by_key(&h.tree(), "settings-action-row-live-created-action").is_some()
            }));

            click(&mut host, "settings-nav-general");
            set_settings_search(&mut host, "Live Created Action");
            assert_eq!(host.app().settings_dialog.page, PageId::Actions);
            assert!(find_by_key(&host.tree(), "settings-action-row-live-created-action").is_some());

            // Deleting the action removes it from Settings search live.
            click(&mut host, "settings-action-delete-live-created-action");
            let delete_gen = host
                .app()
                .settings_dialog
                .actions
                .delete_confirm
                .as_ref()
                .expect("delete dialog")
                .generation;
            click(
                &mut host,
                &format!("settings-action-delete-confirm-{delete_gen}-primary"),
            );
            assert!(host.run_until(PATIENCE, |h| {
                h.app().settings_dialog.search.no_results()
                    && find_by_key(&h.tree(), "settings-action-row-live-created-action").is_none()
            }));
        },
    );
}

#[test]
fn editor_validation_runtime_preservation_examples_and_portal_parser() {
    hosted(
        MODULE,
        "editor_validation_runtime_preservation_examples_and_portal_parser",
        |mut host| {
            let later = host.app().settings_dialog.actions.later.downgrade();
            let highlighter = preview::highlighter(host.app_mut());
            let handle = |definition: ActionDefinition| ActionHandle {
                directory: PathBuf::from("/tmp/actions/test"),
                definition,
                availability: ActionAvailability::Unavailable {
                    reason: "not saved".to_owned(),
                },
            };

            // Validation routes each invalid field to the right tab.
            let initial_handle = handle(draft_definition(
                ActionRuntime::Python,
                ExecutionMode::WholeSelection,
            ));
            let mut form = EditorSession::new(
                EditorDraft {
                    mode: EditorMode::Create,
                    generation: 1,
                    action: &initial_handle,
                    script: None,
                },
                &highlighter,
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
            form.selected_icon = Some("not-bundled".to_owned());
            let (def, script) = form.read().expect("valid draft");
            assert_eq!(def.id, "convert-to-webp");
            assert_eq!(def.when.extensions, vec!["png", "jpg"]);
            assert_eq!(def.icon, None);
            assert_eq!(script.expect("script").file_name, "main.py");

            // Runtime switches preserve Python/Bash/Command drafts and swap default entrypoints.
            form.python_editor.set_text("print('py')\n");
            form.set_runtime(ActionRuntime::Bash, later.clone());
            assert_eq!(form.entrypoint.text, "run.sh");
            form.bash_editor.set_text("echo sh\n");
            form.set_runtime(ActionRuntime::Command, later.clone());
            assert_eq!(form.read().unwrap_err().tab, SCRIPT_TAB);
            form.program.replace_text("sha256sum");
            form.arguments.replace_text("{path}");
            assert_eq!(form.read().unwrap_err().tab, SCRIPT_TAB);
            form.arguments.replace_text("{paths}");
            let (cmd_def, cmd_script) = form.read().expect("command saves");
            assert_eq!(cmd_def.run.args, vec!["{paths}"]);
            assert!(cmd_script.is_none());
            form.set_runtime(ActionRuntime::Python, later.clone());
            assert_eq!(form.python_editor.text(), "print('py')\n");
            assert!(form.read().expect("py").0.run.args.is_empty());

            // Every bundled example yields a valid action definition & script.
            for example in ACTION_EXAMPLES {
                form.apply_example(example, later.clone());
                let (ex_def, ex_script) = form.read().expect("example valid");
                assert_eq!(ex_def.run.runtime, example.runtime());
                assert_eq!(ex_def.run.mode, example.mode);
                assert_eq!(ex_script.expect("script").contents, example.script());
            }

            // Unedited multiline argv and hidden conditions round-trip unchanged.
            let mut preserved = draft_definition(ActionRuntime::Command, ExecutionMode::PerItem);
            preserved.id = "multi".to_owned();
            preserved.name = "Multi".to_owned();
            preserved.run.program = Some("printf".to_owned());
            preserved.run.args = vec!["a\nb".to_owned(), "{path}".to_owned()];
            preserved.when.min_items = 2;
            preserved.when.mime_types = vec!["image/*".to_owned()];
            preserved.run.working_directory = WorkingDirectory::Home;
            preserved.menu = MenuPlacement::Top;
            preserved.run.on_error = ErrorPolicy::Stop;
            let preserved_handle = handle(preserved.clone());
            let form2 = EditorSession::new(
                EditorDraft {
                    mode: EditorMode::Edit,
                    generation: 2,
                    action: &preserved_handle,
                    script: None,
                },
                &highlighter,
                later,
            );
            let (out, _) = form2.read().expect("preserved");
            assert_eq!(out.run.args, preserved.run.args);
            assert_eq!(out.when.min_items, 2);
            assert_eq!(out.when.mime_types, vec!["image/*"]);
            assert_eq!(out.run.working_directory, WorkingDirectory::Home);
            assert_eq!(out.menu, MenuPlacement::Top);
            assert_eq!(out.run.on_error, ErrorPolicy::Stop);
            assert_eq!(out.when.kinds, vec![InputKind::File, InputKind::Folder]);

            // Readiness executable extraction & example matching.
            assert_eq!(
                readiness::executable(ActionRuntime::Python, "#!/usr/bin/env python3\n"),
                Ok("python3".to_owned())
            );
            assert!(readiness::executable(ActionRuntime::Bash, "#!/bin/sh\n").is_ok());
            assert!(examples::matches(&ACTION_EXAMPLES[0], "python", "All"));
            assert!(!examples::matches(
                &ACTION_EXAMPLES[0],
                "nonexistent-xyz",
                "All"
            ));
        },
    );
}

#[test]
fn escape_unwinds_popover_then_editor_then_settings_and_apply_clears_query_focus() {
    hosted(
        MODULE,
        "escape_unwinds_popover_then_editor_then_settings_and_apply_clears_query_focus",
        |mut host| {
            open_actions(&mut host);
            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, "settings-action-editor-tabs-tab-1");
            click(&mut host, examples::EXAMPLES_BTN_KEY);

            assert!(host.app().settings_dialog.is_open());
            assert!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .is_some_and(|e| e.examples_open)
            );

            // First Escape closes only the Library popover.
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.app().settings_dialog.is_open());
            assert!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .is_some_and(|e| !e.examples_open)
            );

            // Applying a template while the library search field is focused clears its focus flag.
            click(&mut host, examples::EXAMPLES_BTN_KEY);
            host.runtime().update(|app, _| {
                let editor = app
                    .settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .expect("editor open");
                editor.examples_query.focused = true;
                editor.examples_query.replace_text("webp");
            });
            idle(&mut host);
            click(
                &mut host,
                "settings-action-library-item-convert-images-to-webp",
            );
            let editor = host
                .app()
                .settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor open");
            assert!(!editor.examples_open);
            assert!(!editor.examples_query.focused);

            // Second Escape closes only the editor modal; Settings stays open.
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.app().settings_dialog.actions.editor.is_none());
            assert!(host.app().settings_dialog.is_open());

            // Third Escape closes Settings.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
        },
    );
}

#[test]
fn closing_settings_discards_in_flight_edit_and_notices() {
    hosted(
        MODULE,
        "closing_settings_discards_in_flight_edit_and_notices",
        |mut host| {
            let actions_dir = config_directory().join("actions");
            write_sample_action(&actions_dir, "demo", "Demo Action", true);
            open_actions(&mut host);
            assert!(
                host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), "settings-action-row-demo").is_some()
                }),
                "demo action loads"
            );

            // Start async edit and immediately close Settings before the read completes.
            host.runtime().update(|app, _| {
                super::start_edit(app, "demo".to_owned());
                crate::settings_dialog::close_settings(app);
            });
            host.wait(std::time::Duration::from_millis(120));
            idle(&mut host);
            assert!(!host.app().settings_dialog.is_open());
            assert!(
                host.app().settings_dialog.actions.editor.is_none(),
                "closing Settings discards an in-flight edit open"
            );

            // Start async import and immediately close Settings before completion.
            let source_root = tempfile::tempdir().expect("source tempdir");
            write_sample_action(source_root.path(), "bg-import", "BG Import", true);
            let import_src = source_root.path().join("bg-import");
            open_actions(&mut host);
            host.runtime().update(move |app, tx| {
                app.settings_dialog.actions.folder_picker =
                    Some(Rc::new(move |_| Ok(Some(import_src.clone()))));
                super::start_import(app, tx);
                crate::settings_dialog::close_settings(app);
            });
            assert!(
                host.run_until(PATIENCE, |_| {
                    actions_dir.join("bg-import/action.toml").exists()
                }),
                "import still writes to disk"
            );
            idle(&mut host);
            assert!(
                host.app().settings_dialog.actions.notice.is_none(),
                "closing Settings suppresses stranded import notice"
            );

            // Start async export and immediately close Settings before completion.
            let export_dest = tempfile::tempdir().expect("export tempdir");
            let dest_path = export_dest.path().to_path_buf();
            let exported_manifest = export_dest.path().join("demo/action.toml");
            open_actions(&mut host);
            host.runtime().update(move |app, _| {
                app.settings_dialog.actions.folder_picker =
                    Some(Rc::new(move |_| Ok(Some(dest_path.clone()))));
                super::start_export(app, "demo".to_owned());
                crate::settings_dialog::close_settings(app);
            });
            assert!(
                host.run_until(PATIENCE, |_| exported_manifest.exists()),
                "export still writes to disk"
            );
            idle(&mut host);
            assert!(
                host.app().settings_dialog.actions.notice.is_none(),
                "closing Settings suppresses stranded export notice"
            );
        },
    );
}

#[test]
fn action_editor_tab_and_runtime_switches_release_bars_cleanly() {
    crate::test_support::view::hosted_with(
        MODULE,
        "columns",
        "text_size = 20\n".to_owned(),
        "action_editor_tab_and_runtime_switches_release_bars_cleanly",
        |mut host| {
            open_actions(&mut host);
            click(&mut host, super::view::NEW_ACTION_KEY);
            click(&mut host, "settings-action-editor-tabs-tab-2");
            let bar_el = host
                .elements()
                .into_iter()
                .find(|el| {
                    !el.exiting
                        && el.key.as_deref() == Some("settings-action-editor-tab-2-scrollbar")
                })
                .expect("behavior tab scrollbar mounted");
            let editor = host
                .app()
                .settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor open");
            assert!(
                editor.editor_bars[2].overflows(),
                "behavior tab overflows: {:?}",
                editor.editor_bars[2].pos()
            );
            let [bx, by, bw, bh] = bar_el.visible;
            host.runtime().pointer_move(bx + bw / 2.0, by + bh / 2.0);
            host.turn();
            host.runtime().pointer_down(bx + bw / 2.0, by + bh / 2.0);
            host.turn();
            assert!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .editor_bars[2]
                    .is_dragging(),
                "pointer press on the behavior tab scrollbar ({bx},{by},{bw},{bh}) starts a drag"
            );

            // Switching tabs via keyboard mid-drag releases the outgoing tab's bar.
            press(
                &mut host,
                Key::PageUp,
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            let editor = host
                .app()
                .settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor open");
            assert_eq!(editor.tabs.selected(), super::editor::SCRIPT_TAB);
            assert!(
                !editor.editor_bars[2].is_dragging(),
                "switching tabs releases drag state on the unmounted scrollbar"
            );
            host.runtime().pointer_up(bx + bw / 2.0, by + bh / 2.0);
            idle(&mut host);

            // Switching runtimes swaps the mounted CodeEditor bars cleanly.
            let has_el = |h: &Offscreen, key: &str| {
                h.elements()
                    .iter()
                    .any(|el| !el.exiting && el.key.as_deref() == Some(key))
            };
            assert!(has_el(&host, "settings-action-script-python-bar"));
            click(&mut host, "settings-action-editor-runtime-1");
            assert!(has_el(&host, "settings-action-script-bash-bar"));
            assert!(!has_el(&host, "settings-action-script-python-bar"));
            click(&mut host, "settings-action-editor-runtime-2");
            assert!(!has_el(&host, "settings-action-script-bash-bar"));
        },
    );
}

struct ScriptTabCase<'a> {
    size: (f32, f32),
    entrypoint: &'a str,
    program: &'a str,
    args: &'a str,
}

fn assert_script_tab_fields_editable(host: &mut Offscreen, case: ScriptTabCase<'_>) {
    resize_window(host, case.size);

    // Python runtime: Script file input is reachable by pointer click.
    click(host, "settings-action-editor-runtime-0");
    host.runtime().update(|app, _| {
        let editor = app
            .settings_dialog
            .actions
            .editor
            .as_mut()
            .expect("editor open");
        editor.entrypoint.replace_text("");
        editor.program.replace_text("");
        editor.arguments.replace_text("");
    });
    idle(host);
    click(host, EDITOR_ENTRYPOINT_KEY);
    type_text(host, case.entrypoint);
    let editor = host
        .app()
        .settings_dialog
        .actions
        .editor
        .as_ref()
        .expect("editor open");
    assert_eq!(
        editor.entrypoint.text, case.entrypoint,
        "Script file input accepts pointer focus and typing at {:?}",
        case.size
    );

    // Command runtime: Program input is reachable by pointer click, and
    // Arguments accepts clicks across the full width of the tab viewport.
    click(host, "settings-action-editor-runtime-2");
    click(host, EDITOR_PROGRAM_KEY);
    type_text(host, case.program);
    let editor = host
        .app()
        .settings_dialog
        .actions
        .editor
        .as_ref()
        .expect("editor open");
    assert_eq!(
        editor.program.text, case.program,
        "Program input accepts pointer focus and typing at {:?}",
        case.size
    );

    let tree = host.tree();
    let scroll = node_bounds(&tree, "settings-action-editor-tab-1-scroll")
        .expect("script tab scroll viewport bounds");
    let args_rect = node_bounds(&tree, EDITOR_ARGUMENTS_KEY).expect("arguments textarea bounds");
    let args_y = (args_rect[1] + 24.0).min(scroll[1] + scroll[3] - 8.0);
    click_at(host, scroll[0] + scroll[2] * 0.75, args_y);
    type_text(host, case.args);
    let editor = host
        .app()
        .settings_dialog
        .actions
        .editor
        .as_ref()
        .expect("editor open");
    assert_eq!(
        editor.arguments.text, case.args,
        "Arguments textarea accepts pointer focus across the full tab width at {:?}",
        case.size
    );
}

#[test]
fn script_tab_fields_accept_pointer_focus_and_typing_across_runtimes_and_widths() {
    hosted(
        MODULE,
        "script_tab_fields_accept_pointer_focus_and_typing_across_runtimes_and_widths",
        |mut host| {
            open_actions(&mut host);
            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, "settings-action-editor-tabs-tab-1");

            for case in [
                ScriptTabCase {
                    size: (1200.0, 760.0),
                    entrypoint: "convert.py",
                    program: "sha256sum",
                    args: "{paths}",
                },
                ScriptTabCase {
                    size: (640.0, 520.0),
                    entrypoint: "narrow.py",
                    program: "wc",
                    args: "{path}",
                },
            ] {
                assert_script_tab_fields_editable(&mut host, case);
            }
        },
    );
}

#[test]
fn structural_aliases_respect_multiline_arguments_text_area_and_repeat_guard() {
    hosted(
        MODULE,
        "structural_aliases_respect_multiline_arguments_text_area_and_repeat_guard",
        |mut host| {
            use strata_desktop::keys::{
                Binding, Key as DesktopKey, Map,
                bindings::{ENTER, ESCAPE, LEFT},
            };

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };

            open_actions(&mut host);
            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, "settings-action-editor-tabs-tab-1");
            click(&mut host, "settings-action-editor-runtime-2");

            // Update keymap live while the action editor is open.
            host.runtime().update(|app: &mut crate::App, _| {
                crate::shell::saved(app).change(|settings| {
                    settings.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![
                            Binding::plain(DesktopKey::Escape),
                            Binding::ctrl(DesktopKey::bracketleft),
                        ],
                    );
                    settings.keymap.set_bindings(
                        Map::Default,
                        ENTER,
                        vec![
                            Binding::plain(DesktopKey::Return),
                            Binding::ctrl(DesktopKey::m),
                            Binding::plain(DesktopKey::o),
                        ],
                    );
                    settings.keymap.set_bindings(
                        Map::Default,
                        LEFT,
                        vec![
                            Binding::plain(DesktopKey::Left),
                            Binding::plain(DesktopKey::h),
                            Binding::ctrl(DesktopKey::b),
                        ],
                    );
                });
            });
            idle(&mut host);

            host.runtime().update(|app: &mut crate::App, tx| {
                let editor = app
                    .settings_dialog
                    .actions
                    .editor
                    .as_mut()
                    .expect("editor open");
                editor.arguments.replace_text("");
                tx.focus(EDITOR_ARGUMENTS_KEY, true);
            });
            idle(&mut host);

            // Plain printable aliases ('o', 'h') type literally into the multi-line TextArea.
            press(&mut host, Key::Text("o".into()), Mods::default());
            press(&mut host, Key::Text("h".into()), Mods::default());
            // Ctrl+M (activate alias) inserts a newline in TextArea instead of submitting.
            press(&mut host, Key::Command('m'), ctrl);
            press(&mut host, Key::Text("x".into()), Mods::default());
            // Ctrl+B (left alias) moves caret left before 'x' so 'y' inserts before 'x'.
            press(&mut host, Key::Command('b'), ctrl);
            press(&mut host, Key::Text("y".into()), Mods::default());

            let args_text = host
                .app()
                .settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor stayed open")
                .arguments
                .text
                .clone();
            assert_eq!(
                args_text, "oh\nyx",
                "TextArea keeps plain aliases typed, inserts newline on Ctrl+M, and moves caret left on Ctrl+B"
            );

            // Held repeat of Ctrl+[ must only dismiss the action editor, NOT also close Settings.
            press(&mut host, Key::Command('['), ctrl);
            host.runtime().repeat_key(rune::KeyEvent {
                key: Key::Command('['),
                mods: ctrl,
            });
            idle(&mut host);
            assert!(
                host.app().settings_dialog.actions.editor.is_none(),
                "Ctrl+[ closed the action editor"
            );
            assert!(
                host.app().settings_dialog.is_open(),
                "held repeat of Ctrl+[ must not also dismiss Settings beneath the editor"
            );

            // A fresh Ctrl+[ closes Settings itself.
            press(&mut host, Key::Command('['), ctrl);
            assert!(
                !host.app().settings_dialog.is_open(),
                "Ctrl+[ closed Settings"
            );
        },
    );
}

#[test]
fn custom_action_row_controls_expose_unique_contextual_names_and_concise_tooltips() {
    hosted(
        MODULE,
        "custom_action_row_controls_expose_unique_contextual_names_and_concise_tooltips",
        |mut host| {
            let actions_dir = config_directory().join("actions");
            let items = [
                ("alpha-task", "Alpha Task", true),
                ("beta-task", "Beta Task", false),
            ];
            for (id, name, enabled) in items {
                write_sample_action(&actions_dir, id, name, enabled);
            }
            open_actions(&mut host);
            assert!(
                host.run_until(PATIENCE, |h| {
                    let tree = h.tree();
                    items.iter().all(|(id, _, _)| {
                        find_by_key(&tree, &format!("settings-action-row-{id}")).is_some()
                    })
                }),
                "both custom action rows load"
            );

            let tree = host.tree();
            let mut seen_names = HashSet::new();
            for (id, name, _) in items {
                let enable_name = rust_i18n::t!("Enable %{name}", name = name).into_owned();
                let switch_matches = view::all(&tree, &|n| view::text(n, "name") == enable_name);
                assert_eq!(
                    switch_matches.len(),
                    1,
                    "expected unique switch named {enable_name:?}"
                );
                assert_eq!(
                    switch_matches[0]["key"],
                    format!("settings-action-enabled-{id}")
                );
                assert!(seen_names.insert(enable_name));

                for (slug, expected_name, expected_tooltip) in [
                    (
                        "edit",
                        rust_i18n::t!("Edit %{name}", name = name).into_owned(),
                        tr("Edit"),
                    ),
                    (
                        "duplicate",
                        rust_i18n::t!("Duplicate %{name}", name = name).into_owned(),
                        tr("Duplicate"),
                    ),
                    (
                        "export",
                        rust_i18n::t!("Export %{name}", name = name).into_owned(),
                        tr("Export…"),
                    ),
                    (
                        "delete",
                        rust_i18n::t!("Delete %{name}", name = name).into_owned(),
                        tr("Delete"),
                    ),
                ] {
                    let key = format!("settings-action-{slug}-{id}");
                    let matches = view::all(&tree, &|n| {
                        n["role"] == "button" && view::text(n, "name") == expected_name
                    });
                    assert_eq!(
                        matches.len(),
                        1,
                        "expected unique button named {expected_name:?}"
                    );
                    assert_eq!(matches[0]["key"], key);
                    assert_eq!(
                        element_help(&host, &key).as_deref(),
                        Some(expected_tooltip.as_str()),
                        "tooltip for {key} should stay concise"
                    );
                    assert!(seen_names.insert(expected_name));
                }
            }
            assert_eq!(seen_names.len(), 10);

            for generic in [
                tr("Enabled"),
                tr("Edit"),
                tr("Duplicate"),
                tr("Export…"),
                tr("Delete"),
            ] {
                assert!(
                    view::all(&tree, &|n| {
                        matches!(
                            n["role"].as_str(),
                            Some("button" | "switch" | "toggle-button")
                        ) && view::text(n, "name") == generic
                    })
                    .is_empty(),
                    "generic control name {generic:?} must not appear on custom action rows"
                );
            }

            // Clicking a row switch resolved strictly by its unique accessible name toggles that action.
            let beta_enable = rust_i18n::t!("Enable %{name}", name = "Beta Task").into_owned();
            let beta_key = view::all(&tree, &|n| view::text(n, "name") == beta_enable)[0]["key"]
                .as_str()
                .expect("beta switch key")
                .to_owned();
            click(&mut host, &beta_key);
            assert!(
                host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), "settings-action-enabled-beta-task")
                        .is_some_and(|node| has_state(node, "checked"))
                }),
                "activating Beta Task switch by accessible name enables it"
            );
        },
    );
}

fn click_backdrop_outside_editor(host: &mut Offscreen) {
    let editor_gen = host
        .app()
        .settings_dialog
        .actions
        .editor
        .as_ref()
        .expect("editor open")
        .generation;
    let dialog_key = format!("settings-action-editor-{editor_gen}-dialog");
    let panel = node_bounds(&host.tree(), &dialog_key).expect("action editor dialog bounds");
    let (x, y) = (5.0, 5.0);
    assert!(
        x < panel[0] || y < panel[1],
        "backdrop point ({x}, {y}) must lie outside editor panel {panel:?}"
    );
    click_at(host, x, y);
}

fn open_actions_with_demo(host: &mut Offscreen) {
    write_sample_action(
        &config_directory().join("actions"),
        "demo",
        "Demo Action",
        true,
    );
    open_actions(host);
    assert!(
        host.run_until(PATIENCE, |h| {
            find_by_key(&h.tree(), "settings-action-row-demo").is_some()
        }),
        "demo action loads into Settings"
    );
}

fn open_edit_demo(host: &mut Offscreen) {
    click(host, "settings-action-edit-demo");
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().settings_dialog.actions.editor.is_some()
        }),
        "Edit action editor opens after async read"
    );
}

fn focused_key(host: &Offscreen) -> Option<String> {
    let tree = host.tree();
    view::all(&tree, &|node| has_state(node, "focused"))
        .into_iter()
        .next()
        .and_then(|node| node["key"].as_str().map(str::to_owned))
}

fn assert_editor_dismissed_to(host: &Offscreen, expected_focus: &str, context: &str) {
    assert!(
        host.app().settings_dialog.actions.editor.is_none(),
        "{context}: editor should close"
    );
    assert!(
        host.app().settings_dialog.is_open(),
        "{context}: Settings should remain open"
    );
    assert_eq!(
        focused_key(host).as_deref(),
        Some(expected_focus),
        "{context}: focus should return to {expected_focus}"
    );
}

#[test]
fn clean_action_editor_dismisses_on_backdrop_click_for_new_and_edit() {
    hosted(
        MODULE,
        "clean_action_editor_dismisses_on_backdrop_click_for_new_and_edit",
        |mut host| {
            open_actions_with_demo(&mut host);

            // Clean New action: switching tabs and dismissing popovers without edits stays clean.
            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, "settings-action-editor-tabs-tab-1");
            click(&mut host, examples::EXAMPLES_BTN_KEY);
            press(&mut host, Key::Escape, Mods::default());
            click(&mut host, "settings-action-editor-tabs-tab-2");
            assert!(
                !host
                    .app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .unwrap()
                    .is_dirty(),
                "tab navigation without edits leaves New action clean"
            );
            click_backdrop_outside_editor(&mut host);
            assert_editor_dismissed_to(&host, NEW_ACTION_KEY, "clean New action backdrop");

            // Clean Edit action also dismisses on backdrop click back to Settings.
            open_edit_demo(&mut host);
            assert!(
                !host
                    .app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .unwrap()
                    .is_dirty(),
                "untouched Edit action starts clean"
            );
            click_backdrop_outside_editor(&mut host);
            assert_editor_dismissed_to(
                &host,
                "settings-action-edit-demo",
                "clean Edit action backdrop",
            );
        },
    );
}

#[test]
fn dirty_or_saving_action_editor_blocks_backdrop_click() {
    hosted(
        MODULE,
        "dirty_or_saving_action_editor_blocks_backdrop_click",
        |mut host| {
            open_actions_with_demo(&mut host);

            // Dirty Name blocks backdrop; Escape still closes only the editor.
            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, EDITOR_NAME_KEY);
            type_text(&mut host, "Draft");
            click_backdrop_outside_editor(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_some());
            press(&mut host, Key::Escape, Mods::default());
            assert_editor_dismissed_to(&host, NEW_ACTION_KEY, "dirty Name Escape");

            // Dirty Command program blocks backdrop.
            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, "settings-action-editor-tabs-tab-1");
            click(&mut host, "settings-action-editor-runtime-2");
            click(&mut host, EDITOR_PROGRAM_KEY);
            type_text(&mut host, "sha256sum");
            click_backdrop_outside_editor(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_some());
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.app().settings_dialog.actions.editor.is_none());

            // Changed icon blocks backdrop; reverting to default Play restores clean backdrop dismiss.
            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, "settings-action-icon-terminal");
            click_backdrop_outside_editor(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_some());
            click(&mut host, "settings-action-icon-play");
            click_backdrop_outside_editor(&mut host);
            assert_editor_dismissed_to(&host, NEW_ACTION_KEY, "reverted icon backdrop");

            // Saving state blocks backdrop even when form fields are unchanged.
            click(&mut host, NEW_ACTION_KEY);
            host.runtime().update(|app, _| {
                app.settings_dialog.actions.editor.as_mut().unwrap().saving = true;
            });
            idle(&mut host);
            click_backdrop_outside_editor(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_some());
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.app().settings_dialog.actions.editor.is_none());

            // Dirty Edit action editor blocks backdrop while keeping Settings open.
            open_edit_demo(&mut host);
            click(&mut host, EDITOR_DESCRIPTION_KEY);
            type_text(&mut host, "Updated");
            click_backdrop_outside_editor(&mut host);
            assert!(host.app().settings_dialog.actions.editor.is_some());
            assert!(host.app().settings_dialog.is_open());
        },
    );
}

fn rect_of(node: &Value) -> Option<[f32; 4]> {
    let b = &node["bounds"];
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    Some([
        b[0].as_f64()? as f32,
        b[1].as_f64()? as f32,
        b[2].as_f64()? as f32,
        b[3].as_f64()? as f32,
    ])
}

fn assert_problem_wraps_inside_card(
    tree: &Value,
    key: &str,
    viewport_w: f32,
    single_line_h: f32,
) -> f32 {
    let row = find_by_key(tree, key).expect("problem row");
    let card = rect_of(row).expect("problem row bounds");
    let labels = view::all(row, &|n| n["role"] == "label");
    assert_eq!(labels.len(), 1, "{key} renders a single problem label");
    let label = rect_of(labels[0]).expect("problem label bounds");
    assert!(
        card[0] + card[2] <= viewport_w + 0.5,
        "{key} card {card:?} exceeds viewport width {viewport_w}"
    );
    assert!(
        label[0] >= card[0] - 0.5 && label[0] + label[2] <= card[0] + card[2] + 0.5,
        "{key} label {label:?} overflows card {card:?} at width {viewport_w}"
    );
    assert!(
        label[3] > single_line_h + 4.0,
        "{key} label height {} did not wrap past single-line height {single_line_h} at width {viewport_w}",
        label[3]
    );
    label[3]
}

fn assert_action_summary_wraps_inside_row(
    tree: &Value,
    id: &str,
    viewport_w: f32,
    single_line_h: f32,
) -> f32 {
    let row = find_by_key(tree, &format!("settings-action-row-{id}")).expect("action row");
    let card = rect_of(row).expect("action row bounds");
    let switch = node_bounds(tree, &format!("settings-action-enabled-{id}")).expect("switch");
    assert!(
        card[0] + card[2] <= viewport_w + 0.5,
        "action card {card:?} exceeds viewport width {viewport_w}"
    );
    let labels = view::all(row, &|n| n["role"] == "label");
    assert_eq!(labels.len(), 2, "action row renders title and summary");
    for label_node in &labels {
        let label = rect_of(label_node).expect("action label bounds");
        assert!(
            label[0] >= card[0] - 0.5 && label[0] + label[2] <= switch[0] + 0.5,
            "action label {label:?} overflows switch {switch:?} / card {card:?} at width {viewport_w}"
        );
    }
    let summary_h = rect_of(labels[1]).expect("summary bounds")[3];
    assert!(
        summary_h > single_line_h + 4.0,
        "action summary height {summary_h} did not wrap past {single_line_h} at width {viewport_w}"
    );
    summary_h
}

#[test]
fn problem_and_action_rows_wrap_long_messages_and_tokens_inside_card_bounds() {
    hosted(
        MODULE,
        "problem_and_action_rows_wrap_long_messages_and_tokens_inside_card_bounds",
        |mut host| {
            let actions_dir = config_directory().join("actions");

            let write_raw = |dir: &str, contents: &str| {
                let path = actions_dir.join(dir);
                fs::create_dir_all(&path).expect("action dir");
                fs::write(path.join("action.toml"), contents).expect("action manifest");
            };

            // Short baseline problem and action rows (1 line each at 1200x760).
            write_raw(
                "short-err",
                "schema_version = 99\nid = \"short-err\"\nname = \"Short\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"echo\"\n",
            );
            write_sample_action(&actions_dir, "short-ok", "Short Action", true);

            // Long multi-word TOML parse error reproducing QA2-INT-DSK-04.
            write_raw(
                "missing-tool",
                "schema_version = 1\nid = \"missing-tool\"\nname = \"Missing Tool\"\nkinds = [\"file\"]\n[run]\nruntime = \"command\"\nprogram = \"echo\"\n",
            );

            // Long unbroken token in both directory name and TOML unknown field.
            let unbroken_slug = format!("unbroken{}", "a".repeat(120));
            write_raw(
                &unbroken_slug,
                &format!(
                    "schema_version = 1\nid = \"unbroken\"\nname = \"Unbroken\"\n{} = 1\n[run]\nruntime = \"command\"\nprogram = \"echo\"\n",
                    "b".repeat(120)
                ),
            );

            // Valid action whose unavailable executable name is a long unbroken token.
            let long_bin = format!("missingtool{}", "x".repeat(140));
            write_raw(
                "unavail-path",
                &format!(
                    "schema_version = 1\nid = \"unavail-path\"\nname = \"Unavailable Path Action\"\nenabled = true\nmenu = \"submenu\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"{long_bin}\"\n"
                ),
            );

            open_actions(&mut host);
            let unbroken_key = format!("settings-action-problem-{unbroken_slug}");
            assert!(
                host.run_until(PATIENCE, |h| {
                    let tree = h.tree();
                    find_by_key(&tree, "settings-action-problem-short-err").is_some()
                        && find_by_key(&tree, "settings-action-problem-missing-tool").is_some()
                        && find_by_key(&tree, &unbroken_key).is_some()
                        && find_by_key(&tree, "settings-action-row-short-ok").is_some()
                        && find_by_key(&tree, "settings-action-row-unavail-path").is_some()
                }),
                "all action and problem rows load"
            );

            let mut unbroken_heights = Vec::new();
            let mut summary_heights = Vec::new();
            for (width, height) in [(1200.0, 760.0), (500.0, 680.0)] {
                resize_window(&mut host, (width, height));
                let tree = host.tree();
                let short_problem_h = rect_of(
                    view::all(
                        find_by_key(&tree, "settings-action-problem-short-err").expect("short"),
                        &|n| n["role"] == "label",
                    )[0],
                )
                .expect("short problem bounds")[3];
                let short_summary_h = rect_of(
                    view::all(
                        find_by_key(&tree, "settings-action-row-short-ok").expect("short ok"),
                        &|n| n["role"] == "label",
                    )[1],
                )
                .expect("short summary bounds")[3];

                assert_problem_wraps_inside_card(
                    &tree,
                    "settings-action-problem-missing-tool",
                    width,
                    short_problem_h,
                );
                unbroken_heights.push(assert_problem_wraps_inside_card(
                    &tree,
                    &unbroken_key,
                    width,
                    short_problem_h,
                ));
                summary_heights.push(assert_action_summary_wraps_inside_row(
                    &tree,
                    "unavail-path",
                    width,
                    short_summary_h,
                ));
            }
            assert!(
                unbroken_heights[1] > unbroken_heights[0] + 4.0,
                "narrowing viewport wraps unbroken problem token onto additional lines: {unbroken_heights:?}"
            );
            assert!(
                summary_heights[1] > summary_heights[0] + 4.0,
                "narrowing viewport wraps unbroken summary token onto additional lines: {summary_heights:?}"
            );
        },
    );
}

#[test]
fn action_editor_tab_strip_arrows_segmented_arrows_and_down_to_open_popovers() {
    hosted(
        MODULE,
        "action_editor_tab_strip_arrows_segmented_arrows_and_down_to_open_popovers",
        |mut host| {
            open_actions(&mut host);
            click(&mut host, NEW_ACTION_KEY);

            // Shift+Tab from Name moves to the active General tab; Left/Right/Home/End switch tabs.
            assert!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .name
                    .focused,
                "editor opens focused on Name"
            );
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            press(&mut host, Key::Tab, shift);
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-action-editor-tabs-tab-0"),
                "Shift+Tab reaches the active tab in the tab strip"
            );

            let mut seen = Vec::new();
            for key in [
                Key::Right,
                Key::Right,
                Key::Right,
                Key::Left,
                Key::End,
                Key::Home,
            ] {
                press(&mut host, key, Mods::default());
                let selected = host
                    .app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .tabs
                    .selected();
                seen.push((
                    host.runtime().presented_focus_key().map(str::to_owned),
                    selected,
                ));
            }
            let want = [1, 2, 0, 2, 2, 0]
                .map(|i| (Some(format!("settings-action-editor-tabs-tab-{i}")), i));
            assert_eq!(
                seen, want,
                "Left/Right/Home/End rove and switch Custom Action Editor tabs"
            );

            // Tab from the tab strip enters the active tab panel; Shift+Tab returns to the tab.
            press(&mut host, Key::Tab, Mods::default());
            assert!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .name
                    .focused,
                "Tab moves from the tab strip into the active panel's controls"
            );
            press(&mut host, Key::Tab, shift);
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-action-editor-tabs-tab-0"),
                "Shift+Tab returns from the panel to the active tab"
            );

            // Unmodified Down on More icons opens its popover; Ctrl+Down does not.
            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            host.runtime()
                .update(|_, tx| tx.focus(icon_chooser::MORE_ICONS_BTN_KEY, true));
            idle(&mut host);
            press(&mut host, Key::Down, ctrl);
            assert!(
                !host
                    .app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .more_icons_open,
                "Ctrl+Down must not open More icons popover"
            );
            press(&mut host, Key::Down, Mods::default());
            assert!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .more_icons_open,
                "unmodified Down opens focused More icons popover"
            );
            press(&mut host, Key::Escape, Mods::default());

            // Switch to Script tab via Right arrow on the tab strip.
            host.runtime()
                .update(|_, tx| tx.focus("settings-action-editor-tabs-tab-0", true));
            idle(&mut host);
            press(&mut host, Key::Right, Mods::default());
            assert_eq!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .tabs
                    .selected(),
                SCRIPT_TAB
            );

            // Left/Right move across Runtime segmented buttons.
            host.runtime()
                .update(|_, tx| tx.focus("settings-action-editor-runtime-0", true));
            idle(&mut host);
            press(&mut host, Key::Right, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-action-editor-runtime-1")
            );
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(
                host.runtime().presented_focus_key(),
                Some("settings-action-editor-runtime-0")
            );

            // Unmodified Down on Library opens the template popover and focuses search.
            host.runtime()
                .update(|_, tx| tx.focus(examples::EXAMPLES_BTN_KEY, true));
            idle(&mut host);
            press(&mut host, Key::Down, ctrl);
            assert!(
                !host
                    .app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .examples_open,
                "Ctrl+Down must not open Script library popover"
            );
            press(&mut host, Key::Down, Mods::default());
            assert!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .examples_open,
                "unmodified Down opens focused Library popover"
            );
            assert!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .examples_query
                    .focused,
                "opening Library popover via Down focuses search field"
            );
            // Down inside the open Library search field moves to the first template instead of closing.
            press(&mut host, Key::Down, Mods::default());
            assert!(
                host.app()
                    .settings_dialog
                    .actions
                    .editor
                    .as_ref()
                    .expect("editor open")
                    .examples_open
            );
            assert!(
                host.runtime()
                    .presented_focus_key()
                    .is_some_and(|key| key.starts_with("settings-action-library-item-")),
                "Down inside Library search moves focus to first template, got {:?}",
                host.runtime().presented_focus_key()
            );
        },
    );
}

fn assert_readiness_indicator_has_no_tooltip(
    host: &mut Offscreen,
    status: readiness::ReadinessStatus,
    expected_label: &str,
    expected_detail: &str,
) {
    host.runtime().update(|app, _| {
        app.settings_dialog
            .actions
            .editor
            .as_mut()
            .expect("editor open")
            .readiness
            .status = status;
    });
    idle(host);

    let indicator = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some("settings-action-readiness"))
        .expect("readiness indicator mounted");
    let [x, y, w, h] = indicator.visible;
    assert!(w > 0.0 && h > 0.0, "readiness indicator is visible");

    let rt = host.runtime();
    rt.pointer_move(0.0, 0.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    let delay = rt.help_delay;
    rt.frame(delay + 0.1);
    assert_eq!(
        rt.help_tooltip(),
        None,
        "hovering the labelled readiness indicator must not open a tooltip"
    );
    assert_eq!(
        element_help(host, "settings-action-readiness"),
        None,
        "labelled readiness indicator must not attach a tooltip"
    );

    let tree = host.tree();
    let label_node = find_by_role_and_name(&tree, "label", expected_label)
        .expect("readiness label node in accessibility tree");
    assert_eq!(
        view::text(label_node, "description"),
        expected_detail,
        "readiness indicator retains accessible description"
    );
}

#[test]
fn readiness_indicator_exposes_a11y_description_without_hover_tooltip() {
    hosted(
        MODULE,
        "readiness_indicator_exposes_a11y_description_without_hover_tooltip",
        |mut host| {
            open_actions(&mut host);
            click(&mut host, NEW_ACTION_KEY);
            click(&mut host, "settings-action-editor-tabs-tab-1");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .settings_dialog
                        .actions
                        .editor
                        .as_ref()
                        .is_some_and(|editor| {
                            !matches!(
                                editor.readiness.status,
                                readiness::ReadinessStatus::Checking
                            )
                        })
                }),
                "initial readiness lookup settles"
            );

            assert_readiness_indicator_has_no_tooltip(
                &mut host,
                readiness::ReadinessStatus::Available {
                    text: "Python available".to_owned(),
                    detail: "Executable: /usr/bin/python3".to_owned(),
                },
                "Python available",
                "Executable: /usr/bin/python3",
            );
            assert_readiness_indicator_has_no_tooltip(
                &mut host,
                readiness::ReadinessStatus::Unavailable {
                    text: "Python not found — cannot run".to_owned(),
                    detail: "Executable not found: python3.".to_owned(),
                },
                "Python not found — cannot run",
                "Executable not found: python3.",
            );
        },
    );
}
