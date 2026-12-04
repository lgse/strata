// SPDX-License-Identifier: MIT

use rune::{El, col, el, icon, row, text};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_kit::slots::collection as tokens;

use crate::App;

/// What a dissolving row's ghost needs once the row itself has been removed from its listing.
#[derive(Clone, Debug)]
pub(super) struct DissolveGhost {
    pub(super) name: String,
    pub(super) icon: &'static str,
    pub(super) tile: bool,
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
    row().w_full().h_full().px(tokens::row_inset(look)).child(
        row()
            .w_full()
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
            ),
    )
}
