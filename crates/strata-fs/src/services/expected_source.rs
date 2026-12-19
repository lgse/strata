// SPDX-License-Identifier: MIT

use super::{InodeNumbers, ItemIdentity, Proof};
use crate::model::Location;
use std::{collections::HashMap, sync::Arc};

/// Indexed by the spelling used by the operation, even after sorting or skipping items.
pub type ExpectedSources = Arc<HashMap<Location, ExpectedSource>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedSource {
    /// Resolved parent and unmodified leaf. Never use this for display or Undo.
    pub key: Location,
    pub folder: bool,
    pub link: bool,
    pub(crate) identity: SourceIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SourceIdentity {
    Native(ItemIdentity),
    Remote(String, String, String),
    Unsupported,
}

impl ExpectedSource {
    pub fn proof(&self, now: &Self) -> Proof {
        if self.key != now.key || self.folder != now.folder || self.link != now.link {
            return Proof::Different;
        }
        match (&self.identity, &now.identity) {
            (SourceIdentity::Native(a), SourceIdentity::Native(b)) => native_proof(a, b),
            (SourceIdentity::Remote(..), SourceIdentity::Remote(..)) => {
                if self.identity == now.identity {
                    Proof::Same
                } else {
                    Proof::Different
                }
            }
            _ => Proof::Unproven,
        }
    }

    pub fn verified(&self) -> bool {
        self.proof(self) == Proof::Same
    }
}

fn native_proof(a: &ItemIdentity, b: &ItemIdentity) -> Proof {
    let (old, new) = (a.evidence, b.evidence);
    if old.device != new.device || old.kind != new.kind {
        return Proof::Different;
    }
    if a.traits.numbers != InodeNumbers::Renewed && b.traits.numbers != InodeNumbers::Renewed {
        return a.proof(b);
    }
    // On a renumbering mount two different files can share a coarse birth time
    // and every recorded attribute. Only independent object evidence permits use.
    let reliable_birth = |id: &ItemIdentity| {
        id.evidence.birth.filter(|&birth| {
            birth != (0, 0)
                && !id.traits.made_up_births
                && (id.evidence.kind != rustix::fs::FileType::Directory || id.traits.folder_births)
        })
    };
    if reliable_birth(a)
        .zip(reliable_birth(b))
        .is_some_and(|(left, right)| left != right)
    {
        return Proof::Different;
    }
    match old.handle.zip(new.handle) {
        Some((left, right)) if left == right => Proof::Same,
        Some(_) => Proof::Different,
        None => Proof::Unproven,
    }
}
