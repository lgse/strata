// SPDX-License-Identifier: MIT

#![warn(missing_docs)]

mod part;
mod queue;
mod step;
mod store;

#[cfg(test)]
mod tests;

pub use part::{
    BADGE, CornerBadge, ERROR_CHIP, GLYPH, IconSlot, ResolvedChip, SYMLINK, THUMB, entry_glyph,
    entry_glyph_in, folder_badge, icon_opacity, icon_slot, picture, src_over,
};
pub(crate) use part::{
    ChipSpec, badge_size, file_icon_opacity, folder_badge_hover, mark_icon, overlay_badge,
    overlay_chip, overlay_error_chip, overlay_symlink, symlink_emblem,
};
pub use queue::{Direction, Request, Tier, ViewerId, Viewport};
pub use step::Step;
pub use store::{Landed, Outcome, Settings, State, Stats, Thumb, ThumbnailStore, Ticket, Why};
