// SPDX-License-Identifier: MIT

//! Updates and About pages.

use rune::{Cursor, El, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant};
use strata_core::i18n::tr;
use strata_desktop::{
    build_info::{AUTHOR, COMMIT, REPOSITORY, build_kind, displayed_version},
    services::BuildKind,
};
use strata_kit::{icons::IconName, look::Look};

use super::controls::{PageCtx, group_card, section_heading};
use crate::{App, buttons};

pub(super) const ABOUT_LOGO_TILE_KEY: &str = "settings-about-logo-tile";
pub(super) const ABOUT_LOGO_ICON_KEY: &str = "settings-about-logo-icon";
pub(super) const ABOUT_LINK_WEBSITE_KEY: &str = "settings-about-link-website";
pub(super) const ABOUT_LINK_SOURCE_KEY: &str = "settings-about-link-source";
pub(super) const ABOUT_LINK_ISSUE_KEY: &str = "settings-about-link-issue";
pub(super) const ABOUT_LINK_LICENSE_KEY: &str = "settings-about-link-license";

pub(super) fn updates_page(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> Vec<El> {
    super::updates::build(ctx, menu_layer)
}

pub(super) fn about_page(ctx: PageCtx<'_>) -> Vec<El> {
    vec![
        about_identity(ctx),
        section_heading(ctx, "about-build", "BUILD"),
        about_build_card(ctx),
        section_heading(ctx, "about-links", "LINKS"),
        about_links_card(ctx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn about_logo_tile(look: &Look) -> El {
    let kit = &look.kit;
    let glyph = icon(look.icon(IconName::StrataLogo), 36.0)
        .key(ABOUT_LOGO_ICON_KEY)
        .color(kit.c.text_base)
        .a11y_hidden();
    el().key(ABOUT_LOGO_TILE_KEY)
        .size(58.0, 58.0)
        .min_w(58.0)
        .min_h(58.0)
        .radius(look.round(14.0))
        .fill(kit.c.layer_01)
        .border(1.0, kit.c.border_base)
        .center()
        .child(glyph)
        .a11y_hidden()
}

fn about_identity(ctx: PageCtx<'_>) -> Option<El> {
    let app = ctx.app;
    if !ctx.search.shows_row(app, "version") {
        return None;
    }
    let look = &app.look;
    let kit = &look.kit;
    let mut heading = row()
        .gap(look.space.sm)
        .items_center()
        .child(text("Strata").font(look.ty.title).color(kit.c.text_base));
    let kind = build_kind();
    if kind != BuildKind::Stable {
        heading = heading.child(
            text(kind.localized_label())
                .font(kit.ty.small)
                .color(kit.c.text_muted),
        );
    }
    let copy_btn = Button::new(tr("Copy version info"))
        .variant(ButtonVariant::Neutral)
        .on_press_tx(|app: &mut App, _: &mut Tx| {
            app.clipboard.write_text(&version_info_string());
        })
        .build(kit);
    let copy_action = buttons::on_return("settings-about-copy", copy_btn);
    let logo = about_logo_tile(look);
    let identity_copy = col().min_w(0.0).gap(3.0).child(heading).child(
        text(tr("Navigate every layer."))
            .font(kit.ty.small)
            .color(kit.c.text_muted)
            .wrap(),
    );
    let line = if ctx.layout.compact_content {
        let top = row()
            .w_full()
            .min_w(0.0)
            .gap(look.space.md)
            .items_center()
            .child(logo)
            .child(identity_copy.grow(1.0));
        col()
            .w_full()
            .min_w(0.0)
            .px(18.0)
            .py(18.0)
            .gap(look.space.md)
            .child(top)
            .child(copy_action)
    } else {
        row()
            .w_full()
            .min_w(0.0)
            .px(18.0)
            .py(18.0)
            .gap(look.space.xl)
            .items_center()
            .child(logo)
            .child(identity_copy.grow(1.0))
            .child(copy_action)
    };
    group_card(look, vec![Some(line)])
}

fn about_build_card(ctx: PageCtx<'_>) -> Option<El> {
    let app = ctx.app;
    if !ctx.search.shows_row(app, "version") {
        return None;
    }
    let version = displayed_version();
    let rows = [
        ("Version", version.as_str()),
        ("Commit", COMMIT),
        ("Toolkit", "Rune"),
    ]
    .into_iter()
    .map(|(label, val)| Some(detail_row(ctx, &tr(label), val)))
    .collect();
    let card = group_card(&app.look, rows)?;
    ctx.search.row(app, &app.look, "version", card)
}

struct AboutLink {
    id: &'static str,
    key: &'static str,
    label: &'static str,
    icon: IconName,
    uri: String,
    detail: &'static str,
}

fn about_links_card(ctx: PageCtx<'_>) -> Option<El> {
    let links = [
        AboutLink {
            id: "website",
            key: ABOUT_LINK_WEBSITE_KEY,
            label: "Website",
            icon: IconName::Globe,
            uri: "https://stratafiles.io/".to_owned(),
            detail: "",
        },
        AboutLink {
            id: "source",
            key: ABOUT_LINK_SOURCE_KEY,
            label: "Source code",
            icon: IconName::Code,
            uri: REPOSITORY.to_owned(),
            detail: "",
        },
        AboutLink {
            id: "issue",
            key: ABOUT_LINK_ISSUE_KEY,
            label: "Report an issue",
            icon: IconName::Bug,
            uri: format!("{REPOSITORY}/issues/new/choose"),
            detail: "",
        },
        AboutLink {
            id: "license",
            key: ABOUT_LINK_LICENSE_KEY,
            label: "License",
            icon: IconName::Scale,
            uri: format!("{REPOSITORY}/blob/main/LICENSE"),
            detail: "MIT",
        },
    ];
    let rows = links
        .into_iter()
        .map(|spec| about_link_row(ctx, spec))
        .collect();
    group_card(&ctx.app.look, rows).map(|card| card.clip_rounded(ctx.app.look.round(10.0)))
}

fn about_link_row(ctx: PageCtx<'_>, spec: AboutLink) -> Option<El> {
    if !ctx.search.shows_row(ctx.app, spec.id) {
        return None;
    }
    let look = &ctx.app.look;
    let kit = &look.kit;
    let icon_color = kit.alpha(kit.c.icon_accent, 0.65);
    let label = tr(spec.label);
    let pad_x = if ctx.layout.compact_content {
        12.0
    } else {
        18.0
    };
    let pad_y = if ctx.layout.compact_content {
        12.0
    } else {
        16.0
    };
    let gap = if ctx.layout.compact_content {
        look.space.md
    } else {
        look.space.lg
    };
    let leading = icon(look.icon(spec.icon), 18.0)
        .color(icon_color)
        .a11y_hidden();
    let title = ctx
        .search
        .title(ctx.app, look, &label, kit.ty.ui_medium)
        .wrap()
        .grow(1.0)
        .min_w(0.0)
        .a11y_hidden();
    let mut trailing = row().gap(look.space.md).items_center().a11y_hidden();
    if !spec.detail.is_empty() {
        trailing = trailing.child(text(spec.detail).font(kit.ty.small).color(kit.c.text_muted));
    }
    trailing = trailing.child(icon(look.icon(IconName::Open), 16.0).color(icon_color));
    let uri = spec.uri;
    let mut link = row()
        .role("link")
        .label(label)
        .w_full()
        .min_w(0.0)
        .px(pad_x)
        .py(pad_y)
        .gap(gap)
        .items_center()
        .hover(kit.c.hover)
        .press(kit.c.pressed)
        .focusable(true)
        .focus_ring(2.0, -2.0, kit.c.border_focus)
        .cursor(Cursor::Pointer)
        .child(leading)
        .child(title)
        .child(trailing)
        .on_press_tx(move |app: &mut App, _: &mut Tx| {
            let _ = super::updates::open_uri(app, &uri);
        });
    if !spec.detail.is_empty() {
        link = link.description(spec.detail);
    }
    let link = buttons::on_return(spec.key, link);
    ctx.search.row(ctx.app, look, spec.id, link)
}

fn detail_row(ctx: PageCtx<'_>, label: &str, value: &str) -> El {
    let look = &ctx.app.look;
    let label_el = text(label.to_owned())
        .font(look.kit.ty.ui_medium)
        .color(look.kit.c.text_base);
    let value_el = text(value.to_owned())
        .font(look.kit.ty.mono)
        .color(look.kit.c.text_muted)
        .selectable(true)
        .wrap();
    if ctx.layout.narrow_controls {
        col()
            .w_full()
            .min_w(0.0)
            .px(18.0)
            .py(16.0)
            .gap(look.space.xs)
            .child(label_el)
            .child(value_el)
    } else {
        row()
            .w_full()
            .min_w(0.0)
            .px(18.0)
            .py(16.0)
            .gap(look.space.xl)
            .items_center()
            .child(label_el.grow(1.0).min_w(0.0))
            .child(value_el)
    }
}

fn version_info_string() -> String {
    rust_i18n::t!(
        "Strata %{value1}\n%{value2}\nCommit: %{value3}\nToolkit: %{value4}\nAuthor: %{value5}\nLicense: MIT",
        value1 = displayed_version(),
        value2 = tr("Navigate every layer."),
        value3 = COMMIT,
        value4 = "Rune",
        value5 = AUTHOR
    )
    .into_owned()
}

#[cfg(test)]
mod tests;
