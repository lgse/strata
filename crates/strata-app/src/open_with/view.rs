// SPDX-License-Identifier: MIT

use std::sync::Arc;

use gio::prelude::*;
use rune::{
    Color, Cursor, El, ImageCache, KeyEvent, ScrollSpec, SurfaceFit, TextEdit, TextStyle, Tx, col,
    el, icon, row, text,
};
use strata_components::contract::search_fold;
use strata_components::controls::form_check::FormCheck;
use strata_components::controls::text_field::text_input;
use strata_components::dialog::{Focus, StrataDialog};
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look, typography::gtk_ui};

use super::{
    ChooserSpec, OpenWithContext,
    icons::{IconSpec, IconStore},
};
use crate::{App, shell, slots::Frame};

/// GTK's `.open-with-dialog`: 480 × 460 inside a 1 px border.
const WIDTH: f32 = 482.0;
const HEIGHT: f32 = 462.0;
const FRAME_RADIUS: f32 = 6.0;
const SEARCH_HEIGHT: f32 = 40.0;
const SEARCH_PAD_X: f32 = 8.0;
const SEARCH_GAP: f32 = 6.0;
const SEARCH_ICON: f32 = 16.0;
const SEARCH_MARGIN: f32 = 8.0;
const LIST_PAD: f32 = 3.0;
const ROW_HEIGHT: f32 = 44.0;
const ROW_PAD_X: f32 = 8.0;
const ROW_PAD_Y: f32 = 4.0;
const ROW_GAP: f32 = 10.0;
const ROW_MARGIN: f32 = 2.0;
const ROW_RADIUS: f32 = 5.0;
pub(super) const APP_ICON: f32 = 22.0;
const SMALL_EM: f32 = 0.846_154;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AppSection {
    Recent,
    Recommended,
    Other,
}

impl AppSection {
    const ALL: [Self; 3] = [Self::Recent, Self::Recommended, Self::Other];

    fn title(self) -> &'static str {
        match self {
            Self::Recent => "Recently Used",
            Self::Recommended => "Recommended Applications",
            Self::Other => "Other Applications",
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::Recommended => "recommended",
            Self::Other => "other",
        }
    }
}

pub(super) struct AppEntry {
    pub(super) app: gio::AppInfo,
    pub(super) icon: Option<IconSpec>,
    pub(super) display_name: String,
    pub(super) description: Option<String>,
    pub(super) section: AppSection,
    pub(super) haystack: String,
}

impl AppEntry {
    fn new(app: gio::AppInfo, section: AppSection) -> Self {
        let icon = IconSpec::from_app(&app);
        let display_name = app.display_name().to_string();
        let description = app.description().map(|value| value.to_string());
        let haystack = format!(
            "{} {} {} {} {}",
            display_name,
            app.name(),
            description.as_deref().unwrap_or_default(),
            app.executable().unwrap_or_default().to_string_lossy(),
            app.id().unwrap_or_default(),
        );
        let haystack = search_fold(&haystack);
        Self {
            app,
            icon,
            display_name,
            description,
            section,
            haystack,
        }
    }
}

pub(super) struct Form {
    pub(super) generation: u64,
    pub(super) files: Vec<gio::File>,
    pub(super) content_types: Vec<String>,
    pub(super) entries: Vec<AppEntry>,
    pub(super) context: OpenWithContext,
    pub(super) search: TextEdit,
    pub(super) selected: Option<usize>,
    pub(super) always_use: bool,
}

impl Form {
    pub(super) fn new(generation: u64, spec: ChooserSpec) -> Self {
        let ChooserSpec {
            files,
            content_types,
            choices,
            context,
        } = spec;
        let mut entries = Vec::new();
        for (section, apps) in [
            (AppSection::Recent, choices.recent),
            (AppSection::Recommended, choices.recommended),
            (AppSection::Other, choices.other),
        ] {
            entries.extend(apps.into_iter().map(|app| AppEntry::new(app, section)));
        }
        let has_apps = !entries.is_empty();
        let mut search = TextEdit::new("");
        search.focused = has_apps;
        Self {
            generation,
            files,
            content_types,
            entries,
            context,
            search,
            selected: has_apps.then_some(0),
            always_use: false,
        }
    }

    pub(super) fn has_apps(&self) -> bool {
        !self.entries.is_empty()
    }

    pub(super) fn field_focused(&self) -> bool {
        self.has_apps() && self.search.focused
    }

    pub(super) fn filtered_indices(&self) -> Vec<usize> {
        let query = search_fold(self.search.text.trim());
        (0..self.entries.len())
            .filter(|&index| query.is_empty() || self.entries[index].haystack.contains(&query))
            .collect()
    }

    pub(super) fn sync_selection(&mut self) {
        let visible = self.filtered_indices();
        if visible.is_empty() {
            self.selected = None;
        } else if self.selected.is_none_or(|sel| !visible.contains(&sel)) {
            self.selected = Some(visible[0]);
        }
    }

    pub(super) fn step_selection(&mut self, down: bool) -> Option<usize> {
        let visible = self.filtered_indices();
        let current = self.selected?;
        let pos = visible.iter().position(|&idx| idx == current)?;
        let next = if down {
            visible.get(pos + 1).copied().unwrap_or(current)
        } else if pos > 0 {
            visible[pos - 1]
        } else {
            current
        };
        self.selected = Some(next);
        Some(next)
    }
}

pub(super) fn dialog_key(generation: u64) -> String {
    format!("open-with-{generation}")
}

pub(super) fn search_key(generation: u64) -> String {
    format!("open-with-{generation}-search")
}

pub(super) fn row_key(generation: u64, index: usize) -> String {
    format!("open-with-{generation}-app-{index}")
}

pub(super) fn icon_key(generation: u64, index: usize) -> String {
    format!("open-with-{generation}-app-{index}-icon")
}

struct RowIcons<'a> {
    store: &'a IconStore,
    cache: Option<&'a Arc<ImageCache>>,
    scale: f32,
}

pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let state = &app.open_with;
    let form = state.form.as_ref()?;
    let icons = RowIcons {
        store: &state.icons,
        cache: app.window.image_cache(),
        scale: frame.cx.env().scale,
    };
    let key = dialog_key(form.generation);
    let close_key = format!("{key}-close");
    let subtitle = tr(if form.files.len() == 1 {
        "Choose an application to open this item"
    } else {
        "Choose an application to open these items"
    });
    let has_apps = form.has_apps();
    let visible = form.filtered_indices();
    let has_matches = !visible.is_empty();
    let initial = if has_apps {
        Focus::First
    } else {
        Focus::Secondary
    };
    let mut dialog = StrataDialog::new(key, tr("Open With"), super::cancel)
        .on_dismiss_tx(move |app: &mut App, tx: &mut Tx| {
            super::dismiss_or_clear_search(app, tx, &close_key);
        })
        .open(state.open)
        .subtitle(subtitle)
        .icon(IconName::Open)
        .width(WIDTH)
        .height(HEIGHT)
        .flex_body(true)
        .children(body(&app.look, &icons, form, &visible))
        .secondary(tr("Cancel"), super::cancel)
        .primary_tx(tr("Open"), super::submit)
        .primary_enabled(has_apps && has_matches)
        .initial_focus(initial)
        .close_label(tr("Close dialog"));
    if has_apps && !form.content_types.is_empty() {
        let (check, width) = always_use_check(&app.look, form);
        dialog = dialog.footer_start(check, width);
    }
    if let Some(view) = shell::view_focus(app) {
        dialog = dialog.return_focus(view);
    }
    dialog.build(&app.look, frame.layer);
    None
}

fn body(look: &Look, icons: &RowIcons<'_>, form: &Form, visible: &[usize]) -> Vec<El> {
    if !form.has_apps() {
        return vec![empty_message(look, &tr(form.context.empty_message()))];
    }
    let search = col()
        .w_full()
        .pb(SEARCH_MARGIN)
        .child(search_field(look, form));
    let rest = if visible.is_empty() {
        empty_message(look, &tr("No matching applications were found."))
    } else {
        app_list(look, icons, form, visible)
    };
    vec![search, rest]
}

/// GTK's `.open-with-empty`, centred in the space the list would take.
fn empty_message(look: &Look, message: &str) -> El {
    col().w_full().grow(1.0).py(24.0).px(12.0).center().child(
        text(message.to_owned())
            .label(message.to_owned())
            .font(font(look, 1.0, look.kit.ty.ui.weight))
            .color(look.kit.c.text_muted)
            .align(rune::Align::Center)
            .wrap(),
    )
}

fn always_use_check(look: &Look, form: &Form) -> (El, f32) {
    let label = tr(if form.content_types.len() > 1 {
        "Always use for these file types"
    } else {
        "Always use for this file type"
    });
    let width = FormCheck::<App>::natural_width(look, &label);
    let check = FormCheck::new(form.always_use, label)
        .on_toggle_tx(|app: &mut App, _: &mut Tx| super::toggle_always_use(app))
        .build(look)
        .key(format!("open-with-{}-always-use", form.generation));
    (check, width)
}

fn font(look: &Look, em: f32, weight: f32) -> TextStyle {
    gtk_ui(look.kit.ty.ui, em, weight)
}

/// GTK's `.open-with-search` and `.open-with-scroll` frame: a faint well with a faint border.
fn well(look: &Look, el: El) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    el.radius(look.round(FRAME_RADIUS))
        .fill(kit.alpha(c.bg_base, c.bg_base.a * 0.42))
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.28))
        .border_layout()
}

fn search_field(look: &Look, form: &Form) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let key = search_key(form.generation);
    let label = tr("Search applications…");
    let input = text_input(&form.search, font(look, 1.0, kit.ty.ui.weight))
        .single_line()
        .key(key.clone())
        .label(label.clone())
        .placeholder(label, c.text_muted)
        .color(c.text_base)
        .caret(c.text_base, kit.selection())
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .on_edit(|app: &mut App| &mut app.open_with.form.as_mut().expect("open-with form").search)
        .on_input_change(|app: &mut App, _: &mut Tx| super::search_changed(app))
        .on_input_key(super::search_key_pressed);
    let frame = well(
        look,
        row()
            .key(format!("{key}-frame"))
            .role("textbox")
            .w_full()
            .h(SEARCH_HEIGHT)
            .px(SEARCH_PAD_X)
            .gap(SEARCH_GAP)
            .items_center()
            .min_w(0.0)
            .child(
                icon(look.icon(IconName::Search), SEARCH_ICON)
                    .color(c.text_muted)
                    .a11y_hidden(),
            )
            .child(input),
    );
    if form.search.focused {
        frame
            .border(1.0, c.bg_accent)
            .outline(2.0, -2.0, kit.alpha(c.bg_accent, 0.3))
    } else {
        frame
    }
}

fn app_list(look: &Look, icons: &RowIcons<'_>, form: &Form, visible: &[usize]) -> El {
    let mut rows = Vec::new();
    for section in AppSection::ALL {
        let indices: Vec<usize> = visible
            .iter()
            .copied()
            .filter(|&idx| form.entries[idx].section == section)
            .collect();
        if indices.is_empty() {
            continue;
        }
        rows.push(section_heading(look, form.generation, section));
        rows.push(
            col()
                .role("none")
                .focus_group()
                .w_full()
                .gap(ROW_MARGIN)
                .pb(ROW_MARGIN)
                .children(
                    indices
                        .into_iter()
                        .map(|index| app_row(look, icons, form, index)),
                ),
        );
    }
    well(
        look,
        col()
            .key(format!("open-with-{}-scroll", form.generation))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(
                col()
                    .key(format!("open-with-{}-list", form.generation))
                    .role("listbox")
                    .label(tr("Applications"))
                    .w_full()
                    .padding(LIST_PAD)
                    .children(rows),
            ),
    )
}

/// GTK's `.open-with-heading-row`: 8 px above, 3 px below, the heading small, bold and dim.
fn section_heading(look: &Look, generation: u64, section: AppSection) -> El {
    let title = tr(section.title());
    row()
        .key(format!("open-with-{generation}-heading-{}", section.slug()))
        .role("listitem")
        .focusable(false)
        .w_full()
        .px(6.0)
        .pt(8.0)
        .pb(3.0)
        .child(
            text(title.clone())
                .label(title)
                .font(font(look, SMALL_EM, 700.0))
                .color(look.kit.c.text_muted)
                .truncate(),
        )
}

fn app_labels(look: &Look, entry: &AppEntry) -> El {
    let c = &look.kit.c;
    let mut labels = col().grow(1.0).shrink().min_w(0.0).child(
        text(entry.display_name.clone())
            .font(font(look, 1.0, 600.0))
            .color(c.text_base)
            .truncate()
            .a11y_hidden(),
    );
    if let Some(desc) = entry
        .description
        .as_deref()
        .filter(|value| !value.is_empty() && *value != entry.display_name)
    {
        labels = labels.child(
            text(desc.to_owned())
                .font(font(look, SMALL_EM, look.kit.ty.ui.weight))
                .color(c.text_muted)
                .truncate()
                .a11y_hidden(),
        );
    }
    labels
}

/// GTK's `.open-with-row`: accent washes for hover, press and selection.
fn app_row(look: &Look, icons: &RowIcons<'_>, form: &Form, index: usize) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let entry = &form.entries[index];
    let is_selected = form.selected == Some(index);
    let fill = if is_selected {
        kit.alpha(c.bg_accent, 0.2)
    } else {
        Color::TRANSPARENT
    };
    let mut item = row()
        .key(row_key(form.generation, index))
        .role("option")
        .label(entry.display_name.clone())
        .focus_selected(is_selected)
        .w_full()
        .min_h(ROW_HEIGHT)
        .px(ROW_PAD_X)
        .py(ROW_PAD_Y)
        .gap(ROW_GAP)
        .items_center()
        .radius(look.round(ROW_RADIUS))
        .fill(fill)
        .press_fill(kit.alpha(c.bg_accent, 0.24))
        .focus_ring(2.0, -2.0, c.bg_accent)
        .cursor(Cursor::Pointer)
        .child(app_icon(
            look,
            icons,
            entry,
            icon_key(form.generation, index),
        ))
        .child(app_labels(look, entry))
        .on_press(move |app: &mut App, tx: &mut Tx| super::select_row(app, index, tx))
        .on_double_press(move |app: &mut App| super::activate_row(app, index))
        .on_key(move |app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            super::list_key_pressed(app, index, ev, tx)
        })
        .focusable(is_selected);
    if !is_selected {
        item = item.hover_fill(kit.alpha(c.bg_accent, 0.12));
    }
    if let Some(desc) = &entry.description {
        item = item.description(desc.clone());
    }
    item
}

fn app_icon(look: &Look, icons: &RowIcons<'_>, entry: &AppEntry, key: String) -> El {
    let size = APP_ICON;
    let fallback = || {
        icon(look.icon(IconName::FileCode), size)
            .key(key.clone())
            .color(look.kit.c.text_base)
            .a11y_hidden()
    };
    let Some(spec) = entry.icon.as_ref() else {
        return fallback();
    };
    let image = icons.store.resolve(icons.cache, spec, size, icons.scale);
    if image.error().is_some() {
        return fallback();
    }
    let tile = el()
        .key(key)
        .size(size, size)
        .pixels_fit(image.pixels(), SurfaceFit::Fit)
        .a11y_hidden();
    if image.size().is_some() {
        tile.role("image")
    } else {
        tile
    }
}
