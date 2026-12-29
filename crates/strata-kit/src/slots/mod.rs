// SPDX-License-Identifier: MIT

use crate::tokens::Token;

#[cfg(doc)]
use crate::look::Look;

pub mod card;
pub mod collection;
pub mod columns;
pub mod icons;
pub mod list;
pub mod media;
pub mod pane;
pub mod scroll;
pub mod sidebar;
pub mod tabs;

#[cfg(test)]
mod tests;

/// Every slot's tokens, held in `Look::slots`.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Slots {
    pub collection: collection::Collection,
    pub columns: columns::Columns,
    pub footer: card::Bar,
    pub header: card::Bar,
    pub icons: icons::Icons,
    pub list: list::List,
    pub media: media::Media,
    pub pane: pane::Pane,
    pub scroll: scroll::Scroll,
    pub sidebar: sidebar::Sidebar,
    pub tabs: tabs::Tabs,
}

pub const TOKENS: &[(&str, &[Token])] = &[
    ("collection", collection::TOKENS),
    ("columns", columns::TOKENS),
    ("footer", card::FOOTER),
    ("header", card::HEADER),
    ("icons", icons::TOKENS),
    ("list", list::TOKENS),
    ("media", media::TOKENS),
    ("pane", pane::TOKENS),
    ("pane", pane::HEADER_TOKENS),
    ("scroll", scroll::TOKENS),
    ("sidebar", sidebar::TOKENS),
    ("sidebar", sidebar::CARD_TOKENS),
    ("tabs", tabs::TOKENS),
];
