// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::Tx;
use strata_components::progress_dock::Notice;
use strata_core::{
    i18n::{capitalize_first, count, list, quoted, tr},
    model::Location,
};
use strata_fs::services::{
    Holder, KeptCause, KeptItem, RenameCause, RenamedItem, SkippedItem, SpecialKind,
    TransferReport, io_error_detail,
};

use crate::{
    App,
    conflict_dialog::shown_name,
    error_dialog::{self, Error},
};

const NOTICE_SECONDS: f64 = 6.0;
const NOTICE_CHARS: usize = 120;
const LISTED_ITEMS: usize = 8;

pub(super) fn cancelled_summary(completed: usize, failed: usize, not_attempted: usize) -> String {
    rust_i18n::t!(
        "%{results}.\n\nCompleted changes were not reverted.",
        results = capitalize_first(list([
            count("items_completed", completed),
            count("items_failed", failed),
            count("items_not_attempted", not_attempted),
        ]))
    )
    .into_owned()
}

fn display_name(location: &Location) -> String {
    shown_name(&location.file_name().unwrap_or_default())
}

fn display_saved_name(saved_as: &Location, requested: &Location) -> String {
    if let (Some(saved), Some(parent)) = (
        saved_as.native_path(),
        requested.native_path().and_then(Path::parent),
    ) && let Ok(relative) = saved.strip_prefix(parent)
        && !relative.as_os_str().is_empty()
    {
        return shown_name(relative.as_os_str());
    }
    display_name(saved_as)
}

fn rename_heading(cause: RenameCause, single: bool) -> String {
    tr(match (cause, single) {
        (RenameCause::Alias, true) => {
            "The destination can\u{2019}t tell this name apart from another"
        }
        (RenameCause::Alias, false) => "The destination can\u{2019}t tell these names apart",
        (RenameCause::Taken, true) => "This name was already taken",
        (RenameCause::Taken, false) => "These names were already taken",
        (RenameCause::Invalid, true) => "The destination doesn\u{2019}t allow this name",
        (RenameCause::Invalid, false) => "The destination doesn\u{2019}t allow these names",
        (RenameCause::TooLong, true) => "This name was too long for the destination",
        (RenameCause::TooLong, false) => "These names were too long for the destination",
    })
}

fn renamed_line(item: &RenamedItem) -> String {
    rust_i18n::t!(
        "“%{name}” was saved as “%{new_name}”",
        name = display_name(&item.requested),
        new_name = display_name(&item.saved_as)
    )
    .into_owned()
}

fn skipped_line(item: &SkippedItem) -> String {
    special_line(&display_name(&item.location), item.kind)
}

fn kept_changed_line(name: &str, folder: &str, in_trash: bool) -> String {
    if in_trash {
        rust_i18n::t!(
            "“%{name}” changed during the restore and was left in the Trash",
            name = name
        )
        .into_owned()
    } else {
        rust_i18n::t!(
            "“%{name}” changed during the move and was left in “%{folder}”",
            name = name,
            folder = folder
        )
        .into_owned()
    }
}

fn kept_still_open(name: &str, folder: &str, holder: &Option<Holder>) -> String {
    match holder {
        Some(Holder::Program(program)) => rust_i18n::t!(
            "“%{name}” was left in “%{folder}”, as a file in it is still open in %{program}",
            name = name,
            folder = folder,
            program = program
        )
        .into_owned(),
        Some(Holder::Strata) => rust_i18n::t!(
            "“%{name}” was left in “%{folder}”, as a file in it is still in use by Strata",
            name = name,
            folder = folder
        )
        .into_owned(),
        None => rust_i18n::t!(
            "“%{name}” was left in “%{folder}”, as a file in it is still open in another program",
            name = name,
            folder = folder
        )
        .into_owned(),
    }
}

fn kept_failure_line(item: &KeptItem, name: &str, folder: &str) -> Option<String> {
    match &item.cause {
        KeptCause::Undeletable(error) => Some(
            rust_i18n::t!(
                "Could not delete “%{name}”: %{error}",
                name = name,
                error = io_error_detail(&std::io::Error::from_raw_os_error(*error))
            )
            .into_owned(),
        ),
        KeptCause::Skipped(kind) => Some(special_line(name, *kind)),
        KeptCause::OriginalNotRemoved(error) => Some(
            rust_i18n::t!(
                "“%{name}” was replaced, but its original could not be removed from “%{kept}”: %{error}",
                name = name,
                kept = folder,
                error = error
            )
            .into_owned(),
        ),
        KeptCause::NameNotRestored { saved_as, error } => Some(
            rust_i18n::t!(
                "“%{new_name}” could not be renamed back to “%{name}”: %{error}",
                new_name = display_saved_name(saved_as, &item.location),
                name = name,
                error = error
            )
            .into_owned(),
        ),
        _ => None,
    }
}

fn kept_line(item: &KeptItem, in_trash: bool) -> String {
    let name = display_name(&item.location);
    let folder = item
        .location
        .parent()
        .map(|parent| display_name(&parent))
        .unwrap_or_default();
    if let Some(line) = kept_failure_line(item, &name, &folder) {
        return line;
    }
    match &item.cause {
        KeptCause::Changed => kept_changed_line(&name, &folder, in_trash),
        KeptCause::ReplacementChanged => rust_i18n::t!(
            "“%{name}” was left in the Trash, as what replaced it may have changed since",
            name = name
        )
        .into_owned(),
        KeptCause::CopyGone => rust_i18n::t!(
            "“%{name}” was left in “%{folder}”, as its copy was no longer where the move put it",
            name = name,
            folder = folder
        )
        .into_owned(),
        KeptCause::StillOpen(holder) => kept_still_open(&name, &folder, holder),
        _ => String::new(),
    }
}

fn special_line(name: &str, kind: SpecialKind) -> String {
    match kind {
        SpecialKind::Pipe => rust_i18n::t!("“%{name}” (named pipe)", name = name),
        SpecialKind::Socket => rust_i18n::t!("“%{name}” (socket)", name = name),
        SpecialKind::Device => rust_i18n::t!("“%{name}” (device file)", name = name),
        SpecialKind::Symlink => rust_i18n::t!("“%{name}” (symbolic link)", name = name),
    }
    .into_owned()
}

struct Lines {
    listed: Vec<String>,
    count: usize,
    note: Option<String>,
}

impl Lines {
    fn new() -> Self {
        Self {
            listed: Vec::new(),
            count: 0,
            note: None,
        }
    }

    fn of<T>(items: impl IntoIterator<Item = T>, line: impl Fn(T) -> String) -> Self {
        let mut lines = Self::new();
        for item in items {
            lines.push(|| line(item));
        }
        lines
    }

    fn push(&mut self, line: impl FnOnce() -> String) {
        if self.count < LISTED_ITEMS {
            self.listed.push(line());
        }
        self.count += 1;
    }
}

fn bullets(lines: &Lines) -> String {
    let mut text = lines
        .listed
        .iter()
        .map(|line| format!("• {line}"))
        .collect::<Vec<_>>()
        .join("\n\n");
    if lines.count > LISTED_ITEMS {
        text.push_str("\n\n");
        text.push_str(&count("more_items", lines.count - LISTED_ITEMS));
    }
    if let Some(note) = &lines.note {
        text.push_str("\n\n");
        text.push_str(note);
    }
    text
}

fn renamed_sections(renamed: &[RenamedItem]) -> Vec<(String, Lines)> {
    let mut sections = Vec::<(RenameCause, Lines)>::new();
    for item in renamed {
        let index = match sections.iter().position(|(cause, _)| *cause == item.cause) {
            Some(index) => index,
            None => {
                sections.push((item.cause, Lines::new()));
                sections.len() - 1
            }
        };
        sections[index].1.push(|| renamed_line(item));
    }
    sections
        .into_iter()
        .map(|(cause, lines)| (rename_heading(cause, lines.count == 1), lines))
        .collect()
}

fn sections(sections: Vec<(String, Lines)>) -> String {
    sections
        .into_iter()
        .map(|(heading, lines)| format!("{heading}\n\n{}", bullets(&lines)))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn kept_undo_note(report: &TransferReport) -> Option<String> {
    if report.kept_out_of_undo.is_empty() {
        return None;
    }
    let left_out = Lines::of(&report.kept_out_of_undo, |item| quoted(&display_name(item)));
    let intro = tr(if report.kept_out_of_undo.len() == 1 {
        "Undo can\u{2019}t move this item back, as part of it stayed in its original folder."
    } else {
        "Undo can\u{2019}t move these items back, as part of each stayed in its original folder."
    });
    Some(format!("{intro}\n\n{}", bullets(&left_out)))
}

fn left_sections(report: &TransferReport) -> Vec<(String, Lines)> {
    let mut left = Vec::new();
    let (links, special): (Vec<_>, Vec<_>) = report
        .skipped
        .iter()
        .partition(|item| item.kind == SpecialKind::Symlink);
    for (skipped, one, several) in [
        (
            special,
            "This special file can\u{2019}t be copied and was left out",
            "These special files can\u{2019}t be copied and were left out",
        ),
        (
            links,
            "This symbolic link can\u{2019}t be stored at the destination and was left out",
            "These symbolic links can\u{2019}t be stored at the destination and were left out",
        ),
    ] {
        if !skipped.is_empty() {
            let heading = tr(if skipped.len() == 1 { one } else { several });
            left.push((heading, Lines::of(skipped, skipped_line)));
        }
    }
    for (kept, heading, in_trash) in [
        (&report.kept, "items_kept", false),
        (&report.kept_in_trash, "items_kept_in_trash", true),
    ] {
        if !kept.is_empty() {
            let mut lines = Lines::of(kept, |item| kept_line(item, in_trash));
            if !in_trash {
                lines.note = kept_undo_note(report);
            }
            left.push((count(heading, lines.count), lines));
        }
    }
    left
}

/// What a report has to tell, under its headings.
pub(crate) fn reported(report: &TransferReport) -> Option<String> {
    let mut reported = renamed_sections(&report.renamed);
    reported.extend(left_sections(report));
    (!reported.is_empty()).then(|| sections(reported))
}

pub(crate) fn outcome_detail(outcome: String, report: &TransferReport) -> String {
    match reported(report) {
        Some(reported) => format!("{outcome}\n\n{reported}"),
        None => outcome,
    }
}

pub(crate) fn present_report(app: &mut App, report: &TransferReport, tx: &mut Tx) -> bool {
    let mut renamed = renamed_sections(&report.renamed);
    let left = left_sections(report);
    if !left.is_empty() {
        renamed.extend(left);
        error_dialog::show(app, Error::partial_failure(sections(renamed)));
        return true;
    }
    let message = count("items_renamed", report.renamed.len());
    if renamed.len() > 1 {
        error_dialog::show(
            app,
            Error::information(
                message,
                tr("Names changed for different reasons"),
                sections(renamed),
            ),
        );
        return true;
    }
    let Some((heading, lines)) = renamed.pop() else {
        return false;
    };
    if let [line] = lines.listed.as_slice()
        && line.chars().count() <= NOTICE_CHARS
    {
        let notice = Notice::new(line.clone())
            .heading(heading)
            .joins()
            .shown_for(NOTICE_SECONDS);
        super::show_notice(app, notice, tx);
        return true;
    }
    error_dialog::show(app, Error::information(message, heading, bullets(&lines)));
    true
}
