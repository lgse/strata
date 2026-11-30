// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{
    Cursor, Drag, El, GrowthSpec, Live, Phase, ScrollSpec, TextStyle, Tx, col, icon, row, text,
};
use rune_kit::SortDir;

use super::super::model::{Cell, UnitKind};
use super::super::render::{Ctx, styled, styled_text};
use super::super::state::DocumentState;
use super::{
    CELL_PAD_X, CELL_PAD_Y, CellRange, MAX_BODY_HEIGHT, MAX_WIDTH, MIN_WIDTH, TableFonts,
    TableLayout,
};
use crate::scroll::{Bar, ScrollFeed, anchor, overlay};

/// Snapshot of a table's resolved layout and sort state for one build pass.
struct TableBuild<'a, S> {
    ctx: &'a Rc<Ctx<S>>,
    st: &'a DocumentState,
    unit: usize,
    scroll_gen: u64,
    row_key: String,
    rows: &'a [Vec<Cell>],
    header: bool,
    virtualized: bool,
    widths: Vec<f32>,
    sort: Vec<(usize, SortDir)>,
    order: Vec<u32>,
    selected: Option<CellRange>,
    layout: TableLayout,
    feed: ScrollFeed,
    bar: Bar,
    vbar: Bar,
    strip_x: Live<[f32; 2]>,
}

impl<S: 'static> TableBuild<'_, S> {
    fn total_width(&self) -> f32 {
        self.widths.iter().sum()
    }

    fn header_font(&self) -> TextStyle {
        header_font_for(self.ctx.paint.body)
    }

    fn column_title(&self, column: usize) -> (String, Option<&Cell>) {
        let cell = self
            .header
            .then(|| self.rows[0].get(column))
            .flatten()
            .filter(|c| !c.text.trim().is_empty());
        let name = match cell {
            Some(c) => c.text.clone(),
            None => fill_placeholder(&self.ctx.labels.column, &(column + 1).to_string()),
        };
        (name, cell)
    }
}

fn header_font_for(body: TextStyle) -> TextStyle {
    TextStyle {
        weight: 700.0,
        ..body
    }
}

pub(crate) fn build<S: 'static>(
    ctx: &Rc<Ctx<S>>,
    st: &DocumentState,
    unit: usize,
    room: Option<f32>,
) -> El {
    let UnitKind::Table { rows, .. } = &st.document().units[unit].kind else {
        return col().role("table").w_full();
    };
    let p = &ctx.paint;
    let inner_room = room.map(|w| (w - 2.0).max(0.0));
    let fonts = TableFonts {
        body: p.body,
        header: header_font_for(p.body),
    };
    let Some(snap) = st.prepare_table(unit, fonts, inner_room) else {
        return col().role("table").w_full();
    };
    if snap.widths.is_empty() {
        return col().role("table").w_full();
    }
    let tb = TableBuild {
        ctx,
        st,
        unit,
        scroll_gen: snap.scroll_gen,
        row_key: st.row_key(unit),
        rows,
        header: snap.header,
        virtualized: snap.virtualized,
        widths: snap.widths,
        sort: snap.sort,
        order: snap.order,
        selected: snap.selected,
        layout: snap.layout,
        feed: snap.feed,
        bar: snap.bar,
        vbar: snap.vbar,
        strip_x: snap.strip_x,
    };
    if tb.virtualized {
        build_virtualized(&tb)
    } else {
        build_compact(&tb)
    }
}

fn build_compact<S: 'static>(tb: &TableBuild<'_, S>) -> El {
    let total_w = tb.total_width();
    let top_layout = tb.layout.clone();
    let mut body = col()
        .w(total_w)
        .drawn_rect_into(tb.layout.drawn_body())
        .on_layout_tx(move |_: &mut S, rect, tx: &mut Tx| {
            tx.live_only();
            top_layout.set_body_top(rect[1]);
        });
    for (dr, &src_offset) in tb.order.iter().enumerate() {
        let src = usize::from(tb.header) + src_offset as usize;
        if let Some(cells) = tb.rows.get(src) {
            body = body.child(body_row_inner(
                tb.ctx,
                tb.st,
                RowSpec {
                    unit: tb.unit,
                    dr,
                    src,
                    cells,
                    widths: &tb.widths,
                    selected: tb.selected,
                    layout: tb.layout.clone(),
                },
            ));
        }
    }
    let body = attach_body_drag(body, tb.ctx.get_mut, tb.unit);
    let grid = col()
        .role("table")
        .w(total_w)
        .child(header_row(tb))
        .child(body);
    wrap_scrollable(tb, grid)
}

fn build_virtualized<S: 'static>(tb: &TableBuild<'_, S>) -> El {
    let p = &tb.ctx.paint;
    let body_list = virtual_body_list(tb);
    let body_area = virtual_body_area(tb, body_list);
    let header_strip = col()
        .role("none")
        .w_full()
        .fill(p.table_head_fill)
        .clip_soft(0.0)
        .child(header_row(tb).live_offset(&tb.strip_x));

    col()
        .key(format!("{}-table", tb.row_key))
        .role("table")
        .w_full()
        .border(1.0, p.table_rule)
        .radius(p.radius)
        .fill(p.surface)
        .clip_soft(0.0)
        .child(header_strip)
        .child(body_area)
}

fn virtual_body_list<S: 'static>(tb: &TableBuild<'_, S>) -> El {
    let p = &tb.ctx.paint;
    let row_count = tb.order.len();
    let est_row_h = (p.body.line_px() + 2.0 * CELL_PAD_Y).ceil();
    let row_prefix = format!("{}-tr", tb.row_key);
    let rows_ctx = tb.ctx.clone();
    let unit = tb.unit;
    let vis_layout = tb.layout.clone();
    let top_layout = tb.layout.clone();

    attach_body_drag(
        col()
            .key(format!("{}-trows", tb.row_key))
            .role("none")
            .w(tb.total_width())
            .growth(GrowthSpec::default())
            .virtual_rows(
                row_count,
                est_row_h,
                move |_: &S, dr| format!("{row_prefix}{dr}").into(),
                move |s: &S, dr| build_virtual_row(&rows_ctx, s, unit, dr),
            )
            .virtual_rows_version((tb.scroll_gen, unit, row_count))
            .on_visible_rows(move |_: &mut S, range| {
                vis_layout.set_visible(range);
                false
            })
            .drawn_rect_into(tb.layout.drawn_body())
            .on_layout_tx(move |_: &mut S, rect, tx: &mut Tx| {
                tx.live_only();
                top_layout.set_body_top(rect[1]);
            }),
        tb.ctx.get_mut,
        unit,
    )
}

fn virtual_body_area<S: 'static>(tb: &TableBuild<'_, S>, body_list: El) -> El {
    let p = &tb.ctx.paint;
    let scroll_key = format!("{}-tscroll-{}", tb.row_key, tb.scroll_gen);
    let feed = tb.feed.clone();
    let hbar = tb.bar.clone();
    let vbar = tb.vbar.clone();
    let strip_x = tb.strip_x.clone();
    let viewport = col()
        .key(scroll_key.clone())
        .role("none")
        .w_full()
        .h(MAX_BODY_HEIGHT)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .scroll_xy()
        .on_scroll_offset(move |pos| {
            feed.set(pos);
            hbar.follow(pos);
            vbar.follow(pos);
            strip_x.set([-pos.offset[0], 0.0]);
        })
        .child(body_list);

    let hbar_el = tb.bar.build::<S>(
        &format!("{}-thbar-{}", tb.row_key, tb.scroll_gen),
        &scroll_key,
        p.bar_look,
    );
    let vbar_el = tb.vbar.build::<S>(
        &format!("{}-tvbar-{}", tb.row_key, tb.scroll_gen),
        &scroll_key,
        p.vbar_look,
    );
    tb.bar
        .area(tb.vbar.area(overlay(viewport, [vbar_el, hbar_el])))
}

fn build_virtual_row<S: 'static>(ctx: &Rc<Ctx<S>>, s: &S, unit: usize, dr: usize) -> El {
    let st = (ctx.get)(s);
    let Some(UnitKind::Table { rows, .. }) = st.document().units.get(unit).map(|u| &u.kind) else {
        return row();
    };
    let Some(row_snap) = st.table_row_snapshot(unit, dr) else {
        return row();
    };
    let Some(cells) = rows.get(row_snap.src) else {
        return row();
    };
    body_row_inner(
        ctx,
        st,
        RowSpec {
            unit,
            dr,
            src: row_snap.src,
            cells,
            widths: &row_snap.widths,
            selected: row_snap.selected,
            layout: row_snap.layout,
        },
    )
}

fn attach_body_drag<S: 'static>(
    el: El,
    get_mut: fn(&mut S) -> &mut DocumentState,
    unit: usize,
) -> El {
    el.on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
        if d.clicks >= 2 {
            tx.live_only();
            return;
        }
        if !get_mut(s).drag_table_cells(unit, d, tx) {
            tx.live_only();
        }
    })
}

fn header_row<S: 'static>(tb: &TableBuild<'_, S>) -> El {
    let p = &tb.ctx.paint;
    let bottom = if tb.order.is_empty() { 0.0 } else { 1.0 };
    let mut line = row()
        .role("row")
        .w(tb.total_width())
        .fill(p.table_head_fill)
        .border_sides([0.0, 0.0, bottom, 0.0], p.table_rule);
    for c in 0..tb.widths.len() {
        line = line.child(header_cell(tb, c));
    }
    line
}

fn header_cell<S: 'static>(tb: &TableBuild<'_, S>, c: usize) -> El {
    let p = &tb.ctx.paint;
    let w = tb.widths[c];
    let (name, cell) = tb.column_title(c);
    let place = tb.sort.iter().position(|&(col, _)| col == c);
    let primary = (place == Some(0)).then(|| tb.sort[0].1);
    let title_row = header_label_row(tb, &name, cell, primary);
    let right_border = if c + 1 < tb.widths.len() { 1.0 } else { 0.0 };
    let mut el = col()
        .key(format!("{}-th{c}", tb.row_key))
        .role("columnheader")
        .label(name.clone())
        .sorted(primary.map(|d| d == SortDir::Ascending))
        .w(w)
        .px(CELL_PAD_X)
        .py(CELL_PAD_Y + 1.0)
        .justify_center()
        .border_sides([0.0, right_border, 0.0, 0.0], p.table_rule)
        .cursor(Cursor::Pointer)
        .hover_group()
        .hover(p.table_head_hover)
        .focusable(true)
        .press_on_return()
        .child(title_row)
        .child(divider(tb, c, w, &name));
    if let Some(k) = place.filter(|&k| k > 0) {
        let dir = match tb.sort[k].1 {
            SortDir::Ascending => &tb.ctx.labels.ascending,
            SortDir::Descending => &tb.ctx.labels.descending,
        };
        let rank = fill_placeholder(&tb.ctx.labels.sort_key, &(k + 1).to_string());
        el = el.description(format!("{rank}, {dir}"));
    }
    let get_mut = tb.ctx.get_mut;
    let unit = tb.unit;
    el.on_press_tx(move |s: &mut S, tx: &mut Tx| {
        get_mut(s).click_table_header(unit, c, tx);
    })
}

fn header_label_row<S: 'static>(
    tb: &TableBuild<'_, S>,
    name: &str,
    cell: Option<&Cell>,
    primary: Option<SortDir>,
) -> El {
    let p = &tb.ctx.paint;
    let st = styled(cell.map_or(&[][..], |c| &c.spans[..]), p);
    let color = if primary.is_some() { p.accent } else { p.text };
    let label = text(name.to_owned())
        .spans(st.spans)
        .strikes(st.strikes)
        .font(tb.header_font())
        .color(color)
        .group_color(p.accent)
        .truncate()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .help_when_truncated(name.to_owned())
        .a11y_hidden();
    let mut line = row().w_full().min_w(0.0).gap(4.0).center_y().child(label);
    if let Some(dir) = primary {
        let glyph = match dir {
            SortDir::Ascending => p.sort_asc,
            SortDir::Descending => p.sort_desc,
        };
        line = line.child(
            icon(glyph, p.icon)
                .key("sort")
                .color(p.icon_accent)
                .a11y_hidden(),
        );
    }
    line
}

fn divider<S: 'static>(tb: &TableBuild<'_, S>, c: usize, w: f32, name: &str) -> El {
    let get_mut = tb.ctx.get_mut;
    let unit = tb.unit;
    let last = c + 1 == tb.widths.len();
    let (right_inset, handle_w) = if last { (0.0, 8.0) } else { (-4.0, 9.0) };
    row()
        .key(format!("{}-th{c}-resize", tb.row_key))
        .role("separator")
        .label(fill_placeholder(&tb.ctx.labels.resize, name))
        .range_value(
            f64::from(w.round()),
            f64::from(MIN_WIDTH),
            f64::from(MAX_WIDTH),
        )
        .a11y_value(format!("{}", w.round()))
        .pin(None, Some(0.0), Some(right_inset), Some(0.0))
        .w(handle_w)
        .cursor(Cursor::ResizeColumn)
        .keeps_text_selection()
        .on_drag(move |s: &mut S, d: &mut Drag, _tx: &mut Tx| {
            let st = get_mut(s);
            match d.phase {
                Phase::Down => d.data = st.begin_table_resize(unit, c),
                Phase::Move if d.dx != 0.0 => st.set_table_column_width(unit, c, d.data + d.dx),
                Phase::Move => {}
                Phase::Up if d.cancelled() || d.dx == 0.0 => st.cancel_table_resize(unit),
                Phase::Up => st.finish_table_resize(unit, c, d.data + d.dx),
            }
        })
        .on_double_press(move |s: &mut S| get_mut(s).fit_table_column(unit, c))
}

struct RowSpec<'a> {
    unit: usize,
    dr: usize,
    src: usize,
    cells: &'a [Cell],
    widths: &'a [f32],
    selected: Option<CellRange>,
    layout: TableLayout,
}

fn body_row_inner<S: 'static>(ctx: &Rc<Ctx<S>>, st: &DocumentState, spec: RowSpec<'_>) -> El {
    let p = &ctx.paint;
    let total_w: f32 = spec.widths.iter().sum();
    let dr = spec.dr;
    let layout = spec.layout;
    let mut line = row()
        .role("row")
        .w(total_w)
        .hover(p.table_row_hover)
        .on_layout_tx(move |_: &mut S, rect, tx: &mut Tx| {
            tx.live_only();
            layout.set_row(dr, rect[1], rect[1] + rect[3]);
        });
    if dr > 0 {
        line = line.border_sides([1.0, 0.0, 0.0, 0.0], p.table_rule);
    }
    let header_font = header_font_for(p.body);
    let cols = spec.widths.len();
    for (c, &w) in spec.widths.iter().enumerate() {
        let cell = spec.cells.get(c);
        let content = cell.map_or_else(String::new, |c| c.text.clone());
        let mut cell_style = styled(cell.map_or(&[][..], |c| &c.spans[..]), p);
        cell_style.highlight = st.cell_highlight(spec.unit, (dr, c), content.len());
        let is_header = cell.is_some_and(|c| c.header);
        let (style, color) = if is_header {
            (header_font, p.accent)
        } else {
            (p.body, p.text)
        };
        let key = format!("r{dr}c{c}");
        let scope = format!("{}/r{}c{c}", spec.unit, spec.src);
        let t = styled_text(ctx, content, cell_style, (style, color), &key, scope, true);
        let right_border = if c + 1 < cols { 1.0 } else { 0.0 };
        let in_range = spec.selected.is_some_and(|r| r.contains(dr, c));
        let mut cell_box = col()
            .w(w)
            .px(CELL_PAD_X)
            .py(CELL_PAD_Y)
            .border_sides([0.0, right_border, 0.0, 0.0], p.table_rule)
            .role(if is_header { "columnheader" } else { "cell" })
            .focus_selected(in_range)
            .child(t);
        if in_range {
            cell_box = cell_box.fill(p.selection);
        }
        line = line.child(cell_box);
    }
    line
}

fn wrap_scrollable<S: 'static>(tb: &TableBuild<'_, S>, grid: El) -> El {
    let p = &tb.ctx.paint;
    let scroll_key = format!("{}-tscroll-{}", tb.row_key, tb.scroll_gen);
    let bar_key = format!("{}-thbar-{}", tb.row_key, tb.scroll_gen);
    let bar_el = tb.bar.build::<S>(&bar_key, &scroll_key, p.bar_look);
    let reveal_bar = tb.bar.clone();
    let viewport = col()
        .key(scroll_key)
        .w_full()
        .scroll_x()
        .on_scroll_offset(tb.bar.watch())
        .child(grid);
    col()
        .key(format!("{}-table", tb.row_key))
        .w_full()
        .border(1.0, p.table_rule)
        .radius(p.radius)
        .fill(p.surface)
        .clip_soft(0.0)
        .on_pointer_move_any(move |_, tx| {
            tx.live_only();
            reveal_bar.reveal();
        })
        .child(viewport)
        .child(anchor(0.0, 0.0, bar_el))
}

fn fill_placeholder(template: &str, value: &str) -> String {
    template.replacen("{}", value, 1)
}
