// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use rune::{Key, Mods};
use strata_components::search_palette::Phase;
use strata_desktop::settings::Preferences;
use strata_kit::icons::IconName;
use strata_plugin_ir::{SearchResponse, SearchTarget};

use super::*;
use crate::{
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture,
        view::{self, hosted_in, idle, press, shift},
    },
};

const MODULE: &str = "palette::search::tests";
const DOCS: &str = "acme.docs";
const MAIL: &str = "acme.mail";

#[test]
fn provider_item_shows_name_path_location_and_snippet() {
    let result = SearchResult {
        path: "/home/u/docs/report.pdf".into(),
        location: Some("page 4".into()),
        target: None,
        snippet: Some("quarterly budget".into()),
        is_directory: false,
    };
    let item = provider_item(0, &result, &Preferences::default());
    assert_eq!(item.id, "0:/home/u/docs/report.pdf");
    assert_eq!(item.label, "report.pdf");
    assert_eq!(item.detail, "/home/u/docs/report.pdf  ·  page 4");
    assert_eq!(item.snippet.as_deref(), Some("quarterly budget"));
    assert_eq!(item.icon, IconName::File);
}

#[test]
fn provider_item_marks_folders_without_a_snippet() {
    let result = SearchResult {
        path: "/home/u/docs".into(),
        location: None,
        target: None,
        snippet: None,
        is_directory: true,
    };
    let item = provider_item(0, &result, &Preferences::default());
    assert_eq!(item.label, "docs");
    assert_eq!(item.detail, "/home/u/docs");
    assert!(item.snippet.is_none());
    assert_eq!(item.icon, IconName::Folder);
}

fn hit(path: &Path, location: Option<&str>) -> SearchResult {
    SearchResult {
        path: path.to_string_lossy().into_owned(),
        location: location.map(str::to_owned),
        target: None,
        snippet: None,
        is_directory: path.is_dir(),
    }
}

#[test]
fn provider_item_derives_the_location_text_from_target_when_location_is_missing() {
    let cases = [
        (
            SearchTarget::Page { page: 4 },
            "/home/u/docs/report.pdf  ·  page 4",
        ),
        (
            SearchTarget::Line {
                line: 120,
                column: Some(8),
            },
            "/home/u/src/main.rs  ·  line 120",
        ),
        (
            SearchTarget::Time { time: 754.5 },
            "/home/u/media/talk.mkv  ·  12:34",
        ),
    ];
    for (target, expected) in cases {
        let path = expected.split("  ·  ").next().unwrap();
        let result = SearchResult {
            path: path.to_owned(),
            location: None,
            target: Some(target),
            snippet: None,
            is_directory: false,
        };
        let item = provider_item(0, &result, &Preferences::default());
        assert_eq!(item.detail, expected, "{target:?}");
    }

    let explicit = SearchResult {
        path: "/home/u/src/main.rs".into(),
        location: Some("match 2".into()),
        target: Some(SearchTarget::Line {
            line: 120,
            column: None,
        }),
        snippet: None,
        is_directory: false,
    };
    assert_eq!(
        provider_item(0, &explicit, &Preferences::default()).detail,
        "/home/u/src/main.rs  ·  match 2"
    );
}

fn answer(results: Vec<SearchResult>) -> SearchOutcome {
    SearchOutcome::Results(SearchResponse { results })
}

/// Opens Ctrl+K over `ids` as its search providers, then switches to `active`.
fn open_with_sources(h: &mut Offscreen, ids: &[&str], active: &str) {
    press(
        h,
        Key::Text("k".into()),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    assert!(h.app().palette.state.is_open());
    let (ids, active): (Vec<String>, String) = (
        ids.iter().map(|id| (*id).to_owned()).collect(),
        active.to_owned(),
    );
    h.runtime().update(move |app: &mut App, tx| {
        app.palette.search.providers = ids
            .iter()
            .map(|id| SearchProviderInfo {
                id: id.clone(),
                label: id.clone(),
            })
            .collect();
        // Only a plugin change after this reads the real (empty) list again.
        let plugins = crate::plugins::service(app);
        app.palette.search.providers_read = (plugins.ui_revision(), plugins.globally_enabled());
        provider_changed(app, &active, tx);
    });
    idle(h);
}

fn source(h: &Offscreen) -> String {
    h.app().palette.provider.clone()
}

#[test]
fn provider_answers_keep_rows_until_replaced_and_open_the_hit_they_name() {
    let name = "provider_answers_keep_rows_until_replaced_and_open_the_hit_they_name";
    hosted_in(MODULE, "columns", name, |mut h| {
        let folder = fixture();
        let readme = folder.path().join("readme.md");
        let documents = folder.path().join("documents");
        open_with_sources(&mut h, &[DOCS], DOCS);

        // An empty query asks nothing, and the spinner stops on the idle text.
        let palette = &h.app().palette.state;
        assert!(!palette.busy(), "an empty provider query does not spin");
        let name_search = tr("Type to search Home and mounted drives");
        let phase = palette.phase();
        assert!(
            matches!(&phase, Some(Phase::Idle(text)) if text.contains(DOCS) && !text.contains(&name_search)),
            "the idle text names the provider, not Name search: {phase:?}"
        );
        let cleared = &palette.mode().unwrap().idle.as_ref().unwrap().cleared;
        assert!(
            cleared.matches(DOCS).count() == 2 && !cleared.contains(&name_search),
            "a cleared query says where results come from: {cleared:?}"
        );

        h.runtime().update(move |app: &mut App, tx| {
            let polled = app.palette.state.set_query("budget");
            super::super::route(app, polled, tx);
            let generation = app.palette.asked;
            let hits = vec![
                hit(&readme, Some("line 3")),
                hit(&readme, Some("line 9")),
                hit(&documents, None),
            ];
            assert!(
                !provider_delivered(app, MAIL, generation, answer(hits.clone()), tx),
                "another source's answer is ignored"
            );
            assert!(
                !provider_delivered(app, DOCS, generation - 1, answer(hits.clone()), tx),
                "an earlier query's answer is ignored"
            );
            assert!(app.palette.state.items().is_empty() && app.palette.state.busy());

            assert!(provider_delivered(app, DOCS, generation, answer(hits), tx));
            let ids: Vec<String> = app
                .palette
                .state
                .items()
                .iter()
                .map(|item| item.id.clone())
                .collect();
            assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 3, "{ids:?}");
            let second = &app.palette.provider_found[&ids[1]];
            assert_eq!(second.location.as_deref(), Some("line 9"));

            // The next keystroke keeps the shown rows working until its own answer lands.
            let polled = app.palette.state.set_query("budgets");
            super::super::route(app, polled, tx);
            assert_eq!(app.palette.state.items().len(), 3);
            let polled = app.palette.state.reveal(&ids[1], tx);
            super::super::route(app, polled, tx);
        });
        let folder_location = Location::local(folder.path());
        assert!(h.run_until(PATIENCE, |h| {
            !h.app().palette.state.is_open()
                && h.app().browser().location_at(0) == Some(folder_location.clone())
                && view::browser_holds(h).0 == ["readme.md"]
        }));
    });
}

#[test]
fn provider_sources_cycle_both_ways_fail_visibly_and_fall_back_when_removed() {
    let name = "provider_sources_cycle_both_ways_fail_visibly_and_fall_back_when_removed";
    hosted_in(MODULE, "columns", name, |mut h| {
        open_with_sources(&mut h, &[DOCS, MAIL], "");
        let switch = h.app().palette.state.mode().unwrap().hints.last().cloned();
        assert!(
            switch.is_some_and(|hint| hint.text.contains("Tab")),
            "the footer names the source keys"
        );
        press(&mut h, Key::Tab, shift());
        assert_eq!(source(&h), MAIL, "Shift+Tab wraps back to the last source");
        press(&mut h, Key::Tab, shift());
        assert_eq!(source(&h), DOCS);
        press(&mut h, Key::Tab, Mods::default());
        assert_eq!(source(&h), MAIL);
        let busy = &h.app().palette.state.mode().unwrap().busy;
        assert_eq!(busy, &tr("Searching…"), "a provider is not indexing");

        h.runtime().update(|app: &mut App, tx| {
            let polled = app.palette.state.set_query("budget");
            super::super::route(app, polled, tx);
            let generation = app.palette.asked;
            let failed = SearchOutcome::Failed("index offline".into());
            assert!(provider_delivered(app, MAIL, generation, failed, tx));
            let phase = app.palette.state.phase();
            assert!(
                matches!(&phase, Some(Phase::Error(text)) if text.contains("index offline")),
                "{phase:?}"
            );
            assert!(!app.palette.state.busy());
        });

        // The plugins changed and no longer offer any source: back to name search.
        h.runtime().update(|app: &mut App, _| {
            app.palette.search.providers_read = ((u64::MAX, u64::MAX), true);
        });
        assert!(h.run_until(PATIENCE, |h| source(h).is_empty()));
        let mode = h.app().palette.state.mode().unwrap();
        assert!(!mode.has_provider_choices());
        assert_eq!(mode.busy, tr("Indexing files…"));
    });
}
