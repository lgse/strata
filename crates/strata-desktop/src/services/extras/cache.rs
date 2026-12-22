// SPDX-License-Identifier: MIT

use std::{collections::BTreeSet, fs, path::PathBuf};

use serde::{Deserialize, Serialize};

use super::{ExtrasError, ExtrasSource, Index, download::IndexFetch};

const CACHE_FILE: &str = "extras-index.json";
const SEEN_FILE: &str = "extras-seen-updates.json";
const CACHE_VERSION: u32 = 1;

/// The last downloaded index, so installed entries can be compared with it offline and an
/// unchanged one is not downloaded again.
#[derive(Clone, Debug)]
pub struct IndexCache {
    directory: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    etag: Option<String>,
    /// As downloaded, to be read under the rules of the Strata that opens it.
    index: String,
}

impl IndexCache {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    /// Where Strata keeps its other downloaded lists.
    pub fn user() -> Self {
        Self::new(glib::user_cache_dir().join("strata"))
    }

    /// Reads a file, without contacting the repository.
    pub fn read(&self) -> Option<Index> {
        self.stored().map(|(index, _)| index)
    }

    fn stored(&self) -> Option<(Index, Option<String>)> {
        let stored: Stored =
            serde_json::from_slice(&fs::read(self.directory.join(CACHE_FILE)).ok()?).ok()?;
        if stored.version != CACHE_VERSION {
            return None;
        }
        let index = ExtrasSource::read_index(stored.index.as_bytes()).ok()?;
        Some((index, stored.etag))
    }

    /// Downloads the index unless the cached one is current. Blocks on the network. A cache
    /// that cannot be written only costs another download. Before the repository's first release
    /// the index is empty; a later release without one leaves the cached index in use.
    pub fn refresh(&self, source: &ExtrasSource) -> Result<Index, ExtrasError> {
        let cached = self.stored();
        let etag = cached.as_ref().and_then(|(_, etag)| etag.as_deref());
        match (source.fetch_index(etag)?, cached) {
            (IndexFetch::Fetched { index, json, etag }, _) => {
                if let Err(error) = self.write(&json, etag) {
                    tracing::warn!(%error, "unable to cache the extras index");
                }
                Ok(index)
            }
            (IndexFetch::Unchanged | IndexFetch::Missing, Some((index, _))) => Ok(index),
            (IndexFetch::Missing, None) => Ok(Index::default()),
            (IndexFetch::Unchanged, None) => {
                Err(ExtrasError::Index("nothing to compare with".to_owned()))
            }
        }
    }

    /// The updates the user was already told about, as [`write_seen`](Self::write_seen) got them.
    pub fn read_seen(&self) -> BTreeSet<String> {
        fs::read(self.directory.join(SEEN_FILE))
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default()
    }

    pub fn write_seen(&self, seen: &BTreeSet<String>) -> std::io::Result<()> {
        fs::create_dir_all(&self.directory)?;
        let json = serde_json::to_vec(seen).map_err(std::io::Error::other)?;
        crate::storage::atomic_write(&self.directory.join(SEEN_FILE), &json)
    }

    fn write(&self, json: &[u8], etag: Option<String>) -> std::io::Result<()> {
        let stored = Stored {
            version: CACHE_VERSION,
            etag,
            index: String::from_utf8_lossy(json).into_owned(),
        };
        fs::create_dir_all(&self.directory)?;
        let bytes = serde_json::to_vec(&stored).map_err(std::io::Error::other)?;
        crate::storage::atomic_write(&self.directory.join(CACHE_FILE), &bytes)
    }
}
