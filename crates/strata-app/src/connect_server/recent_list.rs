// SPDX-License-Identifier: MIT

//! **Recent servers** in the **Connect to server** dialog.

use rune::{Cursor, El, ScrollSpec, TextEdit, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use strata_components::dialog::form;
use strata_core::{i18n::tr, model::Location};
use strata_kit::{icons::IconName, look::Look};

use super::{
    Form, focus_address, idle_form, recent, submit,
    view::{FIELDS_GAP, dialog_key},
};
use crate::{App, buttons, shell};

const MAX_HEIGHT: f32 = 168.0;
const ICON: f32 = 16.0;
const LIST: &str = "connect-server-recent-list";

pub(super) fn server_key(generation: u64, server: &Location) -> String {
    format!(
        "{}-recent-{}",
        dialog_key(generation),
        server.display_path()
    )
}

pub(super) fn remove_key(generation: u64, server: &Location) -> String {
    format!("{}-remove", server_key(generation, server))
}

pub(super) fn clear_key(generation: u64) -> String {
    format!("{}-clear-recent", dialog_key(generation))
}

pub(super) fn show(app: &App, generation: u64) {
    let later = shell::window_later(app).downgrade();
    glib::MainContext::default().spawn_local(async move {
        let Ok(servers) = recent::load().await else {
            return;
        };
        let Some(later) = later.upgrade() else {
            return;
        };
        later.then(move |app: &mut App, _: &mut Tx| {
            let form = app.connect_server.form.as_mut();
            let Some(form) = form.filter(|form| form.generation == generation) else {
                return false;
            };
            form.recent = servers;
            true
        });
        crate::host::queues::wake_pending();
    });
}

pub(super) fn connect(app: &mut App, server: &Location, tx: &mut Tx) {
    if let Some(form) = idle_form(app)
        && let Some(address) = server.uri_value()
    {
        form.address = TextEdit::new(address);
        submit(app, tx);
    }
}

pub(super) fn remove(app: &mut App, server: &Location, tx: &mut Tx) {
    let Some(form) = idle_form(app) else {
        return;
    };
    let Some(index) = form.recent.iter().position(|listed| listed == server) else {
        return;
    };
    recent::remove(form.recent.remove(index));
    let neighbour = form.recent.get(index).or_else(|| form.recent.last());
    match neighbour.map(|server| remove_key(form.generation, server)) {
        Some(key) => tx.focus(key, tx.focus_visible()),
        None => focus_address(form, tx),
    }
}

pub(super) fn clear(app: &mut App, tx: &mut Tx) {
    let Some(form) = idle_form(app) else {
        return;
    };
    form.recent.clear();
    recent::clear();
    focus_address(form, tx);
}

pub(super) fn section(look: &Look, form: &Form) -> Option<El> {
    if form.recent.is_empty() {
        return None;
    }
    let title = tr("Recent servers");
    let heading = row()
        .w_full()
        .items_center()
        .gap(look.space.sm)
        .child(form::field_label(look, title.clone()).grow(1.0).min_w(0.0))
        .child(clear_button(look, form));
    Some(
        col()
            .key(format!("{}-recent", dialog_key(form.generation)))
            .role("group")
            .label(title)
            .w_full()
            .shrink()
            .min_h(0.0)
            .gap(FIELDS_GAP)
            .child(heading)
            .child(list(look, form)),
    )
}

fn clear_button(look: &Look, form: &Form) -> El {
    let clear = Button::new(tr("Clear"))
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .disabled(form.connecting)
        .on_press(clear)
        .build(&look.kit);
    buttons::on_return(clear_key(form.generation), clear)
}

fn list(look: &Look, form: &Form) -> El {
    let kit = &look.kit;
    let keys = form
        .recent
        .iter()
        .map(|server| server_key(form.generation, server))
        .collect();
    let height = form.recent.len() as f32 * look.frame.control + 2.0 * look.space.xs;
    // The scroll bar would otherwise cover the remove buttons.
    let end = if height > MAX_HEIGHT {
        look.space.lg
    } else {
        look.space.xs
    };
    let rows = col().w_full().padding(look.space.xs).pr(end).children(
        form.recent
            .iter()
            .map(|server| server_row(look, form, server)),
    );
    let radius = look.round(kit.radius.md);
    let viewport = col()
        .key(LIST)
        .w_full()
        .shrink()
        .min_h(look.frame.control + 2.0 * look.space.xs)
        .max_h(MAX_HEIGHT)
        .radius(radius)
        .clip_rounded(radius)
        .border(1.0, kit.c.border_base)
        .border_layout()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(buttons::vertical_arrows::<App>(rows, keys, LIST));
    kit.scroll_bar(viewport)
}

fn server_row(look: &Look, form: &Form, server: &Location) -> El {
    let connect = server_button(look, form, server);
    let remove = remove_button(look, form, server);
    row()
        .w_full()
        .items_center()
        .gap(look.space.xs)
        .child(connect)
        .child(remove)
}

fn server_button(look: &Look, form: &Form, server: &Location) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let address = server.display_path();
    let ink = if form.connecting {
        c.text_muted
    } else {
        c.text_base
    };
    let face = row()
        .grow(1.0)
        .min_w(0.0)
        .h(look.frame.control)
        .px(look.space.sm)
        .gap(look.space.sm)
        .items_center()
        .radius(kit.radius.sm)
        .role("button")
        .label(address.clone())
        .child(
            icon(look.icon(IconName::Network), ICON)
                .color(c.text_muted)
                .a11y_hidden(),
        )
        .child(
            text(address)
                .font(form::font(look, 1.0))
                .color(ink)
                .truncate_middle()
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden(),
        );
    let key = server_key(form.generation, server);
    if form.connecting {
        return face.key(key).disabled(true);
    }
    let server = server.clone();
    let button = face
        .cursor(Cursor::Pointer)
        .hover_fill(kit.alpha(c.bg_accent, 0.15))
        .press_fill(kit.alpha(c.bg_accent, 0.22))
        .focusable(true)
        .focus_ring(2.0, -2.0, c.border_focus)
        .on_press(move |app: &mut App, tx: &mut Tx| connect(app, &server, tx));
    buttons::on_return(key, button)
}

fn remove_button(look: &Look, form: &Form, server: &Location) -> El {
    let label = rust_i18n::t!(
        "Remove %{name} from recent servers",
        name = server.display_path()
    )
    .into_owned();
    let key = remove_key(form.generation, server);
    let server = server.clone();
    let remove = IconButton::new(look.icon(IconName::Close))
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(form.connecting)
        .label(label.clone())
        .on_press(move |app: &mut App, tx: &mut Tx| remove(app, &server, tx))
        .build(&look.kit)
        .help(label);
    buttons::on_return(key, remove)
}
