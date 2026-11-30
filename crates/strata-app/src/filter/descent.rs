// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::filter_bar::filter::Shows;

use super::{OpenIn, bar, place::Where, result_entry, results, route};
use crate::{App, listing::Column, shell};

/// A lone `/` edit over `before`: where the caret returns when `/` is stripped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SlashEdit<'a> {
    pub(crate) before: &'a str,
    pub(crate) caret: usize,
}

impl SlashEdit<'_> {
    /// Only a non-blank query schedules a folder descent; empty/whitespace `/` is just swallowed.
    pub(crate) fn descends(&self) -> bool {
        !self.before.trim().is_empty()
    }
}

/// A pending `Ctrl+F` `/` descent waiting for its query or folder listing to settle.
#[derive(Clone, Debug)]
pub(super) struct PendingDescent {
    pub(super) navigation: u64,
    pub(super) query: String,
}

pub(crate) fn slash_over<'a>(before: &'a str, after: &str) -> Option<SlashEdit<'a>> {
    let prefix = before
        .char_indices()
        .zip(after.chars())
        .find(|((_, kept), now)| kept != now)
        .map_or(before.len().min(after.len()), |((at, _), _)| at);
    let (kept, now) = (&before[prefix..], &after[prefix..]);
    let suffix: usize = kept
        .chars()
        .rev()
        .zip(now.chars().rev())
        .take_while(|(kept, now)| kept == now)
        .map(|(kept, _)| kept.len_utf8())
        .sum();
    (&now[..now.len() - suffix] == "/").then_some(SlashEdit {
        before,
        caret: before.len() - suffix,
    })
}

fn is_current(app: &App, pending: &PendingDescent, tx: &Tx) -> bool {
    app.browser.navigation_generation() == pending.navigation
        && app.filter.state.is_open()
        && app.filter.state.field_focused()
        && !app.filter.state.tenxer()
        && app.filter.state.text() == pending.query
        && tx.focused().is_none_or(|key| key == bar(app).field_key())
}

pub(super) fn cancel_stale(app: &mut App, tx: &Tx) {
    if let Some(pending) = app.filter.descent.as_ref()
        && !is_current(app, pending, tx)
    {
        app.filter.descent = None;
    }
}

pub(super) fn finish(app: &mut App, tx: &mut Tx) {
    cancel_stale(app, tx);
    let Some(pending) = app.filter.descent.clone() else {
        return;
    };
    let Some(open) = app.filter.open_in.as_ref() else {
        app.filter.descent = None;
        return;
    };
    if open
        .place
        .listing(app, open.depth)
        .is_some_and(Column::is_loading)
    {
        return;
    }
    let in_place = app.filter.state.shows() == Shows::InPlace;
    let settled =
        in_place || (app.filter.debounce.borrow().is_none() && !app.filter.session.has_pending());
    let active = in_place || app.filter.session.is_active();
    let shown = active && app.filter.state.text().trim() == pending.query.trim();
    if !(settled && shown) {
        return;
    }
    app.filter.descent = None;
    let Some(id) = app.filter.state.target(results(app)) else {
        return;
    };
    let Some(folder) = result_entry(app, id)
        .filter(|entry| entry.is_directory())
        .map(|entry| entry.location)
    else {
        return;
    };
    app.filter.state.edit.replace_text("");
    let polled = app.filter.state.text_edited(Default::default());
    route(app, polled, tx);
    app.filter.typed.clear();
    shell::publish(app);
    app.filter.serial += 1;
    app.filter.seen_in_column = false;
    let place = app
        .filter
        .open_in
        .as_ref()
        .map_or(Where::Columns, |open| open.place);
    let shows = match folder.native_path() {
        Some(_) => Shows::Replace,
        None => Shows::InPlace,
    };
    app.filter.state.set_shows(shows);
    app.filter.open_in = Some(OpenIn {
        place,
        depth: 0,
        folder: folder.clone(),
    });
    let columns = place == Where::Columns;
    if columns {
        app.columns.mirror_no_landing();
    }
    app.browser.navigate(folder);
    if columns {
        app.columns.hold_header(Some(0));
    }
    app.filter.refocus_field = true;
    app.filter.state.focus_field();
    shell::settle(app, tx);
}
