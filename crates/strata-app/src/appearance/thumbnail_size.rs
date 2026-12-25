// SPDX-License-Identifier: MIT

//! The icon and thumbnail size of the view shown: its commands, and what the views' sizes share.

use rune::Tx;
use strata_components::{
    collection::element::CollectionState, contract::EntrySource, icons_grid::SizeCommand,
    progress_dock::Notice,
};
use strata_core::model::Location;
use strata_desktop::keys::{
    Map, Modifiers,
    bindings::{THUMBNAILS_LARGER, THUMBNAILS_RESET, THUMBNAILS_SMALLER},
};

use crate::{
    App, columns,
    commands::{Action, Keys, Outcome, Stage},
    icons, list, shell,
};

const SIZE_NOTICE_DURATION: f64 = 1.2;

pub(super) const LARGER: Action<App> = Action::new("thumbnails-larger", |app, _, tx| {
    apply(app, SizeCommand::Step(1), tx)
})
.command(THUMBNAILS_LARGER)
.keys(&[Keys::at(
    Stage::ZoomShortcut,
    &[THUMBNAILS_LARGER.in_map(Map::Default)],
)]);

pub(super) const SMALLER: Action<App> = Action::new("thumbnails-smaller", |app, _, tx| {
    apply(app, SizeCommand::Step(-1), tx)
})
.command(THUMBNAILS_SMALLER)
.keys(&[Keys::at(
    Stage::ZoomShortcut,
    &[THUMBNAILS_SMALLER.in_map(Map::Default)],
)]);

pub(super) const RESET: Action<App> = Action::new("thumbnails-reset", |app, _, tx| {
    apply(app, SizeCommand::Reset, tx)
})
.command(THUMBNAILS_RESET)
.keys(&[Keys::at(
    Stage::ZoomShortcut,
    &[THUMBNAILS_RESET.ignoring(Modifiers::empty())],
)]);

fn apply(app: &mut App, command: SizeCommand, tx: &mut Tx) -> Outcome {
    let apply = match shell::view_focus(app) {
        Some(columns::VIEW) => columns::size::apply,
        Some(list::VIEW) => list::size::apply,
        Some(icons::VIEW) => icons::size::apply,
        _ => return Outcome::Declined,
    };
    crate::tenxer::cancel_chord(app);
    apply(app, command, tx);
    Outcome::Ran
}

pub(crate) fn step(app: &mut App, steps: i32, tx: &mut Tx) {
    let _ = apply(app, SizeCommand::Step(steps), tx);
}

/// Briefly says the size a key or the wheel left the view at.
pub(crate) fn notify(app: &mut App, size: i32, tx: &mut Tx) {
    let notice = Notice::new(rust_i18n::t!("Thumbnail size: %{size}px", size = size).into_owned())
        .status()
        .shown_for(SIZE_NOTICE_DURATION);
    crate::transfer::show_notice(app, notice, tx);
}

/// A saved size in points.
pub(crate) fn points(saved: i32) -> f32 {
    f32::from(i16::try_from(saved).unwrap_or(i16::MAX))
}

pub(crate) fn saved(points: f32) -> i32 {
    points.round() as i32
}

/// Keeps the cursor in view across a size change, where it was in view before it.
pub(crate) fn keep_cursor_shown(
    scope: &str,
    source: &dyn EntrySource,
    collection: &CollectionState,
    tx: &mut Tx,
) {
    if let Some(index) = collection.selection.cursor_index(source)
        && collection.visible_range().contains(&index)
    {
        collection.reveal(scope, source, index, tx);
    }
}

/// What a folder's size is resolved from, beside the folder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Source<T> {
    /// The folder views' revision: a change there is read again.
    pub(crate) revision: u64,
    /// Whether folders' views are remembered.
    pub(crate) remember: bool,
    pub(crate) default: T,
}

/// The size last resolved for the folder a view shows. A size kept nowhere may be shown over it.
#[derive(Debug)]
pub(crate) struct Resolved<T> {
    folder: Option<Location>,
    source: Source<T>,
    size: T,
}

impl<T: Copy + PartialEq> Resolved<T> {
    pub(crate) fn new(source: Source<T>) -> Self {
        Self {
            folder: None,
            source,
            size: source.default,
        }
    }

    pub(crate) fn is_current(&self, folder: Option<&Location>, source: Source<T>) -> bool {
        self.folder.as_ref() == folder && self.source == source
    }

    /// Records a new resolution; true when the view should take its size.
    pub(crate) fn record(&mut self, folder: Option<Location>, source: Source<T>, size: T) -> bool {
        let anew = self.folder != folder || self.size != size;
        *self = Self {
            folder,
            source,
            size,
        };
        anew
    }
}
