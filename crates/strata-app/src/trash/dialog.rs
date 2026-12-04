// SPDX-License-Identifier: MIT

use rune::El;
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone};
use strata_core::{
    i18n::{count, tr},
    model::{FileEntry, Location},
};
use strata_kit::{icons::IconName, typography::gtk_ui};

use super::sizes::{
    Reach, entry_kind_summary, item_count_label, metadata_text, reach_description,
    trash_unavailable_reason,
};
use crate::{
    App, shell,
    slots::{Frame, TabKey},
};

/// `DELETE_CONFIRMATION_MAX_ROWS`: more collapse into one line.
pub(super) const MAX_ROWS: usize = 50;
/// Cap the file list height so confirmation warnings stay visible below it.
const LIST_MAX_HEIGHT: f32 = 256.0;
const LIST_RADIUS: f32 = 3.0;
const LIST_FILL_ALPHA: f32 = 0.42;
/// GTK's `.delete-confirmation-files` and `-file`.
const LIST_PAD_Y: f32 = 8.0;
const LIST_PAD_X: f32 = 10.0;
const LIST_GAP: f32 = 3.0;
const ROW_HEIGHT: f32 = 24.0;
const ROW_GAP: f32 = 8.0;
const ROW_ICON: f32 = 16.0;
const METADATA_EM: f32 = 0.82;

/// Why the confirmation asks (`DeleteDialog`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    /// The user asked for a permanent delete, or a delete in the Trash.
    Permanent,
    /// The user asked for the Trash, which this location does not support.
    TrashUnavailable,
    /// 10xer's confirmed Move to Trash (`DeleteDialog::Trash`).
    Trash,
}

/// One confirmation: what it was opened for, and what the size task has said since.
pub(super) struct Confirm {
    pub(super) origin_tab: TabKey,
    pub(super) entries: Vec<FileEntry>,
    pub(super) kind: Kind,
    pub(super) reach: Reach,
    /// The text beside each listed item, in their order.
    pub(super) metadata: Vec<String>,
    /// The summary under the title: the kinds, then the total once it is known.
    pub(super) subtitle: String,
    pub(super) sizing: bool,
    /// The cursor when the dialog opened, to put back if Cancel finds it moved.
    pub(super) cursor: Option<(usize, Location)>,
    /// Told apart from the confirmation before, for the size task's answer.
    pub(super) generation: u64,
}

/// Parameters needed to construct one [`Confirm`] prompt.
pub(super) struct ConfirmSpec {
    pub(super) origin_tab: TabKey,
    pub(super) entries: Vec<FileEntry>,
    pub(super) kind: Kind,
    pub(super) reach: Reach,
    pub(super) generation: u64,
}

impl Confirm {
    pub(super) fn new(spec: ConfirmSpec) -> Self {
        let ConfirmSpec {
            origin_tab,
            entries,
            kind,
            reach,
            generation,
        } = spec;
        let metadata = entries.iter().take(MAX_ROWS).map(metadata_text).collect();
        Self {
            origin_tab,
            subtitle: entry_kind_summary(&entries),
            metadata,
            entries,
            kind,
            reach,
            sizing: kind != Kind::Trash,
            cursor: None,
            generation,
        }
    }

    pub(super) fn needs_size_task(&self) -> bool {
        self.kind != Kind::Trash
            || self
                .entries
                .iter()
                .take(MAX_ROWS)
                .any(|entry| entry.kind == strata_core::model::EntryKind::FileSymbolicLink)
    }

    /// `title_and_confirm_label`.
    fn title_and_confirm(&self) -> (String, String) {
        let items = item_count_label(self.entries.len());
        if self.kind == Kind::Trash {
            return (
                rust_i18n::t!("Move %{value1} to Trash?", value1 = items).into_owned(),
                tr("Move to Trash"),
            );
        }
        let (title, confirm) = match self.reach {
            Reach::Local => (
                rust_i18n::t!("Permanently delete %{value1}?", value1 = items),
                rust_i18n::t!("Permanently delete %{value1}", value1 = items),
            ),
            Reach::Remote => (
                rust_i18n::t!("Delete %{value1} without Trash?", value1 = items),
                rust_i18n::t!("Delete %{value1}", value1 = items),
            ),
        };
        (title.into_owned(), confirm.into_owned())
    }

    /// `paragraphs`.
    fn paragraphs(&self) -> Vec<String> {
        let single = self.entries.len() == 1;
        match self.kind {
            Kind::Trash => vec![tr(if single {
                "This item can be restored from Trash."
            } else {
                "These items can be restored from Trash."
            })],
            Kind::TrashUnavailable => [
                Some(tr("This location doesn't support Trash.")),
                trash_unavailable_reason(&self.entries),
                Some(reach_description(self.reach, single)),
            ]
            .into_iter()
            .flatten()
            .collect(),
            Kind::Permanent => vec![reach_description(self.reach, single)],
        }
    }
}

/// Resolves the catalog icon for a confirmation row, falling back to generic folder/file glyphs.
pub(super) fn entry_art(look: &strata_kit::look::Look, entry: &FileEntry) -> &'static rune::Icon {
    let fallback = if entry.is_directory() {
        IconName::Folder
    } else {
        IconName::File
    };
    look.icon_named(crate::entry_icon::entry_icon(entry))
        .unwrap_or_else(|| look.icon(fallback))
}

/// One listed item: its icon, middle-truncated name described by its path, and its size or kind.
fn item_row(app: &App, index: usize, entry: &FileEntry, metadata: &str) -> El {
    let look = &app.look;
    let ui = look.kit.ty.ui;
    let size = rune::text(metadata.to_owned())
        .key("size")
        .font(gtk_ui(ui, METADATA_EM, ui.weight))
        .color(look.kit.c.text_muted);
    let name = row_name(app, entry)
        .grow(1.0)
        .description(entry.location.display_path());
    row_frame(app, entry, name, size).key(format!("item-{index}"))
}

/// A row's middle-truncated name.
fn row_name(app: &App, entry: &FileEntry) -> El {
    let ui = app.look.kit.ty.ui;
    rune::text(entry.display_name.clone())
        .key("name")
        .font(gtk_ui(ui, 1.0, ui.weight))
        .color(app.look.kit.c.text_base)
        .truncate_middle()
        .min_w(0.0)
}

/// `.delete-confirmation-file`: the item's icon, its name, and what follows the name.
fn row_frame(app: &App, entry: &FileEntry, name: El, rest: El) -> El {
    let look = &app.look;
    let icon = rune::icon(entry_art(look, entry), ROW_ICON)
        .key("icon")
        .color(look.kit.c.icon_accent)
        .a11y_hidden();
    rune::row()
        .w_full()
        .min_h(ROW_HEIGHT)
        .center_y()
        .gap(ROW_GAP)
        .child(icon)
        .child(name)
        .child(rest)
}

/// A restore row: the item's name and, beside it, the wrapped destination it returns to.
pub(super) fn restore_row(app: &App, entry: &FileEntry, destination: &str) -> El {
    let ui = app.look.kit.ty.ui;
    let path = rune::text(destination.to_owned())
        .key("destination")
        .font(gtk_ui(ui, METADATA_EM, ui.weight))
        .color(app.look.kit.c.text_muted)
        .selectable(true)
        .wrap_anywhere()
        .grow(1.0)
        .min_w(0.0)
        .description(destination.to_owned());
    row_frame(app, entry, row_name(app, entry).shrink(), path)
}

/// Keep at least one item row visible when the dialog shrinks under tight height or large text.
pub(super) fn list_min_height(look: &strata_kit::look::Look, has_items: bool) -> f32 {
    if !has_items {
        return 0.0;
    }
    let ui = look.kit.ty.ui;
    let row_height = ROW_HEIGHT.max(gtk_ui(ui, 1.0, ui.weight).line_height);
    (row_height + 2.0 * LIST_PAD_Y).min(LIST_MAX_HEIGHT)
}

/// The listed items in a bounded scrollable container, and a line for those past the first 50.
fn item_list(app: &App, confirm: &Confirm, key: String) -> El {
    let kit = &app.look.kit;
    let mut rows: Vec<El> = confirm
        .entries
        .iter()
        .zip(&confirm.metadata)
        .enumerate()
        .map(|(index, (entry, metadata))| item_row(app, index, entry, metadata))
        .collect();
    let hidden = confirm.entries.len().saturating_sub(MAX_ROWS);
    if hidden > 0 {
        rows.push(
            rune::text(count("more_items", hidden))
                .font(gtk_ui(kit.ty.ui, METADATA_EM, kit.ty.ui.weight))
                .color(kit.c.text_muted),
        );
    }
    list_frame(app, key, rows)
}

/// `.delete-confirmation-list`: the rows in a tinted, bounded scroller.
pub(super) fn list_frame(app: &App, key: String, rows: Vec<El>) -> El {
    let look = &app.look;
    let kit = &look.kit;
    let min_height = list_min_height(look, !rows.is_empty());
    let rows = rune::col()
        .w_full()
        .py(LIST_PAD_Y)
        .px(LIST_PAD_X)
        .gap(LIST_GAP)
        .children(rows);
    let radius = look.round(LIST_RADIUS);
    let fill = kit.alpha(look.fill.highlight, look.fill.highlight.a * LIST_FILL_ALPHA);
    let viewport = rune::col()
        .key(key)
        .w_full()
        .shrink()
        .min_h(min_height)
        .max_h(LIST_MAX_HEIGHT)
        .radius(radius)
        .clip_rounded(radius)
        .fill(fill)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(rows);
    kit.scroll_bar(viewport)
}

pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    super::empty::build(app, frame);
    super::restore::build(app, frame);
    let trash = &app.trash;
    let confirm = trash.confirm.as_ref()?;
    let (title, confirm_label) = confirm.title_and_confirm();
    let focus = match confirm.kind {
        Kind::TrashUnavailable => Focus::Secondary,
        Kind::Permanent | Kind::Trash => Focus::Primary,
    };
    let tone = match confirm.kind {
        Kind::Trash => Tone::Accent,
        Kind::Permanent | Kind::TrashUnavailable => Tone::Danger,
    };
    let loading = confirm.sizing.then(|| tr("Calculating total size…"));
    let key = format!("delete-confirm-{}", confirm.generation);
    let mut dialog = StrataDialog::new(key.clone(), title, super::cancelled)
        .open(trash.open)
        .subtitle(confirm.subtitle.clone())
        .icon(IconName::Trash)
        .tone(tone)
        .loading(loading)
        .flex_body(true)
        .child(item_list(app, confirm, format!("{key}-items")));
    for paragraph in confirm.paragraphs() {
        dialog = dialog.message(paragraph);
    }
    dialog = dialog
        .secondary(tr("Cancel"), super::cancelled)
        .primary(confirm_label, super::confirmed)
        .initial_focus(focus)
        .default_button(false)
        .close_label(tr("Close dialog"))
        .width(MESSAGE_WIDTH);
    // The keyboard goes back to the listing (`remember_modal_focus_for_listing`).
    if let Some(view) = shell::view_focus(app) {
        dialog = dialog.return_focus(view);
    }
    dialog.build(&app.look, frame.layer);
    None
}

#[cfg(test)]
mod tests;
