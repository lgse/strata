// SPDX-License-Identifier: MIT

//! New section and Rename section: one dialog that asks for a section's name.

use rune::{El, LiveRegion, TextEdit, Tx, col, row, text, text_input};
use strata_components::{
    dialog::{
        Focus, Measure, StrataDialog, Tone,
        form::{self, EntryState},
        keep_words_whole, remaining, trim_insertion,
    },
    sidebar::Section,
};
use strata_core::{
    i18n::{count, tr},
    model::Location,
};
use strata_desktop::settings::sidebar_sections::{self, NAME_LIMIT, NameProblem};
use strata_kit::{icons::IconName, look::Look};

use crate::{
    App,
    commands::Holds,
    shell,
    sidebar::KEY,
    slots::{Frame, Part, Place, Scope, Setup},
};

/// What the dialog's name is for.
#[derive(Clone, Debug, PartialEq)]
enum Purpose {
    /// A new section, with the pin whose menu asked for it listed under it.
    New {
        pin: Option<Location>,
    },
    Rename {
        id: u32,
    },
}

struct Form {
    generation: u64,
    purpose: Purpose,
    edit: TextEdit,
    return_focus: Option<String>,
}

impl Form {
    fn dialog_key(&self) -> String {
        format!("sidebar-section-{}", self.generation)
    }

    fn input_key(&self) -> String {
        format!("{}-input", self.dialog_key())
    }

    fn renamed(&self) -> Option<u32> {
        match self.purpose {
            Purpose::New { .. } => None,
            Purpose::Rename { id } => Some(id),
        }
    }

    /// The message under the field, and whether the name can be saved.
    fn validation(&self, app: &App) -> (Option<String>, bool) {
        let sections = &shell::preferences(app).sidebar_sections;
        let renamed = self.renamed();
        let problem = sidebar_sections::name_problem(sections, &self.edit.text, renamed);
        let error = match problem {
            None | Some(NameProblem::Empty) => None,
            Some(NameProblem::Taken) => Some(tr("A section with that name already exists")),
            Some(NameProblem::TooLong | NameProblem::ControlCharacter) => Some(
                rust_i18n::t!(
                    "Enter a name of 1–%{max} characters without control characters",
                    max = NAME_LIMIT
                )
                .into_owned(),
            ),
        };
        let unchanged = renamed.is_some_and(|id| {
            sections
                .iter()
                .any(|section| section.id == id && section.name == self.edit.text.trim())
        });
        (error, problem.is_none() && !unchanged)
    }
}

/// The window's New section / Rename section dialog.
pub(crate) struct SectionDialog {
    generation: u64,
    open: bool,
    form: Option<Form>,
}

impl Part for SectionDialog {
    const PLACE: Place<App> = Place::Dialogs(build);
    const SCOPE: Scope = Scope::Window;

    fn new(_: &Setup<'_>) -> Self {
        Self {
            generation: 0,
            open: false,
            form: None,
        }
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.section_dialog
            .open
            .then_some(Holds::Modal { field: true })
    }
}

/// The key of the open dialog.
#[cfg(test)]
pub(crate) fn open_key(app: &App) -> Option<String> {
    let dialog = &app.section_dialog;
    dialog
        .form
        .as_ref()
        .filter(|_| dialog.open)
        .map(Form::dialog_key)
}

fn dismiss(app: &mut App) {
    app.section_dialog.open = false;
}

/// Asks for a new section's name. `pin` is the pinned folder to list under it once made, and
/// `anchor` the sidebar row or heading whose menu asked, which takes the focus back.
pub(super) fn open_new(app: &mut App, pin: Option<Location>, anchor: Option<String>, tx: &mut Tx) {
    open(app, Purpose::New { pin }, anchor, tx);
}

/// Asks for section `id`'s new name.
pub(super) fn open_rename(app: &mut App, id: u32, tx: &mut Tx) {
    let anchor = Section::Custom(id).heading_key(KEY);
    open(app, Purpose::Rename { id }, Some(anchor), tx);
}

/// The name the field starts with: a renamed section's own. `None` when it is gone.
fn starting_name(app: &App, purpose: &Purpose) -> Option<String> {
    let Purpose::Rename { id } = purpose else {
        return Some(String::new());
    };
    let sections = &shell::preferences(app).sidebar_sections;
    let renamed = sections.iter().find(|section| section.id == *id)?;
    Some(renamed.name.clone())
}

fn open(app: &mut App, purpose: Purpose, anchor: Option<String>, tx: &mut Tx) {
    let Some(name) = starting_name(app, &purpose) else {
        return;
    };
    let return_focus = anchor.or_else(|| shell::view_focus(app).map(str::to_owned));
    let dialog = &mut app.section_dialog;
    dialog.generation = dialog.generation.wrapping_add(1);
    let mut edit = TextEdit::new(&name);
    edit.set_selection(0, name.len());
    let form = Form {
        generation: dialog.generation,
        purpose,
        edit,
        return_focus,
    };
    let input_key = form.input_key();
    dialog.form = Some(form);
    dialog.open = true;
    tx.focus_when_shown(input_key, true);
}

fn submit(app: &mut App, tx: &mut Tx) {
    let Some(form) = app.section_dialog.form.as_ref() else {
        return;
    };
    if !form.validation(app).1 {
        return;
    }
    let (purpose, name) = (form.purpose.clone(), form.edit.text.clone());
    match &purpose {
        Purpose::New { pin } => {
            // The new heading takes the focus, in place of the row whose menu asked for it.
            if let Some(id) = super::create(app, &name, pin.as_ref()) {
                tx.focus_when_shown(Section::Custom(id).heading_key(KEY), tx.by_keys());
            }
        }
        Purpose::Rename { id } => {
            super::rename(app, *id, &name);
        }
    }
    dismiss(app);
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let dialog = &app.section_dialog;
    let form = dialog.form.as_ref()?;
    let look = &app.look;
    let (error, can_save) = form.validation(app);
    let (title, primary, icon) = match form.purpose {
        Purpose::New { .. } => (tr("New section"), tr("Create section"), IconName::Plus),
        Purpose::Rename { .. } => (tr("Rename section"), tr("Rename"), IconName::Rename),
    };
    let mut built = StrataDialog::new(form.dialog_key(), title, dismiss)
        .open(dialog.open)
        .icon(icon)
        .tone(Tone::Accent)
        .initial_focus(Focus::First)
        .close_label(tr("Close dialog"))
        .secondary(tr("Cancel"), dismiss)
        .primary_tx(primary, submit)
        .primary_enabled(can_save)
        .child(name_field(look, form, error.as_deref()));
    if matches!(form.purpose, Purpose::New { .. }) {
        built = built.child(hint_text(look));
    }
    if let Some(focus) = &form.return_focus {
        built = built.return_focus(focus.clone());
    }
    built.build(look, frame.layer);
    None
}

fn name_field(look: &Look, form: &Form, error: Option<&str>) -> El {
    let field_label = tr("Name");
    let invalid = error.is_some();
    let input_key = form.input_key();
    let mut input = text_input(&form.edit, form::entry_font(look))
        .single_line()
        .key(input_key.clone())
        .label(field_label.clone())
        .color(look.kit.c.text_base)
        .caret(look.kit.c.bg_accent, look.kit.c.bg_accent)
        .selection_style(form::entry_selection(look))
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .invalid(invalid)
        .on_edit(|app: &mut App| match &mut app.section_dialog.form {
            Some(form) => &mut form.edit,
            None => unreachable!("section name edit while the dialog has no form"),
        })
        .on_input_change(|app: &mut App, _: &mut Tx| {
            if let Some(form) = &mut app.section_dialog.form {
                trim_insertion(&mut form.edit, NAME_LIMIT, Measure::Chars);
            }
        });
    if let Some(message) = error {
        input = input.description(message.to_owned());
    }
    let entry_state = EntryState {
        focused: form.edit.focused,
        invalid,
        disabled: false,
    };
    let frame = row()
        .key(format!("{input_key}-frame"))
        .items_center()
        .min_w(0.0)
        .child(input);
    let left = remaining(&form.edit.text, NAME_LIMIT, Measure::Chars);
    let mut field = col()
        .w_full()
        .gap(form::FIELD_GAP)
        .child(form::entry_frame(look, frame, entry_state))
        .child(form::field_counter(
            look,
            count("chars_remaining", left),
            tr("Characters remaining"),
        ));
    if let Some(message) = error {
        field = field.child(
            form::field_error(look, message.to_owned())
                .key(format!("{}-error", form.dialog_key()))
                .live_region(LiveRegion::Polite),
        );
    }
    form::field_block(look, field_label, field)
}

fn hint_text(look: &Look) -> El {
    let hint = tr(
        "Move a pinned folder into the section from its context menu, or drop a folder under the heading.",
    );
    text(keep_words_whole(&hint))
        .label(hint)
        .font(form::font(look, 1.0))
        .color(look.kit.c.text_muted)
        .wrap()
        .w_full()
}
