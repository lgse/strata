// SPDX-License-Identifier: MIT

use super::*;

#[derive(Clone, Copy)]
struct ExchangePair {
    copy: LocalFileIdentity,
    target: Option<LocalFileIdentity>,
}

fn exchange_with<F: PlacementFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to: PlaceEntry<'_, F::Dir<'_>>,
    pair: ExchangePair,
) -> Result<bool, PlaceError> {
    match fs.rename(from, to, RenameFlags::EXCHANGE) {
        Ok(()) => Ok(true),
        Err(error) if error == Errno::INVAL || is_unsupported(error) => {
            Mount::new(fs, to.dir).learn(|capabilities| capabilities.exchange = Some(false));
            Ok(false)
        }
        Err(Errno::XDEV) => Err(PlaceError::CrossDevice),
        Err(error) if may_have_lost_reply(error) => resolve_exchange(fs, (from, to), pair, error),
        Err(error) => Err(PlaceError::Io(error)),
    }
}

fn resolve_exchange<F: PlacementFs>(
    fs: &F,
    (parked, target): (PlaceEntry<'_, F::Dir<'_>>, PlaceEntry<'_, F::Dir<'_>>),
    pair: ExchangePair,
    error: Errno,
) -> Result<bool, PlaceError> {
    let parked_id = fs.stat(parked, true).ok().map(|stat| stat.identity);
    let target_id = fs.stat(target, true).ok().map(|stat| stat.identity);
    let swapped_by_copy =
        target_id == Some(pair.copy) && parked_id.is_some_and(|id| id != pair.copy);
    let swapped_by_original =
        pair.target.is_some() && parked_id == pair.target && target_id != pair.target;
    if swapped_by_copy || swapped_by_original {
        return Ok(true);
    }
    let kept_by_copy = parked_id == Some(pair.copy) && target_id != Some(pair.copy);
    let kept_by_original =
        pair.target.is_some() && target_id == pair.target && parked_id != pair.target;
    if kept_by_copy || kept_by_original {
        return Err(PlaceError::Io(error));
    }
    Err(PlaceError::Unconfirmed)
}

#[cfg(not(kani))]
const EVACUATE_NAME_ATTEMPTS: usize = NAME_ATTEMPTS;
#[cfg(kani)]
const EVACUATE_NAME_ATTEMPTS: usize = 1;

/// Takes an aborted stage out of `.strata-originals-*`, where `leftovers::recover` would
/// mistake it for a user original. Only a stage whose identity is confirmed is unlinked;
/// one a move left unconfirmed goes out under a fresh stage name instead.
fn evacuate_parked_stage<F: AsideFs>(
    fs: &F,
    originals: &OriginalsOf<F::OwnedDir>,
    (dir, parked): (F::Dir<'_>, PlaceEntry<'_, F::Dir<'_>>),
    expected: Option<LocalFileIdentity>,
) {
    let current = match fs.stat(parked, true) {
        Ok(stat) => stat,
        Err(Errno::NOENT) => {
            let _ = originals.remove_with(fs, dir);
            return;
        }
        Err(_) => return,
    };
    if expected.is_some_and(|id| current.identity != id) {
        return;
    }
    let flags = if current.is_directory() {
        AtFlags::REMOVEDIR
    } else {
        AtFlags::empty()
    };
    if expected.is_none() || fs.unlink(parked, flags).is_err() {
        for index in 0..EVACUATE_NAME_ATTEMPTS {
            let name = fs.fresh_hidden_name(HiddenName::Copy, index);
            match place_with(fs, parked, PlaceEntry::new(dir, &name), None) {
                Err(PlaceError::Exists) => continue,
                _ => break,
            }
        }
    }
    let _ = originals.remove_with(fs, dir);
}

pub(super) enum ExchangedOf<D> {
    Swapped(OriginalsOf<D>),
    Refused,
}

pub(in crate::adapters::local_operations) enum Exchanged {
    Swapped(Originals),
    Refused,
}

pub(in crate::adapters::local_operations) fn exchange_through(
    fs: &dyn FsOps,
    stage: Entry<'_>,
    target: Entry<'_>,
    copy: LocalFileIdentity,
    attributes: Option<Attributes>,
) -> Result<Exchanged, PlaceError> {
    exchange_through_with(&OpsFs(fs), stage.into(), target.into(), (copy, attributes)).map(
        |exchanged| match exchanged {
            ExchangedOf::Swapped(originals) => Exchanged::Swapped(Originals::from_owned(originals)),
            ExchangedOf::Refused => Exchanged::Refused,
        },
    )
}

pub(super) fn exchange_through_with<F: AsideFs>(
    fs: &F,
    stage: PlaceEntry<'_, F::Dir<'_>>,
    target: PlaceEntry<'_, F::Dir<'_>>,
    expected: Expected,
) -> Result<ExchangedOf<F::OwnedDir>, PlaceError> {
    let denied = |error| matches!(error, PlaceError::Io(Errno::ACCESS | Errno::PERM));
    let originals = OriginalsOf::create_with(fs, target.dir)?;
    let parked = originals.place_entry::<F>(target.name);
    let (rollback_expected, outcome) = match move_aside_with(fs, stage, parked, expected) {
        Ok((copy, _)) => {
            let pair = ExchangePair {
                copy,
                target: fs.stat(target, false).ok().map(|stat| stat.identity),
            };
            match exchange_with(fs, parked, target, pair) {
                Ok(true) => return Ok(ExchangedOf::Swapped(originals)),
                Err(error @ PlaceError::Unconfirmed) => return Err(error),
                Err(error) if !denied(error) => (Some(copy), Err(error)),
                Ok(false) | Err(_) => (Some(copy), Ok(ExchangedOf::Refused)),
            }
        }
        Err(PlaceError::Unconfirmed) => (None, Err(PlaceError::Unconfirmed)),
        Err(error) => {
            let _ = originals.remove_with(fs, target.dir);
            return if denied(error) {
                Ok(ExchangedOf::Refused)
            } else {
                Err(error)
            };
        }
    };
    if let Err(error) = place_with(fs, parked, stage, rollback_expected) {
        evacuate_parked_stage(fs, &originals, (target.dir, parked), rollback_expected);
        return match outcome {
            Err(PlaceError::Unconfirmed) => Err(PlaceError::Unconfirmed),
            _ => Err(error),
        };
    }
    let _ = originals.remove_with(fs, target.dir);
    outcome
}

const EXCHANGE_FILESYSTEMS: [u32; 8] = [
    0xEF53,      // ext2/3/4
    0x5846_5342, // XFS
    0x9123_683E, // btrfs
    0xF2F5_2010, // f2fs
    0x0102_1994, // tmpfs
    0xCA45_1A4E, // bcachefs
    0x2FC1_2FC1, // ZFS
    0x4D44,      // vfat
];

pub(super) fn fs_supports_exchange(fs: &dyn FsOps, dir: BorrowedFd<'_>) -> bool {
    fs.statfs(dir)
        .is_some_and(|stat| EXCHANGE_FILESYSTEMS.contains(&(stat.kind as u32)))
}

pub(super) fn exchange_allowed_with<F: AsideFs>(fs: &F, dir: F::Dir<'_>) -> bool {
    fs.exchange_fs_allowed(dir) && Mount::new(fs, dir).capabilities().exchange != Some(false)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::adapters::local_operations) enum Displacement {
    Exchange,
    SetAside,
}

pub(in crate::adapters::local_operations) fn displacement_without_trash(
    fs: &dyn FsOps,
    dir: BorrowedFd<'_>,
    directory: bool,
) -> Result<Option<Displacement>, PlaceError> {
    displacement_without_trash_with(&OpsFs(fs), dir, directory)
}

pub(super) fn displacement_without_trash_with<F: AsideFs>(
    fs: &F,
    dir: F::Dir<'_>,
    directory: bool,
) -> Result<Option<Displacement>, PlaceError> {
    if exchange_allowed_with(fs, dir) {
        return Ok(Some(Displacement::Exchange));
    }
    set_aside_if_safe_with(fs, dir, directory)
}

pub(in crate::adapters::local_operations) fn set_aside_if_safe(
    fs: &dyn FsOps,
    dir: BorrowedFd<'_>,
    directory: bool,
) -> Result<Option<Displacement>, PlaceError> {
    set_aside_if_safe_with(&OpsFs(fs), dir, directory)
}

pub(super) fn set_aside_if_safe_with<F: PlacementFs>(
    fs: &F,
    dir: F::Dir<'_>,
    directory: bool,
) -> Result<Option<Displacement>, PlaceError> {
    Ok(
        (mount::can_set_aside_with(fs, dir, directory)? == Feasibility::Yes)
            .then_some(Displacement::SetAside),
    )
}
