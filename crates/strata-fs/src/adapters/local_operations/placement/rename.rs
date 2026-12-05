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

pub(super) fn rename_in_place_with<'a, 'b, F: AsideFs>(
    fs: &F,
    from: PlaceEntry<'a, F::Dir<'a>>,
    to: PlaceEntry<'b, F::Dir<'b>>,
) -> Result<Renamed, RenameFailure> {
    if from.name == to.name && same_directory_with(fs, from.dir, to.dir) {
        return Ok(Renamed::Unchanged);
    }
    match place_with(fs, from, to, None) {
        Err(PlaceError::Exists) => {}
        result => return result.map(Renamed::Direct).map_err(RenameFailure::Place),
    }
    let Some(identity) = alias_of_with(fs, from, to) else {
        return Err(RenameFailure::Place(PlaceError::Exists));
    };
    let aside = set_aside_with(fs, from, (identity, None))?;
    // The SMB client keeps answering for the lookup of `to` for about a
    // second; revalidating drops it.
    let _ = fs.stat(to, true);
    let renamed = match place_back_with(fs, aside.place_entry::<F>(), to, (aside.identity, None)) {
        Ok(_) => Ok(Renamed::CaseOnly),
        Err(error) => {
            match place_back_with(fs, aside.place_entry::<F>(), from, (aside.identity, None)) {
                Ok(_) => Err(RenameFailure::Place(error)),
                Err(_) => {
                    return Err(RenameFailure::Stranded {
                        temporary: aside.kept(),
                        error,
                    });
                }
            }
        }
    };
    let _ = aside.originals.remove_with(fs, from.dir);
    renamed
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

pub(super) fn alias_of_with<F: AsideFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to: PlaceEntry<'_, F::Dir<'_>>,
) -> Option<LocalFileIdentity> {
    let source = fs.stat(from, true).ok()?;
    let target = fs.stat(to, true).ok()?;
    if source.identity != target.identity {
        // libfuse without `use_ino` numbers each spelling as its own node.
        let same_item = (source.kind, source.size, source.mtime)
            == (target.kind, target.size, target.mtime)
            && same_directory_with(fs, from.dir, to.dir)
            && only_spelling_matches(fs, to.dir, from.name, to.name);
        return same_item.then_some(source.identity);
    }
    let single_name = !source.is_directory() && source.nlink == 1;
    let alias = single_name || no_conflicting_spelling(fs, to.dir, from.name, to.name);
    alias.then_some(source.identity)
}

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
            if same_ignoring_case(name, to_name) {
                if !matched_from && name == from_name {
                    matched_from = true;
                } else {
                    other_match = true;
                    return ControlFlow::Break(());
                }
            }
            ControlFlow::Continue(())
        })
        .is_ok();
    ok && matched_from && !other_match
}

fn no_conflicting_spelling<F: AsideFs>(
    fs: &F,
    dir: F::Dir<'_>,
    from_name: &OsStr,
    to_name: &OsStr,
) -> bool {
    let mut conflict = false;
    let ok = fs
        .visit_dir_names(dir, &mut |name| {
            if name == to_name || (same_ignoring_case(name, to_name) && name != from_name) {
                conflict = true;
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .is_ok();
    ok && !conflict
}

fn same_ignoring_case(left: &OsStr, right: &OsStr) -> bool {
    match (left.to_str(), right.to_str()) {
        (Some(left), Some(right)) => left.to_lowercase() == right.to_lowercase(),
        _ => left.eq_ignore_ascii_case(right),
    }
}
