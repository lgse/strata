// SPDX-License-Identifier: MIT

use std::{borrow::Cow, rc::Rc};

use rune::{Cursor, El, Tx, col, el, icon, row, spacer, text};
use strata_core::model::{FolderSort, NameComparison, SortDirection, SortKey, ViewPreferences};
use strata_desktop::settings::folder_sort_policy::{self, DefaultSort};
use strata_kit::{icons::IconName, look::Look, typography};
use strata_plugin_ir::ColumnSortDir;

use super::{Open, close, plugin};
use crate::{
    App, buttons, folder_views,
    plugins::ComposedColumn,
    popover::{Kind, Plain},
    shell,
    slots::Frame,
};

pub(super) const SURFACE: &str = "sort-menu";
const NATURAL: &str = "sort-natural";
const ALPHABETICAL: &str = "sort-alphabetical";
const CASE_SENSITIVE: &str = "sort-case-sensitive";
const FOLDERS_FIRST: &str = "sort-folders-first";
const HIDDEN_LAST: &str = "sort-hidden-last";
const MAKE_DEFAULT: &str = "sort-make-default";
const RESET: &str = "sort-reset";

pub(super) const FIELDS: [(&str, SortKey, &str); 10] = [
    ("Name", SortKey::Name, "sort-field-name"),
    ("Size", SortKey::Size, "sort-field-size"),
    ("Modified", SortKey::Modified, "sort-field-modified"),
    ("Type", SortKey::Type, "sort-field-type"),
    ("Extension", SortKey::Extension, "sort-field-extension"),
    ("Created", SortKey::Created, "sort-field-created"),
    ("Duration", SortKey::Duration, "sort-field-duration"),
    ("Dimensions", SortKey::Dimensions, "sort-field-dimensions"),
    ("Device order", SortKey::DeviceOrder, "sort-field-device"),
    ("Recency", SortKey::Recency, "sort-field-recency"),
];

fn plugin_row_key(column_id: &str) -> String {
    format!("sort-field-{column_id}")
}

/// What the menu shows for its column: the column's sort, and which rows are live.
struct Shown {
    prefs: ViewPreferences,
    fields: Vec<(&'static str, SortKey, &'static str)>,
    plugin_columns: Vec<ComposedColumn>,
    active_plugin_column: Option<String>,
    is_recent: bool,
    make_default: bool,
    reset: bool,
}

impl Shown {
    fn of(app: &App, open: &Open) -> Self {
        let browser = &app.browser;
        let active_plugin = plugin::active_for(app, open.depth);
        let mut prefs = if active_plugin.is_some() {
            browser
                .requested_column_preferences(open.depth)
                .unwrap_or_default()
        } else {
            browser.column_preferences(open.depth).unwrap_or_default()
        };
        if let Some(active) = active_plugin
            && let Some(comparison) = active.name_comparison
        {
            prefs.name_comparison = comparison;
        }
        let location = browser.location_at(open.depth);
        let is_recent = location.as_ref().is_some_and(|at| at.is_recent_root());
        let fields = FIELDS
            .into_iter()
            .filter(|(_, key, _)| match key {
                SortKey::DeviceOrder => location
                    .as_ref()
                    .is_some_and(|at| at.is_camera_photo_root()),
                SortKey::Recency => is_recent,
                _ => true,
            })
            .collect();
        let plugin_columns = plugin::sortable_columns_for(app, open.depth);
        let active_plugin_column = active_plugin.map(|active| active.column_id.as_str().to_owned());
        let folder_sort = browser.folder_sort_at(open.depth);
        let make_default = active_plugin_column.is_none()
            && folder_sort != FolderSort::Unremembered
            && prefs.sort_key.stored_name().is_some()
            && prefs.sort_options() != browser.preferences().sort_options();
        Self {
            prefs,
            fields,
            plugin_columns,
            active_plugin_column,
            is_recent,
            make_default,
            reset: matches!(folder_sort, FolderSort::Saved(..)),
        }
    }

    fn names_live(&self) -> bool {
        self.active_plugin_column.is_some()
            || !matches!(
                self.prefs.sort_key,
                SortKey::Unsorted | SortKey::DeviceOrder | SortKey::Recency
            )
    }

    fn sections_live(&self) -> bool {
        !self.is_recent
            && (self.active_plugin_column.is_some() || self.prefs.sort_key != SortKey::Recency)
    }

    /// The rows the keys move through, in order: the sensitive ones that show.
    fn stops(&self) -> Vec<Cow<'static, str>> {
        let mut stops: Vec<Cow<'static, str>> = self
            .fields
            .iter()
            .map(|(_, _, key)| Cow::Borrowed(*key))
            .collect();
        stops.extend(
            self.plugin_columns
                .iter()
                .map(|col| Cow::Owned(plugin_row_key(&col.column_id))),
        );
        if self.names_live() {
            stops.extend([
                Cow::Borrowed(NATURAL),
                Cow::Borrowed(ALPHABETICAL),
                Cow::Borrowed(CASE_SENSITIVE),
            ]);
        }
        if self.sections_live() {
            stops.extend([Cow::Borrowed(FOLDERS_FIRST), Cow::Borrowed(HIDDEN_LAST)]);
        }
        stops.extend(self.make_default.then_some(Cow::Borrowed(MAKE_DEFAULT)));
        stops.extend(self.reset.then_some(Cow::Borrowed(RESET)));
        stops
    }
}

/// The menu's rows the keys move through, in order; none while it is closed.
pub(super) fn stops(app: &App) -> Vec<Cow<'static, str>> {
    app.sort
        .open
        .as_ref()
        .map_or_else(Vec::new, |open| Shown::of(app, open).stops())
}

/// The menu's surface, in the layer while it is open.
pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) {
    let Some(open) = app.sort.open.as_ref() else {
        return;
    };
    let shown = Shown::of(app, open);
    let look = &app.look;
    let labels = &app.sort.labels;
    let prefs = shown.prefs;
    let builtin_active = shown.active_plugin_column.is_none();
    let mut body = col()
        .min_w(0.0)
        .items_stretch()
        .padding(look.space.sm)
        .gap(look.space.xxs)
        .child(heading(look, &labels.sort_by))
        .children(shown.fields.iter().map(|(_, key, row_key)| {
            let row = field_row(app, *key, row_key);
            option(
                look,
                Row {
                    checked: builtin_active && prefs.sort_key == *key,
                    ..row
                },
            )
        }));
    if !shown.plugin_columns.is_empty() {
        body = body
            .child(separator(look))
            .children(shown.plugin_columns.iter().map(|col| {
                let checked = shown.active_plugin_column.as_deref() == Some(col.column_id.as_str());
                option(look, plugin_field_row(col, checked))
            }));
    }
    body = body
        .child(separator(look))
        .child(heading(look, &labels.name_order))
        .children(name_rows(app, &shown))
        .child(separator(look))
        .children(section_rows(app, &shown));
    if shown.make_default || shown.reset {
        body = body
            .child(separator(look))
            .children(default_rows(app, &shown));
    }
    let plain = Plain {
        key: SURFACE,
        anchor: open.anchor.clone(),
        kind: Kind::Menu,
        label: labels.choose.clone(),
        min_width: 300.0,
        stops: shown.stops(),
        own_arrows: &[],
        listing: shell::view_focus(app),
        viewports: shell::listing_viewports(app),
        close,
        parent: None,
    };
    plain.build(look, body, frame);
}

fn field_row(app: &App, key: SortKey, row_key: &'static str) -> Row {
    let description =
        (key == SortKey::DeviceOrder).then(|| app.sort.labels.device_order_description.clone());
    Row {
        key: Cow::Borrowed(row_key),
        role: "menuitemradio",
        name: app.sort.labels.field(key).to_owned(),
        description,
        checked: false,
        sensitive: true,
        press: Rc::new(move |app, tx| field(app, key, tx)),
    }
}

fn plugin_field_row(col: &ComposedColumn, checked: bool) -> Row {
    let col_owned = col.clone();
    Row {
        key: Cow::Owned(plugin_row_key(&col.column_id)),
        role: "menuitemradio",
        name: col.title.clone(),
        description: None,
        checked,
        sensitive: true,
        press: Rc::new(move |app, tx| {
            let Some(depth) = depth(app) else {
                return;
            };
            let direction = match col_owned.default_sort_dir {
                ColumnSortDir::Asc => SortDirection::Ascending,
                ColumnSortDir::Desc => SortDirection::Descending,
            };
            plugin::activate(app, depth, &col_owned, direction, tx);
        }),
    }
}

fn name_rows(app: &App, shown: &Shown) -> Vec<El> {
    let labels = &app.sort.labels;
    let comparison = shown.prefs.name_comparison;
    let live = shown.names_live();
    let row = |key: &'static str, role, name, checked, press: fn(&mut App, &mut Tx)| Row {
        key: Cow::Borrowed(key),
        role,
        name,
        description: None,
        checked,
        sensitive: live,
        press: Rc::new(press),
    };
    vec![
        option(
            &app.look,
            row(
                NATURAL,
                "menuitemradio",
                labels.natural.clone(),
                comparison.natural,
                |app, tx| {
                    names(app, |comparison| comparison.natural = true, tx);
                },
            ),
        ),
        option(
            &app.look,
            row(
                ALPHABETICAL,
                "menuitemradio",
                labels.alphabetical.clone(),
                !comparison.natural,
                |app, tx| {
                    names(app, |comparison| comparison.natural = false, tx);
                },
            ),
        ),
        option(
            &app.look,
            row(
                CASE_SENSITIVE,
                "menuitemcheckbox",
                labels.case_sensitive.clone(),
                comparison.case_sensitive,
                |app, tx| {
                    names(
                        app,
                        |comparison| comparison.case_sensitive = !comparison.case_sensitive,
                        tx,
                    );
                },
            ),
        ),
    ]
}

fn section_rows(app: &App, shown: &Shown) -> Vec<El> {
    let labels = &app.sort.labels;
    let row = |key: &'static str, name: &str, checked, press: fn(&mut App, &mut Tx)| Row {
        key: Cow::Borrowed(key),
        role: "menuitemcheckbox",
        name: name.to_owned(),
        description: None,
        checked,
        sensitive: shown.sections_live(),
        press: Rc::new(press),
    };
    vec![
        option(
            &app.look,
            row(
                FOLDERS_FIRST,
                &labels.folders_first,
                shown.prefs.folders_first,
                folders_first,
            ),
        ),
        option(
            &app.look,
            row(
                HIDDEN_LAST,
                &labels.hidden_last,
                shown.prefs.hidden_last,
                hidden_last,
            ),
        ),
    ]
}

fn default_rows(app: &App, shown: &Shown) -> Vec<El> {
    let labels = &app.sort.labels;
    let row = |key: &'static str, name, press: fn(&mut App, &mut Tx)| Row {
        key: Cow::Borrowed(key),
        role: "menuitem",
        name,
        description: None,
        checked: false,
        sensitive: true,
        press: Rc::new(press),
    };
    let mut rows = Vec::new();
    if shown.make_default {
        rows.push(option(
            &app.look,
            row(MAKE_DEFAULT, labels.make_default.clone(), make_default),
        ));
    }
    if shown.reset {
        rows.push(option(&app.look, row(RESET, labels.reset.clone(), reset)));
    }
    rows
}

type PressFn = Rc<dyn Fn(&mut App, &mut Tx)>;

/// A row: a frameless button with its role, its name, and a check at its right while on.
struct Row {
    key: Cow<'static, str>,
    role: &'static str,
    name: String,
    description: Option<String>,
    checked: bool,
    sensitive: bool,
    press: PressFn,
}

fn option(look: &Look, row_of: Row) -> El {
    let kit = &look.kit;
    let name = row_of.name;
    let checked = row_of.checked;
    let check = look.icon(IconName::Check);
    let press = row_of.press;
    let min_h = look
        .frame
        .control
        .max(typography::line_of(kit.ty.ui_medium) + 2.0 * look.space.xs);
    let mut built = row()
        .w_full()
        .min_w(0.0)
        .min_h(min_h)
        .px(look.space.md)
        .py(look.space.xs)
        .gap(look.space.md)
        .items_center()
        .radius(kit.radius.md)
        .role(row_of.role)
        .label(name.clone())
        .child(
            text(name)
                .font(kit.ty.ui_medium)
                .color(kit.c.text_base)
                .shrink()
                .min_w(0.0)
                .truncate()
                .a11y_hidden(),
        );
    if checked {
        built = built.child(spacer().a11y_hidden()).child(
            icon(check, look.icon_size.md)
                .color(kit.c.text_base)
                .a11y_hidden(),
        );
    }
    if row_of.role != "menuitem" {
        built = built.checked(checked);
    }
    if let Some(description) = row_of.description {
        built = built.description(description);
    }
    let built = if row_of.sensitive {
        built
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover(kit.c.hover)
            .press(kit.c.pressed)
            .focus_ring(2.0, -2.0, kit.alpha(kit.c.border_focus, 0.6))
            .on_press(move |app: &mut App, tx: &mut Tx| press(app, tx))
    } else {
        built.disabled(true).layer_opacity(0.5)
    };
    buttons::on_return(row_of.key.into_owned(), built)
}

fn heading(look: &Look, words: &str) -> El {
    text(words.to_owned())
        .font(look.ty.heading)
        .color(look.kit.c.text_muted)
        .shrink()
        .min_w(0.0)
        .truncate()
        .px(look.space.sm)
        .py(look.space.xs)
}

fn separator(look: &Look) -> El {
    el().role("separator")
        .w_full()
        .h(1.0)
        .my(look.space.xxs)
        .fill(look.kit.c.border_base)
}

/// The depth of the column the open menu sorts.
fn depth(app: &App) -> Option<usize> {
    app.sort.open.as_ref().map(|open| open.depth)
}

fn field(app: &mut App, key: SortKey, tx: &mut Tx) {
    let Some(depth) = depth(app) else {
        return;
    };
    let had_plugin = plugin::active_for(app, depth).is_some();
    plugin::clear_at(app, depth, tx);
    let browser = app.browser.clone();
    let active = !had_plugin
        && browser
            .column_preferences(depth)
            .is_some_and(|prefs| prefs.sort_key == key);
    if active {
        browser.set_sort_key(depth, SortKey::Unsorted);
    } else {
        browser.set_sort(depth, key, key.natural_direction());
    }
}

fn names(app: &mut App, change: fn(&mut NameComparison), tx: &mut Tx) {
    let Some(depth) = depth(app) else {
        return;
    };
    let browser = app.browser.clone();
    let mut comparison = plugin::active_for(app, depth)
        .and_then(|active| active.name_comparison)
        .unwrap_or_else(|| {
            browser
                .requested_column_preferences(depth)
                .unwrap_or_default()
                .name_comparison
        });
    change(&mut comparison);
    browser.set_name_comparison(depth, comparison);
    if !plugin::set_name_comparison(app, depth, comparison, tx) {
        plugin::sync_all(app, false, tx);
    }
}

fn folders_first(app: &mut App, tx: &mut Tx) {
    if let Some(depth) = depth(app) {
        app.browser.clone().toggle_folders_first(depth);
        plugin::sync_all(app, false, tx);
    }
}

fn hidden_last(app: &mut App, tx: &mut Tx) {
    if let Some(depth) = depth(app) {
        app.browser.clone().toggle_hidden_last(depth);
        plugin::sync_all(app, false, tx);
    }
}

fn make_default(app: &mut App, tx: &mut Tx) {
    let Some(depth) = depth(app) else {
        return;
    };
    let browser = app.browser.clone();
    let Some(options) = browser
        .requested_column_preferences(depth)
        .map(|prefs| prefs.sort_options())
    else {
        return;
    };
    let mut set = DefaultSort::Unstorable;
    shell::saved(app).change(|settings| {
        set = folder_sort_policy::set_default_sort_options(settings, options);
    });
    let DefaultSort::Stored(prune) = set else {
        return;
    };
    let mut defaults = browser.preferences();
    defaults.set_sort_options(options);
    shell::sync_default_preferences(app, defaults);
    if let Some(prune) = prune {
        folder_views::change_sorts(app, |views| prune.apply(views), tx);
    }
    super::focus_surface(app, tx);
}

fn reset(app: &mut App, tx: &mut Tx) {
    let Some(depth) = depth(app) else {
        return;
    };
    plugin::clear_at(app, depth, tx);
    let browser = app.browser.clone();
    let Some(location) = browser.location_at(depth) else {
        return;
    };
    let settings = shell::preferences(app);
    if let Some(forgotten) = folder_sort_policy::forget_folder_sort(settings, &location) {
        folder_views::change_sorts(app, |views| forgotten.apply(views), tx);
    }
    browser.restore_default_sort(depth, browser.preferences().sort_options());
    super::focus_surface(app, tx);
}
