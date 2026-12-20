// SPDX-License-Identifier: MIT

//! Whether one staged path is, or is inside, another, through symlinked folders too.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use strata_core::model::Location;

use super::Item;

/// Locations as given, and as `Canonical` resolves them, so a path through a symlinked folder
/// meets the real one.
#[derive(Clone)]
pub(super) struct LocationSet {
    locations: HashSet<Location>,
    paths: HashSet<PathBuf>,
}

impl LocationSet {
    pub(super) fn from_items<'a>(items: impl Iterator<Item = &'a Item>) -> Self {
        let mut locations = HashSet::new();
        let mut paths = HashSet::new();
        for item in items {
            locations.insert(item.entry.location.clone());
            if let Some(path) = &item.canonical {
                paths.insert(path.clone());
            }
        }
        Self { locations, paths }
    }

    pub(super) fn from_locations(raw: &[Location]) -> Self {
        let mut canonical = Canonical::default();
        let mut locations = HashSet::new();
        let mut paths = HashSet::new();
        for location in raw {
            locations.insert(location.clone());
            if let Some(path) = canonical.of(location) {
                paths.insert(path);
            }
        }
        Self { locations, paths }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.locations.is_empty() && self.paths.is_empty()
    }

    pub(super) fn contains(&self, location: &Location, canonical: Option<&Path>) -> bool {
        self.locations.contains(location) || canonical.is_some_and(|path| self.paths.contains(path))
    }

    pub(super) fn covers(&self, location: &Location, canonical: Option<&Path>) -> bool {
        has_ancestor(location, &self.locations)
            || canonical.is_some_and(|path| has_path_ancestor(path, &self.paths))
    }

    pub(super) fn insert(&mut self, location: &Location, canonical: Option<&Path>) -> bool {
        if self.contains(location, canonical) {
            return false;
        }
        self.locations.insert(location.clone());
        if let Some(path) = canonical {
            self.paths.insert(path.to_path_buf());
        }
        true
    }
}

/// Native paths with their parent folder resolved: a path through a symlinked folder becomes
/// the real one, while a staged symlink stays itself. Each folder is resolved once, since a
/// drag over the shelf asks again on every move.
#[derive(Default)]
pub(super) struct Canonical(HashMap<PathBuf, Option<PathBuf>>);

impl Canonical {
    pub(super) fn of(&mut self, location: &Location) -> Option<PathBuf> {
        let path = location.native_path()?;
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return std::fs::canonicalize(path).ok();
        };
        self.0
            .entry(parent.to_path_buf())
            .or_insert_with(|| std::fs::canonicalize(parent).ok())
            .as_ref()
            .map(|parent| parent.join(name))
    }
}

fn has_ancestor(location: &Location, candidates: &HashSet<Location>) -> bool {
    !candidates.is_empty()
        && std::iter::successors(location.parent(), Location::parent)
            .any(|parent| candidates.contains(&parent))
}

fn has_path_ancestor(path: &Path, candidates: &HashSet<PathBuf>) -> bool {
    !candidates.is_empty()
        && path
            .ancestors()
            .skip(1)
            .any(|parent| candidates.contains(parent))
}
