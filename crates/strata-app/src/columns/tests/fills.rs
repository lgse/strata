// SPDX-License-Identifier: MIT

use strata_core::model::{FileEntry, MetadataValue};

use super::{MODULE, click, fixture, folder_name, open, rest, save_settings};
use crate::{
    host::offscreen::Offscreen,
    test_support::{PATIENCE, hosted_after},
};

fn entry(host: &Offscreen, depth: usize, name: &str) -> Option<FileEntry> {
    host.app()
        .browser()
        .with_column_entries(depth, |es| {
            es.iter()
                .find(|e| e.display_name == name)
                .map(|e| FileEntry::clone(e))
        })
        .flatten()
}
fn filled(host: &Offscreen, depth: usize, name: &str) -> bool {
    entry(host, depth, name).is_some_and(|e| {
        e.modified_unix_seconds != MetadataValue::Unknown && e.mode != MetadataValue::Unknown
    })
}

#[test]
fn columns_metadata_fill_respects_show_sizes_setting_and_reload() {
    hosted_after(
        MODULE,
        "fills::columns_metadata_fill_respects_show_sizes_setting_and_reload",
        || save_settings("columns_show_sizes = false\n"),
        |mut host| {
            let folder = fixture();
            open(&mut host, folder.path());
            assert!(host.run_until(PATIENCE, |h| filled(h, 0, "readme.md")
                && filled(h, 0, "documents")));
            click(&mut host, &folder_name(folder.path()), "documents");
            assert!(host.run_until(PATIENCE, |h| filled(h, 1, "notes.txt")));
            rest(&mut host);
            assert!(entry(&host, 0, "readme.md").unwrap().size != MetadataValue::Unknown);
            assert_eq!(
                entry(&host, 0, "documents").unwrap().child_count,
                MetadataValue::Unknown
            );

            host.runtime().update(|a, _| {
                crate::shell::saved(a).change(|s| s.columns_show_sizes = true);
                a.columns.show_sizes(true);
            });
            rest(&mut host);
            let f2 = fixture();
            open(&mut host, f2.path());
            host.app().browser().reload_active();
            assert!(host.run_until(PATIENCE, |h| {
                filled(h, 0, "documents")
                    && entry(h, 0, "documents").unwrap().child_count != MetadataValue::Unknown
            }));
        },
    );
}
