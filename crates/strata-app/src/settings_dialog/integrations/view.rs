// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use std::rc::Rc;

use rune::{Color, Cursor, El, Icon, Pixels, SurfaceFit, Tx, col, el, icon, row, text};
use strata_components::dialog::keep_words_whole;
use strata_core::i18n::{integer, tr};
use strata_desktop::services::integration_catalog::Category;
use strata_kit::{icons::IconName, look::Look};

use super::{REFRESH_KEY, catalog, installed, open_folder, refresh};
use crate::{
    App, buttons,
    settings_dialog::{
        controls::{PageCtx, PickHandler, action_states, group_card, panel_border, row_pad},
        extras,
    },
};

const HEADER_DESCRIPTION: &str = "Optional integrations bundled with Strata connect the context menu to other apps and services, such as sending files to a phone. They run with your permissions, like any program you install.";

pub(in crate::settings_dialog) fn build(ctx: PageCtx<'_>) -> Vec<El> {
    let app = ctx.app;
    let mut items = Vec::new();
    if ctx.search.shows_row(app, "integrations") {
        let state = &app.settings_dialog.integrations;
        items.extend(header_card(ctx));
        items.extend(installed::section(app, state));
        items.extend(catalog::section(app, state, ctx.layout));
    }
    items.extend(extras::section(ctx, extras::Page::Integrations));
    items
}

fn header_card(ctx: PageCtx<'_>) -> Option<El> {
    let app = ctx.app;
    let look = &app.look;
    let kit = &look.kit;
    let c = &kit.c;
    let description = tr(HEADER_DESCRIPTION);
    let stacked = ctx.layout.compact_content;
    let stretch = |button: El| if stacked { button.w_full() } else { button };
    let actions = if stacked {
        col()
    } else {
        row().flex_wrap().justify_end().items_center()
    };
    let mut actions =
        actions
            .w_full()
            .min_w(0.0)
            .pt(6.0)
            .gap(8.0)
            .child(stretch(icon_label_button(
                look,
                IconLabelButton {
                    key: REFRESH_KEY.to_owned(),
                    icon: IconName::Refresh,
                    label: tr("Refresh"),
                    accessible: tr("Refresh"),
                    disabled: false,
                    on_press: Rc::new(|app, _| refresh(app)),
                },
            )));
    if app.settings_dialog.integrations.source.root.is_some() {
        actions = actions.child(stretch(icon_label_button(
            look,
            IconLabelButton {
                key: "integrations-open-folder".to_owned(),
                icon: IconName::FolderOpen,
                label: tr("Open folder"),
                accessible: tr("Open folder"),
                disabled: false,
                on_press: Rc::new(|app, _| open_folder(app)),
            },
        )));
    }
    let content = col()
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(2.0)
        .child(
            ctx.search
                .title(app, look, &tr("Integrations"), fonts::title(look)),
        )
        .child(
            text(keep_words_whole(&description))
                .label(description)
                .font(fonts::description(look))
                .color(c.text_muted)
                .wrap(),
        )
        .child(actions);
    let wrapped = ctx.search.row(app, look, "integrations", content);
    group_card(look, vec![wrapped])
}

pub(super) fn counted_heading(look: &Look, heading: &str, count: usize) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    row()
        .w_full()
        .pt(24.0)
        .pb(10.0)
        .px(4.0)
        .gap(8.0)
        .items_center()
        .child(
            text(tr(heading))
                .font(fonts::heading(look))
                .color(c.text_muted),
        )
        .child(
            el().px(7.0)
                .py(1.0)
                .radius(look.round(8.0))
                .fill(kit.alpha(c.std_border, c.std_border.a * 0.35))
                .child(
                    text(integer(count as u64))
                        .font(fonts::badge(look))
                        .color(c.text_muted),
                ),
        )
}

pub(super) fn logo_tile(look: &Look, pixels: Option<&Pixels>, category: Category) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let artwork = match pixels {
        Some(px) => el()
            .size(20.0, 20.0)
            .pixels_fit(px, SurfaceFit::Fit)
            .a11y_hidden(),
        None => icon(category_icon(look, category), 20.0)
            .color(c.icon_accent)
            .a11y_hidden(),
    };
    el().size(36.0, 36.0)
        .center()
        .radius(look.round(8.0))
        .fill(kit.alpha(c.bg_base, 0.55))
        .border(1.0, panel_border(look))
        .child(artwork)
}

pub(super) fn category_icon(look: &Look, category: Category) -> &'static Icon {
    look.icon(crate::file_providers::category_icon(Some(category)))
}

pub(in crate::settings_dialog) struct IconLabelButton {
    pub(in crate::settings_dialog) key: String,
    pub(in crate::settings_dialog) icon: IconName,
    pub(in crate::settings_dialog) label: String,
    pub(in crate::settings_dialog) accessible: String,
    pub(in crate::settings_dialog) disabled: bool,
    pub(in crate::settings_dialog) on_press: PickHandler,
}

pub(in crate::settings_dialog) fn icon_label_button(look: &Look, spec: IconLabelButton) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (fill, border, ink) = if spec.disabled {
        (c.surface_disabled, c.border_disabled, c.text_muted)
    } else {
        (
            Color::TRANSPARENT,
            kit.alpha(c.std_border, c.std_border.a * 0.54),
            c.text_base,
        )
    };
    let mut btn = row()
        .role("button")
        .label(spec.accessible)
        .min_h(28.0)
        .px(8.0)
        .gap(6.0)
        .center()
        .radius(look.round(5.0))
        .fill(fill)
        .border(1.0, border)
        .focusable(!spec.disabled)
        .disabled(spec.disabled)
        .child(
            icon(look.icon(spec.icon), fonts::icon_size(look, 16.0))
                .color(ink)
                .a11y_hidden(),
        )
        .child(
            text(spec.label)
                .font(fonts::text(look))
                .color(ink)
                .a11y_hidden(),
        );
    if spec.disabled {
        return btn.key(spec.key).layer_opacity(0.6);
    }
    let on_press = spec.on_press;
    btn = action_states(look, btn)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 1.0, kit.alpha(c.border_focus, 0.50))
        .on_press(move |app: &mut App, tx: &mut Tx| on_press(app, tx));
    buttons::on_return(spec.key, btn)
}

pub(in crate::settings_dialog) fn note_text(look: &Look, message: String, error: bool) -> El {
    let color = if error {
        look.kit.c.danger.fg
    } else {
        look.kit.c.text_muted
    };
    text(keep_words_whole(&message))
        .label(message)
        .font(fonts::description(look))
        .color(color)
        .wrap()
}
