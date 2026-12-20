// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use rustix::fs::FileType;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IdentityTraits {
    pub numbers: InodeNumbers,
    /// Whether a folder keeps its birth time when an entry is renamed into or within it.
    pub folder_births: bool,
    pub made_up_births: bool,
}

impl Default for IdentityTraits {
    fn default() -> Self {
        Self {
            numbers: InodeNumbers::Unknown,
            folder_births: true,
            made_up_births: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InodeNumbers {
    Kept,
    Renewed,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Proof {
    Same,
    Different,
    Unproven,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Attributes {
    pub size: u64,
    pub mtime: (i64, u32),
    pub ctime: Option<(i64, u32)>,
}

impl Attributes {
    fn matches(&self, now: &Self, traits: IdentityTraits) -> bool {
        let changed = traits.made_up_births
            && self
                .ctime
                .zip(now.ctime)
                .is_some_and(|(recorded, now)| recorded != now);
        self.size == now.size && self.mtime == now.mtime && !changed
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Evidence {
    pub device: u64,
    pub inode: u64,
    pub kind: FileType,
    pub birth: Option<(i64, u32)>,
    pub handle: Option<u64>,
    pub attributes: Option<Attributes>,
}

fn reported_birth(birth: Option<(i64, u32)>) -> Option<(i64, u32)> {
    birth.filter(|&birth| birth != (0, 0))
}

impl Evidence {
    pub fn compare(&self, traits: IdentityTraits, current: &Self) -> Proof {
        let handles = self.handle.zip(current.handle);
        if current.device != self.device
            || current.kind != self.kind
            || handles.is_some_and(|(recorded, now)| recorded != now)
        {
            return Proof::Different;
        }
        let folder = self.kind == FileType::Directory;
        let births = reported_birth(self.birth)
            .zip(reported_birth(current.birth))
            .filter(|_| !folder || traits.folder_births);
        if births.is_some_and(|(recorded, now)| recorded != now) {
            return Proof::Different;
        }
        if traits.numbers != InodeNumbers::Renewed {
            return if current.inode == self.inode {
                Proof::Same
            } else {
                Proof::Different
            };
        }
        let attributes = self.attributes.zip(current.attributes).filter(|_| !folder);
        match attributes {
            Some((recorded, now)) if recorded.matches(&now, traits) => Proof::Same,
            Some(_) => Proof::Different,
            None if folder && births.is_some() => Proof::Same,
            None => Proof::Unproven,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ItemIdentity {
    pub evidence: Evidence,
    pub traits: IdentityTraits,
}

impl ItemIdentity {
    pub fn same(&self, other: &Self) -> bool {
        self.proof(other) == Proof::Same
    }

    pub fn unchanged(&self, other: &Self) -> bool {
        match self.proof(other) {
            Proof::Same => true,
            Proof::Different => false,
            Proof::Unproven => {
                let (recorded, now) = (self.evidence, other.evidence);
                recorded.inode == now.inode
                    && reported_birth(recorded.birth)
                        .zip(reported_birth(now.birth))
                        .is_none_or(|(recorded, now)| recorded == now)
            }
        }
    }

    /// Whether `now` could be this item, edited in place since: only proof of another item says
    /// no. Where a mount renumbers its files, a changed size or time proves one only beside a new
    /// number, and an equal number vouches for nothing beside made-up birth times.
    pub fn could_be(&self, now: &Self) -> bool {
        if self.proof(now) != Proof::Different {
            return true;
        }
        let bare = |identity: &Self| Self {
            evidence: Evidence {
                attributes: None,
                ..identity.evidence
            },
            traits: identity.traits,
        };
        !self.traits.made_up_births
            && !now.traits.made_up_births
            && self.evidence.inode == now.evidence.inode
            && bare(self).proof(&bare(now)) != Proof::Different
    }

    pub fn proof(&self, other: &Self) -> Proof {
        let numbers = match (self.traits.numbers, other.traits.numbers) {
            (InodeNumbers::Kept, InodeNumbers::Kept) => InodeNumbers::Kept,
            (InodeNumbers::Renewed, _) | (_, InodeNumbers::Renewed) => InodeNumbers::Renewed,
            _ => InodeNumbers::Unknown,
        };
        let traits = IdentityTraits {
            numbers,
            folder_births: self.traits.folder_births && other.traits.folder_births,
            made_up_births: self.traits.made_up_births || other.traits.made_up_births,
        };
        self.evidence.compare(traits, &other.evidence)
    }
}
