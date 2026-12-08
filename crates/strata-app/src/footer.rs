// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{El, Tx};
use strata_components::footer::{Footer as Bar, FooterLabels, SortIndicator};
use strata_core::i18n::tr;
use strata_desktop::keys::{
    self, Keys,
    bindings::{PASTE, REFERENCE},
};

use crate::{
    App, clipboard, filter,
    location::labels::with_keys,
    shell,
    slots::{Frame, Listener, Part, Place, Setup},
    tenxer,
};

mod count;
#[cfg(test)]
mod tests;

pub(crate) use count::selection_announcement;

pub(crate) struct Footer {
    counted: count::Counted,
}

impl Part for Footer {
    const PLACE: Place<App> = Place::Footer(build);

    fn new(_: &Setup<'_>) -> Self {
        Self {
            counted: count::Counted::default(),
        }
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(count::listener())
    }

    fn poll(app: &mut App, clock: f64, _: &mut Tx) -> bool {
        count::poll(app, clock)
    }
}

const SHORTCUTS: &str = "footer-shortcuts";

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let prefs = shell::preferences(app);
    let chooser = app.browser.is_chooser_mode();
    if chooser && !prefs.tenxer_mode {
        return None;
    }
    let shows = prefs.show_keybinding_hints;
    let prompt = tenxer::prompt_el(app, frame.cx, frame.layer);
    let jobs = (!chooser && prompt.is_none())
        .then(|| crate::custom_actions::jobs_el(app, frame.layer))
        .flatten();
    let footer = Bar::new("footer")
        .shortcuts(shows.then_some((
            |app: &App| &app.shortcuts.reference,
            |app: &mut App| &mut app.shortcuts.reference,
        )))
        .clipboard(!chooser && clipboard::has_files(app))
        .tenxer(prefs.tenxer_mode)
        .mark(filter::tenxer_mark(app))
        .current_hit(filter::current_hit_path(app))
        .range(tenxer::active_range(app))
        .flash(tenxer::flash_el(app))
        .chord(tenxer::chord_pill_el(app))
        .jobs(jobs)
        .prompt(prompt)
        .count(count::shown(app))
        .sort_indicator(sort_indicator(app))
        .labels(labels());
    debug_assert_eq!(footer.shortcuts_key(), SHORTCUTS);
    footer.build(app, &app.look)
}

fn sort_indicator(app: &App) -> Option<SortIndicator> {
    let depth = app.browser.active_depth()?;
    let active = crate::sort::active_plugin_sort(app, depth)?;
    Some(build_sort_indicator(&active.title))
}

/// Builds a locale-order-preserving [`SortIndicator`] by splitting `"Sorted by %{column}"`.
pub(crate) fn build_sort_indicator(column_title: &str) -> SortIndicator {
    const SENTINEL: &str = "\x1f";
    let template = rust_i18n::t!("Sorted by %{column}", column = SENTINEL);
    let accessible = rust_i18n::t!("Sorted by %{column}", column = column_title).into_owned();
    let (prefix, suffix) = match template.split_once(SENTINEL) {
        Some((pre, suf)) => (pre.to_owned(), suf.to_owned()),
        None => (template.into_owned(), String::new()),
    };
    SortIndicator {
        prefix,
        field: column_title.to_owned(),
        suffix,
        accessible,
    }
}

fn labels() -> FooterLabels {
    let reference = Keys::One(REFERENCE.alternate(0).shown());
    let mode = tr("10xer mode");
    let caveat = tr("(experimental feature, under active development)");
    let filter_prefix = tr("filter:");
    let search_prefix = tr("search:");
    FooterLabels {
        shortcuts: with_keys("%{keys} Shortcuts", Some("Shortcuts"), reference),
        shortcuts_description: with_keys(
            "Show all file-view shortcuts (%{keys})",
            Some("Show all file-view shortcuts"),
            reference,
        ),
        clipboard: tr("Files on clipboard"),
        clipboard_description: paste_description(),
        tenxer: "10X".to_owned(),
        tenxer_name: rust_i18n::t!(
            "%{mode} (experimental feature, under active development)",
            mode = mode
        )
        .into_owned(),
        tenxer_caveat: caveat,
        filter: Rc::new(move |q| format!("{filter_prefix} {q}")),
        search: Rc::new(move |q| format!("{search_prefix} {q}")),
        visual: (tr("VISUAL"), tr("Visual select")),
        unset: (tr("UNSET"), tr("Visual unset")),
    }
}

fn paste_description() -> String {
    let label = keys::label(&Keys::One(PASTE.shown()));
    if label.is_empty() {
        String::new()
    } else {
        rust_i18n::t!(
            "Press %{keys} to paste into a supported directory.",
            keys = label
        )
        .into_owned()
    }
}
