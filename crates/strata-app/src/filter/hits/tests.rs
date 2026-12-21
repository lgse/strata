// SPDX-License-Identifier: MIT

use std::{collections::HashMap, path::Path};

use strata_components::contract::EntryId;
use strata_core::model::{FileEntry, Location};
use strata_fs::services::SearchItem;

use super::{entry_of, paths, relative_display_path, relative_path};
use crate::test_support::remote::remote_file_entry;

fn local_entry(path: &str) -> FileEntry {
    entry_of(&SearchItem::for_test(path.into(), false))
}

#[test]
fn uri_entry_keeps_the_uri_location_and_decodes_the_native_name() {
    let entry = entry_of(&SearchItem::for_test(
        "file:///tmp/My%20File.txt".into(),
        false,
    ));
    assert_eq!(
        entry.location.uri_value(),
        Some("file:///tmp/My%20File.txt")
    );
    assert_eq!(entry.native_name, std::ffi::OsString::from("My File.txt"));
}

#[test]
fn paths_strips_filtered_folder_prefix_and_matches_non_native_parity() {
    let root = Location::local("/tmp/strata-root");
    let direct = EntryId::new(1);
    let nested = EntryId::new(2);
    let deep = EntryId::new(3);
    let outside = EntryId::new(4);
    let remote = EntryId::new(5);

    let found = HashMap::from([
        (direct, local_entry("/tmp/strata-root/report-root.md")),
        (nested, local_entry("/tmp/strata-root/alpha/report.md")),
        (
            deep,
            local_entry("/tmp/strata-root/alpha/nested/deep-report.md"),
        ),
        (outside, local_entry("/var/other/external.md")),
        (
            remote,
            remote_file_entry(Location::uri("sftp://host/alpha/remote.md"), "remote.md"),
        ),
    ]);

    let got = paths(&root, &found);
    assert_eq!(got.get(&direct).map(String::as_str), Some("report-root.md"));
    assert_eq!(
        got.get(&nested).map(String::as_str),
        Some("alpha/report.md")
    );
    assert_eq!(
        got.get(&deep).map(String::as_str),
        Some("alpha/nested/deep-report.md")
    );
    assert_eq!(
        got.get(&outside).map(String::as_str),
        Some("/var/other/external.md")
    );
    assert_eq!(got.get(&remote), None);

    // Non-native root yields no relative paths, matching `pane::relative_path_of`.
    let remote_root = Location::uri("sftp://host/root");
    assert!(paths(&remote_root, &found).is_empty());
    assert_eq!(
        relative_path(&root, &Location::local("/tmp/strata-root/alpha/report.md")),
        Some(Path::new("alpha/report.md"))
    );
    assert_eq!(
        relative_display_path(&remote_root, &Location::local("/tmp/strata-root/a.md")),
        None
    );
    assert!(local_entry("/tmp/strata-root/.hidden.md").is_hidden);
    assert!(!local_entry("/tmp/strata-root/.config/settings.toml").is_hidden);
}
