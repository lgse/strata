// SPDX-License-Identifier: MIT

use rune::Icon;
use strata_kit::{icons::IconName, look::Look};

const CHOICES: &[(&str, IconName)] = &[
    ("play", IconName::Play),
    ("terminal", IconName::Terminal),
    ("image", IconName::Pictures),
    ("file-code", IconName::FileCode),
    ("code-xml", IconName::Code),
    ("file-archive", IconName::Archive),
    ("file-text", IconName::FileText),
    ("copy", IconName::Copy),
    ("scissors", IconName::Cut),
    ("pencil", IconName::Rename),
    ("refresh", IconName::Refresh),
    ("download", IconName::Downloads),
    ("scale", IconName::Scale),
    ("bug", IconName::Bug),
    ("key", IconName::Key),
    ("lock", IconName::Lock),
    ("printer", IconName::Printer),
    ("search", IconName::Search),
    ("folder", IconName::Folder),
    ("check", IconName::Check),
    ("triangle-alert", IconName::Warning),
    ("globe", IconName::Globe),
    ("plus", IconName::Plus),
    ("monitor", IconName::Monitor),
];

pub(crate) const ACTION_ICON_SLUGS: &[&str] = &[
    "play",
    "terminal",
    "image",
    "file-code",
    "code-xml",
    "file-archive",
    "file-text",
    "copy",
    "scissors",
    "pencil",
    "refresh",
    "download",
    "scale",
    "bug",
    "key",
    "lock",
    "printer",
    "search",
    "folder",
    "check",
    "triangle-alert",
    "globe",
    "plus",
    "monitor",
];

pub(crate) fn is_known_action_icon(slug: &str) -> bool {
    CHOICES.iter().any(|(known, _)| *known == slug)
}

pub(crate) fn action_icon(slug: Option<&str>) -> IconName {
    slug.and_then(|candidate| {
        CHOICES
            .iter()
            .find(|(known, _)| *known == candidate)
            .map(|(_, icon)| *icon)
    })
    .unwrap_or(IconName::Play)
}

pub(crate) fn action_icon_glyph(look: &Look, slug: Option<&str>) -> &'static Icon {
    look.icon(action_icon(slug))
}
