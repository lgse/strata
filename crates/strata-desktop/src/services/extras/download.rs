// SPDX-License-Identifier: MIT

use std::{collections::BTreeMap, fmt};
#[cfg(feature = "online")]
use std::{io::Read as _, time::Duration};

use sha2::{Digest as _, Sha256};

use super::{Entry, Index, Kind};
use crate::services::{integration_catalog, network_error::NetworkError};

/// GitHub redirects this to the asset of the newest release.
const INDEX_URL: &str = "https://github.com/lgse/strata-extras/releases/latest/download/index.json";
const FILES_URL: &str = "https://raw.githubusercontent.com/lgse/strata-extras";
#[cfg(feature = "online")]
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(feature = "online")]
const MAX_INDEX_BYTES: u64 = 8 * 1024 * 1024;
pub(super) const MAX_FILE_BYTES: u64 = 1024 * 1024;
#[cfg(feature = "online")]
const MAX_ENTRY_BYTES: usize = 16 * 1024 * 1024;
#[cfg(feature = "online")]
const NOT_FOUND: u16 = 404;
#[cfg(feature = "online")]
const NOT_MODIFIED: u16 = 304;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtrasError {
    Network(NetworkError),
    /// The index is not one this Strata can read.
    Index(String),
    /// A file is not the one the index describes, or the files do not make a valid entry.
    Entry(String),
    /// The entry needs a newer Strata.
    Unsupported,
}

impl fmt::Display for ExtrasError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(error) => write!(f, "{error:?}"),
            Self::Index(problem) => write!(f, "invalid extras index: {problem}"),
            Self::Entry(problem) => write!(f, "invalid extras entry: {problem}"),
            Self::Unsupported => f.write_str("the entry needs a newer Strata"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(feature = "online"),
    expect(
        dead_code,
        reason = "online fetch variants are only constructed with the online feature"
    )
)]
pub(super) enum IndexFetch {
    /// `json` is the index as downloaded, for the cache to read back.
    Fetched {
        index: Index,
        json: Vec<u8>,
        etag: Option<String>,
    },
    /// The index still has the given `ETag`.
    Unchanged,
    /// The newest release has no index, or there is no release.
    Missing,
}

/// Where the index and the files come from.
#[derive(Clone, Debug)]
pub struct ExtrasSource {
    index_url: String,
    files_url: String,
}

impl Default for ExtrasSource {
    fn default() -> Self {
        Self::new(INDEX_URL, FILES_URL)
    }
}

impl ExtrasSource {
    pub fn new(index_url: impl Into<String>, files_url: impl Into<String>) -> Self {
        Self {
            index_url: index_url.into(),
            files_url: files_url.into(),
        }
    }

    /// Refuses to be redirected from HTTPS to plain HTTP.
    #[cfg(feature = "online")]
    fn agent(&self) -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .https_only(self.index_url.starts_with("https://"))
            .build()
            .into()
    }

    pub(super) fn read_index(json: &[u8]) -> Result<Index, ExtrasError> {
        Index::parse(json).map_err(ExtrasError::Index)
    }

    /// Blocks on the network.
    #[cfg(not(feature = "online"))]
    pub(super) fn fetch_index(&self, _etag: Option<&str>) -> Result<IndexFetch, ExtrasError> {
        let _ = (&self.index_url, &self.files_url);
        Ok(IndexFetch::Missing)
    }

    /// Blocks on the network.
    #[cfg(feature = "online")]
    pub(super) fn fetch_index(&self, etag: Option<&str>) -> Result<IndexFetch, ExtrasError> {
        let mut request = self
            .agent()
            .get(&self.index_url)
            .header("User-Agent", "strata-file-manager");
        if let Some(etag) = etag {
            request = request.header("If-None-Match", etag);
        }
        let mut response = match request.call() {
            Ok(response) if response.status().as_u16() == NOT_MODIFIED => {
                return Ok(IndexFetch::Unchanged);
            }
            Ok(response) => response,
            Err(ureq::Error::StatusCode(NOT_FOUND)) => {
                return Ok(IndexFetch::Missing);
            }
            Err(error) => return Err(network(&error)),
        };
        let etag = response
            .headers()
            .get("etag")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let json = read_body(&mut response, MAX_INDEX_BYTES)?
            .ok_or_else(|| ExtrasError::Index("too large".to_owned()))?;
        Ok(IndexFetch::Fetched {
            index: Self::read_index(&json)?,
            json,
            etag,
        })
    }

    /// Downloads every file of `entry`, blocking on the network, and checks each against the
    /// index.
    #[cfg(not(feature = "online"))]
    pub fn fetch_files(
        &self,
        _index: &Index,
        _entry: &Entry,
    ) -> Result<BTreeMap<String, Vec<u8>>, ExtrasError> {
        Err(ExtrasError::Network(NetworkError::Reason {
            message: "Online features are disabled in this build.".to_owned(),
        }))
    }

    /// Downloads every file of `entry`, blocking on the network, and checks each against the
    /// index.
    #[cfg(feature = "online")]
    pub fn fetch_files(
        &self,
        index: &Index,
        entry: &Entry,
    ) -> Result<BTreeMap<String, Vec<u8>>, ExtrasError> {
        if !entry.supported {
            return Err(ExtrasError::Unsupported);
        }
        let root = format!("{}/{}/{}", self.files_url, index.commit, entry.directory());
        let agent = self.agent();
        let mut files = BTreeMap::new();
        let mut total = 0;
        for (path, hash) in &entry.files {
            let mut response = agent
                .get(format!("{root}/{path}"))
                .header("User-Agent", "strata-file-manager")
                .call()
                .map_err(|error| network(&error))?;
            let bytes = read_body(&mut response, MAX_FILE_BYTES)?
                .ok_or_else(|| ExtrasError::Entry(format!("{path} is too large")))?;
            if hex_digest(&bytes) != *hash {
                return Err(ExtrasError::Entry(format!(
                    "{path} does not match the index"
                )));
            }
            total += bytes.len();
            if total > MAX_ENTRY_BYTES {
                return Err(ExtrasError::Entry("the files are too large".to_owned()));
            }
            files.insert(path.clone(), bytes);
        }
        Ok(files)
    }

    /// Downloads an integration as a catalog entry, for [`integration_catalog::install`].
    pub fn fetch_integration(
        &self,
        index: &Index,
        entry: &Entry,
    ) -> Result<integration_catalog::Entry, ExtrasError> {
        if !matches!(entry.kind, Kind::Integration(_)) {
            return Err(ExtrasError::Entry("not an integration".to_owned()));
        }
        let files = self.fetch_files(index, entry)?;
        let fetched = integration_catalog::parse(&entry.id, files).map_err(ExtrasError::Entry)?;
        if fetched.supported {
            Ok(fetched)
        } else {
            Err(ExtrasError::Unsupported)
        }
    }
}

#[cfg(feature = "online")]
fn network(error: &ureq::Error) -> ExtrasError {
    ExtrasError::Network(NetworkError::from_ureq(error))
}

/// `None` when the body is longer than `limit`.
#[cfg(feature = "online")]
fn read_body(
    response: &mut ureq::http::Response<ureq::Body>,
    limit: u64,
) -> Result<Option<Vec<u8>>, ExtrasError> {
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ExtrasError::Network(NetworkError::from_io(&error)))?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

pub(super) fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(all(test, feature = "online"))]
mod tests;
