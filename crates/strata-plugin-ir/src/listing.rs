// SPDX-License-Identifier: MIT

//! What a list of plugins files a plugin under: one category and a few topics.

use serde::{Deserialize, Deserializer, Serialize};

pub const MAX_TOPICS: usize = 5;
pub const MAX_TOPIC_BYTES: usize = 24;

/// What a plugin is for. A category a newer Strata added reads as [`Self::Other`], so that a
/// plugin naming it still loads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginCategory {
    Developer,
    Network,
    Media,
    Documents,
    Security,
    System,
    #[default]
    Other,
}

impl PluginCategory {
    pub const ALL: [Self; 7] = [
        Self::Developer,
        Self::Network,
        Self::Media,
        Self::Documents,
        Self::Security,
        Self::System,
        Self::Other,
    ];

    /// The spelling in `manifest.toml` and in the community index.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Developer => "developer",
            Self::Network => "network",
            Self::Media => "media",
            Self::Documents => "documents",
            Self::Security => "security",
            Self::System => "system",
            Self::Other => "other",
        }
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|category| category.as_str() == id)
    }
}

impl<'de> Deserialize<'de> for PluginCategory {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Ok(Self::from_id(&id).unwrap_or_default())
    }
}

/// Lowercase ASCII letters, digits and hyphens, starting and ending with a letter or digit.
#[must_use]
pub fn is_valid_topic(topic: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let bytes = topic.as_bytes();
    (1..=MAX_TOPIC_BYTES).contains(&bytes.len())
        && bytes.first().copied().is_some_and(plain)
        && bytes.last().copied().is_some_and(plain)
        && bytes.iter().all(|byte| plain(*byte) || *byte == b'-')
}

/// The topics a list shows of those a plugin names: the first [`MAX_TOPICS`] valid ones, each
/// once. The others are left out, so that a topic this Strata cannot show never stops a plugin
/// from loading.
#[must_use]
pub fn shown_topics(named: &[String]) -> Vec<&str> {
    let mut shown: Vec<&str> = Vec::new();
    let valid = named.iter().map(String::as_str);
    for topic in valid.filter(|topic| is_valid_topic(topic)) {
        if !shown.contains(&topic) {
            shown.push(topic);
        }
    }
    shown.truncate(MAX_TOPICS);
    shown
}
