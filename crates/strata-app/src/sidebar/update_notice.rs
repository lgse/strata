// SPDX-License-Identifier: MIT

//! The sidebar's footer notices: an update of Strata, and updates of community plugins and
//! integrations.

use rune::{Color, Cursor, El, Side, Tx, col, el, icon, row, text};
use strata_components::sidebar::Step;
use strata_core::i18n::{count, join_sentences, list, tr};
use strata_desktop::services::{InstallSource, ManagedInstall, ReleaseMetadata, UpdateMethod};
use strata_kit::{icons::IconName, look::Look, slots::sidebar as slot, typography};

use crate::{
    App, buttons,
    settings_dialog::{self, AvailableUpdate, ExtrasNotice},
};

pub(crate) const KEY: &str = "sidebar-update-notice";
pub(crate) const EXTRAS_KEY: &str = "sidebar-extras-notice";

#[cfg(test)]
std::thread_local! {
    static TEST_NOTICE: std::cell::RefCell<Option<AvailableUpdate>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn seed_for_test(notice: Option<AvailableUpdate>) {
    TEST_NOTICE.with(|slot| *slot.borrow_mut() = notice);
}

/// What the footer tells the user about.
pub(super) struct Notices {
    app: Option<AvailableUpdate>,
    extras: Option<ExtrasNotice>,
}

/// `None` when there is nothing to tell.
pub(super) fn for_sidebar(app: &App) -> Option<Notices> {
    if app.browser.is_chooser_mode() {
        return None;
    }
    let notices = Notices {
        app: app_update(app),
        extras: settings_dialog::extras_notice(app),
    };
    (notices.app.is_some() || notices.extras.is_some()).then_some(notices)
}

fn app_update(app: &App) -> Option<AvailableUpdate> {
    #[cfg(test)]
    if let Some(notice) = TEST_NOTICE.with(|slot| slot.borrow().clone()) {
        return Some(notice);
    }
    settings_dialog::available_update(app)
}

pub(super) fn build(look: &Look, notices: &Notices, step: Step) -> El {
    let buttons = [
        notices
            .app
            .as_ref()
            .map(|update| app_button(look, update, step)),
        notices
            .extras
            .map(|notice| extras_button(look, notice, step)),
    ];
    let divider = || {
        el().w_full()
            .h(1.0)
            .fill(slot::divider_color(look))
            .a11y_hidden()
    };
    col().key("sidebar-update-area").w_full().children(
        buttons
            .into_iter()
            .flatten()
            .flat_map(|button| [divider(), button]),
    )
}

fn app_button(look: &Look, notice: &AvailableUpdate, step: Step) -> El {
    let tooltip = update_tooltip(&notice.release, notice.method);
    let button = button(
        look,
        Copy {
            title: tr("Update available"),
            detail: format!("v{}", notice.release.version),
            description: tooltip.clone(),
            tooltip,
        },
        step,
    );
    buttons::on_return(
        KEY,
        button.on_press(|app: &mut App, tx: &mut Tx| {
            settings_dialog::open_update_dialog_tx(app, Some(KEY.to_owned()), tx);
        }),
    )
}

fn extras_button(look: &Look, notice: ExtrasNotice, step: Step) -> El {
    let pages = [
        (notice.plugins, "Plugins"),
        (notice.integrations, "Integrations"),
    ];
    let detail = list(
        pages
            .into_iter()
            .filter(|(updates, _)| *updates > 0)
            .map(|(_, page)| tr(page)),
    );
    let title = count("extra_updates", notice.plugins + notice.integrations);
    let button = button(
        look,
        Copy {
            tooltip: join_sentences(&title, &detail),
            title,
            description: detail.clone(),
            detail,
        },
        step,
    );
    buttons::on_return(
        EXTRAS_KEY,
        button.on_press(move |app: &mut App, tx: &mut Tx| {
            settings_dialog::open_extras_updates_tx(app, notice, tx);
        }),
    )
}

struct Copy {
    title: String,
    detail: String,
    /// What the button is called beside its title.
    description: String,
    /// On the rail, which shows neither `title` nor `detail`.
    tooltip: String,
}

fn button(look: &Look, copy: Copy, step: Step) -> El {
    match step {
        Step::Rail => rail_button(look, copy),
        Step::Full | Step::Hidden => full_button(look, copy),
    }
}

const MIN_HEIGHT: f32 = 38.0;

fn notice_min_height(look: &Look) -> f32 {
    let ty = &look.kit.ty;
    let labels = typography::line_of(ty.small_medium) + typography::line_of(ty.small);
    let content = labels.max(slot::icon_box(look));
    (content + 2.0 * look.space.xs).max(MIN_HEIGHT)
}

fn notice_button_base(look: &Look, title: String, description: String) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    row()
        .role("button")
        .label(title)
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

fn rail_button(look: &Look, copy: Copy) -> El {
    notice_button_base(look, copy.title, copy.description)
        .help(copy.tooltip)
        .help_side(Side::Right)
        .px(look.space.xs)
        .py(look.space.xs)
        .center()
        .child(notice_icon(look))
}

fn full_button(look: &Look, copy: Copy) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let labels = col()
        .grow(1.0)
        .min_w(0.0)
        .a11y_hidden()
        .child(
            text(copy.title.clone())
                .font(kit.ty.small_medium)
                .color(c.text_accent)
                .truncate(),
        )
        .child(
            text(copy.detail)
                .font(kit.ty.small)
                .color(kit.alpha(c.text_accent, 0.85))
                .truncate(),
        );
    let dot = el()
        .size(6.0, 6.0)
        .radius(3.0)
        .fill(c.icon_accent)
        .a11y_hidden();
    notice_button_base(look, copy.title, copy.description)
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
        UpdateMethod::Aur | UpdateMethod::Notify => rust_i18n::t!(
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
