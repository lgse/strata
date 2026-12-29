// SPDX-License-Identifier: MIT

//! "Extract here" on several archives: one extraction after another, each through the
//! single-archive pipeline, with one report when the last has ended.

use std::collections::VecDeque;

use rune::Tx;
use strata_core::{
    i18n::{count, quoted, tr},
    model::{FileEntry, Location},
};
use strata_fs::services::TransferReport;

use super::{Afterwards, ExtractJob};
use crate::{
    App,
    error_dialog::{self, Error},
    shell,
    slots::TabKey,
    transfer,
};

/// Failed archives named in the closing report before the rest are counted.
const LISTED_FAILURES: usize = 8;

struct Failure {
    archive: String,
    detail: String,
}

/// How one archive's turn ended.
pub(super) struct Done {
    /// Where the archive went and the name to select there.
    pub(super) extracted: Option<(Location, String)>,
    pub(super) removal: Option<FileEntry>,
    pub(super) cancelled: bool,
}

pub(super) struct Batch {
    afterwards: Afterwards,
    pending: VecDeque<FileEntry>,
    total: usize,
    started: usize,
    /// The archive extracting, or waiting on its password.
    current: String,
    extracting: bool,
    succeeded: usize,
    /// Where each archive went and the name it left to select.
    extracted: Vec<(Location, String)>,
    /// Extracted archives to remove once the batch ends.
    removals: Vec<FileEntry>,
    failures: Vec<Failure>,
    report: TransferReport,
}

impl Batch {
    fn new(entries: Vec<FileEntry>, afterwards: Afterwards) -> Self {
        Self {
            afterwards,
            total: entries.len(),
            pending: entries.into(),
            started: 0,
            current: String::new(),
            extracting: false,
            succeeded: 0,
            extracted: Vec::new(),
            removals: Vec::new(),
            failures: Vec::new(),
            report: TransferReport::default(),
        }
    }

    pub(super) fn position(&self) -> (usize, usize) {
        (self.started, self.total)
    }

    pub(super) fn extracting(&self) -> bool {
        self.extracting
    }

    pub(super) fn pause(&mut self) {
        self.extracting = false;
    }

    pub(super) fn resume(&mut self) {
        self.extracting = true;
    }

    pub(super) fn absorb(&mut self, report: TransferReport) {
        self.report.extend(report);
    }

    /// The next archive's extraction; an archive without a folder fails on the spot.
    fn next_archive(&mut self) -> Option<ExtractJob> {
        self.extracting = false;
        while let Some(entry) = self.pending.pop_front() {
            self.started += 1;
            self.current.clone_from(&entry.display_name);
            if let Some(parent) = entry.location.parent() {
                return Some(ExtractJob::new(entry, parent, self.afterwards));
            }
            self.fail(tr("This archive has no parent directory."));
        }
        None
    }

    fn fail(&mut self, detail: String) {
        self.failures.push(Failure {
            archive: self.current.clone(),
            detail,
        });
    }

    /// The failed archives and what the others reported, when there is either.
    pub(super) fn detail(&self) -> Option<String> {
        let mut blocks: Vec<String> = self
            .failures
            .iter()
            .take(LISTED_FAILURES)
            .map(|failure| format!("• {}\n{}", quoted(&failure.archive), failure.detail))
            .collect();
        if self.failures.len() > LISTED_FAILURES {
            blocks.push(count("more_items", self.failures.len() - LISTED_FAILURES));
        }
        blocks.extend(transfer::reported(&self.report));
        (!blocks.is_empty()).then(|| blocks.join("\n\n"))
    }

    fn present(self, app: &mut App, tx: &mut Tx) {
        if self.failures.is_empty() {
            transfer::present_report(app, &self.report, tx);
            return;
        }
        let detail = self.detail().unwrap_or_default();
        let error = if self.succeeded == 0 {
            Error::new(tr("Unable to complete operation"), detail)
        } else {
            Error::partial_failure(detail)
        };
        error_dialog::show(app, error);
    }

    /// The names to select in the folder the last extracted archive went to.
    fn results(&self) -> Option<(Location, Vec<String>)> {
        let (folder, _) = self.extracted.last()?;
        let names = self
            .extracted
            .iter()
            .filter(|(destination, _)| destination == folder)
            .map(|(_, name)| name.clone())
            .collect();
        Some((folder.clone(), names))
    }
}

pub(super) fn start(app: &mut App, entries: Vec<FileEntry>, afterwards: Afterwards, tx: &mut Tx) {
    app.archive.batch = Some(Batch::new(entries, afterwards));
    start_next(app, shell::tabs::shown_tab(app), tx);
}

fn start_next(app: &mut App, tab: TabKey, tx: &mut Tx) {
    let next = shell::tabs::with_tab_archive(app, tab, |browser, archive| {
        let turn = archive.batch.as_mut()?.next_archive()?;
        let can_start = browser.can_start_operation();
        if let Some(batch) = &mut archive.batch {
            batch.extracting = can_start;
        }
        Some((turn, can_start))
    })
    .flatten();
    let Some((turn, can_start)) = next else {
        return finish(app, tab, tx);
    };
    if !can_start {
        // The browser says why below, and then no outcome would move the batch on.
        finish(app, tab, tx);
    }
    super::run_extract(app, tab, (turn, None), tx);
}

pub(super) fn on_archive_done(app: &mut App, tab: TabKey, done: Done, tx: &mut Tx) -> bool {
    let continues = shell::tabs::with_tab_archive(app, tab, |_, archive| {
        let Some(batch) = &mut archive.batch else {
            return false;
        };
        batch.extracting = false;
        if done.cancelled {
            // `OperationCancelled` follows and takes what the batch has to report.
            return false;
        }
        batch.succeeded += 1;
        batch.extracted.extend(done.extracted);
        batch.removals.extend(done.removal);
        true
    })
    .unwrap_or(false);
    if continues {
        start_next(app, tab, tx);
    }
    continues
}

/// Records the current archive's failure and moves on; `false` outside a batch.
pub(super) fn on_archive_failed(app: &mut App, tab: TabKey, detail: &str, tx: &mut Tx) -> bool {
    let batched = shell::tabs::with_tab_archive(app, tab, |_, archive| match &mut archive.batch {
        Some(batch) => {
            batch.fail(detail.to_owned());
            true
        }
        None => false,
    })
    .unwrap_or(false);
    if batched {
        start_next(app, tab, tx);
    }
    batched
}

/// Ends the batch where it stands: selects what was extracted, removes the archives that are
/// done with, and reports what was not extracted.
pub(super) fn finish(app: &mut App, tab: TabKey, tx: &mut Tx) {
    let batch = shell::tabs::with_tab_archive(app, tab, |_, archive| archive.batch.take());
    let Some(mut batch) = batch.flatten() else {
        return;
    };
    if let Some((folder, names)) = batch.results() {
        super::when_shown(app, tab, tx, move |app, tx| {
            super::show_archive_result(app, Some(folder), names, tx)
        });
    }
    let removals = std::mem::take(&mut batch.removals);
    crate::trash::remove_extracted(app, tab, removals, tx);
    batch.present(app, tx);
}
