// SPDX-License-Identifier: MIT

pub mod data;
mod palette;
pub mod views;

use rune::{Cx, El, KeyEvent, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant};
use strata_components::collection::element::CollectionState;
use strata_components::collection::selection::{CursorGone, Listing, SyncRule};
use strata_components::columns::{ColumnsState, Focus, Opening};
use strata_components::contract::{EntryId, EntrySource, ListSource};
use strata_components::icons_grid::IconsGridState;
use strata_components::list_table::{
    ColumnId, ColumnLayout, ColumnWidths, ListTableState, SortDir,
};
use strata_components::scroll::Autoscroll;
use strata_components::thumbnails::{ThumbnailStore, ViewerId};
use strata_kit::look::Look;
use strata_kit::shape::LookParams;
use strata_kit::theme;
use strata_plugin_ir::ItemBadgeStyle;

use crate::scenes::k1;
use crate::{Gallery, Scene};
use data::{DemoColumns, SELECTED_COLUMN_ID, SELECTED_LIST_ID, SortField, build_repo_source};
use palette::build_matrix_body;
use views::{
    COLUMNS_KEY, ICONS_SCOPE, LIST_SCOPE, build_columns_view, build_footer_bar, build_header_bar,
    build_icons_grid, build_list_table, columns_view, icons_grid, list_collection, list_table,
};

/// Active showcase layout on the Annotations page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Matrix,
    List,
    Icons,
    Columns,
}

const THEME_PRESETS: [(&str, Option<k1::Shown>, bool); 4] = [
    ("Light", None, false),
    ("Dark", None, true),
    (
        "Tokyo Night",
        Some(k1::Shown::Bundled(theme::DEFAULT_ID)),
        true,
    ),
    (
        "Atelier Dune Light",
        Some(k1::Shown::Bundled("atelier-dune-light")),
        false,
    ),
];

/// State owned by the Item Annotations showcase page.
pub struct Demo {
    pub mode: Mode,
    pub chip_style: ItemBadgeStyle,
    pub sort_field: SortField,
    pub sort_dir: SortDir,
    pub list_source: ListSource,
    pub list_coll: CollectionState,
    pub list_table: ListTableState,
    pub list_layout: ColumnLayout,
    pub list_widths: ColumnWidths,
    pub icons_coll: CollectionState,
    pub icons_grid: IconsGridState,
    pub columns_sources: DemoColumns,
    pub columns_state: ColumnsState,
    pub thumbs: ThumbnailStore,
    pub viewer: ViewerId,
    pub version: u64,
    pub status: String,
    pub theme_index: usize,
    initialized: bool,
}

impl Default for Demo {
    fn default() -> Self {
        let mut thumbs = ThumbnailStore::default();
        let viewer = thumbs.viewer();
        let sort_field = SortField::GitStatus;
        let sort_dir = SortDir::Descending;
        let list_source = build_repo_source(sort_field, sort_dir);
        let list_layout = ColumnLayout::new([
            ColumnId::new("name"),
            ColumnId::new("git-status"),
            ColumnId::new("size"),
        ]);
        let mut list_coll = CollectionState::new();
        let mut icons_coll = CollectionState::new();
        select_entry(&list_source, &mut list_coll, SELECTED_LIST_ID);
        select_entry(&list_source, &mut icons_coll, SELECTED_LIST_ID);

        Self {
            mode: Mode::Matrix,
            chip_style: ItemBadgeStyle::Icon,
            sort_field,
            sort_dir,
            list_source,
            list_coll,
            list_table: ListTableState::new(),
            list_layout,
            list_widths: ColumnWidths::default(),
            icons_coll,
            icons_grid: IconsGridState::new(),
            columns_sources: DemoColumns::default(),
            columns_state: ColumnsState::new(COLUMNS_KEY, Autoscroll::new()),
            thumbs,
            viewer,
            version: 1,
            status: "Ready".to_owned(),
            theme_index: 0,
            initialized: false,
        }
    }
}

impl Demo {
    pub fn ensure_init(&mut self, look: &Look, tx: &mut Tx) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.columns_state = ColumnsState::new(COLUMNS_KEY, Autoscroll::new());
        self.columns_state.set_default_width(180.0);
        self.columns_state.push(
            Opening::new(&self.columns_sources.parent, Listing::Complete),
            Focus::No,
            look,
            tx,
        );
        self.columns_state.push(
            Opening::new(&self.columns_sources.child, Listing::Complete),
            Focus::No,
            look,
            tx,
        );
        self.columns_state.set_active(1, look, tx);
        if let Some(col_state) = self.columns_state.column_mut(1) {
            select_entry(
                &self.columns_sources.child,
                &mut col_state.collection,
                SELECTED_COLUMN_ID,
            );
        }
    }

    pub fn set_chip_style(&mut self, style: ItemBadgeStyle) {
        if self.chip_style == style {
            return;
        }
        self.chip_style = style;
        self.bump_version();
        self.status = match style {
            ItemBadgeStyle::Icon => "Badge style: Icons".to_owned(),
            ItemBadgeStyle::Dot => "Badge style: Dots".to_owned(),
        };
    }

    pub fn toggle_chip_style(&mut self) {
        let next = match self.chip_style {
            ItemBadgeStyle::Icon => ItemBadgeStyle::Dot,
            ItemBadgeStyle::Dot => ItemBadgeStyle::Icon,
        };
        self.set_chip_style(next);
    }

    pub fn heard_sort(&mut self, column: &ColumnId, direction: SortDir, tx: &mut Tx) {
        self.sort_field = match column.as_str() {
            "name" => SortField::Name,
            _ => SortField::GitStatus,
        };
        self.sort_dir = direction;
        self.list_source = build_repo_source(self.sort_field, self.sort_dir);
        self.bump_version();
        self.list_coll.sync(
            LIST_SCOPE,
            &self.list_source,
            SyncRule::complete(CursorGone::Neighbor),
            tx,
        );
        self.icons_coll.sync(
            ICONS_SCOPE,
            &self.list_source,
            SyncRule::complete(CursorGone::Neighbor),
            tx,
        );
        self.status = format!("Sorted by {} ({direction:?})", self.sort_field.label());
    }

    fn bump_version(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.columns_sources.version = self.version;
    }
}

fn select_entry(source: &ListSource, coll: &mut CollectionState, id: EntryId) {
    if let Some(index) = source.index_of(id) {
        let _ = coll.selection.select_only(source, index);
        coll.keyboard_moved();
        coll.note_selection(source);
    }
}

pub const SCENES: &[Scene] = &[
    ("annotations-matrix-light", |g| {
        open_scene(g, false, Mode::Matrix, ItemBadgeStyle::Icon)
    }),
    ("annotations-matrix-dark", |g| {
        open_scene(g, true, Mode::Matrix, ItemBadgeStyle::Icon)
    }),
    ("annotations-dots-light", |g| {
        open_scene(g, false, Mode::Matrix, ItemBadgeStyle::Dot)
    }),
    ("annotations-dots-dark", |g| {
        open_scene(g, true, Mode::Matrix, ItemBadgeStyle::Dot)
    }),
    ("annotations-list-light", |g| {
        open_scene(g, false, Mode::List, ItemBadgeStyle::Icon)
    }),
    ("annotations-list-dark", |g| {
        open_scene(g, true, Mode::List, ItemBadgeStyle::Icon)
    }),
    ("annotations-icons-light", |g| {
        open_scene(g, false, Mode::Icons, ItemBadgeStyle::Icon)
    }),
    ("annotations-icons-dark", |g| {
        open_scene(g, true, Mode::Icons, ItemBadgeStyle::Icon)
    }),
    ("annotations-columns-light", |g| {
        open_scene(g, false, Mode::Columns, ItemBadgeStyle::Icon)
    }),
    ("annotations-columns-dark", |g| {
        open_scene(g, true, Mode::Columns, ItemBadgeStyle::Icon)
    }),
];

pub const REVIEW: &[Scene] = &[
    ("annotations-theme-tokyo-night", |g| open_themed_scene(g, 2)),
    ("annotations-theme-atelier-dune-light", |g| {
        open_themed_scene(g, 3)
    }),
];

fn open_scene(g: &mut Gallery, dark: bool, mode: Mode, style: ItemBadgeStyle) {
    g.open("annotations", dark);
    g.annotations = Demo::default();
    g.annotations.mode = mode;
    g.annotations.chip_style = style;
    g.annotations.theme_index = usize::from(dark);
    let look = g.look.clone();
    g.annotations.ensure_init(&look, &mut Tx::default());
}

fn open_themed_scene(g: &mut Gallery, preset: usize) {
    let (_, shown, dark) = THEME_PRESETS[preset];
    g.open("annotations", dark);
    g.theme = shown;
    g.look = g.theme_look(&LookParams::default());
    g.dark = g.look.kit.dark;
    g.annotations = Demo::default();
    g.annotations.theme_index = preset;
    let look = g.look.clone();
    g.annotations.ensure_init(&look, &mut Tx::default());
}

fn cycle_theme(g: &mut Gallery, tx: &mut Tx) {
    let next_index = (g.annotations.theme_index + 1) % THEME_PRESETS.len();
    let (label, shown, dark) = THEME_PRESETS[next_index];
    g.annotations.theme_index = next_index;
    g.dark = dark;
    g.theme = shown;
    let next = g.theme_look(&LookParams::default());
    theme::switch(&mut g.look, next, tx);
    g.dark = g.look.kit.dark;
    g.annotations.status = format!("Theme: {label}");
}

pub fn view(g: &Gallery, cx: &mut Cx<Gallery>) -> El {
    let look = g.look();
    cx.reduced_motion(!look.animations);
    let mut layer = Vec::new();

    let body = match g.annotations.mode {
        Mode::Matrix => build_matrix_body(g, cx, &mut layer),
        Mode::List => build_list_table(g, &mut layer),
        Mode::Icons => build_icons_grid(g, cx),
        Mode::Columns => build_columns_view(g, cx),
    };

    let page = col()
        .key("annotations-page")
        .w_full()
        .h_full()
        .child(toolbar(g))
        .child(build_header_bar(g))
        .child(col().w_full().grow(1.0).min_h(0.0).child(body))
        .children(build_footer_bar(g));

    rune_kit::root(page, layer)
}

fn toolbar(g: &Gallery) -> El {
    let look = g.look();
    let kit = &look.kit;
    let d = &g.annotations;
    let mode_btn = |label: &'static str, key: &'static str, target: Mode| {
        let variant = if d.mode == target {
            ButtonVariant::Submit
        } else {
            ButtonVariant::Outline
        };
        Button::new(label)
            .variant(variant)
            .on_press(move |g: &mut Gallery| g.annotations.mode = target)
            .build(kit)
            .key(key)
    };
    let style_label = match d.chip_style {
        ItemBadgeStyle::Icon => "Style: Icons",
        ItemBadgeStyle::Dot => "Style: Dots",
    };
    let theme_label = format!("Theme: {}", THEME_PRESETS[d.theme_index].0);

    row()
        .key("ann-toolbar")
        .w_full()
        .px(look.space.md)
        .py(look.space.xs)
        .gap(look.space.xs)
        .items_center()
        .fill(kit.c.layer_01)
        .border_sides([0.0, 0.0, 1.0, 0.0], kit.c.border_muted)
        .child(mode_btn("Matrix", "ann-mode-matrix", Mode::Matrix))
        .child(mode_btn("List", "ann-mode-list", Mode::List))
        .child(mode_btn("Icons", "ann-mode-icons", Mode::Icons))
        .child(mode_btn("Columns", "ann-mode-columns", Mode::Columns))
        .child(
            Button::new(style_label)
                .on_press(|g: &mut Gallery| g.annotations.toggle_chip_style())
                .build(kit)
                .key("ann-toggle-style"),
        )
        .child(
            Button::new(theme_label)
                .on_press_tx(cycle_theme)
                .build(kit)
                .key("ann-cycle-theme"),
        )
        .child(
            text(d.status.clone())
                .key("ann-status")
                .font(kit.ty.small)
                .color(kit.c.text_muted)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
}

pub fn on_key(_g: &mut Gallery, _key: &KeyEvent, _tx: &mut Tx) -> bool {
    false
}

pub fn poll(g: &mut Gallery, t: f64, tx: &mut Tx) -> bool {
    let first = !g.annotations.initialized;
    let look = g.look.clone();
    g.annotations.ensure_init(&look, tx);
    let mut changed = first;
    match g.annotations.mode {
        Mode::Matrix => {
            let base = list_collection(g);
            changed |= list_table().collection(g, base).tick(g, tx);
            changed |= columns_view().tick(g, t, tx);
        }
        Mode::List => {
            let base = list_collection(g);
            changed |= list_table().collection(g, base).tick(g, tx);
        }
        Mode::Icons => {
            let grid = icons_grid();
            changed |= grid.collection(g).tick(g, tx);
            grid.poll(g, tx);
        }
        Mode::Columns => {
            changed |= columns_view().tick(g, t, tx);
        }
    }
    changed
}
