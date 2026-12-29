// SPDX-License-Identifier: MIT

use strata_desktop::settings::Preferences;
use strata_kit::icons::IconName;

use super::*;

#[test]
fn provider_item_shows_name_path_location_and_snippet() {
    let result = SearchResult {
        path: "/home/u/docs/report.pdf".into(),
        location: Some("page 4".into()),
        snippet: Some("quarterly budget".into()),
        is_directory: false,
    };
    let item = provider_item(&result, &Preferences::default());
    assert_eq!(item.id, "/home/u/docs/report.pdf");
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
        snippet: None,
        is_directory: true,
    };
    let item = provider_item(&result, &Preferences::default());
    assert_eq!(item.label, "docs");
    assert_eq!(item.detail, "/home/u/docs");
    assert!(item.snippet.is_none());
    assert_eq!(item.icon, IconName::Folder);
}
