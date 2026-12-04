// SPDX-License-Identifier: MIT

//! GTK's `GtkColorChooserWidget`: a palette of swatches over a row of custom colours, and an
//! editor with a sample, a hex entry, a vertical hue scale and a value/saturation plane.

mod editor;
mod palette;
mod state;
mod view;
mod words;

pub use state::ColorChooserState;
pub use view::ColorChooser;
pub use words::ChooserWords;

#[cfg(test)]
mod tests;
