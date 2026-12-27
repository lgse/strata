// SPDX-License-Identifier: MIT

//! Which release the flake's `stable` branch holds: the newest one a Nix install can update to.

use std::io::Read as _;

use serde::Deserialize;

use super::{NetworkError, Version, agent, request_failure_message};

const STABLE_MANIFEST_URL: &str = "https://raw.githubusercontent.com/lgse/strata/stable/Cargo.toml";
const MANIFEST_LIMIT: u64 = 256 * 1024;

#[derive(Deserialize)]
struct Manifest {
    package: Package,
}

#[derive(Deserialize)]
struct Package {
    version: String,
}

/// `None` until a stable release has put the branch in place.
pub(super) fn stable_version() -> Result<Option<Version>, String> {
    stable_version_at(STABLE_MANIFEST_URL)
}

pub(super) fn stable_version_at(url: &str) -> Result<Option<Version>, String> {
    let mut response = match agent()
        .get(url)
        .header("User-Agent", "strata-file-manager")
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(error) => return Err(request_failure_message(&NetworkError::from_ureq(&error))),
    };
    let mut manifest = String::new();
    response
        .body_mut()
        .as_reader()
        .take(MANIFEST_LIMIT)
        .read_to_string(&mut manifest)
        .map_err(|error| request_failure_message(&NetworkError::from_io(&error)))?;
    toml::from_str::<Manifest>(&manifest)
        .ok()
        .and_then(|manifest| Version::parse(&manifest.package.version))
        .map(Some)
        .ok_or_else(|| crate::i18n::tr("the flake's stable branch names no release version"))
}
