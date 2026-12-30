// SPDX-License-Identifier: MIT

use std::time::Duration;

/// A machine-readable destination inside a previewed file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PreviewTarget {
    /// A 1-based PDF page.
    Page(u32),
    /// A 1-based source line, with an optional 1-based column.
    Line { line: u32, column: Option<u32> },
    /// A media playback position.
    Time(Duration),
}

/// Which form of a document the preview shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DocumentView {
    #[default]
    Rendered,
    Source,
}

impl DocumentView {
    /// The other form: what the header's switch button offers.
    pub fn other(self) -> DocumentView {
        match self {
            DocumentView::Rendered => DocumentView::Source,
            DocumentView::Source => DocumentView::Rendered,
        }
    }
}

/// Where find stands in the hosted view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FindStatus {
    /// The selected match, from 1, or `None` with no match selected.
    pub current: Option<usize>,
    /// How many matches the query has.
    pub total: usize,
}

pub trait HostedPreview {
    fn document_view(&self) -> Option<DocumentView> {
        None
    }
    fn wrap(&self) -> Option<bool> {
        None
    }
    /// Whether the header offers to turn the picture ([`super::DrawerIntent::Rotate`]).
    fn rotatable(&self) -> bool {
        false
    }
    fn searchable(&self) -> bool {
        false
    }
    /// Runs `query`: selects and reveals the first match. An empty query clears the matches.
    fn find(&mut self, _query: &str) {}
    /// Moves to the next match, or the previous one, wrapping at either end.
    fn find_step(&mut self, _forward: bool) {}
    fn find_status(&self) -> Option<FindStatus> {
        None
    }
    /// Whether the find results cover only part of the document (e.g., a truncated or unavailable text index).
    fn find_partial(&self) -> bool {
        false
    }
    /// The find bar closed: drop the highlights and keep the selected match selected.
    fn find_end(&mut self) {}
    /// Jumps to `target` when this viewer understands that kind of destination. Returns whether
    /// the target was accepted (possibly waiting until the viewer is ready).
    fn jump_to(&mut self, _target: PreviewTarget, _tx: &mut rune::Tx) -> bool {
        false
    }
    fn busy(&self) -> Option<&str> {
        None
    }
}

/// A view with nothing to offer the header: placeholders and the empty reserved slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoPreview;

impl HostedPreview for NoPreview {}
