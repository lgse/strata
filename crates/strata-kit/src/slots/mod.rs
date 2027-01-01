// SPDX-License-Identifier: MIT

use crate::tokens::Token;

#[cfg(doc)]
use crate::look::Look;

pub mod card;
pub mod category;
pub mod collection;
pub mod columns;
pub mod footer;
pub mod header;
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
    pub category: category::Category,
    pub collection: collection::Collection,
    pub columns: columns::Columns,
    pub footer: footer::Footer,
    pub header: header::Header,
    pub icons: icons::Icons,
    pub list: list::List,
    pub media: media::Media,
    pub pane: pane::Pane,
    pub scroll: scroll::Scroll,
    pub sidebar: sidebar::Sidebar,
    pub tabs: tabs::Tabs,
}

pub const TOKENS: &[(&str, &[Token])] = &[
    ("category", category::TOKENS),
    ("collection", collection::TOKENS),
    ("columns", columns::TOKENS),
    ("footer", footer::TOKENS),
    ("header", header::TOKENS),
    ("icons", icons::TOKENS),
    ("list", list::TOKENS),
    ("media", media::TOKENS),
    ("pane", pane::TOKENS),
    ("pane", pane::CARD_TOKENS),
    ("scroll", scroll::TOKENS),
    ("sidebar", sidebar::TOKENS),
    ("sidebar", sidebar::CARD_TOKENS),
    ("tabs", tabs::TOKENS),
    ("tabs", tabs::CARD_TOKENS),
];
