// SPDX-License-Identifier: MIT

use rune::{Color, Cx, El, col, el, icon, row, text};
use rune_kit::TableStyle;
use strata_components::thumbnails::{ResolvedChip, src_over};
use strata_kit::icons::{IconName, IconStrokeContext, stroke_scale};
use strata_kit::look::Look;
use strata_kit::slots::collection as col_tokens;
use strata_plugin_ir::{AnnotationTone, ItemBadgeStyle};

use super::data::{DOT_PALETTE, MATRIX_STATES, StateSpec, resolve_chip, tone_chip_fill, tone_fg};
use super::views::{build_columns_view, build_list_table};
use crate::Gallery;

const SWATCH_BOX: f32 = 28.0;
const SWATCH_ICON: f32 = 18.0;
const CHIP_DIAMETER: f32 = 11.0;
const CHIP_GLYPH: f32 = 7.0;
const DOT_DIAMETER: f32 = 7.0;
const CHIP_RING: f32 = 1.0;

/// Builds the default Matrix & Contrast showcase body (all 8 states, dot palette, and live split preview).
pub fn build_matrix_body(g: &Gallery, cx: &mut Cx<Gallery>, layer: &mut Vec<El>) -> El {
    let look = g.look();
    let style = g.annotations.chip_style;

    col()
        .key("ann-matrix-body")
        .w_full()
        .h_full()
        .min_h(0.0)
        .px(look.space.md)
        .py(look.space.md)
        .gap(look.space.md)
        .child(chip_matrix_section(look, style))
        .child(dot_palette_section(look))
        .child(live_contrast_section(g, cx, layer))
}

fn chip_matrix_section(look: &Look, style: ItemBadgeStyle) -> El {
    let kit = &look.kit;
    let first_row = row().w_full().gap(look.space.sm).children(
        MATRIX_STATES[..4]
            .iter()
            .map(|spec| state_card(look, spec, style)),
    );
    let second_row = row().w_full().gap(look.space.sm).children(
        MATRIX_STATES[4..]
            .iter()
            .map(|spec| state_card(look, spec, style)),
    );

    col()
        .key("ann-chip-matrix")
        .w_full()
        .gap(look.space.xs)
        .child(section_heading(
            look,
            "ann-matrix-heading",
            "CHIP STATES (SKETCH PAGE 2)",
            match style {
                ItemBadgeStyle::Icon => "Icons style",
                ItemBadgeStyle::Dot => "Dots style",
            },
        ))
        .child(first_row)
        .child(second_row)
        .border_sides([0.0, 0.0, 1.0, 0.0], kit.c.border_muted)
        .pb(look.space.sm)
}

fn state_card(look: &Look, spec: &StateSpec, style: ItemBadgeStyle) -> El {
    let kit = &look.kit;
    let chip = resolve_chip(look, spec.kind, style);
    let swatch = entry_chip_swatch(look, spec, chip, kit.c.layer_01);
    let label_color = if spec.dimmed {
        kit.c.text_faint
    } else {
        kit.c.text_base
    };
    let status_preview = (!spec.column_label.is_empty()).then(|| {
        text(spec.column_label)
            .font(kit.ty.small)
            .color(tone_fg(look, spec.tone))
    });

    row()
        .key(format!("ann-state-{}", spec.key))
        .grow(1.0)
        .min_w(0.0)
        .px(look.space.sm)
        .py(look.space.sm)
        .gap(look.space.sm)
        .items_center()
        .radius(look.round(kit.radius.md))
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.border_muted)
        .child(swatch)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    row()
                        .w_full()
                        .gap(look.space.xs)
                        .items_center()
                        .child(
                            text(spec.title)
                                .font(kit.ty.ui_compact)
                                .color(label_color)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        )
                        .children(status_preview),
                )
                .child(
                    text(spec.subtitle)
                        .font(kit.ty.small)
                        .color(kit.c.text_muted)
                        .truncate(),
                ),
        )
}

fn entry_chip_swatch(
    look: &Look,
    spec: &StateSpec,
    chip: Option<ResolvedChip>,
    surface: Color,
) -> El {
    let kit = &look.kit;
    let art = if spec.is_dir {
        look.icon(IconName::Folder)
    } else {
        look.icon_named(spec.sample_icon)
            .unwrap_or_else(|| look.icon(IconName::File))
    };
    let icon_color = if spec.is_dir {
        kit.c.icon_accent
    } else {
        kit.c.icon_muted
    };
    let mut glyph = icon(art, SWATCH_ICON)
        .icon_stroke_scale(stroke_scale(art, SWATCH_ICON, IconStrokeContext::Interface))
        .color(icon_color)
        .a11y_hidden();
    if spec.dimmed {
        glyph = glyph.opacity(col_tokens::dimmed_opacity(look));
    }

    let base = el().w(SWATCH_BOX).h(SWATCH_BOX).center().child(glyph);

    match chip {
        Some(resolved) => paint_chip(base, resolved, surface),
        None => base,
    }
}

fn paint_chip(container: El, chip: ResolvedChip, cutout: Color) -> El {
    let is_icon = !chip.dot && chip.icon.is_some();
    let diameter = if is_icon { CHIP_DIAMETER } else { DOT_DIAMETER };
    let edge = (SWATCH_BOX - diameter).max(0.0);
    let mut badge = row()
        .absolute(edge, edge)
        .w(diameter)
        .h(diameter)
        .center()
        .radius(diameter * 0.5)
        .fill(chip.fill)
        .border(CHIP_RING, cutout)
        .a11y_hidden();
    if is_icon && let Some(art) = chip.icon {
        badge = badge.child(
            icon(art, CHIP_GLYPH)
                .icon_stroke_scale(stroke_scale(art, CHIP_GLYPH, IconStrokeContext::Interface))
                .color(chip.ink)
                .a11y_hidden(),
        );
    }
    container.child(badge)
}

#[derive(Clone, Copy)]
struct DotSurfaces {
    unselected: Color,
    selected: Color,
}

fn dot_palette_section(look: &Look) -> El {
    let kit = &look.kit;
    let selected_fill = TableStyle::from_kit(kit).selected;
    let surfaces = DotSurfaces {
        unselected: kit.c.bg_base,
        selected: src_over(selected_fill, kit.c.bg_base),
    };

    row()
        .key("ann-dot-palette")
        .w_full()
        .px(look.space.sm)
        .py(look.space.xs)
        .gap(look.space.md)
        .items_center()
        .radius(look.round(kit.radius.md))
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.border_muted)
        .child(text("DOT STYLE").font(kit.ty.small).color(kit.c.text_muted))
        .children(
            DOT_PALETTE
                .iter()
                .map(|entry| dot_tone_item(look, *entry, surfaces)),
        )
}

fn dot_tone_item(
    look: &Look,
    (key, label, tone): (&str, &str, AnnotationTone),
    bg: DotSurfaces,
) -> El {
    let kit = &look.kit;
    let fill = tone_chip_fill(look, tone);
    let dot_on = |surface: Color| {
        row()
            .w(16.0)
            .h(16.0)
            .center()
            .radius(look.round(kit.radius.sm))
            .fill(surface)
            .child(
                el().w(DOT_DIAMETER)
                    .h(DOT_DIAMETER)
                    .radius(DOT_DIAMETER * 0.5)
                    .fill(fill)
                    .border(CHIP_RING, surface)
                    .a11y_hidden(),
            )
    };

    row()
        .key(format!("ann-dot-{key}"))
        .gap(look.space.xs)
        .items_center()
        .child(dot_on(bg.unselected))
        .child(dot_on(bg.selected))
        .child(text(label).font(kit.ty.small).color(tone_fg(look, tone)))
}

fn live_contrast_section(g: &Gallery, cx: &mut Cx<Gallery>, layer: &mut Vec<El>) -> El {
    let look = g.look();
    let kit = &look.kit;

    let list_card = col()
        .key("ann-preview-list")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(look.space.xs)
        .child(section_heading(
            look,
            "ann-preview-list-heading",
            "LIST VIEW · SELECTED-ROW CONTRAST",
            "README.md selected → text_base + src_over ring",
        ))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .radius(look.round(kit.radius.md))
                .border(1.0, kit.c.border_muted)
                .clip_soft(0.0)
                .child(build_list_table(g, layer)),
        );

    let columns_card = col()
        .key("ann-preview-columns")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .gap(look.space.xs)
        .child(section_heading(
            look,
            "ann-preview-columns-heading",
            "COLUMNS VIEW · TINT & SUBTLE BADGE",
            "strata-docs clean repo · README.md tint suppressed",
        ))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .radius(look.round(kit.radius.md))
                .border(1.0, kit.c.border_muted)
                .clip_soft(0.0)
                .child(build_columns_view(g, cx)),
        );

    row()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(look.space.md)
        .child(list_card)
        .child(columns_card)
}

fn section_heading(look: &Look, key: &str, title: &str, detail: &str) -> El {
    let kit = &look.kit;
    row()
        .key(key)
        .w_full()
        .gap(look.space.sm)
        .items_center()
        .child(text(title).font(kit.ty.small).color(kit.c.text_muted))
        .child(
            text(detail)
                .font(kit.ty.small)
                .color(kit.c.text_faint)
                .grow(1.0)
                .min_w(0.0)
                .truncate(),
        )
}
