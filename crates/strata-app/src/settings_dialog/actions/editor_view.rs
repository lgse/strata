// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{
    Color, Cursor, El, KeyEvent, LiveRegion, ScrollSpec, TextEdit, TextStyle, Tx, col, row, text,
    text_input,
};
use strata_components::{
    code_view::editor::CodeEditor,
    controls::{
        form_check::FormCheck,
        switch::Switch,
        tabbed_form::{FormLabels, FormPage, Mounting, TabbedForm},
    },
    dialog::{
        Chrome, StrataDialog,
        form::{self, EntryState},
        newline_on_enter,
    },
};
use strata_core::{
    i18n::tr,
    model::{
        ActionRuntime, ErrorPolicy, ExecutionMode, JobsPanel, MenuPlacement, WorkingDirectory,
    },
};
use strata_kit::look::Look;

use super::{
    close_editor, confirm_editor,
    editor::{
        BEHAVIOR_TAB, EDITOR_ARGUMENTS_KEY, EDITOR_DESCRIPTION_KEY, EDITOR_ENTRYPOINT_KEY,
        EDITOR_EXTENSIONS_KEY, EDITOR_FILES_KEY, EDITOR_ID_KEY, EDITOR_MAX_ITEMS_KEY,
        EDITOR_NAME_KEY, EDITOR_PROGRAM_KEY, EDITOR_SUBMENU_KEY, EditorMode, EditorSession,
        GENERAL_TAB, SCRIPT_TAB, default_entrypoint,
    },
    examples, icon_chooser, readiness,
};
use crate::{
    App, buttons,
    custom_actions::action_icon,
    settings_dialog::controls::{
        SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET, bounded_scroll_with_bar, settings_bar_look,
    },
};

/// `min-width: 760px` inside the dialog's 1 px border.
const EDITOR_DIALOG_WIDTH: f32 = 762.0;
/// The notebook's `height_request`, its tab strip included.
const EDITOR_BODY_HEIGHT: f32 = 520.0;
/// A tab's 36 px and the strip's rule.
const TAB_STRIP_HEIGHT: f32 = 37.0;
/// `.settings-action-page`'s padding and spacing.
const PAGE_PAD: f32 = 22.0;
const PAGE_GAP: f32 = 22.0;
const FIELD_GAP: f32 = 8.0;
const ROW_GAP: f32 = 18.0;
/// The Id entry's `width_chars(28)`.
const ID_WIDTH: f32 = 244.0;
const HINT_EM: f32 = 0.88;
/// The Extensions and Maximum items entries' `width_chars(18)`.
const CONDITION_ENTRY_WIDTH: f32 = 170.0;
/// The script and arguments views' `min_content_height`.
const SCRIPT_MIN_H: f32 = 240.0;
const ARGUMENTS_MIN_H: f32 = 160.0;
/// `.settings-action-script`, and its text view's margins.
const SCRIPT_TINT: f32 = 0.3;
const SCRIPT_BORDER_ALPHA: f32 = 0.4;
const SCRIPT_RADIUS: f32 = 6.0;
const SCRIPT_MARGIN_X: f32 = 12.0;
const SCRIPT_MARGIN_Y: f32 = 10.0;
const ERROR_EM: f32 = 0.82;
/// `.segmented-control` and its options: 26 px tall inside 2 px of padding.
const TROUGH_PAD: f32 = 2.0;
const TROUGH_RADIUS: f32 = 6.0;
const SEGMENT_HEIGHT: f32 = 30.0;
const SEGMENT_PAD_X: f32 = 10.0;
const SEGMENT_RADIUS: f32 = 4.0;
const ERROR_MAX_CHARS: usize = 44;
/// `.settings-action-option`'s content height and vertical padding.
const OPTION_MIN_H: f32 = 36.0;
const OPTION_PAD_Y: f32 = 8.0;
const OPTION_DISABLED_OPACITY: f32 = 0.4;

type PickHandler = Rc<dyn Fn(&mut App, &mut Tx)>;
type SegmentOption = (String, bool, PickHandler);

pub(super) fn tabbed_form() -> TabbedForm<App> {
    TabbedForm::new(
        "settings-action-editor-tabs",
        |app: &App| {
            &app.settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor open")
                .tabs
        },
        |app: &mut App| {
            &mut app
                .settings_dialog
                .actions
                .editor
                .as_mut()
                .expect("editor open")
                .tabs
        },
    )
    .mounting(Mounting::Rebuilt)
    .on_select(|app: &mut App, _, _| {
        if let Some(editor) = app.settings_dialog.actions.editor.as_ref() {
            editor.release_bars();
        }
    })
}

pub(super) fn build_dialog(app: &App, layer: &mut Vec<El>) {
    let Some(session) = app.settings_dialog.actions.editor.as_ref() else {
        return;
    };
    let look = &app.look;
    let (title_key, confirm_key) = match session.mode {
        EditorMode::Create => ("New action", "Create action"),
        EditorMode::Edit => ("Edit action", "Save changes"),
    };
    let title = tr(title_key);
    let pages = [
        FormPage::new("general", tr("General")).errors(session.error_tab == Some(GENERAL_TAB)),
        FormPage::new("script", tr("Script")).errors(session.error_tab == Some(SCRIPT_TAB)),
        FormPage::new("behavior", tr("Behavior")).errors(session.error_tab == Some(BEHAVIOR_TAB)),
    ];
    let form = tabbed_form().labels(FormLabels {
        tabs: title.clone(),
        has_errors: session.error.clone().unwrap_or_default(),
    });
    let body = col()
        .w_full()
        .min_h(EDITOR_BODY_HEIGHT)
        .on_key(|app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            tabbed_form().window_key(app, 3, ev, tx)
        })
        .child(form.build(app, look, &pages, build_tab));
    let mut dialog = StrataDialog::new(
        format!("settings-action-editor-{}", session.generation),
        title,
        close_editor,
    )
    .open(true)
    .stacked(true)
    .blocking(session.blocks_backdrop())
    .chrome(Chrome::ACTION_EDITOR)
    .flush_body(true)
    .width(EDITOR_DIALOG_WIDTH)
    .icon(action_icon(session.selected_icon.as_deref()))
    .subtitle(tr(
        "Saved as action.toml under ~/.config/strata/actions/<id>",
    ))
    .child(body)
    .secondary(tr("Cancel"), close_editor)
    .primary_enabled(!session.saving)
    .primary_tx(tr(confirm_key), confirm_editor)
    .close_label(tr("Close dialog"));
    if let Some(error) = &session.error {
        let (banner, width) = error_banner(look, error);
        dialog = dialog.footer_start(banner, width);
    }
    dialog.build(look, layer);

    icon_chooser::build_popover(look, session, layer);
    examples::build_popover(look, session, layer);
}

fn build_tab(app: &App, index: usize) -> El {
    let look = &app.look;
    let session = app
        .settings_dialog
        .actions
        .editor
        .as_ref()
        .expect("editor open");
    let content = match index {
        GENERAL_TAB => general_tab(look, session),
        SCRIPT_TAB => script_tab(app, look, session),
        _ => behavior_tab(look, session),
    };
    let scroll_key = format!("settings-action-editor-tab-{index}-scroll");
    let bar_key = format!("settings-action-editor-tab-{index}-scrollbar");
    let bar = &session.editor_bars[index.min(session.editor_bars.len() - 1)];
    let inner = col()
        .w_full()
        .min_w(0.0)
        .min_h(EDITOR_BODY_HEIGHT - TAB_STRIP_HEIGHT)
        .padding(PAGE_PAD)
        .child(content.grow(1.0));
    let viewport = col()
        .key(scroll_key.clone())
        .w_full()
        .max_h(EDITOR_BODY_HEIGHT - TAB_STRIP_HEIGHT)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(bar.watch())
        .child(inner);
    bounded_scroll_with_bar(
        viewport,
        bar,
        (&bar_key, &scroll_key),
        settings_bar_look(look, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET),
    )
}

fn general_tab(look: &Look, session: &EditorSession) -> El {
    let description_input = single_line_input(
        look,
        InputSpec {
            key: EDITOR_DESCRIPTION_KEY,
            label: tr("Description"),
            placeholder: tr("Describes this action to assistive technology"),
            description: tr("Optional accessible description"),
            disabled: false,
            width: None,
            edit: &session.description,
            on_edit: |app| &mut editor_mut(app).description,
        },
    );
    let icon_field = field_block(
        look,
        "Icon",
        "Bundled Lucide icon",
        icon_chooser::build_row(look, session),
    );
    let enabled_switch = Switch::new(session.enabled)
        .label(tr("Enabled"))
        .description(tr("Show this action in menus"))
        .on_toggle(|app: &mut App| {
            let editor = editor_mut(app);
            editor.enabled = !editor.enabled;
        })
        .build(look)
        .key("settings-action-editor-enabled");
    let enabled_row = col()
        .w_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], option_divider(look))
        .border_layout()
        .child(option_row(
            look,
            OptionRow {
                title: "Enabled",
                description: "Show this action in menus",
                control: enabled_switch,
                disabled: false,
            },
        ));
    col()
        .w_full()
        .gap(PAGE_GAP)
        .child(identity_row(look, session))
        .child(field_block(
            look,
            "Description",
            "Optional accessible description",
            description_input,
        ))
        .child(icon_field)
        .child(enabled_row)
}

fn identity_row(look: &Look, session: &EditorSession) -> El {
    let name_input = single_line_input(
        look,
        InputSpec {
            key: EDITOR_NAME_KEY,
            label: tr("Name"),
            placeholder: tr("Batch rename"),
            description: tr("Shown in the context menu"),
            disabled: false,
            width: None,
            edit: &session.name,
            on_edit: |app| &mut editor_mut(app).name,
        },
    );
    let id_desc = tr(if session.mode == EditorMode::Create {
        "Folder name: lowercase letters, digits, and dashes. Leave blank to use the name."
    } else {
        "The action id cannot change; duplicate it to create a variant."
    });
    let id_input = single_line_input(
        look,
        InputSpec {
            key: EDITOR_ID_KEY,
            label: tr("Id"),
            placeholder: session.id_placeholder(),
            description: id_desc,
            disabled: session.mode == EditorMode::Edit,
            width: None,
            edit: &session.id,
            on_edit: |app| &mut editor_mut(app).id,
        },
    );
    row()
        .w_full()
        .gap(ROW_GAP)
        .child(field_block(look, "Name", "Shown in the context menu", name_input).grow(1.0))
        .child(field_block(look, "Id", "Folder name", id_input).w(ID_WIDTH))
}

fn script_tab(app: &App, look: &Look, session: &EditorSession) -> El {
    let runtime_bar = segmented_choice(
        look,
        SegmentSpec {
            key_prefix: "settings-action-editor-runtime",
            group_label: Some(tr("Runtime")),
            disabled: false,
            tall: true,
            width: None,
            choices: vec![
                (
                    tr("Python"),
                    session.runtime == ActionRuntime::Python,
                    Rc::new(|app, _| set_runtime(app, ActionRuntime::Python)),
                ),
                (
                    tr("Bash"),
                    session.runtime == ActionRuntime::Bash,
                    Rc::new(|app, _| set_runtime(app, ActionRuntime::Bash)),
                ),
                (
                    tr("Command"),
                    session.runtime == ActionRuntime::Command,
                    Rc::new(|app, _| set_runtime(app, ActionRuntime::Command)),
                ),
            ],
        },
    );
    let is_script = session.runtime != ActionRuntime::Command;
    let runtime_field = field_block(look, "Runtime", "How it starts", runtime_bar).w_fit();
    let secondary_field = launch_target_field(look, session, is_script)
        .grow(1.0)
        .min_w(260.0);
    let top_row = row()
        .w_full()
        .flex_wrap()
        .gap(ROW_GAP)
        .child(runtime_field)
        .child(secondary_field);
    let body_section = if is_script {
        script_editor_section(app, look, session)
    } else {
        arguments_section(look, session)
    };
    col()
        .w_full()
        .gap(PAGE_GAP)
        .child(top_row)
        .child(body_section.grow(1.0))
}

fn launch_target_field(look: &Look, session: &EditorSession, is_script: bool) -> El {
    if is_script {
        let entry = single_line_input(
            look,
            InputSpec {
                key: EDITOR_ENTRYPOINT_KEY,
                label: tr("Script file"),
                placeholder: default_entrypoint(session.runtime).to_owned(),
                description: tr("Saved beside action.toml"),
                disabled: false,
                width: None,
                edit: &session.entrypoint,
                on_edit: |app| &mut editor_mut(app).entrypoint,
            },
        );
        field_block(look, "Script file", "Saved beside action.toml", entry)
    } else {
        let program = single_line_input(
            look,
            InputSpec {
                key: EDITOR_PROGRAM_KEY,
                label: tr("Program"),
                placeholder: tr("Installed program, for example make"),
                description: tr("Installed executable"),
                disabled: false,
                width: None,
                edit: &session.program,
                on_edit: |app| &mut editor_mut(app).program,
            },
        );
        field_block(look, "Program", "Installed executable", program)
    }
}

fn script_editor_section(app: &App, look: &Look, session: &EditorSession) -> El {
    let mut heading = row().w_full().gap(12.0).items_center().child(
        text(tr("Script"))
            .font(form::entry_font(look))
            .color(look.kit.c.text_base)
            .grow(1.0),
    );
    if let Some(status) = readiness::indicator(look, &session.readiness) {
        heading = heading.child(status);
    }
    heading = heading.child(examples::library_button(look, session.examples_open));
    let code = CodeEditor::new(
        |app: &App| {
            app.settings_dialog
                .actions
                .editor
                .as_ref()
                .expect("editor open")
                .active_script_editor()
        },
        |app: &mut App| {
            let later = app.settings_dialog.actions.later.downgrade();
            let editor = editor_mut(app);
            editor.refresh_readiness(later, false);
            editor.active_script_editor_mut()
        },
    )
    .label(tr("Script"))
    .rows(12)
    .build(app, look);
    col()
        .w_full()
        .grow(1.0)
        .gap(FIELD_GAP)
        .child(heading)
        .child(col().w_full().h(SCRIPT_MIN_H).grow(1.0).child(code))
}

fn arguments_section(look: &Look, session: &EditorSession) -> El {
    let kit = &look.kit;
    let heading = row()
        .w_full()
        .gap(12.0)
        .items_center()
        .child(
            text(tr("Arguments"))
                .font(form::entry_font(look))
                .color(kit.c.text_base)
                .grow(1.0),
        )
        .child(
            text(tr("One per line · {path}, {paths}, or {parent}"))
                .font(form::font(look, HINT_EM))
                .color(kit.c.text_muted),
        )
        .child(examples::library_button(look, session.examples_open));
    col()
        .w_full()
        .grow(1.0)
        .gap(FIELD_GAP)
        .child(heading)
        .child(arguments_box(look, &session.arguments))
}

/// GTK's monospace arguments view in a `.settings-action-script` box.
fn arguments_box(look: &Look, edit: &TextEdit) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let font = TextStyle {
        family: kit.ty.mono.family,
        ..form::font(look, 1.0)
    };
    let newline = newline_on_enter::<App>();
    let field = text_input(edit, font)
        .key(EDITOR_ARGUMENTS_KEY)
        .label(tr("Arguments"))
        .description(tr("One argument per line; {path}, {paths}, or {parent}"))
        .color(c.text_base)
        .caret(c.bg_accent, c.bg_accent)
        .selection_color(kit.selection())
        .no_focus_ring()
        .spellcheck(false)
        .w_full()
        .on_edit(|app: &mut App| &mut editor_mut(app).arguments)
        .on_input_key(move |app: &mut App, ev: &KeyEvent, tx: &mut Tx| newline(app, ev, tx));
    let viewport = col()
        .key(format!("{EDITOR_ARGUMENTS_KEY}-scroll"))
        .w_full()
        .h_full()
        .px(SCRIPT_MARGIN_X)
        .py(SCRIPT_MARGIN_Y)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .cursor(Cursor::Text)
        .on_press(|_: &mut App, tx: &mut Tx| tx.focus(EDITOR_ARGUMENTS_KEY, false))
        .child(field);
    let ring = if edit.focused {
        c.bg_accent
    } else {
        kit.alpha(c.std_border, c.std_border.a * SCRIPT_BORDER_ALPHA)
    };
    col()
        .w_full()
        .h(ARGUMENTS_MIN_H)
        .grow(1.0)
        .fill(kit.alpha(c.bg_base, c.bg_base.a * SCRIPT_TINT))
        .border(1.0, ring)
        .border_layout()
        .radius(look.round(SCRIPT_RADIUS))
        .clip_soft(look.round(SCRIPT_RADIUS))
        .child(viewport)
}

fn behavior_tab(look: &Look, session: &EditorSession) -> El {
    let mut rows = vec![
        run_mode_row(look, session),
        failure_policy_row(look, session),
        jobs_panel_row(look, session),
        working_dir_row(look, session),
        placement_row(look, session),
    ];
    if session.placement == MenuPlacement::Submenu {
        rows.push(condition_input_row(
            look,
            ConditionInput {
                key: EDITOR_SUBMENU_KEY,
                title: "Submenu name",
                placeholder: "Actions",
                description: "Leave blank to use Actions",
                edit: &session.submenu,
                on_edit: |app| &mut editor_mut(app).submenu,
            },
        ));
    }
    rows.extend([
        applies_to_row(look, session),
        extensions_row(look, session),
        max_items_row(look, session),
        confirm_row(look, session),
    ]);
    let divider = option_divider(look);
    let mut stack = col().w_full();
    for (idx, item) in rows.into_iter().enumerate() {
        let wrapped = if idx > 0 {
            col()
                .w_full()
                .border_sides([1.0, 0.0, 0.0, 0.0], divider)
                .border_layout()
                .child(item)
        } else {
            item.pt(0.0).min_h(OPTION_MIN_H + OPTION_PAD_Y)
        };
        stack = stack.child(wrapped);
    }
    stack
}

struct BehaviorChoice {
    key_prefix: &'static str,
    title: &'static str,
    description: &'static str,
    disabled: bool,
    choices: Vec<SegmentOption>,
}

/// A Behavior row whose control is a segmented choice named after the row.
fn behavior_choice_row(look: &Look, spec: BehaviorChoice) -> El {
    let control = segmented_choice(
        look,
        SegmentSpec {
            key_prefix: spec.key_prefix,
            group_label: Some(tr(spec.title)),
            disabled: spec.disabled,
            tall: false,
            width: Some(behavior_control_width(look)),
            choices: spec.choices,
        },
    );
    option_row(
        look,
        OptionRow {
            title: spec.title,
            description: spec.description,
            control,
            disabled: spec.disabled,
        },
    )
}

fn run_mode_row(look: &Look, session: &EditorSession) -> El {
    behavior_choice_row(
        look,
        BehaviorChoice {
            key_prefix: "settings-action-editor-mode",
            title: "Run",
            description: "Once, or once per selected item",
            disabled: false,
            choices: vec![
                (
                    tr("Whole selection"),
                    session.mode_choice == ExecutionMode::WholeSelection,
                    Rc::new(|app, _| editor_mut(app).mode_choice = ExecutionMode::WholeSelection),
                ),
                (
                    tr("Per item"),
                    session.mode_choice == ExecutionMode::PerItem,
                    Rc::new(|app, _| editor_mut(app).mode_choice = ExecutionMode::PerItem),
                ),
            ],
        },
    )
}

fn failure_policy_row(look: &Look, session: &EditorSession) -> El {
    behavior_choice_row(
        look,
        BehaviorChoice {
            key_prefix: "settings-action-editor-policy",
            title: "On failure",
            description: "Only used when running per item",
            disabled: session.mode_choice != ExecutionMode::PerItem,
            choices: vec![
                (
                    tr("Continue"),
                    session.policy == ErrorPolicy::Continue,
                    Rc::new(|app, _| editor_mut(app).policy = ErrorPolicy::Continue),
                ),
                (
                    tr("Stop"),
                    session.policy == ErrorPolicy::Stop,
                    Rc::new(|app, _| editor_mut(app).policy = ErrorPolicy::Stop),
                ),
            ],
        },
    )
}

fn jobs_panel_row(look: &Look, session: &EditorSession) -> El {
    behavior_choice_row(
        look,
        BehaviorChoice {
            key_prefix: "settings-action-editor-jobs",
            title: "Show Jobs panel",
            description: "You can always open Jobs from the footer",
            disabled: false,
            choices: vec![
                (
                    tr("Always"),
                    session.jobs_panel == JobsPanel::Always,
                    Rc::new(|app, _| editor_mut(app).jobs_panel = JobsPanel::Always),
                ),
                (
                    tr("On error"),
                    session.jobs_panel == JobsPanel::OnError,
                    Rc::new(|app, _| editor_mut(app).jobs_panel = JobsPanel::OnError),
                ),
                (
                    tr("Never"),
                    session.jobs_panel == JobsPanel::Never,
                    Rc::new(|app, _| editor_mut(app).jobs_panel = JobsPanel::Never),
                ),
            ],
        },
    )
}

fn working_dir_row(look: &Look, session: &EditorSession) -> El {
    behavior_choice_row(
        look,
        BehaviorChoice {
            key_prefix: "settings-action-editor-directory",
            title: "Working folder",
            description: "Where the process starts",
            disabled: false,
            choices: vec![
                (
                    tr("Invoking"),
                    session.working_directory == WorkingDirectory::Parent,
                    Rc::new(|app, _| editor_mut(app).working_directory = WorkingDirectory::Parent),
                ),
                (
                    tr("Home"),
                    session.working_directory == WorkingDirectory::Home,
                    Rc::new(|app, _| editor_mut(app).working_directory = WorkingDirectory::Home),
                ),
                (
                    tr("Action"),
                    session.working_directory == WorkingDirectory::Action,
                    Rc::new(|app, _| editor_mut(app).working_directory = WorkingDirectory::Action),
                ),
            ],
        },
    )
}

fn placement_row(look: &Look, session: &EditorSession) -> El {
    behavior_choice_row(
        look,
        BehaviorChoice {
            key_prefix: "settings-action-editor-placement",
            title: "Placement",
            description: "Where the action appears",
            disabled: false,
            choices: vec![
                (
                    tr("Menu item"),
                    session.placement == MenuPlacement::Top,
                    Rc::new(|app, _| editor_mut(app).placement = MenuPlacement::Top),
                ),
                (
                    tr("Submenu"),
                    session.placement == MenuPlacement::Submenu,
                    Rc::new(|app, _| editor_mut(app).placement = MenuPlacement::Submenu),
                ),
            ],
        },
    )
}

fn applies_to_row(look: &Look, session: &EditorSession) -> El {
    let control = row()
        .gap(12.0)
        .items_center()
        .child(
            FormCheck::new(session.files, tr("Files"))
                .on_toggle(|app: &mut App| {
                    let editor = editor_mut(app);
                    editor.files = !editor.files;
                })
                .build(look)
                .key(EDITOR_FILES_KEY),
        )
        .child(
            FormCheck::new(session.folders, tr("Folders"))
                .on_toggle(|app: &mut App| {
                    let editor = editor_mut(app);
                    editor.folders = !editor.folders;
                })
                .build(look)
                .key("settings-action-editor-folders"),
        );
    option_row(
        look,
        OptionRow {
            title: "Applies to",
            description: "Which selected entries offer this action",
            control,
            disabled: false,
        },
    )
}

struct ConditionInput<'a> {
    key: &'static str,
    title: &'static str,
    placeholder: &'static str,
    description: &'static str,
    edit: &'a TextEdit,
    on_edit: fn(&mut App) -> &mut TextEdit,
}

/// A Conditions row whose control is a short single-line entry named after the row.
fn condition_input_row(look: &Look, spec: ConditionInput<'_>) -> El {
    let control = single_line_input(
        look,
        InputSpec {
            key: spec.key,
            label: tr(spec.title),
            placeholder: tr(spec.placeholder),
            description: tr(spec.description),
            disabled: false,
            width: Some(CONDITION_ENTRY_WIDTH),
            edit: spec.edit,
            on_edit: spec.on_edit,
        },
    );
    option_row(
        look,
        OptionRow {
            title: spec.title,
            description: spec.description,
            control,
            disabled: false,
        },
    )
}

fn extensions_row(look: &Look, session: &EditorSession) -> El {
    condition_input_row(
        look,
        ConditionInput {
            key: EDITOR_EXTENSIONS_KEY,
            title: "Extensions",
            placeholder: "Any",
            description: "Comma separated, without dots",
            edit: &session.extensions,
            on_edit: |app| &mut editor_mut(app).extensions,
        },
    )
}

fn max_items_row(look: &Look, session: &EditorSession) -> El {
    condition_input_row(
        look,
        ConditionInput {
            key: EDITOR_MAX_ITEMS_KEY,
            title: "Maximum items",
            placeholder: "No limit",
            description: "Optional selection limit",
            edit: &session.max_items,
            on_edit: |app| &mut editor_mut(app).max_items,
        },
    )
}

fn confirm_row(look: &Look, session: &EditorSession) -> El {
    let control = Switch::new(session.confirm)
        .label(tr("Confirm"))
        .description(tr("Ask before running this action"))
        .on_toggle(|app: &mut App| {
            let editor = editor_mut(app);
            editor.confirm = !editor.confirm;
        })
        .build(look)
        .key("settings-action-editor-confirm");
    option_row(
        look,
        OptionRow {
            title: "Confirm",
            description: "Ask before running this action",
            control,
            disabled: false,
        },
    )
}

struct InputSpec<'a> {
    key: &'static str,
    label: String,
    placeholder: String,
    description: String,
    disabled: bool,
    width: Option<f32>,
    edit: &'a TextEdit,
    on_edit: fn(&mut App) -> &mut TextEdit,
}

/// GTK's `form_entry`.
fn single_line_input(look: &Look, spec: InputSpec<'_>) -> El {
    let c = &look.kit.c;
    let ink = if spec.disabled {
        c.text_muted
    } else {
        c.text_base
    };
    let mut input = text_input(spec.edit, form::entry_font(look))
        .single_line()
        .key(spec.key)
        .label(spec.label)
        .description(spec.description)
        .placeholder(spec.placeholder, c.text_faint)
        .color(ink)
        .caret(c.bg_accent, c.bg_accent)
        .selection_style(form::entry_selection(look))
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0);
    input = if spec.disabled {
        input.disabled(true)
    } else {
        input.on_edit(spec.on_edit)
    };
    let state = EntryState {
        focused: spec.edit.focused && !spec.disabled,
        invalid: false,
        disabled: spec.disabled,
    };
    let frame = row()
        .key(format!("{}-frame", spec.key))
        .items_center()
        .min_w(0.0)
        .child(input);
    let framed = form::entry_frame(look, frame, state);
    match spec.width {
        Some(width) => framed.w(width),
        None => framed,
    }
}

fn field_block(look: &Look, title: &str, hint: &str, control: El) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let mut heading = row().w_full().gap(12.0).items_center().child(
        text(tr(title))
            .font(form::entry_font(look))
            .color(c.text_base)
            .grow(1.0),
    );
    if !hint.is_empty() {
        heading = heading.child(
            text(tr(hint))
                .font(form::font(look, HINT_EM))
                .color(c.text_muted),
        );
    }
    col().w_full().gap(FIELD_GAP).child(heading).child(control)
}

struct OptionRow<'a> {
    title: &'a str,
    description: &'a str,
    control: El,
    disabled: bool,
}

fn option_row(look: &Look, spec: OptionRow<'_>) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let copy = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            text(tr(spec.title))
                .font(form::entry_font(look))
                .color(c.text_base)
                .wrap(),
        )
        .child(
            text(tr(spec.description))
                .font(form::font(look, HINT_EM))
                .color(c.text_muted)
                .wrap(),
        );
    let mut line = row()
        .w_full()
        .min_h(OPTION_MIN_H + 2.0 * OPTION_PAD_Y)
        .py(OPTION_PAD_Y)
        .gap(16.0)
        .items_center()
        .child(copy)
        .child(spec.control);
    if spec.disabled {
        line = line.layer_opacity(OPTION_DISABLED_OPACITY);
    }
    line
}

struct SegmentSpec<'a> {
    key_prefix: &'a str,
    group_label: Option<String>,
    disabled: bool,
    tall: bool,
    /// A width the options share out beyond their own, as GTK's size group gave them.
    width: Option<f32>,
    choices: Vec<SegmentOption>,
}

struct SegmentItemSpec<'a> {
    key_prefix: &'a str,
    idx: usize,
    disabled: bool,
    height: f32,
    grow: bool,
    option: SegmentOption,
}

/// The Behavior tab's segmented controls share the widest one's width.
fn behavior_control_width(look: &Look) -> f32 {
    const CHOICES: [&[&str]; 5] = [
        &["Whole selection", "Per item"],
        &["Continue", "Stop"],
        &["Always", "On error", "Never"],
        &["Invoking", "Home", "Action"],
        &["Menu item", "Submenu"],
    ];
    let font = form::entry_font(look);
    let natural = |labels: &[&str]| {
        labels
            .iter()
            .map(|l| rune::text::measure(&tr(l), &[], font, None).0.ceil() + 2.0 * SEGMENT_PAD_X)
            .sum::<f32>()
            + 2.0 * (TROUGH_PAD + 1.0)
    };
    CHOICES
        .iter()
        .map(|labels| natural(labels))
        .fold(0.0, f32::max)
}

/// GTK's `.segmented-control`, its options at their natural widths.
fn segmented_choice(look: &Look, spec: SegmentSpec<'_>) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let keys: Vec<String> = (0..spec.choices.len())
        .map(|idx| format!("{}-{idx}", spec.key_prefix))
        .collect();
    let height = if spec.tall {
        form::ENTRY_HEIGHT - 2.0 * (TROUGH_PAD + 1.0)
    } else {
        SEGMENT_HEIGHT
    };
    let items: Vec<El> = spec
        .choices
        .into_iter()
        .enumerate()
        .map(|(idx, option)| {
            segment_item(
                look,
                SegmentItemSpec {
                    key_prefix: spec.key_prefix,
                    idx,
                    disabled: spec.disabled,
                    height,
                    grow: spec.width.is_some(),
                    option,
                },
            )
        })
        .collect();
    let mut bar = row()
        .key(spec.key_prefix.to_owned())
        .padding(TROUGH_PAD)
        .radius(look.round(TROUGH_RADIUS))
        .fill(kit.alpha(c.bg_base, c.bg_base.a * 0.25))
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.4))
        .border_layout()
        .children(items);
    if let Some(width) = spec.width {
        bar = bar.w(width);
    }
    if let Some(label) = spec.group_label {
        bar = bar.role("group").label(label);
    }
    if spec.disabled {
        bar
    } else {
        buttons::horizontal_arrows::<App>(bar, keys)
    }
}

fn segment_item(look: &Look, spec: SegmentItemSpec<'_>) -> El {
    let SegmentItemSpec {
        key_prefix,
        idx,
        disabled,
        height,
        grow,
        option: (label, active, on_pick),
    } = spec;
    let kit = &look.kit;
    let c = &kit.c;
    let (fill, ink) = match (active, disabled) {
        (true, false) => (kit.alpha(c.bg_accent, 0.22), c.text_accent),
        (true, true) => (Color::TRANSPARENT, c.text_accent),
        _ => (Color::TRANSPARENT, c.text_muted),
    };
    let mut text_el = text(label.clone())
        .font(form::entry_font(look))
        .color(ink)
        .a11y_hidden();
    if !active && !disabled {
        text_el = text_el.group_color(c.text_base);
    }
    let mut btn = row()
        .role("button")
        .label(label)
        .checked(active)
        .h(height)
        .px(SEGMENT_PAD_X)
        .center()
        .radius(look.round(SEGMENT_RADIUS))
        .fill(fill)
        .focusable(!disabled)
        .disabled(disabled)
        .child(text_el);
    if grow {
        btn = btn.grow(1.0);
    }
    if disabled {
        return btn
            .key(format!("{key_prefix}-{idx}"))
            .opacity(OPTION_DISABLED_OPACITY);
    }
    let btn = btn
        .hover_group()
        .press_fill(kit.alpha(c.bg_accent, 0.28))
        .focus_ring(2.0, -2.0, c.bg_accent)
        .cursor(Cursor::Pointer)
        .on_press(move |app: &mut App, tx: &mut Tx| on_pick(app, tx));
    buttons::on_return(format!("{key_prefix}-{idx}"), btn)
}

/// GTK's footer error: `.form-field-error`, at most 44 characters wide.
fn error_banner(look: &Look, message: &str) -> (El, f32) {
    let font = form::font(look, ERROR_EM);
    let widest = rune::text::measure(&"0".repeat(ERROR_MAX_CHARS), &[], font, None).0;
    let width = rune::text::measure(message, &[], font, None)
        .0
        .min(widest)
        .ceil();
    let banner = form::field_error(look, message)
        .key("settings-action-editor-error")
        .max_w(widest)
        .min_w(0.0)
        .shrink()
        .live_region(LiveRegion::Polite);
    (banner, width)
}

fn option_divider(look: &Look) -> Color {
    look.kit
        .alpha(look.kit.c.std_border, look.kit.c.std_border.a * 0.30)
}

fn set_runtime(app: &mut App, runtime: ActionRuntime) {
    let later = app.settings_dialog.actions.later.downgrade();
    if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
        editor.set_runtime(runtime, later);
    }
}

fn editor_mut(app: &mut App) -> &mut EditorSession {
    app.settings_dialog
        .actions
        .editor
        .as_mut()
        .expect("editor open")
}
