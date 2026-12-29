// SPDX-License-Identifier: MIT

use std::{fs, path::PathBuf, rc::Rc};

use rune::{Key, Mods, Tx};
use serde_json::Value;
use strata_core::{
    i18n::tr,
    model::{
        ActionDefinition, ActionRuntime, ErrorPolicy, ExecutionMode, InputKind, JobsPanel,
        MenuPlacement, WorkingDirectory,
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
        BEHAVIOR_TAB, EDITOR_ARGUMENTS_KEY, EDITOR_NAME_KEY, EDITOR_SUBMENU_KEY, EditorDraft,
        EditorMode, EditorSession, GENERAL_TAB, SCRIPT_TAB, draft_definition,
    },
    examples, icon_chooser,
    view::{IMPORT_ACTION_KEY, NEW_ACTION_KEY},
};
use crate::{
    App, custom_actions, error_dialog,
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

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}
fn upd(h: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx)) {
    h.runtime().update(f);
    idle(h);
}
fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}
fn esc(h: &mut Offscreen) {
    press(h, Key::Escape, Mods::default());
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
fn acts(h: &Offscreen) -> &super::ActionsState {
    &h.app().settings_dialog.actions
}
fn ed(h: &Offscreen) -> &EditorSession {
    acts(h).editor.as_ref().expect("editor open")
}
fn ed_mut(h: &mut Offscreen, f: impl FnOnce(&mut EditorSession) + 'static) {
    upd(h, move |a, _| {
        f(a.settings_dialog.actions.editor.as_mut().unwrap())
    });
}
fn write_action(root: &std::path::Path, id: &str, name: &str, enabled: bool) {
    let dir = root.join(id);
    fs::create_dir_all(&dir).unwrap();
    let toml = format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\nenabled = {enabled}\nmenu = \"submenu\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", \"true\"]\n"
    );
    fs::write(dir.join("action.toml"), toml).unwrap();
}
fn click_backdrop(h: &mut Offscreen) {
    let k = format!("settings-action-editor-{}-dialog", ed(h).generation);
    let panel = node_bounds(&h.tree(), &k).unwrap();
    assert!(5.0 < panel[0] || 5.0 < panel[1]);
    click_at(h, 5.0, 5.0);
}
fn confirm_delete(h: &mut Offscreen, id: &str) {
    click(h, &format!("settings-action-delete-{id}"));
    let dg = acts(h).delete_confirm.as_ref().unwrap().generation;
    click(h, &format!("settings-action-delete-confirm-{dg}-primary"));
}

#[test]
fn observer_search_a11y_crud_and_examples_library_workflow() {
    hosted(
        MODULE,
        "observer_search_a11y_crud_and_examples_library_workflow",
        run_observer_and_crud,
    );
}
fn run_observer_and_crud(mut host: Offscreen) {
    let dir = config_directory().join("actions");
    open_actions(&mut host);
    assert!(acts(&host).is_observing() && has(&host, "settings-actions-empty"));

    write_action(&dir, "alpha-task", "Alpha Task", true);
    write_action(&dir, "beta-task", "Beta Task", false);
    fs::create_dir_all(dir.join("broken")).unwrap();
    fs::write(dir.join("broken/action.toml"), "not valid = [").unwrap();
    host.runtime().update(|a, _| {
        glib::MainContext::default().spawn_local(custom_actions::shared_registry(a).reload());
    });
    wait(&mut host, |h| {
        has(h, "settings-action-row-alpha-task") && has(h, "settings-action-problem-broken")
    });

    let tree = host.tree();
    let name_of = |k| view::text(find(&tree, k).unwrap(), "name");
    assert_eq!(
        name_of("settings-action-enabled-alpha-task"),
        rust_i18n::t!("Enable %{name}", name = "Alpha Task")
    );
    assert_eq!(
        name_of("settings-action-delete-alpha-task"),
        rust_i18n::t!("Delete %{name}", name = "Alpha Task")
    );
    assert_eq!(
        element_help(&host, "settings-action-delete-alpha-task").as_deref(),
        Some(tr("Delete").as_str())
    );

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
    click(&mut host, "settings-search-field");
    type_text(&mut host, "Alpha Task");
    assert!(
        host.app().settings_dialog.page == PageId::Actions
            && has(&host, "settings-action-row-alpha-task")
            && !has(&host, "settings-action-row-beta-task")
    );
    press(&mut host, Key::Enter, Mods::default());
    assert_eq!(
        host.app().settings_dialog.search.highlighted(),
        Some(super::action_target_id("alpha-task").as_str())
    );

    confirm_delete(&mut host, "alpha-task");
    wait(&mut host, |h| h.app().settings_dialog.search.no_results());
    click(&mut host, "settings-search-clear");
    click(&mut host, "settings-nav-actions");

    click(&mut host, NEW_ACTION_KEY);
    let g = ed(&host).generation;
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
    ed_mut(&mut host, |e| e.examples_query.replace_text("webp"));
    click(
        &mut host,
        "settings-action-library-item-convert-images-to-webp",
    );
    assert!(
        ed(&host).name.text == tr("Convert images to WebP")
            && ed(&host).mode_choice == ExecutionMode::PerItem
    );

    ed_mut(&mut host, |e| e.python_editor.set_text("print('custom')\n"));
    click(&mut host, examples::EXAMPLES_BTN_KEY);
    click(
        &mut host,
        "settings-action-library-item-convert-images-to-webp",
    );
    click(&mut host, "settings-action-library-replace");
    assert_ne!(ed(&host).python_editor.text(), "print('custom')\n");
    ed_mut(&mut host, |e| e.python_editor.edit.undo());
    assert_eq!(ed(&host).python_editor.text(), "print('custom')\n");
    esc(&mut host);

    click(&mut host, NEW_ACTION_KEY);
    let g = ed(&host).generation;
    ed_mut(&mut host, |e| {
        e.name.replace_text("Convert Images");
        e.description.replace_text("Converts images");
        e.submenu.replace_text(" Image tools ");
    });
    click(&mut host, icon_chooser::MORE_ICONS_BTN_KEY);
    click(&mut host, "settings-action-icon-printer");
    let hdr = format!("settings-action-editor-{g}");
    custom_actions::tests::assert_dialog_header_icon(
        &mut host,
        &hdr,
        "strata-printer",
        "strata-play",
    );
    click(&mut host, "settings-action-editor-tabs-tab-2");
    click(&mut host, "settings-action-editor-jobs-1");
    click(&mut host, &format!("settings-action-editor-{g}-primary"));
    wait(&mut host, |h| {
        acts(h).editor.is_none() && has(h, "settings-action-row-convert-images")
    });

    click(&mut host, "settings-action-edit-convert-images");
    wait(&mut host, |h| acts(h).editor.is_some());
    assert!(disabled(&host, "settings-action-editor-id"));
    assert_eq!(ed(&host).jobs_panel, JobsPanel::OnError);
    let eg = ed(&host).generation;
    click(&mut host, "settings-action-editor-tabs-tab-2");
    click(&mut host, "settings-action-editor-jobs-2");
    assert!(ed(&host).blocks_backdrop());
    ed_mut(&mut host, |e| e.description.replace_text("Updated desc"));
    click(&mut host, &format!("settings-action-editor-{eg}-primary"));
    wait(&mut host, |h| acts(h).editor.is_none());
    let saved = fs::read_to_string(dir.join("convert-images/action.toml")).expect("saved action");
    let action = ActionDefinition::parse(&saved).expect("valid action manifest");
    assert_eq!(action.description.as_deref(), Some("Updated desc"));
    assert_eq!(action.submenu.as_deref(), Some("Image tools"));
    assert_eq!(action.run.jobs_panel, JobsPanel::Never);

    confirm_delete(&mut host, "convert-images");
    wait(&mut host, |h| !has(h, "settings-action-row-convert-images"));
    esc(&mut host);
    assert!(!host.app().settings_dialog.is_open() && !acts(&host).is_observing());
}

#[test]
fn import_export_editor_validation_and_backdrop_aliases() {
    hosted(
        MODULE,
        "import_export_editor_validation_and_backdrop_aliases",
        run_import_validation_and_aliases,
    );
}
fn run_import_validation_and_aliases(mut host: Offscreen) {
    let later = acts(&host).later.downgrade();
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
    let draft = EditorDraft {
        mode: EditorMode::Create,
        generation: 1,
        action: &h,
        script: None,
    };
    let mut form = EditorSession::new(draft, &hl, later.clone());
    assert_eq!(form.read().unwrap_err().tab, GENERAL_TAB);
    form.name.replace_text("Convert to WebP");
    form.max_items.replace_text("lots");
    assert_eq!(form.read().unwrap_err().tab, BEHAVIOR_TAB);
    form.max_items.replace_text("");
    form.submenu.replace_text("x".repeat(200));
    assert_eq!(form.read().unwrap_err().field_key, EDITOR_SUBMENU_KEY);
    form.placement = MenuPlacement::Top;
    assert_eq!(form.read().unwrap().0.submenu, None, "its field is hidden");
    form.placement = MenuPlacement::Submenu;
    form.submenu.replace_text("");
    form.entrypoint.replace_text("../escape.py");
    assert_eq!(form.read().unwrap_err().tab, SCRIPT_TAB);
    form.entrypoint.replace_text("main.py");
    form.extensions.replace_text(" .PNG , jpg ,, ");
    form.selected_icon = Some("not-bundled".into());
    let (def, script) = form.read().unwrap();
    assert_eq!((def.id.as_str(), def.icon), ("convert-to-webp", None));
    assert_eq!(
        (def.when.extensions, script.unwrap().file_name.as_str()),
        (vec!["png".into(), "jpg".into()], "main.py")
    );

    form.python_editor.set_text("print('py')\n");
    form.set_runtime(ActionRuntime::Command, later.clone());
    assert_eq!(form.read().unwrap_err().tab, SCRIPT_TAB);
    form.program.replace_text("sha256sum");
    form.arguments.replace_text("{path}");
    assert_eq!(form.read().unwrap_err().tab, SCRIPT_TAB);
    form.arguments.replace_text("{paths}");
    assert_eq!(form.read().unwrap().0.run.args, ["{paths}"]);
    form.set_runtime(ActionRuntime::Python, later.clone());
    assert_eq!(form.python_editor.text(), "print('py')\n");

    let mut p = draft_definition(ActionRuntime::Command, ExecutionMode::PerItem);
    (p.id, p.name, p.run.program) = ("multi".into(), "Multi".into(), Some("printf".into()));
    (p.run.args, p.when.min_items, p.when.mime_types) = (
        vec!["a\nb".into(), "{path}".into()],
        2,
        vec!["image/*".into()],
    );
    (p.run.working_directory, p.menu, p.run.on_error) = (
        WorkingDirectory::Home,
        MenuPlacement::Top,
        ErrorPolicy::Stop,
    );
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
    assert_eq!(
        (out.run.args, out.when.min_items, out.when.mime_types),
        (p.run.args, 2, vec!["image/*".into()])
    );
    assert!(
        out.when.kinds == [InputKind::File, InputKind::Folder]
            && out.run.working_directory == WorkingDirectory::Home
            && out.menu == MenuPlacement::Top
            && out.run.on_error == ErrorPolicy::Stop
    );

    open_actions(&mut host);
    click(&mut host, NEW_ACTION_KEY);
    click_backdrop(&mut host);
    assert!(acts(&host).editor.is_none());
    click(&mut host, NEW_ACTION_KEY);
    click(&mut host, EDITOR_NAME_KEY);
    type_text(&mut host, "Draft");
    click_backdrop(&mut host);
    assert!(acts(&host).editor.is_some());

    click(&mut host, "settings-action-editor-tabs-tab-1");
    click(&mut host, "settings-action-editor-runtime-2");
    upd(&mut host, |a, tx| {
        crate::shell::saved(a).change(|s| {
            let binds = [
                (
                    ESCAPE,
                    vec![
                        Binding::plain(DesktopKey::Escape),
                        Binding::ctrl(DesktopKey::bracketleft),
                    ],
                ),
                (
                    ENTER,
                    vec![
                        Binding::plain(DesktopKey::Return),
                        Binding::ctrl(DesktopKey::m),
                        Binding::plain(DesktopKey::o),
                    ],
                ),
                (
                    LEFT,
                    vec![
                        Binding::plain(DesktopKey::Left),
                        Binding::plain(DesktopKey::h),
                        Binding::ctrl(DesktopKey::b),
                    ],
                ),
            ];
            for (cmd, bs) in binds {
                s.keymap.set_bindings(Map::Default, cmd, bs);
            }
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
    assert!(acts(&host).editor.is_none() && host.app().settings_dialog.is_open());

    let dir = config_directory().join("actions");
    let src_root = tempfile::tempdir().unwrap();
    write_action(src_root.path(), "shared-tool", "Shared Tool", true);
    let set_picker = |h: &mut Offscreen, p: PathBuf| {
        h.app_mut().settings_dialog.actions.folder_picker =
            Some(Rc::new(move |_| Ok(Some(p.clone()))));
    };
    let dismiss_notice = |h: &mut Offscreen| {
        wait(h, |h| acts(h).notice.is_some());
        let ng = acts(h).notice.as_ref().unwrap().generation;
        click(h, &format!("settings-action-notice-{ng}-primary"));
    };

    set_picker(&mut host, src_root.path().join("shared-tool"));
    click(&mut host, IMPORT_ACTION_KEY);
    dismiss_notice(&mut host);
    assert!(!has_state(
        find(&host.tree(), "settings-action-enabled-shared-tool").unwrap(),
        "checked"
    ));

    let exp = tempfile::tempdir().unwrap();
    set_picker(&mut host, exp.path().to_path_buf());
    click(&mut host, "settings-action-export-shared-tool");
    dismiss_notice(&mut host);
    assert!(exp.path().join("shared-tool/action.toml").exists());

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
    esc(&mut host);

    write_action(src_root.path(), "bg-import", "BG Import", true);
    let bg_src = src_root.path().join("bg-import");
    host.runtime().update(move |a, tx| {
        a.settings_dialog.actions.folder_picker = Some(Rc::new(move |_| Ok(Some(bg_src.clone()))));
        super::start_edit(a, "shared-tool".into());
        super::start_import(a, tx);
        crate::settings_dialog::close_settings(a);
    });
    wait(&mut host, |_| dir.join("bg-import/action.toml").exists());
    idle(&mut host);
    assert!(acts(&host).editor.is_none() && acts(&host).notice.is_none());
}
