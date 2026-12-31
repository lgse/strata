// SPDX-License-Identifier: MIT

mod view;

#[cfg(test)]
mod tests;

use std::array;

use rune::{TextEdit, Tx};
use strata_components::controls::color_picker::{
    ColorPicker, ColorPickerState, RECENT_MAX, Srgba, remember,
};
use strata_core::{i18n::tr, storage};
use strata_kit::theme::{Colors, Key as ThemeKey, Rgba8, Source, Theme};

use crate::{
    App,
    error_dialog::{self, Error},
    settings::ThemePreviewHandle,
    shell,
    slots::Later,
    theme::custom::{
        CustomThemeId, DeleteFailure, TakenThemeIds, ThemeDraft, ThemeName, delete_custom_theme,
        delete_error_text, save_error_text, save_existing_custom_theme, save_new_custom_theme,
        starter_colors,
    },
};

use super::{
    appearance_page::{THEME_CATALOG_SCROLL_KEY, YOUR_THEMES_HEADING_KEY},
    controls::PAGE_SCROLL,
    step_aside,
};
#[cfg(test)]
pub(super) use view::{ADD_THEME_KEY, CANCEL_KEY, DELETE_CONFIRM_KEY, SAVE_KEY};
pub(super) use view::{
    EDITOR_HEADING_KEY, EDITOR_PANEL_KEY, NAME_KEY, build_delete_dialog, custom_card_actions,
    editor, library_footer, picker_words,
};

type PickerGet = fn(&App) -> &ColorPickerState;
type PickerGetMut = fn(&mut App) -> &mut ColorPickerState;
type PickerAccess = (PickerGet, PickerGetMut);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ColorField {
    Background,
    Surface,
    Text,
    Accent,
    Danger,
    Muted,
    Highlight,
    Border,
    DimText,
    SyntaxKeyword,
    SyntaxString,
    SyntaxConstant,
    SyntaxType,
    SyntaxPreprocessor,
}

impl ColorField {
    pub(super) const ALL: [Self; 14] = [
        Self::Background,
        Self::Surface,
        Self::Text,
        Self::Accent,
        Self::Danger,
        Self::Muted,
        Self::Highlight,
        Self::Border,
        Self::DimText,
        Self::SyntaxKeyword,
        Self::SyntaxString,
        Self::SyntaxConstant,
        Self::SyntaxType,
        Self::SyntaxPreprocessor,
    ];

    const fn index(self) -> usize {
        self as usize
    }

    pub(super) const fn theme_key(self) -> ThemeKey {
        match self {
            Self::Background => ThemeKey::Background,
            Self::Surface => ThemeKey::Surface,
            Self::Text => ThemeKey::Text,
            Self::Accent => ThemeKey::Accent,
            Self::Danger => ThemeKey::Danger,
            Self::Muted => ThemeKey::Muted,
            Self::Highlight => ThemeKey::Highlight,
            Self::Border => ThemeKey::Border,
            Self::DimText => ThemeKey::DimText,
            Self::SyntaxKeyword => ThemeKey::SyntaxKeyword,
            Self::SyntaxString => ThemeKey::SyntaxString,
            Self::SyntaxConstant => ThemeKey::SyntaxConstant,
            Self::SyntaxType => ThemeKey::SyntaxType,
            Self::SyntaxPreprocessor => ThemeKey::SyntaxPreprocessor,
        }
    }

    pub(super) const fn label_key(self) -> &'static str {
        match self {
            Self::Background => "Background",
            Self::Surface => "Surface",
            Self::Text => "Text",
            Self::Accent => "Accent",
            Self::Danger => "Danger",
            Self::Muted => "Muted",
            Self::Highlight => "Highlight",
            Self::Border => "Border",
            Self::DimText => "Dim text / comments",
            Self::SyntaxKeyword => "Syntax keywords",
            Self::SyntaxString => "Syntax strings",
            Self::SyntaxConstant => "Syntax constants",
            Self::SyntaxType => "Syntax types",
            Self::SyntaxPreprocessor => "Syntax preprocessor",
        }
    }

    pub(super) const fn element_key(self) -> &'static str {
        match self {
            Self::Background => "settings-theme-color-background",
            Self::Surface => "settings-theme-color-surface",
            Self::Text => "settings-theme-color-text",
            Self::Accent => "settings-theme-color-accent",
            Self::Danger => "settings-theme-color-danger",
            Self::Muted => "settings-theme-color-muted",
            Self::Highlight => "settings-theme-color-highlight",
            Self::Border => "settings-theme-color-border",
            Self::DimText => "settings-theme-color-dim-text",
            Self::SyntaxKeyword => "settings-theme-color-syntax-keyword",
            Self::SyntaxString => "settings-theme-color-syntax-string",
            Self::SyntaxConstant => "settings-theme-color-syntax-constant",
            Self::SyntaxType => "settings-theme-color-syntax-type",
            Self::SyntaxPreprocessor => "settings-theme-color-syntax-preprocessor",
        }
    }

    fn has_alpha(self) -> bool {
        !self.theme_key().is_syntax()
    }

    fn accessors(self) -> PickerAccess {
        macro_rules! pair {
            ($i:expr) => {
                (
                    |app: &App| &app.settings_dialog.theme_editor.pickers[$i],
                    |app: &mut App| &mut app.settings_dialog.theme_editor.pickers[$i],
                )
            };
        }
        match self {
            Self::Background => pair!(0),
            Self::Surface => pair!(1),
            Self::Text => pair!(2),
            Self::Accent => pair!(3),
            Self::Danger => pair!(4),
            Self::Muted => pair!(5),
            Self::Highlight => pair!(6),
            Self::Border => pair!(7),
            Self::DimText => pair!(8),
            Self::SyntaxKeyword => pair!(9),
            Self::SyntaxString => pair!(10),
            Self::SyntaxConstant => pair!(11),
            Self::SyntaxType => pair!(12),
            Self::SyntaxPreprocessor => pair!(13),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum EditorMode {
    #[default]
    Create,
    Edit {
        id: String,
    },
}

pub(super) struct DeleteConfirm {
    pub(super) id: String,
    pub(super) name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum EditorError {
    Name(String),
    Other(String),
}

pub(super) struct ThemeEditorState {
    open: bool,
    mode: EditorMode,
    name: TextEdit,
    pickers: [ColorPickerState; 14],
    recent: Vec<Srgba>,
    error: Option<EditorError>,
    saving: bool,
    save_generation: u64,
    preview_generation: Option<u64>,
    preview_handle: Option<ThemePreviewHandle>,
    delete_confirm: Option<DeleteConfirm>,
    later: Later<App>,
}

impl Drop for ThemeEditorState {
    fn drop(&mut self) {
        if let (Some(generation), Some(handle)) =
            (self.preview_generation.take(), self.preview_handle.as_ref())
        {
            handle.cancel_from(generation);
        }
    }
}

impl ThemeEditorState {
    pub(super) fn new(later: Later<App>) -> Self {
        Self {
            open: false,
            mode: EditorMode::Create,
            name: TextEdit::default(),
            pickers: array::from_fn(|i| {
                ColorPickerState::new(Srgba::BLACK).alpha(ColorField::ALL[i].has_alpha())
            }),
            recent: Vec::new(),
            error: None,
            saving: false,
            save_generation: 0,
            preview_generation: None,
            preview_handle: None,
            delete_confirm: None,
            later,
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn is_creating(&self) -> bool {
        self.open && self.mode == EditorMode::Create
    }

    pub(super) fn confirm_open(&self) -> bool {
        self.delete_confirm.is_some()
    }

    pub(super) fn popover_open(&self) -> bool {
        self.open && self.pickers.iter().any(ColorPickerState::is_open)
    }

    pub(super) fn has_focused_field(&self) -> bool {
        self.open && (self.name.focused || self.pickers.iter().any(|picker| picker.edit().focused))
    }

    pub(super) fn hold_fields(&mut self, held: bool) {
        for picker in &mut self.pickers {
            picker.hold(held);
        }
    }

    pub(super) fn clear_preview_tracking(&mut self) {
        self.preview_generation = None;
    }

    pub(super) fn picker(&self, field: ColorField) -> &ColorPickerState {
        &self.pickers[field.index()]
    }

    fn bump_save_generation(&mut self) {
        self.save_generation = self.save_generation.wrapping_add(1);
    }

    fn load_colors(&mut self, colors: &Colors) {
        for field in ColorField::ALL {
            let rgba = colors.get(field.theme_key()).unwrap_or(Rgba8::BLACK);
            self.pickers[field.index()] = ColorPickerState::new(Srgba::BLACK)
                .alpha(field.has_alpha())
                .with_value(srgba_of(rgba));
        }
    }

    fn draft_colors(&self) -> Colors {
        let mut colors = Colors {
            background: rgba_of(self.picker(ColorField::Background).value()),
            surface: rgba_of(self.picker(ColorField::Surface).value()),
            text: rgba_of(self.picker(ColorField::Text).value()),
            accent: rgba_of(self.picker(ColorField::Accent).value()),
            danger: rgba_of(self.picker(ColorField::Danger).value()),
            muted: rgba_of(self.picker(ColorField::Muted).value()),
            highlight: rgba_of(self.picker(ColorField::Highlight).value()),
            border: rgba_of(self.picker(ColorField::Border).value()),
            dim_text: rgba_of(self.picker(ColorField::DimText).value()),
            syntax: Default::default(),
        };
        for field in ColorField::ALL.into_iter().filter(|f| !f.has_alpha()) {
            let value = rgba_of(self.picker(field).value()).opaque();
            colors.set(field.theme_key(), Some(value));
        }
        colors
    }

    fn reset_form(&mut self) {
        self.open = false;
        self.mode = EditorMode::Create;
        self.name.replace_text("");
        self.name.focused = false;
        self.error = None;
        self.saving = false;
        self.pickers = array::from_fn(|i| {
            ColorPickerState::new(Srgba::BLACK).alpha(ColorField::ALL[i].has_alpha())
        });
    }
}

fn srgba_of(c: Rgba8) -> Srgba {
    Srgba::rgba(c.r, c.g, c.b, c.a)
}

fn rgba_of(c: Srgba) -> Rgba8 {
    Rgba8 {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

pub(super) fn picker(field: ColorField) -> ColorPicker<App> {
    let (get, get_mut) = field.accessors();
    ColorPicker::new(field.element_key(), get, get_mut)
        .label(tr(field.label_key()))
        .words(view::picker_words())
        .on_change(|app, _color, _change, tx| on_color_change(app, tx))
        .on_close(move |app, changed, _| on_color_close(app, field, changed))
}

fn focus_and_reveal_editor(tx: &mut Tx) {
    tx.focus_when_shown(NAME_KEY, tx.focus_visible() || tx.by_keys());
    // Reveal the full panel first; on viewports shorter than the panel, follow up with the
    // heading and focused name field so the top of the editor is not scrolled past the top edge.
    tx.scroll_into_view_in(PAGE_SCROLL, EDITOR_PANEL_KEY);
    tx.scroll_into_view_in(PAGE_SCROLL, EDITOR_HEADING_KEY);
    tx.scroll_into_view_in(PAGE_SCROLL, NAME_KEY);
}

/// Opens the inline editor in Create mode seeded with the selected theme's colors.
pub(super) fn open_create(app: &mut App, tx: &mut Tx) {
    if app.settings_dialog.theme_editor.open
        && app.settings_dialog.theme_editor.mode == EditorMode::Create
    {
        focus_and_reveal_editor(tx);
        return;
    }
    cancel_own_preview(app, Some(tx));
    let colors = shell::themes(app).starter_colors(shell::preferences(app));
    let state = &mut app.settings_dialog.theme_editor;
    state.bump_save_generation();
    state.mode = EditorMode::Create;
    state.name.replace_text("");
    state.load_colors(&colors);
    state.error = None;
    state.saving = false;
    state.open = true;
    focus_and_reveal_editor(tx);
}

/// Opens the inline editor in Edit mode seeded with an existing custom theme.
pub(super) fn open_edit(app: &mut App, id: &str, tx: &mut Tx) {
    let Some(theme) = shell::themes(app).custom_theme(id).cloned() else {
        return;
    };
    cancel_own_preview(app, Some(tx));
    let colors = starter_colors(&theme);
    let state = &mut app.settings_dialog.theme_editor;
    state.bump_save_generation();
    state.mode = EditorMode::Edit { id: theme.id };
    state.name.replace_text(theme.name);
    state.load_colors(&colors);
    state.error = None;
    state.saving = false;
    state.open = true;
    focus_and_reveal_editor(tx);
}

/// Discards the draft and any live preview started by this editor, and collapses the panel.
pub(super) fn dismiss(app: &mut App, tx: &mut Tx) {
    cancel_own_preview(app, Some(tx));
    step_aside(app, tx);
    app.settings_dialog.theme_editor.bump_save_generation();
    app.settings_dialog.theme_editor.reset_form();
    app.settings_dialog.theme_editor.delete_confirm = None;
}

/// Collapses the inline editor and clears preview tracking when another theme or mode takes over.
///
/// The caller clears the process-wide theme preview and applies the newly selected theme so the
/// window transitions directly without flashing the prior theme.
pub(super) fn discard_for_switch(app: &mut App) {
    let state = &mut app.settings_dialog.theme_editor;
    state.clear_preview_tracking();
    if state.open || state.delete_confirm.is_some() {
        state.bump_save_generation();
        state.reset_form();
        state.delete_confirm = None;
    }
}

/// Called when Settings closes without a `Tx`, discarding any unsaved preview and form state.
pub(super) fn closed(app: &mut App) {
    cancel_own_preview(app, None);
    app.settings_dialog.theme_editor.bump_save_generation();
    app.settings_dialog.theme_editor.reset_form();
    app.settings_dialog.theme_editor.delete_confirm = None;
}

/// Closes any open color picker popover inside the editor. Returns true if one was open.
/// When `cancel` is true, reverts the color to its opening value.
pub(super) fn close_open_popover(app: &mut App, cancel: bool, tx: &mut Tx) -> bool {
    if !app.settings_dialog.theme_editor.popover_open() {
        return false;
    }
    for field in ColorField::ALL {
        if picker(field).close_popover(app, cancel, tx) {
            if cancel {
                tx.focus(format!("{}-button", field.element_key()), true);
            }
            return true;
        }
    }
    false
}

pub(super) fn poll(app: &mut App, tx: &mut Tx) -> bool {
    if !app.settings_dialog.theme_editor.open {
        return false;
    }
    let mut changed = false;
    for field in ColorField::ALL {
        changed |= picker(field).poll(app, tx);
    }
    changed
}

fn on_color_change(app: &mut App, tx: &mut Tx) {
    app.settings_dialog.theme_editor.error = None;
    apply_live_preview(app, tx);
}

fn on_color_close(app: &mut App, field: ColorField, changed: bool) {
    if changed {
        let value = app.settings_dialog.theme_editor.picker(field).value();
        remember(
            &mut app.settings_dialog.theme_editor.recent,
            value,
            RECENT_MAX,
        );
    }
}

fn apply_live_preview(app: &mut App, tx: &mut Tx) {
    let colors = app.settings_dialog.theme_editor.draft_colors();
    let name = app.settings_dialog.theme_editor.name.text.trim().to_owned();
    let (tokens, snow) = match &app.settings_dialog.theme_editor.mode {
        EditorMode::Edit { id } => shell::themes(app)
            .custom_theme(id)
            .map_or_else(Default::default, |theme| (theme.tokens.clone(), theme.snow)),
        EditorMode::Create => Default::default(),
    };
    let theme = Theme {
        id: "__preview__".to_owned(),
        name,
        colors,
        source: Source::Custom,
        snow,
        tokens,
    };
    let handle = shell::saved(app).preview_handle();
    let generation = shell::saved(app).set_theme_preview(theme);
    app.settings_dialog.theme_editor.preview_handle = Some(handle);
    app.settings_dialog.theme_editor.preview_generation = Some(generation);
    shell::follow_look_tx(app, tx);
}

fn cancel_own_preview(app: &mut App, tx: Option<&mut Tx>) {
    let Some(generation) = app.settings_dialog.theme_editor.preview_generation.take() else {
        return;
    };
    if shell::saved(app).cancel_theme_preview_from(generation) {
        match tx {
            Some(tx) => shell::follow_look_tx(app, tx),
            None => shell::follow_look(app),
        }
    }
}

/// Validates every picker's color field, committing valid pending edits or failing on invalid text.
fn validate_and_commit_pickers(state: &mut ThemeEditorState) -> Result<(), &'static str> {
    for field in ColorField::ALL {
        validate_and_commit_picker(field, &mut state.pickers[field.index()])?;
    }
    Ok(())
}

fn validate_and_commit_picker(
    field: ColorField,
    picker: &mut ColorPickerState,
) -> Result<(), &'static str> {
    if picker.invalid() {
        return Err("Every color must be a valid CSS color");
    }
    let text = picker.edit().text.clone();
    if text == picker.value().hex() {
        return Ok(());
    }
    let parsed = Srgba::parse_css(&text).ok_or("Every color must be a valid CSS color")?;
    let color = if field.has_alpha() {
        parsed
    } else {
        parsed.opaque()
    };
    picker.set_value(color);
    Ok(())
}

/// Validates and saves the current draft to `~/.config/strata/themes/`, then selects it live.
pub(super) fn save(app: &mut App, _tx: &mut Tx) {
    if app.settings_dialog.theme_editor.saving {
        return;
    }
    if let Err(key) = validate_and_commit_pickers(&mut app.settings_dialog.theme_editor) {
        app.settings_dialog.theme_editor.error = Some(EditorError::Other(tr(key)));
        return;
    }
    let name = match ThemeName::parse(&app.settings_dialog.theme_editor.name.text) {
        Ok(name) => name,
        Err(key) => {
            app.settings_dialog.theme_editor.error = Some(EditorError::Name(tr(key)));
            return;
        }
    };
    let draft = ThemeDraft {
        name,
        colors: app.settings_dialog.theme_editor.draft_colors(),
    };
    let mode = app.settings_dialog.theme_editor.mode.clone();
    let taken = TakenThemeIds::from_iter(
        shell::themes(app)
            .library()
            .themes()
            .iter()
            .map(|theme| theme.id.clone()),
    );
    app.settings_dialog.theme_editor.saving = true;
    app.settings_dialog.theme_editor.error = None;
    let generation = app.settings_dialog.theme_editor.save_generation;
    let weak = app.settings_dialog.theme_editor.later.downgrade();
    let job = storage::writer::run(move || match mode {
        EditorMode::Create => save_new_custom_theme(&draft, &taken),
        EditorMode::Edit { id } => {
            CustomThemeId::parse(&id).and_then(|id| save_existing_custom_theme(&id, &draft))
        }
    });
    glib::MainContext::default().spawn_local(async move {
        let outcome = job
            .await
            .unwrap_or_else(|_| Err(std::io::Error::other("theme save cancelled")));
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(move |app, tx| finish_save(app, generation, outcome, tx));
    });
}

fn finish_save(
    app: &mut App,
    generation: u64,
    outcome: std::io::Result<String>,
    tx: &mut Tx,
) -> bool {
    if generation != app.settings_dialog.theme_editor.save_generation {
        if outcome.is_ok() {
            app.window.themes_mut().ensure_custom_watch();
            if shell::reload_custom_themes(app) {
                shell::follow_look_tx(app, tx);
            }
            shell::saved(app).notify_custom_themes_changed();
            return true;
        }
        return false;
    }
    app.settings_dialog.theme_editor.saving = false;
    match outcome {
        Ok(id) => {
            app.window.themes_mut().ensure_custom_watch();
            shell::reload_custom_themes(app);
            app.settings_dialog.theme_editor.preview_generation = None;
            shell::saved(app).clear_theme_preview();
            shell::saved(app).notify_custom_themes_changed();
            select_saved_theme(app, &id, tx);
            step_aside(app, tx);
            app.settings_dialog.theme_editor.reset_form();
            tx.scroll_into_view_in(PAGE_SCROLL, THEME_CATALOG_SCROLL_KEY);
            tx.scroll_into_view_in(THEME_CATALOG_SCROLL_KEY, YOUR_THEMES_HEADING_KEY);
            tx.scroll_into_view_in(
                THEME_CATALOG_SCROLL_KEY,
                format!("settings-theme-custom-row-{id}"),
            );
        }
        Err(error) => {
            app.settings_dialog.theme_editor.error =
                Some(EditorError::Other(save_error_text(&error)));
        }
    }
    true
}

fn select_saved_theme(app: &mut App, id: &str, tx: &mut Tx) {
    let keep_system = shell::preferences(app).mode == "system";
    let mode = if keep_system { "system" } else { "theme" };
    let chosen = id.to_owned();
    shell::saved(app).change(|s| {
        s.mode = mode.to_owned();
        s.theme = chosen;
    });
    shell::follow_look_tx(app, tx);
}

pub(super) fn ask_delete(app: &mut App, id: String, name: String, tx: &mut Tx) {
    close_open_popover(app, false, tx);
    app.settings_dialog.theme_editor.delete_confirm = Some(DeleteConfirm { id, name });
}

pub(super) fn dismiss_delete(app: &mut App) {
    app.settings_dialog.theme_editor.delete_confirm = None;
}

pub(super) fn confirm_delete(app: &mut App, _tx: &mut Tx) {
    let Some(confirm) = app.settings_dialog.theme_editor.delete_confirm.take() else {
        return;
    };
    let weak = app.settings_dialog.theme_editor.later.downgrade();
    let id = confirm.id.clone();
    let job = storage::writer::run(move || {
        CustomThemeId::parse(&id).and_then(|id| delete_custom_theme(&id))
    });
    glib::MainContext::default().spawn_local(async move {
        let outcome = job
            .await
            .unwrap_or_else(|_| Err(std::io::Error::other("theme delete cancelled")));
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(move |app, tx| {
            finish_delete(app, confirm, outcome, tx);
            true
        });
    });
}

fn finish_delete(app: &mut App, confirm: DeleteConfirm, outcome: std::io::Result<()>, tx: &mut Tx) {
    match outcome {
        Ok(()) => {
            if app.settings_dialog.theme_editor.mode
                == (EditorMode::Edit {
                    id: confirm.id.clone(),
                })
            {
                dismiss(app, tx);
            }
            shell::reload_custom_themes(app);
            shell::saved(app).notify_custom_themes_changed();
            let active_removed = shell::preferences(app).theme == confirm.id
                && shell::themes(app).library().get(&confirm.id).is_none();
            if active_removed {
                shell::saved(app).change(|s| s.theme = strata_kit::theme::DEFAULT_ID.to_owned());
            }
            shell::follow_look_tx(app, tx);
        }
        Err(error) => {
            error_dialog::show(
                app,
                Error::new(
                    tr("Unable to delete the theme"),
                    delete_error_text(DeleteFailure {
                        name: &confirm.name,
                        error: &error,
                    }),
                ),
            );
        }
    }
}
