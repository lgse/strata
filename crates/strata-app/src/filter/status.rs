// SPDX-License-Identifier: MIT

use rune::El;
use strata_components::contract::EntrySource;
use strata_core::i18n::{join_sentences, tr};
use strata_kit::icons::IconName;

use super::{OpenIn, place::Where, results, shows_in_place};
use crate::{
    App,
    listing::Load,
    surface::{Notice, notice_banner},
};

pub(crate) const STATUS_KEY: &str = "filter-status";

pub(crate) fn status(app: &App) -> Option<String> {
    let open = app.filter.open_in.as_ref()?;
    if open.place.shows_hits(app, open.depth) {
        let partial = app
            .filter
            .coverage
            .is_partial()
            .then(|| app.filter.coverage.message());
        if results(app).source.is_empty() {
            if app.filter.session.awaiting() {
                return Some(tr("Searching…"));
            }
            let empty = tr("No matching files");
            return Some(match partial {
                Some(message) => join_sentences(&empty, &message),
                None => empty,
            });
        }
        return partial;
    }
    if shows_in_place(app, open.depth)
        && open
            .place
            .listing(app, open.depth)
            .is_some_and(|column| *column.load() == Load::Listed && column.is_empty())
    {
        return Some(tr("No matching files"));
    }
    None
}

pub(crate) fn status_element(app: &App) -> Option<El> {
    let said = status(app)?;
    let look = &app.look;
    let line = rune::text(said.clone())
        .font(look.kit.ty.ui)
        .color(look.kit.c.text_muted)
        .wrap()
        .w_full()
        .a11y_hidden();
    Some(
        rune::col()
            .key(STATUS_KEY)
            .role("status")
            .label(said)
            .live_region(rune::LiveRegion::Polite)
            .w_full()
            .min_w(0.0)
            .px(look.space.lg)
            .py(look.space.lg)
            .child(line),
    )
}

/// Partial-search status banner rendered above non-empty hits in Columns.
pub(crate) fn partial_notice(app: &App, depth: usize) -> Option<El> {
    let open = app.filter.open_in.as_ref()?;
    if open.place != Where::Columns || open.depth != depth {
        return None;
    }
    notice_when_non_empty(app, open)
}

/// Partial-search status banner rendered above non-empty hits in Icons or List.
pub(crate) fn pane_partial_notice(app: &App) -> Option<El> {
    let open = app.filter.open_in.as_ref()?;
    if open.place == Where::Columns || Where::shown(app) != Some(open.place) {
        return None;
    }
    notice_when_non_empty(app, open)
}

fn notice_when_non_empty(app: &App, open: &OpenIn) -> Option<El> {
    if !open.place.shows_hits(app, open.depth)
        || results(app).source.is_empty()
        || !app.filter.coverage.is_partial()
    {
        return None;
    }
    let message = app.filter.coverage.message();
    Some(notice_banner(
        &app.look,
        Notice {
            key: STATUS_KEY.to_owned(),
            glyph: IconName::Warning,
            text: &message,
            live: true,
        },
    ))
}
