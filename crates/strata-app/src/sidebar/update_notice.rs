// SPDX-License-Identifier: MIT

//! The sidebar's footer notice when an application update is available.

use rune::{Color, Cursor, El, Side, Tx, col, el, icon, row, text};
use strata_components::sidebar::Step;
use strata_core::i18n::tr;
use strata_desktop::services::{InstallSource, ManagedInstall, ReleaseMetadata, UpdateMethod};
use strata_kit::{icons::IconName, look::Look, slots::sidebar as slot, typography};

use crate::{
    App, buttons,
    settings_dialog::{self, AvailableUpdate},
};

pub(crate) const KEY: &str = "sidebar-update-notice";

#[cfg(test)]
std::thread_local! {
    static TEST_NOTICE: std::cell::RefCell<Option<AvailableUpdate>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn seed_for_test(notice: Option<AvailableUpdate>) {
    TEST_NOTICE.with(|slot| *slot.borrow_mut() = notice);
}

pub(super) fn for_sidebar(app: &App) -> Option<AvailableUpdate> {
    if app.browser.is_chooser_mode() {
        return None;
    }
    #[cfg(test)]
    if let Some(notice) = TEST_NOTICE.with(|slot| slot.borrow().clone()) {
        return Some(notice);
    }
    settings_dialog::available_update(app)
}

pub(super) fn build(look: &Look, notice: &AvailableUpdate, step: Step) -> El {
    let divider = el()
        .w_full()
        .h(1.0)
        .fill(slot::divider_color(look))
        .a11y_hidden();
    let tooltip = update_tooltip(&notice.release, notice.method);
    let button = match step {
        Step::Rail => rail_button(look, tooltip),
        Step::Full | Step::Hidden => full_button(look, &notice.release.version, tooltip),
    };
    col()
        .key("sidebar-update-area")
        .w_full()
        .child(divider)
        .child(buttons::on_return(KEY, button))
}

const MIN_HEIGHT: f32 = 38.0;

fn notice_min_height(look: &Look) -> f32 {
    let ty = &look.kit.ty;
    let labels = typography::line_of(ty.small_medium) + typography::line_of(ty.small);
    let content = labels.max(slot::icon_box(look));
    (content + 2.0 * look.space.xs).max(MIN_HEIGHT)
}

fn notice_button_base(look: &Look, description: String) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    row()
        .role("button")
        .label(tr("Update available"))
        .description(description)
        .w_full()
        .min_h(notice_min_height(look))
        .center_y()
        .fill(Color::TRANSPARENT)
        .hover(kit.alpha(c.bg_accent, 0.15))
        .press(kit.alpha(c.bg_accent, 0.22))
        .focusable(true)
        .focus_ring(2.0, -2.0, c.border_focus)
        .cursor(Cursor::Pointer)
        .on_press_tx(|app: &mut App, tx: &mut Tx| {
            settings_dialog::open_update_dialog_tx(app, Some(KEY.to_owned()), tx);
        })
}

fn notice_icon(look: &Look) -> El {
    let size = slot::icon_box(look);
    row()
        .size(size, size)
        .center()
        .child(
            icon(look.icon(IconName::Downloads), look.icon_size.sm.min(size))
                .color(look.kit.c.icon_accent),
        )
        .a11y_hidden()
}

fn rail_button(look: &Look, tooltip: String) -> El {
    notice_button_base(look, tooltip.clone())
        .help(tooltip)
        .help_side(Side::Right)
        .px(look.space.xs)
        .py(look.space.xs)
        .center()
        .child(notice_icon(look))
}

fn full_button(look: &Look, version: &str, description: String) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let labels = col()
        .grow(1.0)
        .min_w(0.0)
        .a11y_hidden()
        .child(
            text(tr("Update available"))
                .font(kit.ty.small_medium)
                .color(c.text_accent)
                .truncate(),
        )
        .child(
            text(format!("v{version}"))
                .font(kit.ty.small)
                .color(kit.alpha(c.text_accent, 0.85))
                .truncate(),
        );
    let dot = el()
        .size(6.0, 6.0)
        .radius(3.0)
        .fill(c.icon_accent)
        .a11y_hidden();
    notice_button_base(look, description)
        .px(look.space.xs + slot::ROW_INSET)
        .py(look.space.xs)
        .gap(look.space.sm)
        .child(notice_icon(look))
        .child(labels)
        .child(dot)
}

fn update_tooltip(release: &ReleaseMetadata, method: UpdateMethod) -> String {
    match method {
        UpdateMethod::InPlace => {
            rust_i18n::t!("Install Strata v%{value1}", value1 = release.version).into_owned()
        }
        UpdateMethod::Aur => rust_i18n::t!(
            "Strata v%{value1} is available through %{value2}",
            value1 = release.version,
            value2 = InstallSource::detect()
                .managed()
                .map_or_else(|| tr("your package manager"), ManagedInstall::manager)
        )
        .into_owned(),
        UpdateMethod::Omarchy => rust_i18n::t!(
            "Strata v%{value1} is available through Omarchy",
            value1 = release.version
        )
        .into_owned(),
        UpdateMethod::Pacman => rust_i18n::t!(
            "Strata v%{value1} is available through pacman",
            value1 = release.version
        )
        .into_owned(),
    }
}
