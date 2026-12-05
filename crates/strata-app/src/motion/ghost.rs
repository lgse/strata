// SPDX-License-Identifier: MIT

use rune::{El, col, el, icon, row, text};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_kit::slots::collection as tokens;
use strata_kit::slots::list;

use crate::App;

/// What a dissolving row's ghost needs once the row itself has been removed from its listing.
#[derive(Clone, Debug)]
pub(super) struct DissolveGhost {
    pub(super) name: String,
    pub(super) icon: &'static str,
    pub(super) tile: bool,
    pub(super) height: f32,
    /// The List-view cells beside the name, placed from the row's left edge.
    pub(super) cells: Vec<GhostCell>,
}

#[derive(Clone, Debug)]
pub(super) struct GhostCell {
    pub(super) x: f32,
    pub(super) width: f32,
    pub(super) text: String,
}

/// Builds the fragment ghost for a dissolving row or tile, using semantic kit tokens.
pub(super) fn build(app: &App, token: u64, look: &Look) -> El {
    let Some(info) = app.motion.ghost(token) else {
        return el();
    };
    let kit = &look.kit;
    let glyph = look
        .icon_named(info.icon)
        .unwrap_or_else(|| look.icon(IconName::File));
    let fill = rune_kit::TableStyle::from_kit(kit).selected;
    if info.tile {
        return col()
            .w_full()
            .h_full()
            .px(look.space.xs)
            .py(look.space.xs)
            .gap(look.space.xs)
            .center()
            .radius(tokens::row_radius(look))
            .fill(fill)
            .child(icon(glyph, look.icon_size.lg).color(kit.c.icon_base))
            .child(
                text(info.name.clone())
                    .font(kit.ty.ui_compact)
                    .color(kit.c.text_base)
                    .truncate(),
            );
    }
    let pad = list::cell_pad(look);
    let cells = info.cells.iter().map(|cell| {
        row()
            .absolute(cell.x, 0.0)
            .size(cell.width, info.height)
            .center_y()
            .child(
                text(cell.text.clone())
                    .font(kit.ty.ui_compact)
                    .color(kit.c.text_base)
                    .pl(pad)
                    .truncate(),
            )
    });
    let inset = tokens::row_inset(look);
    let name_end = info.cells.iter().map(|cell| cell.x).reduce(f32::min);
    let name = row()
        .h_full()
        .radius(tokens::row_radius(look))
        .px(look.space.xs)
        .gap(look.space.sm)
        .center_y()
        .fill(fill)
        .child(icon(glyph, look.icon_size.md).color(kit.c.icon_base))
        .child(
            text(info.name.clone())
                .font(kit.ty.ui_compact)
                .color(kit.c.text_base)
                .truncate(),
        );
    let name = match name_end {
        Some(end) => name.w((end - inset).max(0.0)),
        None => name.w_full(),
    };
    cells.fold(
        row().w_full().h_full().px(inset).child(name),
        |outer, cell| outer.child(cell),
    )
}
