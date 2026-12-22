// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;

use serde_json::json;
use strata_test_support::FileServer;

use super::{ExtrasError, ExtrasSource, IndexFetch, hex_digest};
use crate::services::extras::{Index, IndexCache};

const COMMIT: &str = "0123456789012345678901234567890123456789";

/// A source with one integration, `demo`, whose index gives `listed` as its files while the
/// server has `served`.
fn source(listed: &[(&str, &[u8])], served: &[(&str, &[u8])]) -> ExtrasSource {
    let hashes: BTreeMap<_, _> = listed
        .iter()
        .map(|(path, bytes)| (*path, hex_digest(bytes)))
        .collect();
    let index = json!({
        "schema_version": 1, "commit": COMMIT,
        "entries": [{
            "kind": "integration", "id": "demo", "name": "Demo", "category": "other",
            "protocol": 1, "runtime": "python3", "files": hashes,
        }],
    });
    let server = FileServer::start();
    server.put("/index.json", index.to_string());
    for (path, bytes) in served {
        server.put(
            format!("/files/{COMMIT}/integrations/demo/{path}"),
            bytes.to_vec(),
        );
    }
    source_of(&server)
}

fn source_of(server: &FileServer) -> ExtrasSource {
    ExtrasSource::new(
        format!("{}/index.json", server.url),
        format!("{}/files", server.url),
    )
}

fn fetch(source: &ExtrasSource) -> Result<BTreeMap<String, Vec<u8>>, ExtrasError> {
    let IndexFetch::Fetched { index, .. } = source.fetch_index(None).expect("index") else {
        panic!("no index");
    };
    source.fetch_files(&index, index.integration("demo").expect("demo"))
}

#[test]
fn the_index_is_fetched_once_per_etag_and_can_be_read_back() {
    let source = source(&[("a", b"a")], &[]);
    let Ok(IndexFetch::Fetched { index, json, etag }) = source.fetch_index(None) else {
        panic!("not fetched");
    };
    assert_eq!(ExtrasSource::read_index(&json), Ok(index));
    assert!(etag.is_some());
    assert_eq!(
        source.fetch_index(etag.as_deref()),
        Ok(IndexFetch::Unchanged)
    );
}

#[test]
fn a_cached_index_is_used_until_it_changes_and_a_damaged_cache_is_replaced() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let cache = IndexCache::new(directory.path().join("strata"));
    let source = source(&[("a", b"a")], &[]);
    assert_eq!(cache.read(), None);
    let index = cache.refresh(&source).expect("downloaded");
    assert_eq!(cache.read().as_ref(), Some(&index));
    assert_eq!(cache.refresh(&source).as_ref(), Ok(&index));

    let file = directory.path().join("strata/extras-index.json");
    std::fs::write(&file, "{").expect("damaged");
    assert_eq!(cache.read(), None);
    assert_eq!(cache.refresh(&source), Ok(index));
}

#[test]
fn a_repository_without_an_index_leaves_the_cached_one_in_use() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let cache = IndexCache::new(directory.path().to_path_buf());
    let nothing = source_of(&FileServer::start());
    assert_eq!(cache.refresh(&nothing).expect("empty"), Index::default());
    assert!(cache.read().is_none());

    let files: [(&str, &[u8]); 1] = [("catalog.toml", b"x")];
    let released = source(&files, &files);
    let known = cache.refresh(&released).expect("index");
    assert_eq!(cache.refresh(&nothing).expect("cached"), known);
    assert_eq!(cache.read(), Some(known));
}

#[test]
fn files_come_from_the_indexed_commit_and_must_match_it() {
    let files: [(&str, &[u8]); 2] = [("catalog.toml", b"x"), ("locales/fr.json", b"{}")];
    let fetched = fetch(&source(&files, &files)).expect("files");
    assert_eq!(fetched["locales/fr.json"], b"{}");

    let changed: [(&str, &[u8]); 2] = [("catalog.toml", b"y"), files[1]];
    assert!(matches!(
        fetch(&source(&files, &changed)),
        Err(ExtrasError::Entry(_))
    ));
    assert!(matches!(
        fetch(&source(&files, &files[..1])),
        Err(ExtrasError::Network(_))
    ));
}

#[test]
fn a_file_over_the_limit_is_refused() {
    let large = vec![0; 1024 * 1024 + 1];
    let files: [(&str, &[u8]); 1] = [("large", &large)];
    assert!(matches!(
        fetch(&source(&files, &files)),
        Err(ExtrasError::Entry(_))
    ));
}
