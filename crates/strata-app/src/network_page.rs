// SPDX-License-Identifier: MIT

//! The servers **Network** lists above the devices that advertise themselves: the connected ones
//! and the recent ones.

use rune::{Cursor, El, ScrollSpec, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use strata_components::dialog::form;
use strata_core::{i18n::tr, model::Location};
use strata_fs::services::is_network_root;
use strata_kit::{icons::IconName, look::Look};

use crate::{
    App, buttons,
    connect_server::recent::{self, same_mount},
    filter, shell,
    sidebar::{self, NetworkShare},
};

pub(crate) mod discovery;

/// Navigation moves the focus from keys that start with `surface-` into the listing.
const PANEL: &str = "surface-network";
const CLEAR: &str = "surface-network-clear";
const TITLE_EM: f32 = 1.0;
const SMALL_EM: f32 = 0.85;
const HEADING_WEIGHT: f32 = 600.0;
/// The panel's largest share of the window, so the devices below it stay in view.
const MAX_SHARE: f32 = 0.45;
const MIN_HEIGHT: f32 = 120.0;
const FALLBACK_HEIGHT: f32 = 320.0;

enum Server {
    Connected {
        address: Location,
        share: NetworkShare,
    },
    Recent(Location),
}

impl Server {
    fn address(&self) -> &Location {
        match self {
            Self::Connected { address, .. } | Self::Recent(address) => address,
        }
    }

    fn key(&self) -> String {
        match self {
            Self::Connected { share, .. } => format!("{PANEL}-share-{}", share.id),
            Self::Recent(address) => recent_key(address),
        }
    }
}

fn recent_key(address: &Location) -> String {
    format!("{PANEL}-recent-{}", address.display_path())
}

fn remove_key(address: &Location) -> String {
    format!("{}-remove", recent_key(address))
}

/// The connected servers, each under the address it was last opened at, then the recent ones
/// that are not connected.
fn servers(app: &App) -> (Vec<Server>, Vec<Server>) {
    let known = recent::known();
    let shares = sidebar::network_shares(app);
    let recent = known
        .iter()
        .filter(|server| !shares.iter().any(|share| same_mount(server, &share.root)))
        .cloned()
        .map(Server::Recent)
        .collect();
    let connected = shares
        .into_iter()
        .map(|share| {
            let listed = known.iter().find(|server| same_mount(server, &share.root));
            Server::Connected {
                address: listed.unwrap_or(&share.root).clone(),
                share,
            }
        })
        .collect();
    (connected, recent)
}

fn belongs(app: &App, location: &Location, depth: usize) -> bool {
    is_network_root(location)
        && !app.browser.is_chooser_mode()
        && !filter::shows_in_place(app, depth)
}

/// Whether servers are listed above `depth`'s folder.
pub(crate) fn shows(app: &App, location: &Location, depth: usize) -> bool {
    belongs(app, location, depth)
        && !(recent::known().is_empty() && sidebar::network_shares(app).is_empty())
}

pub(crate) fn panel(app: &App, location: &Location, depth: usize) -> Option<El> {
    if !belongs(app, location, depth) {
        return None;
    }
    let (connected, recent) = servers(app);
    if connected.is_empty() && recent.is_empty() {
        return None;
    }
    let look = &app.look;
    let keys = connected.iter().chain(&recent).map(Server::key).collect();
    let clear = (!recent.is_empty()).then(|| clear_button(look));
    let sections = col()
        .w_full()
        .min_w(0.0)
        .px(look.space.md)
        .pt(look.space.sm)
        .gap(look.space.sm)
        .children(section(look, tr("Connected"), &connected, None))
        .children(section(look, tr("Recent servers"), &recent, clear));
    let viewport = col()
        .key(PANEL)
        .w_full()
        .shrink()
        .min_h(0.0)
        .max_h(max_height(app))
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(buttons::vertical_arrows::<App>(sections, keys, PANEL));
    let devices = heading(look, tr("Available"), None);
    Some(
        col()
            .w_full()
            .shrink()
            .min_h(0.0)
            .gap(look.space.sm)
            .child(look.kit.scroll_bar(viewport))
            .child(col().w_full().min_w(0.0).px(look.space.md).child(devices)),
    )
}

/// Where the panel's text starts, for what is drawn under it.
fn text_inset(look: &Look) -> f32 {
    look.space.md + look.space.sm
}

fn max_height(app: &App) -> f32 {
    app.window_size().map_or(FALLBACK_HEIGHT, |(_, height)| {
        (height as f32 * MAX_SHARE).max(MIN_HEIGHT)
    })
}

fn section(look: &Look, title: String, servers: &[Server], action: Option<El>) -> Option<El> {
    if servers.is_empty() {
        return None;
    }
    Some(
        col()
            .role("group")
            .label(title.clone())
            .w_full()
            .min_w(0.0)
            .child(heading(look, title, action))
            .children(servers.iter().map(|server| server_row(look, server))),
    )
}

fn heading(look: &Look, title: String, action: Option<El>) -> El {
    let mut font = form::font(look, TITLE_EM);
    font.weight = HEADING_WEIGHT;
    row()
        .w_full()
        .min_w(0.0)
        .h(look.frame.control)
        .px(look.space.sm)
        .gap(look.space.sm)
        .items_center()
        .child(
            text(title)
                .font(font)
                .color(look.kit.c.text_base)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .children(action)
}

fn server_row(look: &Look, server: &Server) -> El {
    let name = server_name(server.address());
    row()
        .w_full()
        .min_w(0.0)
        .pr(look.space.sm)
        .gap(look.space.xs)
        .items_center()
        .child(open_button(look, server, &name))
        .children(trailing_button(look, server, &name))
}

/// The folder and the server it is on, as GVfs names a mount.
fn server_name(address: &Location) -> String {
    let uri = address.uri_value().unwrap_or_default();
    let host = glib::Uri::parse(uri, glib::UriFlags::NON_DNS | glib::UriFlags::PARSE_RELAXED)
        .ok()
        .and_then(|parsed| parsed.host());
    match host {
        Some(server) if address.parent().is_some() => rust_i18n::t!(
            "%{folder} on %{server}",
            folder = address.display_name(),
            server = server
        )
        .into_owned(),
        Some(server) => server.into(),
        None => address.display_name(),
    }
}

fn open_button(look: &Look, server: &Server, name: &str) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let address = server.address().clone();
    let shown = address.display_path();
    let line = |said: String, em: f32, ink| {
        text(said)
            .font(form::font(look, em))
            .color(ink)
            .truncate_middle()
            .w_full()
            .min_w(0.0)
    };
    let lines = col()
        .grow(1.0)
        .min_w(0.0)
        .a11y_hidden()
        .child(line(name.to_owned(), TITLE_EM, c.text_base))
        .child(line(shown.clone(), SMALL_EM, c.text_muted));
    let button = row()
        .grow(1.0)
        .min_w(0.0)
        .px(look.space.sm)
        .py(look.space.xs)
        .gap(look.space.md)
        .items_center()
        .radius(kit.radius.sm)
        .role("button")
        .label(name.to_owned())
        .description(shown)
        .cursor(Cursor::Pointer)
        .hover_fill(kit.alpha(c.bg_accent, 0.15))
        .press_fill(kit.alpha(c.bg_accent, 0.22))
        .focusable(true)
        .focus_ring(2.0, -2.0, c.border_focus)
        .on_press(move |app: &mut App, tx: &mut Tx| open(app, &address, tx))
        .child(
            icon(look.icon(IconName::Network), look.icon_size.lg)
                .color(c.icon_accent)
                .a11y_hidden(),
        )
        .child(lines);
    buttons::on_return(server.key(), button)
}

fn open(app: &mut App, address: &Location, tx: &mut Tx) {
    shell::publish(app);
    app.browser.navigate_location(address.clone(), true);
    shell::settle(app, tx);
}

fn trailing_button(look: &Look, server: &Server, name: &str) -> Option<El> {
    match server {
        Server::Connected { share, .. } => share
            .can_disconnect
            .then(|| disconnect_button(look, share, name)),
        Server::Recent(address) => Some(remove_button(look, address)),
    }
}

fn disconnect_button(look: &Look, share: &NetworkShare, name: &str) -> El {
    let label = rust_i18n::t!("Disconnect %{name}", name = name).into_owned();
    let id = share.id.clone();
    let button = IconButton::new(look.icon(IconName::Eject))
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(share.pending)
        .label(label.clone())
        .on_press(move |app: &mut App, tx: &mut Tx| sidebar::disconnect_share(app, &id, tx))
        .build(&look.kit)
        .help(label);
    buttons::on_return(format!("{PANEL}-share-{}-disconnect", share.id), button)
}

fn remove_button(look: &Look, address: &Location) -> El {
    let label = rust_i18n::t!(
        "Remove %{name} from recent servers",
        name = address.display_path()
    )
    .into_owned();
    let key = remove_key(address);
    let address = address.clone();
    let button = IconButton::new(look.icon(IconName::Close))
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(label.clone())
        .on_press(move |app: &mut App, tx: &mut Tx| remove(app, &address, tx))
        .build(&look.kit)
        .help(label);
    buttons::on_return(key, button)
}

fn remove(app: &mut App, address: &Location, tx: &mut Tx) {
    let listed = servers(app).1;
    let index = listed.iter().position(|server| server.address() == address);
    recent::remove(address.clone());
    let left = servers(app).1;
    match index.and_then(|index| left.get(index).or(left.last())) {
        Some(next) => tx.focus(remove_key(next.address()), tx.focus_visible()),
        None => focus_view(app, tx),
    }
}

fn clear_button(look: &Look) -> El {
    let clear = Button::new(tr("Clear"))
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(|app: &mut App, tx: &mut Tx| {
            recent::clear();
            focus_view(app, tx);
        })
        .build(&look.kit);
    buttons::on_return(CLEAR, clear)
}

fn focus_view(app: &App, tx: &mut Tx) {
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, false);
    }
}

#[cfg(test)]
mod tests;
