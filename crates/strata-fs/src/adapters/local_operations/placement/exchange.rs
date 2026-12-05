// SPDX-License-Identifier: MIT

use super::*;

pub(super) fn exchange_with<F: PlacementFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to: PlaceEntry<'_, F::Dir<'_>>,
) -> Result<bool, PlaceError> {
    match fs.rename(from, to, RenameFlags::EXCHANGE) {
        Ok(()) => Ok(true),
        Err(error) if error == Errno::INVAL || is_unsupported(error) => {
            Mount::new(fs, to.dir).learn(|capabilities| capabilities.exchange = Some(false));
            Ok(false)
        }
        Err(Errno::XDEV) => Err(PlaceError::CrossDevice),
        Err(error) => Err(PlaceError::Io(error)),
    }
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

pub(super) fn exchange_through_with<'a, 'b, F: AsideFs>(
    fs: &F,
    stage: PlaceEntry<'a, F::Dir<'a>>,
    target: PlaceEntry<'b, F::Dir<'b>>,
    expected: Expected,
) -> Result<ExchangedOf<F::OwnedDir>, PlaceError> {
    let denied = |error| matches!(error, PlaceError::Io(Errno::ACCESS | Errno::PERM));
    let originals = OriginalsOf::create_with(fs, target.dir)?;
    let parked = originals.place_entry::<F>(target.name);
    let copy = match move_aside_with(fs, stage, parked, expected) {
        Ok((copy, _)) => copy,
        Err(error) => {
            if error != PlaceError::Unconfirmed {
                let _ = originals.remove_with(fs, target.dir);
            }
            return if denied(error) {
                Ok(ExchangedOf::Refused)
            } else {
                Err(error)
            };
        }
    };
    let exchanged = exchange_with(fs, parked, target);
    if let Ok(true) = exchanged {
        return Ok(ExchangedOf::Swapped(originals));
    }
    place_with(fs, parked, stage, Some(copy))?;
    let _ = originals.remove_with(fs, target.dir);
    match exchanged {
        Err(error) if !denied(error) => Err(error),
        _ => Ok(ExchangedOf::Refused),
    }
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
