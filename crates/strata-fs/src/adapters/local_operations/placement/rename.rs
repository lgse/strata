// SPDX-License-Identifier: MIT

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::adapters::local_operations) enum Renamed {
    Direct(Placed),
    CaseOnly,
    Unchanged,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::adapters::local_operations) enum RenameFailure {
    Place(PlaceError),
    Stranded {
        temporary: OsString,
        error: PlaceError,
    },
}

pub(in crate::adapters::local_operations) fn rename_in_place(
    fs: &dyn FsOps,
    from: Entry<'_>,
    to: Entry<'_>,
) -> Result<Renamed, RenameFailure> {
    rename_in_place_with(&OpsFs(fs), from.into(), to.into())
}

#[derive(Clone, Copy)]
struct CaseExpected<'a> {
    identity: LocalFileIdentity,
    attributes: Option<Attributes>,
    link_target: Option<&'a OsStr>,
}

struct RenameOp<'fs, 'a, 'b, F: AsideFs> {
    fs: &'fs F,
    from: PlaceEntry<'a, F::Dir<'a>>,
    to: PlaceEntry<'b, F::Dir<'b>>,
}

impl<F: AsideFs> RenameOp<'_, '_, '_, F> {
    fn direct_place(&self, initial: Option<&EntryStat>) -> Result<Placed, PlaceError> {
        match place_with(self.fs, self.from, self.to, None) {
            Err(PlaceError::Io(error)) if may_have_lost_reply(error) => match initial {
                Some(source) => self.resolve_direct_lost_reply(source.identity, error),
                None => Err(PlaceError::Io(error)),
            },
            result => result,
        }
    }

    fn resolve_direct_lost_reply(
        &self,
        expected: LocalFileIdentity,
        error: Errno,
    ) -> Result<Placed, PlaceError> {
        let traits = self.fs.identity_at(self.to.dir);
        match (self.fs.stat(self.from, true), self.fs.stat(self.to, true)) {
            (Err(Errno::NOENT), Ok(target))
                if !traits.made_up_births
                    && target.identity == expected
                    && self
                        .fs
                        .dir_contains_name(self.to.dir, self.to.name)
                        .is_ok_and(|has| has) =>
            {
                Ok(Placed::Renamed)
            }
            (Ok(still), Err(Errno::NOENT)) if still.identity == expected => {
                Err(PlaceError::Io(error))
            }
            (Ok(still), Ok(target))
                if still.identity == expected
                    && (target.identity != expected
                        || self
                            .fs
                            .dir_contains_name(self.to.dir, self.to.name)
                            .is_ok_and(|has| !has)) =>
            {
                Err(PlaceError::Io(error))
            }
            _ => Err(PlaceError::Unconfirmed),
        }
    }

    fn recover_case_rename(
        &self,
        aside: &SetAsideOf<F::OwnedDir>,
        expected: CaseExpected<'_>,
        error: PlaceError,
    ) -> Result<Renamed, RenameFailure> {
        let aside_entry = aside.place_entry::<F>();
        if matches!(self.fs.stat(aside_entry, true), Err(Errno::NOENT)) {
            return if error_may_have_moved(error) && landed_at(self.fs, self.to, expected) {
                Ok(Renamed::CaseOnly)
            } else {
                Err(RenameFailure::Place(PlaceError::Unconfirmed))
            };
        }
        let place_expected = (aside.identity, aside.attributes);
        match place_back_with(self.fs, aside_entry, self.from, place_expected) {
            Ok(_) => Err(RenameFailure::Place(error)),
            Err(rollback_error) => {
                self.after_failed_rollback(aside, expected, error, rollback_error)
            }
        }
    }

    fn after_failed_rollback(
        &self,
        aside: &SetAsideOf<F::OwnedDir>,
        expected: CaseExpected<'_>,
        error: PlaceError,
        rollback_error: PlaceError,
    ) -> Result<Renamed, RenameFailure> {
        if !matches!(
            self.fs.stat(aside.place_entry::<F>(), true),
            Err(Errno::NOENT)
        ) {
            return Err(RenameFailure::Stranded {
                temporary: aside.kept(),
                error,
            });
        }
        if error_may_have_moved(rollback_error) && landed_at(self.fs, self.from, expected) {
            Err(RenameFailure::Place(error))
        } else if error_may_have_moved(error) && landed_at(self.fs, self.to, expected) {
            Ok(Renamed::CaseOnly)
        } else {
            Err(RenameFailure::Place(PlaceError::Unconfirmed))
        }
    }
}

pub(super) fn rename_in_place_with<'a, 'b, F: AsideFs>(
    fs: &F,
    from: PlaceEntry<'a, F::Dir<'a>>,
    to: PlaceEntry<'b, F::Dir<'b>>,
) -> Result<Renamed, RenameFailure> {
    if from.name == to.name && same_directory_with(fs, from.dir, to.dir) {
        return Ok(Renamed::Unchanged);
    }
    let op = RenameOp { fs, from, to };
    let initial = fs.stat(from, false).ok();
    match op.direct_place(initial.as_ref()) {
        Err(PlaceError::Exists) => {}
        result => return result.map(Renamed::Direct).map_err(RenameFailure::Place),
    }
    let Some(source) = alias_stat_with(fs, from, to) else {
        return Err(RenameFailure::Place(PlaceError::Exists));
    };
    let link_target = (source.kind == rustix::fs::FileType::Symlink)
        .then(|| fs.readlink(from).ok())
        .flatten();
    let aside = set_aside_with(fs, from, (source.identity, source.kept_attributes()))?;
    // The SMB client keeps answering for the lookup of `to` for about a
    // second; revalidating drops it.
    let _ = fs.stat(to, true);
    let expected = (aside.identity, aside.attributes);
    let case_expected = CaseExpected {
        identity: aside.identity,
        attributes: aside.attributes,
        link_target: link_target.as_deref(),
    };
    let renamed = match place_back_with(fs, aside.place_entry::<F>(), to, expected) {
        Ok(_) => Ok(Renamed::CaseOnly),
        Err(error) => op.recover_case_rename(&aside, case_expected, error),
    };
    if !matches!(renamed, Err(RenameFailure::Stranded { .. })) {
        let _ = aside.originals.remove_with(fs, from.dir);
    }
    renamed
}

fn error_may_have_moved(error: PlaceError) -> bool {
    matches!(error, PlaceError::Unconfirmed)
        || matches!(error, PlaceError::Io(errno) if may_have_lost_reply(errno))
}

fn link_target_matches<F: PlacementFs>(
    fs: &F,
    entry: PlaceEntry<'_, F::Dir<'_>>,
    expected: Option<&OsStr>,
) -> bool {
    let Some(expected) = expected else {
        return false;
    };
    fs.readlink(entry)
        .is_ok_and(|current| current.as_os_str() == expected)
}

fn matches_case_moved<F: PlacementFs>(
    fs: &F,
    entry: PlaceEntry<'_, F::Dir<'_>>,
    expected: CaseExpected<'_>,
    current: &EntryStat,
) -> bool {
    let traits = fs.identity_at(entry.dir);
    if current.kind != expected.identity.kind || current.identity.device != expected.identity.device
    {
        return false;
    }
    if expected.identity.kind == rustix::fs::FileType::Symlink
        && !link_target_matches(fs, entry, expected.link_target)
    {
        return false;
    }
    if traits.made_up_births {
        let Some(recorded) = expected.attributes else {
            return false;
        };
        let attrs_ok = recorded.size == current.size && recorded.mtime == current.mtime;
        let id_ok =
            traits.numbers == InodeNumbers::Renewed || current.identity == expected.identity;
        return attrs_ok && id_ok;
    }
    let checked = native_fs::beside_birth(expected.identity, expected.attributes);
    native_fs::unchanged(traits, expected.identity, checked, current)
}

fn landed_at<F: PlacementFs>(
    fs: &F,
    entry: PlaceEntry<'_, F::Dir<'_>>,
    expected: CaseExpected<'_>,
) -> bool {
    let Ok(current) = fs.stat(entry, true) else {
        return false;
    };
    matches_case_moved(fs, entry, expected, &current)
        && fs
            .dir_contains_name(entry.dir, entry.name)
            .is_ok_and(|has| has)
}

pub(super) fn same_directory_with<F: PlacementFs>(
    fs: &F,
    left: F::Dir<'_>,
    right: F::Dir<'_>,
) -> bool {
    match (fs.stat_dir(left), fs.stat_dir(right)) {
        (Ok(left), Ok(right)) => left.identity == right.identity,
        _ => false,
    }
}

pub(in crate::adapters::local_operations) fn alias_of(
    fs: &dyn FsOps,
    from: Entry<'_>,
    to: Entry<'_>,
) -> Option<LocalFileIdentity> {
    alias_of_with(&OpsFs(fs), from.into(), to.into())
}

/// Whether `left` and `right` are different spellings of the same directory entry.
pub(in crate::adapters::local_operations) fn same_alias(
    fs: &dyn FsOps,
    left: Entry<'_>,
    right: Entry<'_>,
) -> bool {
    same_alias_with(&OpsFs(fs), left.into(), right.into())
}

pub(super) fn alias_of_with<F: AsideFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to: PlaceEntry<'_, F::Dir<'_>>,
) -> Option<LocalFileIdentity> {
    alias_stat_with(fs, from, to).map(|stat| stat.identity)
}

pub(super) fn same_alias_with<F: AsideFs>(
    fs: &F,
    left: PlaceEntry<'_, F::Dir<'_>>,
    right: PlaceEntry<'_, F::Dir<'_>>,
) -> bool {
    if !same_directory_with(fs, left.dir, right.dir) {
        return false;
    }
    let (Ok(first), Ok(second)) = (fs.stat(left, true), fs.stat(right, true)) else {
        return false;
    };
    let case_equal = same_ignoring_case(left.name, right.name);
    if first.identity != second.identity {
        // libfuse without `use_ino` numbers each spelling as its own node.
        return (first.kind, first.size, first.mtime) == (second.kind, second.size, second.mtime)
            && case_equal
            && unique_case_match(fs, right.dir, left.name);
    }
    if !first.is_directory() && first.nlink == 1 {
        return true;
    }
    if case_equal {
        return unique_case_match(fs, right.dir, left.name);
    }
    // A folder has one name, so a spelling that leads to it is its own even where the mount
    // matches names by more than case, as casefolded ext4 does for `ß` and `SS` or NFC and
    // NFD. Such a spelling of a hard-linked file could be another link's name.
    first.is_directory() && one_listed_folder_spelling(fs, right.dir, left.name, right.name)
}

fn alias_stat_with<F: AsideFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to: PlaceEntry<'_, F::Dir<'_>>,
) -> Option<EntryStat> {
    if !same_directory_with(fs, from.dir, to.dir) {
        return None;
    }
    let source = fs.stat(from, true).ok()?;
    let target = fs.stat(to, true).ok()?;
    if source.identity != target.identity {
        // libfuse without `use_ino` numbers each spelling as its own node.
        let same_item = (source.kind, source.size, source.mtime)
            == (target.kind, target.size, target.mtime)
            && same_ignoring_case(from.name, to.name)
            && only_spelling_matches(fs, to.dir, from.name, to.name);
        return same_item.then_some(source);
    }
    let single_name = !source.is_directory() && source.nlink == 1;
    // A folder has one name, so a spelling that leads to it is its own even where the mount
    // matches names by more than case, as casefolded ext4 does for `ß` and `SS` or NFC and
    // NFD. Such a spelling of a hard-linked file could be another link's name.
    let own_spelling = source.is_directory() || same_ignoring_case(from.name, to.name);
    let alias =
        single_name || (own_spelling && only_spelling_matches(fs, to.dir, from.name, to.name));
    alias.then_some(source)
}

/// Whether the folder lists `from_name` and no other name that matches `to_name` ignoring case.
fn only_spelling_matches<F: AsideFs>(
    fs: &F,
    dir: F::Dir<'_>,
    from_name: &OsStr,
    to_name: &OsStr,
) -> bool {
    let mut matched_from = false;
    let mut other_match = false;
    let ok = fs
        .visit_dir_names(dir, &mut |name| {
            if !matched_from && name == from_name {
                matched_from = true;
            } else if same_ignoring_case(name, to_name) {
                other_match = true;
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })
        .is_ok();
    ok && matched_from && !other_match
}

/// Whether the folder lists exactly one name matching `spelling` ignoring case.
fn unique_case_match<F: AsideFs>(fs: &F, dir: F::Dir<'_>, spelling: &OsStr) -> bool {
    let mut matches = 0usize;
    let ok = fs
        .visit_dir_names(dir, &mut |name| {
            if same_ignoring_case(name, spelling) {
                matches += 1;
                if matches > 1 {
                    return ControlFlow::Break(());
                }
            }
            ControlFlow::Continue(())
        })
        .is_ok();
    ok && matches == 1
}

/// Whether the folder lists `left` or `right` and no other name matching either ignoring case.
fn one_listed_folder_spelling<F: AsideFs>(
    fs: &F,
    dir: F::Dir<'_>,
    left: &OsStr,
    right: &OsStr,
) -> bool {
    let mut listed = false;
    let mut other_match = false;
    let ok = fs
        .visit_dir_names(dir, &mut |name| {
            if !listed && (name == left || name == right) {
                listed = true;
            } else if same_ignoring_case(name, left) || same_ignoring_case(name, right) {
                other_match = true;
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })
        .is_ok();
    ok && listed && !other_match
}

pub(in crate::adapters::local_operations) fn same_ignoring_case(
    left: &OsStr,
    right: &OsStr,
) -> bool {
    match (left.to_str(), right.to_str()) {
        (Some(left), Some(right)) => left.to_lowercase() == right.to_lowercase(),
        _ => left.eq_ignore_ascii_case(right),
    }
}
