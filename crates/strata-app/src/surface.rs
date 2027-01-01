// SPDX-License-Identifier: MIT

use std::{borrow::Cow, time::Duration};

use rune::{Align, El, LiveRegion, Tx, col, icon, row, text};
use strata_components::{
    contract::EntrySource,
    dialog::{form, outline_button, outline_button_with_icon},
};
use strata_core::{i18n::tr, model::Location};
use strata_fs::services::{NetworkDiscovery, is_network_root};
use strata_kit::{icons::IconName, look::Look};

use crate::{
    App, buttons,
    listing::{Column, Load},
    location, network_page, shell,
};

pub(crate) const GRACE: Duration = Duration::from_millis(150);

#[derive(Debug, Default)]
struct Reading {
    of: Option<Location>,
    since: f64,
    announced: bool,
}

/// What a listing with no shown entries communicates to visuals and assistive technology.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status<'a> {
    /// Reading within [`GRACE`]: silent description and blank viewport.
    Pending,
    /// Reading past [`GRACE`]: announced as loading and rendered as a view-shaped skeleton.
    Loading(&'a str),
    /// Finished reading with no entries: rendered as the empty-directory message.
    Empty(&'a str),
    /// The Network folder holds nothing: rendered as the reason, with Retry.
    Undiscovered(String),
    /// Failed to read: rendered as the error message with Retry (and optional Administrator) actions.
    Failed(String),
}

impl<'a> Status<'a> {
    pub(crate) fn description(&self) -> Cow<'a, str> {
        match self {
            Self::Pending => Cow::Borrowed(""),
            Self::Loading(said) | Self::Empty(said) => Cow::Borrowed(said),
            Self::Undiscovered(said) | Self::Failed(said) => Cow::Owned(said.clone()),
        }
    }
}

/// GTK drew a column's status page (`.directory-feedback`) apart from a pane's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    /// Padded, dim and centre-justified.
    Column,
    /// Unpadded, in the text colour, its lines left-justified.
    Pane,
}

const MESSAGE_EM: f32 = 0.95;
const PAGE_GAP: f32 = 8.0;
/// Keeps the reason an empty Network folder gives readable in a wide pane.
const REASON_WIDTH: f32 = 520.0;
/// `.retry-button`'s top margin.
const ACTION_MARGIN: f32 = 4.0;
/// `.directory-feedback`'s padding.
const COLUMN_PAD: f32 = 24.0;

/// What a view's listings say while they show no entry, and the reads they are waiting out.
pub(crate) struct Surface {
    page: Page,
    empty: String,
    loading: String,
    retry: String,
    administrator: String,
    not_responding: String,
    disconnected: String,
    administrator_notice: String,
    readings: Vec<Reading>,
}

/// The listing is being read and shows nothing yet.
fn reading(listing: &Column) -> bool {
    listing.len() == 0 && listing.is_loading() && !matches!(listing.load(), Load::Failed(_))
}

impl Reading {
    fn watch(&mut self, listing: Option<&Column>, clock: f64, tx: &mut Tx) -> bool {
        let Some(listing) = listing.filter(|listing| reading(listing)) else {
            *self = Self::default();
            return false;
        };
        if self.of.as_ref() != Some(listing.location()) {
            *self = Self {
                of: Some(listing.location().clone()),
                since: clock,
                announced: false,
            };
            tx.wake_after(GRACE);
            return false;
        }
        if self.announced {
            return false;
        }
        let left = GRACE.as_secs_f64() - (clock - self.since);
        // A wake lands on its deadline give or take the clock's rounding.
        if left > 1e-6 {
            tx.wake_after(Duration::from_secs_f64(left));
            return false;
        }
        self.announced = true;
        true
    }
}

impl Surface {
    pub(crate) fn translated(page: Page) -> Self {
        Self {
            page,
            empty: tr("This directory is empty"),
            loading: tr("Loading"),
            retry: tr("Retry"),
            administrator: tr("Open as Administrator"),
            not_responding: tr("Not responding. This list may be out of date."),
            disconnected: tr("Disconnected. This location is no longer mounted."),
            administrator_notice: tr(
                "Browsing as administrator. New items belong to root, and deleted items skip Trash.",
            ),
            readings: Vec::new(),
        }
    }

    pub(crate) fn status<'a>(&'a self, place: usize, listing: &'a Column) -> Option<Status<'a>> {
        if listing.len() > 0 {
            return None;
        }
        let announced = self.readings.get(place).is_some_and(|read| read.announced);
        let network = is_network_root(listing.location());
        match listing.load() {
            Load::Failed(message) if network => {
                Some(Status::Failed(location::labels::with_address_hint(message)))
            }
            Load::Failed(message) => Some(Status::Failed(unreadable(message))),
            _ if reading(listing) && announced => Some(Status::Loading(&self.loading)),
            _ if reading(listing) => Some(Status::Pending),
            _ if network => Some(Status::Undiscovered(location::labels::with_address_hint(
                &NetworkDiscovery::last().message(),
            ))),
            _ => Some(Status::Empty(&self.empty)),
        }
    }

    pub(crate) fn watch<'a>(
        &mut self,
        listings: impl ExactSizeIterator<Item = Option<&'a Column>>,
        clock: f64,
        tx: &mut Tx,
    ) -> bool {
        self.readings.resize_with(listings.len(), Reading::default);
        let mut changed = false;
        for (read, listing) in self.readings.iter_mut().zip(listings) {
            changed |= read.watch(listing, clock, tx);
        }
        changed
    }
}

fn unreadable(message: &str) -> String {
    rust_i18n::t!(
        "Unable to read this directory\n%{message}",
        message = message
    )
    .into_owned()
}

/// An empty Network folder's reason sits under the servers listed there, when there are any.
fn sits_under_servers(app: &App, status: &Status<'_>, depth: Option<usize>) -> bool {
    let Some(depth) = depth.filter(|_| matches!(status, Status::Undiscovered(_))) else {
        return false;
    };
    let location = app.browser.location_at(depth);
    location.is_some_and(|location| network_page::shows(app, &location, depth))
}

fn message(look: &Look, page: Page, status: &Status<'_>, under_servers: bool) -> El {
    let c = &look.kit.c;
    let column = page == Page::Column;
    let colour = match (status, column) {
        (Status::Failed(_), _) => c.text_accent,
        (_, true) => c.text_muted,
        (_, false) => c.text_base,
    };
    let reason = matches!(status, Status::Undiscovered(_));
    let justify = match under_servers {
        false if column || reason => Align::Center,
        _ => Align::Start,
    };
    let message = text(status.description().into_owned())
        .font(form::font(look, MESSAGE_EM))
        .color(colour)
        .align(justify)
        .wrap();
    if reason {
        message.max_w(REASON_WIDTH)
    } else {
        message
    }
}

/// The page of an empty or failed listing. `depth` is the column that Retry reads again.
pub(crate) fn drawn(app: &App, surface: &Surface, status: &Status<'_>, depth: Option<usize>) -> El {
    let look = &app.look;
    let under_servers = sits_under_servers(app, status, depth);
    let page = col().w_full().gap(PAGE_GAP);
    let page = if under_servers {
        page.px(network_page::text_inset(look)).items_start()
    } else {
        let pad = match surface.page {
            Page::Column => COLUMN_PAD,
            Page::Pane => 0.0,
        };
        page.h_full().padding(pad).items_center().justify_center()
    };
    let page = page.child(message(look, surface.page, status, under_servers));
    let retries = matches!(status, Status::Undiscovered(_) | Status::Failed(_));
    let Some(depth) = depth.filter(|_| retries) else {
        return page;
    };
    let placed = |key: String, button: El| buttons::on_return(key, button).mt(ACTION_MARGIN);
    let page = match administrator(app, depth) {
        Some(_) => page.child(placed(
            format!("surface-administrator-{depth}"),
            outline_button(
                look,
                surface.administrator.clone(),
                move |app: &mut App, tx| open_as_administrator(app, depth, tx),
            ),
        )),
        None => page,
    };
    page.child(placed(
        format!("surface-retry-{depth}"),
        outline_button_with_icon(
            look,
            IconName::Refresh,
            surface.retry.clone(),
            move |app: &mut App, tx| retry(app, depth, tx),
        ),
    ))
}

pub(crate) fn failed(listing: &Column, depth: usize) -> Option<usize> {
    matches!(listing.load(), Load::Failed(_)).then_some(depth)
}

/// A status or informational notice banner placed above a listing.
pub(crate) struct Notice<'a> {
    pub(crate) key: String,
    pub(crate) glyph: IconName,
    pub(crate) text: &'a str,
    pub(crate) live: bool,
}

/// Renders one listing notice banner using semantic accent-tint and border tokens.
pub(crate) fn notice_banner(look: &Look, notice: Notice<'_>) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    styled_notice_banner(
        look,
        notice,
        (
            kit.alpha(c.bg_accent, 0.12),
            kit.alpha(c.std_border, 0.5),
            c.icon_accent,
        ),
    )
}

fn danger_notice_banner(look: &Look, notice: Notice<'_>) -> El {
    let c = &look.kit.c;
    styled_notice_banner(look, notice, (c.danger.bg, c.danger.border, c.danger.icon))
}

fn styled_notice_banner(
    look: &Look,
    notice: Notice<'_>,
    (fill, border, icon_color): (rune::Color, rune::Color, rune::Color),
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let body = col().grow(1.0).min_w(0.0).child(
        text(notice.text.to_owned())
            .font(kit.ty.small)
            .color(c.text_base)
            .wrap_anywhere()
            .w_full()
            .a11y_hidden(),
    );
    let mut banner = row()
        .key(notice.key)
        .role("status")
        .label(notice.text.to_owned())
        .w_full()
        .min_w(0.0)
        .px(look.space.lg)
        .py(look.space.sm)
        .gap(look.space.md)
        .items_start()
        .fill(fill)
        .border_sides([0.0, 0.0, 1.0, 0.0], border)
        .child(
            icon(look.icon(notice.glyph), look.icon_size.md)
                .color(icon_color)
                .a11y_hidden(),
        )
        .child(body);
    if notice.live {
        banner = banner.live_region(LiveRegion::Polite);
    }
    banner
}

/// Where listing notices are placed for a column.
pub(crate) struct NoticeSlot<'a> {
    pub(crate) scope: &'a str,
    pub(crate) listing: &'a Column,
    pub(crate) administrator: bool,
}

/// Listing notices stacked above a column's entries (disconnected, stalled-mount, and administrator warnings).
pub(crate) fn notices(look: &Look, surface: &Surface, slot: NoticeSlot<'_>) -> Option<El> {
    let mut banners = Vec::new();
    if slot.listing.disconnected()
        && (slot.listing.len() > 0 || !matches!(slot.listing.load(), Load::Failed(_)))
    {
        banners.push(danger_notice_banner(
            look,
            Notice {
                key: format!("{}-disconnected", slot.scope),
                glyph: IconName::Error,
                text: &surface.disconnected,
                live: true,
            },
        ));
    } else if slot.listing.not_responding() && !matches!(slot.listing.load(), Load::Failed(_)) {
        banners.push(notice_banner(
            look,
            Notice {
                key: format!("{}-not-responding", slot.scope),
                glyph: IconName::Warning,
                text: &surface.not_responding,
                live: true,
            },
        ));
    }
    if slot.administrator && slot.listing.location().is_administrator() {
        banners.push(notice_banner(
            look,
            Notice {
                key: format!("{}-administrator", slot.scope),
                glyph: IconName::Lock,
                text: &surface.administrator_notice,
                live: false,
            },
        ));
    }
    match banners.len() {
        0 => None,
        1 => banners.pop(),
        _ => Some(col().w_full().min_w(0.0).children(banners)),
    }
}

fn administrator(app: &App, depth: usize) -> Option<Location> {
    app.browser.column_snapshot(depth)?.administrator
}

/// Retry: the column's folder is read again (`install_pane_surface`'s `retry_column`).
fn retry(app: &mut App, depth: usize, tx: &mut Tx) {
    shell::publish(app);
    if !crate::open_failed::retry_disconnected(app, depth) {
        app.browser.retry_column(depth);
    }
    shell::settle(app, tx);
}

fn open_as_administrator(app: &mut App, depth: usize, tx: &mut Tx) {
    let Some(administrator) = administrator(app, depth) else {
        return;
    };
    shell::publish(app);
    app.browser.navigate_location(administrator, true);
    shell::settle(app, tx);
}

#[cfg(test)]
pub(crate) mod tests;
