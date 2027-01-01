// SPDX-License-Identifier: MIT

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use strata_plugin_ir::{
    CURRENT_PLUGIN_API_VERSION, MIN_SUPPORTED_PLUGIN_API_VERSION, PluginCategory, locale_of_file,
    shown_topics,
};

use super::{EntryVersion, download::hex_digest};
use crate::{
    build_info,
    services::{
        Version, file_providers,
        integration_catalog::{self, Category, PROTOCOL},
    },
    settings::plugins::bundled_plugin_ids,
};

const SCHEMA_VERSION: u32 = 1;
const COMMIT_LENGTH: usize = 40;
const HASH_LENGTH: usize = 64;
pub(super) const MAX_FILES: usize = 128;
/// How many directories deep a file may be.
pub(super) const MAX_DEPTH: usize = 8;
const MAX_PATH_BYTES: usize = 200;
const MAX_NAME_BYTES: usize = 256;
const MAX_DESCRIPTION_BYTES: usize = 1600;

/// What the extras repository offers, as of the release it was published with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    /// Every file is downloaded at this commit, whose content cannot change.
    pub commit: String,
    pub entries: Vec<Entry>,
    /// Entries the repository no longer has, for a notice on installed copies.
    pub removed: Vec<Removed>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    pub id: String,
    pub name: String,
    pub description: String,
    translations: BTreeMap<String, Translation>,
    /// Always there for a plugin.
    pub version: Option<EntryVersion>,
    /// The GitHub user who answers issues about it.
    pub maintainer: Option<String>,
    pub unmaintained: bool,
    /// Whether this Strata can run it. One it cannot is listed but not installed.
    pub supported: bool,
    /// The SHA-256 of each file to install, by its path in the entry.
    pub files: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Plugin(PluginInfo),
    Integration(IntegrationInfo),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginInfo {
    pub api_version: u32,
    /// What turning it on would allow, as [`PluginManifest::permissions`] lists it.
    ///
    /// [`PluginManifest::permissions`]: strata_plugin_ir::PluginManifest::permissions
    pub permissions: BTreeSet<String>,
    pub category: PluginCategory,
    pub topics: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntegrationInfo {
    pub category: Category,
    pub runtime: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removed {
    pub plugin: bool,
    pub id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
struct Translation {
    name: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize)]
struct RawIndex {
    schema_version: u32,
    commit: String,
    entries: Vec<serde_json::Value>,
    #[serde(default)]
    removed: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawEntry {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    translations: BTreeMap<String, Translation>,
    version: Option<String>,
    maintainer: Option<String>,
    #[serde(default)]
    status: String,
    min_strata: Option<String>,
    files: BTreeMap<String, String>,
    #[serde(flatten)]
    kind: RawKind,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum RawKind {
    Plugin {
        api_version: u32,
        grants: BTreeSet<String>,
        #[serde(default)]
        category: PluginCategory,
        #[serde(default)]
        topics: Vec<String>,
    },
    Integration {
        category: Category,
        protocol: u32,
        runtime: String,
    },
}

#[derive(Deserialize)]
struct RawRemoved {
    kind: String,
    id: String,
}

impl Index {
    /// An entry this Strata cannot read, such as one of a kind it does not know, is left out
    /// and logged. The error is for the log too.
    pub(super) fn parse(json: &[u8]) -> Result<Self, String> {
        let raw: RawIndex = serde_json::from_slice(json).map_err(|error| error.to_string())?;
        if raw.schema_version != SCHEMA_VERSION {
            return Err(format!("unsupported schema_version {}", raw.schema_version));
        }
        if !lowercase_hex(&raw.commit, COMMIT_LENGTH) {
            return Err("commit is not a full SHA".to_owned());
        }
        let mut entries: Vec<Entry> = Vec::new();
        for value in raw.entries {
            let id = value["id"].as_str().unwrap_or_default().to_owned();
            match Entry::from_json(value) {
                Ok(entry) if entries.iter().any(|known| known.id == entry.id) => {
                    tracing::warn!(id, "left out a repeated extras entry");
                }
                Ok(entry) => entries.push(entry),
                Err(error) => tracing::warn!(id, error, "left out an extras entry"),
            }
        }
        let removed = raw
            .removed
            .into_iter()
            .filter_map(|value| serde_json::from_value::<RawRemoved>(value).ok())
            .map(|removed| Removed {
                plugin: removed.kind == "plugin",
                id: removed.id,
            })
            .collect();
        Ok(Self {
            commit: raw.commit,
            entries,
            removed,
        })
    }

    pub fn plugin(&self, id: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|entry| entry.id == id && matches!(entry.kind, Kind::Plugin(_)))
    }

    pub fn integration(&self, id: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|entry| entry.id == id && matches!(entry.kind, Kind::Integration(_)))
    }
}

impl Entry {
    fn from_json(value: serde_json::Value) -> Result<Self, String> {
        let raw: RawEntry = serde_json::from_value(value).map_err(|error| error.to_string())?;
        let plugin = matches!(raw.kind, RawKind::Plugin { .. });
        if !valid_id(&raw.id, plugin) {
            return Err("invalid id".to_owned());
        }
        if bundled(&raw.id, plugin) {
            return Err("this Strata bundles it".to_owned());
        }
        if !shown_text(&raw.name, MAX_NAME_BYTES)
            || !(raw.description.is_empty() || shown_text(&raw.description, MAX_DESCRIPTION_BYTES))
        {
            return Err("name or description is not plain text".to_owned());
        }
        if raw.files.is_empty() || raw.files.len() > MAX_FILES {
            return Err(format!("needs 1 to {MAX_FILES} files"));
        }
        for (path, hash) in &raw.files {
            if !valid_path(path) || !lowercase_hex(hash, HASH_LENGTH) {
                return Err(format!("invalid file {path:?}"));
            }
        }
        let version = raw
            .version
            .map(|text| EntryVersion::parse(&text).ok_or(format!("invalid version {text:?}")))
            .transpose()?;
        if plugin && version.is_none() {
            return Err("a plugin needs a version".to_owned());
        }
        let min_strata = raw
            .min_strata
            .map(|text| Version::parse(&text).ok_or(format!("invalid min_strata {text:?}")))
            .transpose()?;
        let new_enough = min_strata
            .zip(build_info::release_version())
            .is_none_or(|(needed, running)| running >= needed);
        let (kind, understood) = raw.kind.into_kind();
        Ok(Self {
            kind,
            supported: understood && new_enough,
            id: raw.id,
            name: raw.name,
            description: raw.description,
            translations: raw.translations,
            version,
            maintainer: raw.maintainer.filter(|login| valid_login(login)),
            unmaintained: raw.status == "unmaintained",
            files: raw.files,
        })
    }

    pub fn shown_name(&self) -> &str {
        self.translated(|text| text.name.as_deref(), MAX_NAME_BYTES)
            .unwrap_or(&self.name)
    }

    pub fn shown_description(&self) -> &str {
        self.translated(|text| text.description.as_deref(), MAX_DESCRIPTION_BYTES)
            .unwrap_or(&self.description)
    }

    fn translated(
        &self,
        field: impl Fn(&Translation) -> Option<&str>,
        limit: usize,
    ) -> Option<&str> {
        let locale = rust_i18n::locale();
        field(self.translations.get(&*locale)?).filter(|text| shown_text(text, limit))
    }

    /// Tells one version of the files from another.
    pub fn fingerprint(&self) -> String {
        fingerprint(&self.files)
    }

    /// Where the entry's files are in the repository.
    #[cfg_attr(
        not(feature = "online"),
        expect(
            dead_code,
            reason = "only used when fetching files with the online feature"
        )
    )]
    pub(super) fn directory(&self) -> String {
        let kind = match self.kind {
            Kind::Plugin(_) => "plugins",
            Kind::Integration(_) => "integrations",
        };
        format!("{kind}/{}", self.id)
    }
}

impl RawKind {
    /// With whether this Strata speaks the entry's plugin API or provider protocol.
    fn into_kind(self) -> (Kind, bool) {
        match self {
            Self::Plugin {
                api_version,
                grants,
                category,
                topics,
            } => (
                Kind::Plugin(PluginInfo {
                    api_version,
                    permissions: grants,
                    category,
                    topics: shown_topics(&topics)
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                }),
                (MIN_SUPPORTED_PLUGIN_API_VERSION..=CURRENT_PLUGIN_API_VERSION)
                    .contains(&api_version),
            ),
            Self::Integration {
                category,
                protocol,
                runtime,
            } => (
                Kind::Integration(IntegrationInfo { category, runtime }),
                (1..=PROTOCOL).contains(&protocol),
            ),
        }
    }
}

pub(super) fn fingerprint(files: &BTreeMap<String, String>) -> String {
    let listing: String = files
        .iter()
        .map(|(path, hash)| format!("{hash}  {path}\n"))
        .collect();
    hex_digest(listing.as_bytes())
}

fn lowercase_hex(text: &str, length: usize) -> bool {
    text.len() == length
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// An extra must not replace what Strata bundles, nor get the consent given to it.
fn bundled(id: &str, plugin: bool) -> bool {
    if plugin {
        bundled_plugin_ids().any(|bundled| bundled == id)
    } else {
        integration_catalog::bundled()
            .iter()
            .any(|entry| entry.id == id)
    }
}

/// `<author>.<name>` for a plugin, a provider slug for an integration.
fn valid_id(id: &str, plugin: bool) -> bool {
    if !plugin {
        return file_providers::slug(id);
    }
    let part = |part: &str| {
        !part.is_empty()
            && !part.starts_with('-')
            && part
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
    };
    id.len() <= 128
        && id
            .split_once('.')
            .is_some_and(|(author, name)| part(author) && part(name))
}

/// A relative path of plain names, none hidden, that also needs no escaping in a URL.
fn valid_path(path: &str) -> bool {
    path.len() <= MAX_PATH_BYTES
        && path.split('/').count() <= MAX_DEPTH + 1
        && path.split('/').all(|name| {
            !name.is_empty()
                && !name.starts_with('.')
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
        })
        && path
            .strip_prefix("locales/")
            .is_none_or(|name| locale_of_file(name).is_some())
}

fn valid_login(login: &str) -> bool {
    (1..=39).contains(&login.len())
        && login
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn shown_text(text: &str, limit: usize) -> bool {
    !text.trim().is_empty() && text.len() <= limit && !text.chars().any(char::is_control)
}

#[cfg(test)]
mod tests;
