// SPDX-License-Identifier: MIT

//! The card that says why **Network** found no devices, with the command that fixes it.

use std::path::Path;

use rune::{Color, El, ScrollSpec, Tx, col, row, text};
use rune_kit::Keybind;
use strata_components::dialog::{form, icon_tile};
use strata_desktop::services::package_manager::PackageManager;
use strata_fs::services::NetworkDiscovery;
use strata_kit::{icons::IconName, look::Look};

use super::{HEADING_WEIGHT, text_inset};
use crate::{
    App,
    location::labels::{self, AddressHint},
    missing_tools::{CopyFeedback, CopyableCommand},
    settings_dialog::controls::{card_surface, panel_border},
    shell,
    slots::{Frame, Part, Place, Scope, Setup},
    surface::Page,
};

const CARD: &str = "surface-discovery";
const COPY: &str = "surface-discovery-copy";
const CARD_WIDTH: f32 = 640.0;
const COMMAND_WIDTH: f32 = 400.0;
const TEXT_EM: f32 = 0.95;
const RADIUS: f32 = 6.0;
/// Fedora's `gvfs` already holds the backend.
const BACKEND_PACKAGES: &[(PackageManager, &str)] = &[
    (PackageManager::Pacman, "gvfs-dnssd"),
    (PackageManager::Apt, "gvfs-backends"),
    (PackageManager::Zypper, "gvfs-backends"),
];
const ANY_BACKEND_PACKAGE: &str = "gvfs-dnssd / gvfs-backends";
const START_AVAHI: &str = "sudo systemctl enable --now avahi-daemon";

/// What the commands depend on.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct System {
    pub(crate) manager: Option<PackageManager>,
    pub(crate) systemd: bool,
}

impl System {
    fn detect() -> Self {
        Self {
            manager: PackageManager::detect(),
            systemd: Path::new("/run/systemd/system").is_dir(),
        }
    }

    fn backend_package(self) -> Option<&'static str> {
        let (_, package) = BACKEND_PACKAGES
            .iter()
            .find(|(manager, _)| Some(*manager) == self.manager)?;
        Some(package)
    }

    fn command(self, found: NetworkDiscovery) -> Option<String> {
        match found {
            NetworkDiscovery::Searched => None,
            NetworkDiscovery::BackendMissing => {
                self.manager?.install_command(&[self.backend_package()?])
            }
            NetworkDiscovery::ServiceStopped => self.systemd.then(|| START_AVAHI.to_owned()),
        }
    }
}

#[derive(Default)]
pub(crate) struct Discovery {
    system: System,
    asked: bool,
    copied: CopyFeedback,
}

impl Discovery {
    #[cfg(test)]
    pub(crate) fn on_system(system: System) -> Self {
        Self {
            system,
            asked: true,
            ..Self::default()
        }
    }
}

fn nothing(_: &App, _: &mut Frame<'_, App>) -> Option<El> {
    None
}

impl Part for Discovery {
    const PLACE: Place<App> = Place::Overlays(nothing);
    const SCOPE: Scope = Scope::Window;

    fn new(_: &Setup<'_>) -> Self {
        Self::default()
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        if !app.discovery.asked && NetworkDiscovery::last() != NetworkDiscovery::Searched {
            app.discovery.asked = true;
            detect_system(app);
        }
        app.discovery.copied.poll(clock, tx)
    }
}

fn detect_system(app: &App) {
    let weak = shell::window_later(app).downgrade();
    glib::MainContext::default().spawn_local(async move {
        let Ok(system) = gio::spawn_blocking(System::detect).await else {
            return;
        };
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(move |app: &mut App, _: &mut Tx| {
            app.discovery.system = system;
            true
        });
        crate::host::queues::wake_pending();
    });
}

/// The card as one text, for the description of the listing.
pub(crate) fn described() -> String {
    let found = NetworkDiscovery::last();
    let explained = found.explanation(ANY_BACKEND_PACKAGE);
    labels::with_address_hint(&format!("{}\n{explained}", found.title()))
}

/// The card under the servers, or in the middle of a page without any.
pub(crate) fn page(app: &App, page: Page, under_servers: bool, retry: El) -> El {
    let look = &app.look;
    let viewport = col()
        .key(CARD)
        .w_full()
        .max_w(CARD_WIDTH)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(card(app, page, retry));
    let page = col().w_full().h_full().min_h(0.0).child(viewport);
    if under_servers {
        page.px(text_inset(look)).pb(look.space.md).items_start()
    } else {
        page.padding(look.space.md).items_center().justify_center()
    }
}

fn card(app: &App, page: Page, retry: El) -> El {
    let look = &app.look;
    let found = NetworkDiscovery::last();
    let card = match page {
        Page::Column => col(),
        Page::Pane => row().items_start(),
    };
    card.w_full()
        .min_w(0.0)
        .padding(look.space.lg)
        .gap(look.space.lg)
        .radius(look.round(RADIUS))
        .fill(card_surface(look))
        .border(1.0, panel_border(look))
        .border_layout()
        .child(tile(look, found))
        .child(body(app, found, retry).grow(1.0))
}

fn tile(look: &Look, found: NetworkDiscovery) -> El {
    let c = &look.kit.c;
    let (glyph, tone) = match found {
        NetworkDiscovery::Searched => (IconName::Network, &c.info),
        _ => (IconName::Warning, &c.warning),
    };
    icon_tile(look, glyph, (tone.bg, tone.border, tone.icon))
}

fn body(app: &App, found: NetworkDiscovery, retry: El) -> El {
    let look = &app.look;
    let c = &look.kit.c;
    let system = app.discovery.system;
    let package = system.backend_package().unwrap_or(ANY_BACKEND_PACKAGE);
    let command = system
        .command(found)
        .map(|command| command_box(app, &command));
    let mut title = form::font(look, 1.0);
    title.weight = HEADING_WEIGHT;
    let actions = row()
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .gap(look.space.md)
        .child(retry)
        .children(labels::address_hint().map(|hint| hint_line(look, hint)));
    col()
        .min_w(0.0)
        .gap(look.space.sm)
        .child(text(found.title()).font(title).color(c.text_base).wrap())
        .child(paragraph(look, found.explanation(package), c.text_muted).w_full())
        .children(command)
        .child(actions.mt(look.space.xs))
}

fn paragraph(look: &Look, said: String, ink: Color) -> El {
    text(said)
        .font(form::font(look, TEXT_EM))
        .color(ink)
        .wrap_anywhere()
}

/// The words are laid out one by one, so that the line wraps around the keycap. Their spaces do
/// not break, which keeps the width a trailing space would lose.
fn hint_line(look: &Look, hint: AddressHint) -> El {
    let words = |said: &str| {
        said.split_inclusive(' ')
            .map(|word| paragraph(look, word.replace(' ', "\u{a0}"), look.kit.c.text_muted))
            .collect::<Vec<_>>()
    };
    let keycap = Keybind::new(&[&hint.keys]).keep_case().build(&look.kit);
    let line = words(&hint.before)
        .into_iter()
        .chain([keycap])
        .chain(words(&hint.after));
    row()
        .role("label")
        .label(hint.to_string())
        .shrink()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .children(line.map(El::a11y_hidden))
}

fn command_box(app: &App, command: &str) -> El {
    let copyable = CopyableCommand {
        key: format!("{CARD}-command"),
        copy_key: COPY.to_owned(),
        command,
        copied: app.discovery.copied.shown(),
        on_copy: copy_command,
    };
    copyable.build(&app.look).min_w(0.0).max_w(COMMAND_WIDTH)
}

fn copy_command(app: &mut App, tx: &mut Tx) {
    let App {
        discovery,
        clipboard,
        ..
    } = app;
    if let Some(command) = discovery.system.command(NetworkDiscovery::last()) {
        discovery.copied.copy(&command, clipboard, tx);
    }
}

#[cfg(test)]
mod tests;
