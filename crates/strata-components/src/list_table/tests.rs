// SPDX-License-Identifier: MIT

mod runtime;
mod tooltip;

use std::sync::Arc;

use rune::Align;
use strata_kit::look::Look;

use super::resolve::{Inputs, resolve};
use super::*;
use crate::collection::element::Region;
use crate::contract::Point;
use crate::row_size::RowSize;

fn id(s: &str) -> ColumnId {
    ColumnId::new(s)
}
fn ids(v: &[&str]) -> Vec<ColumnId> {
    v.iter().map(|s| id(s)).collect()
}

fn strata() -> Vec<Column<()>> {
    let cell = |_: &(), _: &RowCx<'_>| Cell::text("");
    vec![
        Column::primary("name", "Name")
            .width(160.0)
            .min(160.0)
            .sortable(),
        Column::new("mode", "Mode", cell).width(160.0).min(80.0),
        Column::new("size", "Size", cell)
            .width(90.0)
            .min(70.0)
            .align(Align::End)
            .sortable(),
        Column::new("type", "Type", cell)
            .width(120.0)
            .min(80.0)
            .sortable(),
        Column::new("modified", "Modified", cell)
            .width(150.0)
            .min(110.0)
            .sortable(),
    ]
}

fn defaults() -> Vec<ColumnId> {
    ids(&["name", "mode", "size", "type", "modified"])
}

fn resolved(layout: &ColumnLayout, widths: &ColumnWidths, viewport: f32) -> resolve::Resolved {
    let inputs = Inputs {
        layout,
        widths,
        live: None,
        viewport,
        lead: 0.0,
        scale: 1.0,
    };
    resolve(&strata(), &inputs)
}

#[test]
fn layout_normalization_move_width_bounds_sort_and_regions() {
    let layout = ColumnLayout::normalize(
        &defaults(),
        Some(&id("name")),
        ["type", "type", "bogus"],
        ["name", "size", "size", "bogus"],
    );
    assert_eq!(
        layout.order(),
        ids(&["type", "name", "mode", "size", "modified"])
    );
    assert!(layout.is_visible(&id("name")) && !layout.is_visible(&id("size")));
    assert_eq!(
        layout.visible().cloned().collect::<Vec<_>>(),
        ids(&["type", "name", "mode", "modified"])
    );

    let table = ListTable::new(
        "t",
        strata(),
        |_: &()| unreachable!(),
        |_: &mut ()| unreachable!(),
    );
    let norm = table.normalize(["size", "size"], ["name", "mode"]);
    assert_eq!(
        norm.order(),
        ids(&["size", "name", "mode", "type", "modified"])
    );
    assert!(norm.is_visible(&id("name")) && !norm.is_visible(&id("mode")));

    let base = ColumnLayout::new(defaults());
    let site = |t: &str, after| DropSite {
        target: id(t),
        after,
    };
    assert_eq!(
        base.moved(&id("mode"), &site("type", false))
            .unwrap()
            .order(),
        ids(&["name", "size", "mode", "type", "modified"])
    );
    assert_eq!(
        base.moved(&id("name"), &site("modified", true))
            .unwrap()
            .order(),
        ids(&["mode", "size", "type", "modified", "name"])
    );
    assert_eq!(base.moved(&id("mode"), &site("size", false)), None);

    for (input, exp) in [
        (f32::NAN, 90.0),
        (f32::INFINITY, 90.0),
        (1e9, WIDTH_CEILING),
        (-5.0, 70.0),
    ] {
        assert_eq!(
            resolved(&base, &ColumnWidths::new().with(&id("size"), input), 1200.0).cols[2].w,
            exp
        );
    }

    // Reorder drop_site and sort direction toggling.
    let r = resolved(&base, &ColumnWidths::new().with(&id("name"), 160.0), 0.0);
    assert_eq!(r.drop_site(&id("mode"), 420.0), Some(site("type", false)));
    assert_eq!(
        r.drop_site(&id("mode"), 2000.0),
        Some(site("modified", true))
    );
    assert_eq!(r.drop_site(&id("mode"), 251.0), None);
    assert_eq!(r.drop_site(&id("modified"), 2000.0), None);

    let shown = SortShown {
        column: id("size"),
        dir: SortDir::Ascending,
    };
    assert_eq!(
        next_direction(Some(&shown), &id("size")),
        SortDir::Descending
    );
    assert_eq!(
        next_direction(Some(&shown), &id("name")),
        SortDir::Ascending
    );
    assert_eq!(next_direction(None, &id("size")), SortDir::Ascending);

    // Hit regions: only primary icon & drawn name hit Content/Name; metadata/padding stay Gutter.
    let look = Look::fallback(false);
    let moved = base.moved(&id("name"), &site("modified", true)).unwrap();
    let mut r = resolved(&moved, &ColumnWidths::new(), 1200.0);
    r.lead = 10.0;
    let name = r.cols.iter().find(|p| p.primary).unwrap().clone();
    let mid_y = (strata_kit::slots::list::row_height(&look) - 2.0) * 0.5;
    let hit = |size| rows::HitRow {
        look: &look,
        size,
        name: "a.txt",
    };
    let normal = hit(RowSize {
        height: strata_kit::slots::list::row_height(&look),
        icon: strata_kit::slots::list::icon_size(&look),
    });
    let at = |x: f32| rows::region(&r, &normal, Point::new(r.lead + x, mid_y));
    let lead = strata_kit::slots::list::NAME_PAD;
    let icon = strata_kit::slots::list::icon_size(&look) + strata_kit::slots::list::NAME_GAP;
    assert_eq!(at(name.x + 2.0), Region::Gutter);
    assert_eq!(at(name.x + lead + 2.0), Region::Content);
    assert_eq!(at(name.x + lead + icon + 2.0), Region::Name);
    assert_eq!(at(name.x + name.w - 20.0), Region::Gutter);
    assert_eq!(at(r.cols[0].x + 30.0), Region::Gutter);
    assert_eq!(
        rows::region(&r, &normal, Point::new(4.0, mid_y)),
        Region::Gutter
    );
    assert_eq!(
        rows::region(&r, &normal, Point::new(r.lead + name.x + 2.0, 0.5)),
        Region::Gutter
    );

    // A zoomed icon takes the presses it is drawn under, and the name starts after it.
    let zoomed = hit(RowSize {
        height: 72.0,
        icon: 64.0,
    });
    let name_x = 64.0 + strata_kit::slots::list::NAME_GAP + 2.0;
    for (x, y, want) in [
        (2.0, 36.0, Region::Content),
        (62.0, 6.0, Region::Content),
        (62.0, 66.0, Region::Content),
        (62.0, 2.0, Region::Gutter),
        (name_x, 36.0, Region::Name),
        (name_x, 10.0, Region::Gutter),
    ] {
        let p = Point::new(r.lead + name.x + lead + x, y);
        assert_eq!(rows::region(&r, &zoomed, p), want, "({x}, {y})");
    }
}

#[test]
fn groups_from_runs_splits_returning_keys_with_unique_ids() {
    let keys = [1u64, 1, 2, 2, 2, 3, 1];
    let g = groups_from_runs(keys.len(), |i| {
        (keys[i], Arc::from(format!("g{}", keys[i])))
    });
    let got: Vec<_> = g
        .groups()
        .iter()
        .map(|g| (g.label.as_ref(), g.len))
        .collect();
    assert!(g.len() == keys.len() && got == [("g1", 2), ("g2", 3), ("g3", 1), ("g1", 1)]);

    for input in [&keys[..], &[0u64, 1, 0, 0x9e37_79b9_7f4a_7c15, 1, 2][..]] {
        let g = groups_from_runs(input.len(), |i| (input[i], Arc::from("g")));
        let mut ks: Vec<u64> = g.groups().iter().map(|g| g.key).collect();
        let n = ks.len();
        ks.sort_unstable();
        ks.dedup();
        assert_eq!(ks.len(), n);
    }
}

#[test]
fn default_sort_dir_and_semantic_cell_color_contrast_behavior() {
    let shown_other = SortShown {
        column: id("name"),
        dir: SortDir::Ascending,
    };
    let shown_desc = SortShown {
        column: id("status"),
        dir: SortDir::Descending,
    };
    let shown_asc = SortShown {
        column: id("status"),
        dir: SortDir::Ascending,
    };
    for (shown, default, want) in [
        (None, SortDir::Descending, SortDir::Descending),
        (Some(&shown_other), SortDir::Descending, SortDir::Descending),
        (Some(&shown_desc), SortDir::Descending, SortDir::Ascending),
        (Some(&shown_asc), SortDir::Descending, SortDir::Descending),
        (None, SortDir::Ascending, SortDir::Ascending),
    ] {
        assert_eq!(next_direction_with(shown, &id("status"), default), want);
    }

    let look = Look::fallback(false);
    let fonts = rows::Fonts::of(&look, 18.0);
    let warn = look.kit.c.warning.fg;
    let base = look.kit.c.text_base;
    let muted = look.kit.c.text_muted;
    let rcx_for = |selected: bool, drop_target: bool| RowCx {
        index: 0,
        entry: crate::contract::Entry {
            id: crate::contract::EntryId::new(1),
            name: "README.md",
            display_name: None,
            kind: crate::contract::EntryKind::File,
            icon: "",
            thumbnail: None,
            icon_category: None,
            glyph: None,
            color: None,
            hidden: false,
        },
        state: crate::collection::element::RowState {
            selected,
            drop_target,
            ..crate::collection::element::RowState::default()
        },
        look: &look,
        scope: "t",
        hover_live: false,
    };

    let semantic = Cell::text("Modified").semantic_color(warn);
    let fixed = Cell::text("Pinned").color(warn);
    let muted_cell = Cell::text("Ignored").muted();

    let unsel = rcx_for(false, false);
    let sel = rcx_for(true, false);
    let drop = rcx_for(false, true);

    assert_eq!(
        rows::resolve_cell_color(semantic.color, semantic.muted, &unsel, &fonts),
        warn
    );
    assert_eq!(
        rows::resolve_cell_color(semantic.color, semantic.muted, &sel, &fonts),
        warn
    );
    assert_eq!(
        rows::resolve_cell_color(semantic.color, semantic.muted, &drop, &fonts),
        warn
    );
    assert_eq!(
        rows::resolve_cell_color(fixed.color, fixed.muted, &sel, &fonts),
        warn
    );
    assert_eq!(
        rows::resolve_cell_color(muted_cell.color, muted_cell.muted, &unsel, &fonts),
        muted
    );
    assert_eq!(rows::resolve_cell_color(None, false, &unsel, &fonts), base);
}
