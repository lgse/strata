// SPDX-License-Identifier: MIT

use std::borrow::Cow;

use strata_kit::icons::IconName;

pub const CRUMB_CHARS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Crumb {
    /// The host's identity for the folder (a URI, say). Intents carry it.
    pub id: String,
    pub label: String,
    /// The folder's full path as the host displays it: the crumb's accessible description.
    pub description: String,
    /// The folder's icon in the hierarchy menu.
    pub icon: IconName,
    /// An icon drawn before the label (Strata's lock on an administrator root).
    pub badge: Option<IconName>,
    /// No separator follows the crumb: the `/` root, which reads as the separator itself.
    pub joins_next: bool,
}

impl Crumb {
    /// The folder `id`, shown as `label`, described by its label, with a folder icon.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        let label = label.into();
        Self {
            id: id.into(),
            description: label.clone(),
            label,
            icon: IconName::Folder,
            badge: None,
            joins_next: false,
        }
    }

    /// The same crumb, described by `path`.
    pub fn description(mut self, path: impl Into<String>) -> Self {
        self.description = path.into();
        self
    }

    /// The same crumb, with `icon` in the hierarchy menu.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = icon;
        self
    }

    /// The same crumb, with `badge` before its label.
    pub fn badge(mut self, badge: Option<IconName>) -> Self {
        self.badge = badge;
        self
    }

    /// The same crumb, followed by no separator or by one.
    pub fn joins_next(mut self, joins: bool) -> Self {
        self.joins_next = joins;
        self
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trail {
    pub crumbs: Vec<Crumb>,
    pub text: String,
}

impl Trail {
    pub fn new(crumbs: Vec<Crumb>, text: impl Into<String>) -> Self {
        Self {
            crumbs,
            text: text.into(),
        }
    }

    /// The current folder's crumb, if any.
    pub fn current(&self) -> Option<&Crumb> {
        self.crumbs.last()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocationLabels {
    /// The bar: a navigation landmark.
    pub bar: String,
    /// The crumbs' group.
    pub crumbs: String,
    pub new_tab: String,
    pub new_window: String,
    /// The entry and the combobox around it.
    pub entry: String,
    /// What the empty entry shows.
    pub placeholder: String,
    /// The entry's buttons.
    pub navigate: String,
    pub cancel: String,
    /// The current crumb's copy button, at rest and for two seconds after a copy.
    pub copy: String,
    pub copied: String,
    /// The suggestion list.
    pub suggestions: String,
}

impl Default for LocationLabels {
    fn default() -> Self {
        Self {
            bar: "Location".into(),
            crumbs: "Path".into(),
            new_tab: String::new(),
            new_window: String::new(),
            entry: "Location (Ctrl+L)".into(),
            placeholder: "Enter a path or URI…".into(),
            navigate: "Navigate (Enter)".into(),
            cancel: "Cancel (Escape)".into(),
            copy: "Copy path".into(),
            copied: "Path copied".into(),
            suggestions: "Suggestions".into(),
        }
    }
}

pub fn elide_middle(label: &str, max: usize) -> Cow<'_, str> {
    let count = label.chars().count();
    if count <= max || max < 3 {
        return Cow::Borrowed(label);
    }
    let keep = max - 1;
    let head = keep / 2;
    let tail = keep - head;
    let start: String = label.chars().take(head).collect();
    let end: String = label.chars().skip(count - tail).collect();
    Cow::Owned(format!("{start}…{end}"))
}
