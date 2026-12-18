// SPDX-License-Identifier: MIT

//! The 10xer chord panel: the armed chord, its pill and its panel of next keys.

mod state;
mod view;

pub use state::{ChordMap, ChordOption, ChordOutcome, ChordState};
pub use view::{PanelRoom, TrailingPane, option_key, panel, panel_in, panel_key, pill, pill_key};
