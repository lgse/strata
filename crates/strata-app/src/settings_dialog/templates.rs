// SPDX-License-Identifier: MIT

//! The Templates section of General settings: the files offered under New Document.

use std::{
    io,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
};

use rune::{Color, El, KeyEvent, LiveRegion, TextEdit, Tx, col, icon, row, text};
use rune_kit::TextInput;
use strata_components::scroll::Bar;
use strata_core::{error_text::io_error_detail, i18n::tr};
use strata_desktop::{
    keys::bindings::ENTER,
    services::templates::{self, AddError, Template, TemplateCatalog},
};
use strata_kit::{icons::IconName, look::Look};

use super::{
    controls::{
        PageCtx, RowSpec, action_surface, entry_kit, entry_surface, form_button, group_card,
        row_pad, settings_bar, switch_row,
    },
    exclusions::{bounded_list, remove_icon_button},
    folder_picker, fonts, general_more,
};
use crate::{
    App, buttons,
    commands::{self, Situation},
    launch, shell,
};

#[cfg(test)]
mod tests;

pub(super) const ROW: &str = "templates";
pub(super) const INPUT_KEY: &str = "settings-templates-input";
pub(super) const ADD_KEY: &str = "settings-templates-add";
pub(super) const BROWSE_KEY: &str = "settings-templates-browse";
pub(super) const ERROR_KEY: &str = "settings-templates-error";
pub(super) const EMPTY_KEY: &str = "settings-templates-empty";
const SCROLL_KEY: &str = "settings-templates-scroll";
const SCROLLBAR_KEY: &str = "settings-templates-scrollbar";

pub(super) struct TemplatesState {
    pub(super) input: TextEdit,
    pub(super) error: Option<String>,
    list_bar: Bar,
    /// The catalog this window listens to, so opening Settings again adds no second listener.
    watched: Weak<TemplateCatalog>,
}

impl TemplatesState {
    pub(super) fn new() -> Self {
        Self {
            input: TextEdit::default(),
            error: None,
            list_bar: settings_bar(),
            watched: Weak::new(),
        }
    }

    pub(super) fn focused(&self) -> bool {
        self.input.focused
    }

    pub(super) fn release_bar(&self) {
        self.list_bar.release();
    }

    pub(super) fn closed(&mut self) {
        self.input.replace_text("");
        self.error = None;
        self.list_bar.release();
    }
}

/// Rebuilds Settings whenever the stored templates change, from any window.
pub(super) fn on_open(app: &mut App) {
    let catalog = app.menu.catalog.clone();
    let state = &mut app.settings_dialog.templates;
    if state
        .watched
        .upgrade()
        .is_some_and(|watched| Rc::ptr_eq(&watched, &catalog))
    {
        return;
    }
    state.watched = Rc::downgrade(&catalog);
    let later = app.settings_dialog.later.downgrade();
    catalog.connect_changed(move || {
        let Some(later) = later.upgrade() else {
            return glib::ControlFlow::Break;
        };
        later.then(|app: &mut App, _| app.settings_dialog.is_open());
        crate::host::queues::wake_pending();
        glib::ControlFlow::Continue
    });
}

pub(super) fn build_section(ctx: PageCtx<'_>) -> Option<El> {
    let enabled = shell::preferences(ctx.app).document_templates;
    let toggle = switch_row(
        ctx,
        RowSpec::new(
            "document-templates",
            "Enable document templates",
            "Show New Document with these templates in the right-click menu.",
        ),
        enabled,
        |app, on, _| shell::saved(app).change(|s| s.document_templates = on),
    );
    let editor = enabled.then(|| editor(ctx)).flatten();
    group_card(&ctx.app.look, vec![toggle, editor])
}

/// The template editor, shown while templates are enabled.
fn editor(ctx: PageCtx<'_>) -> Option<El> {
    let app = ctx.app;
    if !ctx.search.shows_row(app, ROW) {
        return None;
    }
    let look = &app.look;
    let state = &app.settings_dialog.templates;
    let mut content = col()
        .w_full()
        .min_w(0.0)
        .padding(row_pad(app))
        .gap(8.0)
        .child(header_copy(ctx).pb(8.0))
        .child(input_row(ctx, state));
    if let Some(error) = &state.error {
        content = content.child(
            text(error.clone())
                .key(ERROR_KEY)
                .font(fonts::description(look))
                .color(look.kit.c.danger.fg)
                .live_region(LiveRegion::Polite)
                .wrap(),
        );
    }
    let stored = app.menu.catalog.templates();
    content = content.child(templates_list(look, &state.list_bar, &stored));
    ctx.search.row(app, look, ROW, content)
}

fn header_copy(ctx: PageCtx<'_>) -> El {
    let look = &ctx.app.look;
    col()
        .gap(2.0)
        .child(ctx.search.title(
            ctx.app,
            look,
            &tr("Document templates"),
            fonts::title(look),
        ))
        .child(
            text(tr(
                "Files added here appear under New Document in the right-click menu. Strata keeps its own copy, so later changes to the original file do not change the template.",
            ))
            .font(fonts::description(look))
            .color(look.kit.c.text_muted)
            .wrap(),
        )
}

fn input_row(ctx: PageCtx<'_>, state: &TemplatesState) -> El {
    let look = &ctx.app.look;
    let kit = &look.kit;
    let mut field = TextInput::new(&state.input)
        .label(tr("Template file"))
        .placeholder(tr("Path to a file, e.g. ~/Documents/Report.docx"))
        .width(None)
        .invalid(state.error.is_some())
        .on_edit(|app: &mut App| &mut app.settings_dialog.templates.input)
        .on_change(|app: &mut App, _: &mut Tx| {
            app.settings_dialog.templates.error = None;
        })
        .on_key(|app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            let at = Situation::of(app, tx);
            if commands::read(app, ev, &at, tx).untyped().is(ENTER) {
                add_from_input(app);
                return true;
            }
            false
        });
    if let Some(error) = &state.error {
        field = field.description(error.clone());
    }
    let input = entry_surface(look, field.build(&entry_kit(kit)).key(INPUT_KEY));
    let add = form_button(tr("Add"))
        .on_press(|app: &mut App, _: &mut Tx| add_from_input(app))
        .build(kit);
    let add = buttons::on_return(ADD_KEY, action_surface(look, add));
    let browse = form_button(tr("Browse…")).on_press(browse_file).build(kit);
    let browse = buttons::on_return(BROWSE_KEY, action_surface(look, browse));
    if ctx.layout.compact_content {
        col()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .child(input.w_full().min_w(0.0))
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .items_center()
                    .child(browse.grow(1.0))
                    .child(add.grow(1.0)),
            )
    } else {
        row()
            .w_full()
            .min_w(0.0)
            .gap(8.0)
            .items_center()
            .child(input.grow(1.0).min_w(0.0))
            .child(browse)
            .child(add)
    }
}

/// Puts the chosen file's path in the field, as the exclusions editor does, for Add to take.
fn browse_file(app: &mut App, _: &mut Tx) {
    folder_picker::pick_file(app, tr("Choose a template file"), |app, tx, picked| {
        if !app.settings_dialog.is_open() {
            return false;
        }
        let state = &mut app.settings_dialog.templates;
        match picked {
            Ok(Some(path)) => {
                state.error = None;
                state
                    .input
                    .replace_text(general_more::abbreviate_home(&path));
                tx.focus(INPUT_KEY, true);
                true
            }
            Ok(None) => false,
            Err(message) => {
                state.error = Some(message);
                true
            }
        }
    });
}

fn templates_list(look: &Look, list_bar: &Bar, stored: &[Template]) -> El {
    let kit = &look.kit;
    let inner = if stored.is_empty() {
        col().w_full().min_w(0.0).padding(8.0).child(
            text(tr("No templates added."))
                .key(EMPTY_KEY)
                .font(fonts::description(look))
                .color(kit.c.text_muted)
                .wrap(),
        )
    } else {
        let border = kit.alpha(kit.c.std_border, kit.c.std_border.a * 0.35);
        let rows: Vec<El> = stored
            .iter()
            .enumerate()
            .map(|(idx, template)| template_row(look, idx, template, border))
            .collect();
        col().w_full().min_w(0.0).children(rows)
    };
    bounded_list(look, list_bar, (SCROLLBAR_KEY, SCROLL_KEY), inner)
}

fn template_row(look: &Look, idx: usize, template: &Template, border: Color) -> El {
    let c = &look.kit.c;
    let name = file_name(&template.path);
    let label = rust_i18n::t!("Remove template %{name}", name = name).into_owned();
    let stored = template.path.clone();
    let remove = remove_icon_button(look, label, tr("Remove template"))
        .on_press(move |app: &mut App, _: &mut Tx| remove(app, stored.clone()));
    let mut line = row()
        .key(format!("settings-template-row-{idx}"))
        .w_full()
        .min_w(0.0)
        .padding(8.0)
        .gap(9.0)
        .items_center()
        .child(
            icon(look.icon(IconName::File), fonts::icon_size(look, 16.0))
                .color(c.icon_accent)
                .a11y_hidden(),
        )
        .child(
            text(name)
                .font(look.kit.ty.ui)
                .color(c.text_base)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(buttons::on_return(
            format!("settings-template-remove-{idx}"),
            remove,
        ));
    if idx > 0 {
        line = line.border_sides([1.0, 0.0, 0.0, 0.0], border);
    }
    line
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `raw` with a leading `~` standing for `home`.
pub(super) fn expand_home(raw: &str, home: &Path) -> PathBuf {
    match raw.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(raw),
    }
}

fn add_from_input(app: &mut App) {
    let raw = app.settings_dialog.templates.input.text.trim().to_owned();
    if raw.is_empty() {
        return;
    }
    let source = expand_home(&raw, &launch::home_directory());
    in_store(
        app,
        move |dir| templates::add_template(dir, &source).map(drop),
        |app, result| match result {
            Ok(()) => app.settings_dialog.templates.input.replace_text(""),
            Err(AddError::NotAFile) => {
                app.settings_dialog.templates.error = Some(tr("This path is not a file."));
            }
            Err(AddError::Io(error)) => {
                let error = io_error_detail(&error);
                app.settings_dialog.templates.error = Some(
                    rust_i18n::t!("Could not add the template: %{error}", error = error)
                        .into_owned(),
                );
            }
        },
    );
}

fn remove(app: &mut App, stored: PathBuf) {
    in_store(
        app,
        move |dir| templates::remove_template(dir, &stored),
        |app, result: io::Result<()>| {
            if let Err(error) = result {
                let error = io_error_detail(&error);
                app.settings_dialog.templates.error = Some(
                    rust_i18n::t!("Could not remove the template: %{error}", error = error)
                        .into_owned(),
                );
            }
        },
    );
}

/// Runs `work` on the store off the main thread, then `finish` in the window, rescanning
/// the catalog right away so the list does not wait for the folder monitor.
fn in_store<T: Send + 'static>(
    app: &mut App,
    work: impl FnOnce(&Path) -> T + Send + 'static,
    finish: impl FnOnce(&mut App, T) + 'static,
) {
    let catalog = app.menu.catalog.clone();
    let Some(dir) = catalog.dir().map(Path::to_path_buf) else {
        return;
    };
    app.settings_dialog.templates.error = None;
    let later = app.settings_dialog.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let Ok(result) = gio::spawn_blocking(move || work(&dir)).await else {
            return;
        };
        catalog.refresh();
        later.then(move |app: &mut App, _| {
            finish(app, result);
            true
        });
        crate::host::queues::wake_pending();
    });
}
