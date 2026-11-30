// SPDX-License-Identifier: MIT

use strata_core::{
    i18n::{count, tr},
    model::{Location, hidden_names::Leftover},
};
use strata_fs::services::LeftoverInside;

/// What a review card's "Contains" section shows, or a standalone status line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Inside {
    Contains(String),
    Status(String),
}

pub(super) fn title() -> String {
    tr("Items left by an interrupted operation")
}

pub(super) fn heading(kind: Leftover) -> String {
    tr(match kind {
        Leftover::Originals => "Set-aside originals",
        Leftover::MergeOriginals => "Originals set aside by a merge",
        Leftover::Original => "Set-aside original",
        Leftover::MaybeOriginal => "Possible original",
        Leftover::IncompleteCopy | Leftover::Probe => "Incomplete copy",
    })
}

pub(super) fn explanation(kind: Leftover) -> String {
    tr(match kind {
        Leftover::Originals => {
            "Originals moved aside before being replaced. Restore puts them back."
        }
        Leftover::MergeOriginals => {
            "Originals a merge moved aside before replacing them. Restore puts them back."
        }
        Leftover::Original => {
            "An original an earlier version kept under a hidden name. Restore brings it back under a new name."
        }
        Leftover::MaybeOriginal => {
            "May be a replaced original or an incomplete copy. Restore brings it back under a new name."
        }
        Leftover::IncompleteCopy | Leftover::Probe => {
            "A copy that never finished. Its source was not changed."
        }
    })
}

pub(super) fn restorable(kind: Leftover, folder: &Location) -> bool {
    match kind {
        Leftover::Originals | Leftover::MergeOriginals => folder.native_path().is_some(),
        Leftover::Original | Leftover::MaybeOriginal => true,
        Leftover::IncompleteCopy | Leftover::Probe => false,
    }
}

pub(super) fn recovered_name(taken: &[String]) -> String {
    let base = tr("Recovered item");
    std::iter::once(base.clone())
        .chain((1..).map(|number| format!("{base} ({number})")))
        .find(|name| !taken.contains(name))
        .unwrap_or(base)
}

pub(super) fn describe(inside: &LeftoverInside) -> Option<Inside> {
    match inside {
        LeftoverInside::Item => None,
        LeftoverInside::Items { names, more } if names.is_empty() && *more == 0 => {
            Some(Inside::Contains(tr("Nothing inside")))
        }
        LeftoverInside::Items { names, more } => {
            let mut lines: Vec<String> = names
                .iter()
                .map(|name| name.to_string_lossy().into_owned())
                .collect();
            if *more > 0 {
                lines.push(count("more_items", *more));
            }
            Some(Inside::Contains(lines.join("\n")))
        }
        LeftoverInside::StillOpen(reason) | LeftoverInside::Unreadable(reason) => {
            Some(Inside::Status(reason.clone()))
        }
        LeftoverInside::Gone => Some(Inside::Status(tr("No longer here"))),
    }
}
