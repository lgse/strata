// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::filter_bar::filter::Shows;

use super::{OpenIn, place::Where, result_entry, results, route};
use crate::{App, shell};

pub(crate) fn slash_over<'a>(before: &'a str, after: &str) -> Option<&'a str> {
    if before.trim().is_empty() {
        return None;
    }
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
    // The edit keeps at least its first character, whole.
    let first = now.chars().next().map_or(0, char::len_utf8);
    let suffix = suffix.min(now.len() - first);
    (&now[..now.len() - suffix] == "/").then_some(before)
}

pub(super) fn finish(app: &mut App, tx: &mut Tx) {
    let Some(query) = app.filter.descent.clone() else {
        return;
    };
    let in_place = app.filter.state.shows() == Shows::InPlace;
    let settled =
        in_place || (app.filter.debounce.borrow().is_none() && !app.filter.session.awaiting());
    let active = in_place || app.filter.session.is_active();
    let shown = active && app.filter.state.text().trim() == query.trim();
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
