// SPDX-License-Identifier: MIT

use super::*;

pub(super) struct OriginalsOf<D> {
    pub name: OsString,
    pub(super) handle: D,
}

impl<D> OriginalsOf<D> {
    pub(super) fn create_with<F: AsideFs<OwnedDir = D>>(
        fs: &F,
        dir: F::Dir<'_>,
    ) -> Result<Self, PlaceError> {
        let (name, identity) = reserve_hidden_name_with(fs, HiddenName::Originals, |name| {
            let entry = PlaceEntry::new(dir, name);
            if let Err(error) = fs.mkdir(entry, Mode::from_raw_mode(0o700)) {
                if may_have_lost_reply(error) {
                    let _ = fs.unlink(entry, AtFlags::REMOVEDIR);
                }
                return Err(creation_error(error));
            }
            match fs.stat(entry, false) {
                Ok(stat) => Ok(stat.identity),
                Err(error) => {
                    let _ = fs.unlink(entry, AtFlags::REMOVEDIR);
                    Err(PlaceError::Io(error))
                }
            }
        })
        .map_err(|error| match error {
            PlaceError::InvalidName => PlaceError::Unsupported,
            error => error,
        })?;
        let opened = fs.open_beneath(dir, &name).and_then(|handle| {
            match fs.stat_dir(F::borrow_dir(&handle)) {
                Ok(stat) if stat.identity == identity => Ok(handle),
                Ok(_) => Err(PlaceError::Changed),
                Err(error) => Err(PlaceError::Io(error)),
            }
        });
        match opened {
            Ok(handle) => Ok(Self { name, handle }),
            Err(error) => {
                remove_if_unchanged_with(
                    fs,
                    PlaceEntry::new(dir, &name),
                    identity,
                    None,
                    AtFlags::REMOVEDIR,
                );
                Err(error)
            }
        }
    }

    pub(super) fn place_entry<'a, F: PlacementFs<OwnedDir = D>>(
        &'a self,
        name: &'a OsStr,
    ) -> PlaceEntry<'a, F::Dir<'a>> {
        PlaceEntry::new(F::borrow_dir(&self.handle), name)
    }

    pub(super) fn kept(&self, name: &OsStr) -> OsString {
        Path::new(&self.name).join(name).into_os_string()
    }

    pub(super) fn remove_with<F: AsideFs<OwnedDir = D>>(
        &self,
        fs: &F,
        dir: F::Dir<'_>,
    ) -> Result<(), Refused> {
        fs.remove_originals_dir(dir, &self.name, F::borrow_dir(&self.handle))
    }
}

pub(in crate::adapters::local_operations) struct Originals {
    pub name: OsString,
    handle: OffMain<Arc<OwnedFd>>,
}

impl Originals {
    pub(super) fn from_owned(owned: OriginalsOf<OwnedFd>) -> Self {
        Self {
            name: owned.name,
            handle: OffMain::new(Arc::new(owned.handle)),
        }
    }

    pub(in crate::adapters::local_operations) fn entry<'a>(&'a self, name: &'a OsStr) -> Entry<'a> {
        Entry::new(&**self.handle, name)
    }

    pub(in crate::adapters::local_operations) fn handle(&self) -> Arc<OwnedFd> {
        Arc::clone(&self.handle)
    }

    pub(in crate::adapters::local_operations) fn kept(&self, name: &OsStr) -> OsString {
        Path::new(&self.name).join(name).into_os_string()
    }

    pub(in crate::adapters::local_operations) fn remove(
        &self,
        fs: &dyn FsOps,
        dir: BorrowedFd<'_>,
        deadline: &Deadline,
    ) -> Result<(), Refused> {
        let folder = at(dir, &self.name);
        leftovers::remove_held_folder(fs, folder, self.handle.as_fd(), deadline, &|| false)
    }

    pub(in crate::adapters::local_operations) fn refusal(
        &self,
        fs: &dyn FsOps,
        dir: BorrowedFd<'_>,
        refused: Refused,
    ) -> String {
        let folder = at(dir, &self.name);
        match refused {
            Refused::StillOpen(_) => {
                leftovers::still_open(fs, folder).map(crate::services::error_detail)
            }
            Refused::Changed(_) => Some(
                rust_i18n::t!(
                    "%{name} changed while the operation was in progress",
                    name = self.name.to_string_lossy()
                )
                .into_owned(),
            ),
            _ => None,
        }
        .unwrap_or_else(|| native_fs::os_error_detail(refused.errno()))
    }
}

pub(super) struct SetAsideOf<D> {
    pub originals: OriginalsOf<D>,
    pub name: OsString,
    pub identity: LocalFileIdentity,
    pub attributes: Option<Attributes>,
}

impl<D> SetAsideOf<D> {
    pub(super) fn place_entry<F: PlacementFs<OwnedDir = D>>(&self) -> PlaceEntry<'_, F::Dir<'_>> {
        self.originals.place_entry::<F>(&self.name)
    }

    pub(super) fn kept(&self) -> OsString {
        self.originals.kept(&self.name)
    }

    #[cfg(kani)]
    #[allow(dead_code)]
    pub(super) fn as_ref<F: PlacementFs<OwnedDir = D>>(&self) -> SetAsideRef<'_, F::Dir<'_>> {
        SetAsideRef {
            originals_name: &self.originals.name,
            originals_dir: F::borrow_dir(&self.originals.handle),
            name: &self.name,
            identity: self.identity,
            attributes: self.attributes,
        }
    }
}

pub(super) struct SetAsideRef<'a, D: Copy> {
    pub originals_name: &'a OsStr,
    pub originals_dir: D,
    pub name: &'a OsStr,
    pub identity: LocalFileIdentity,
    pub attributes: Option<Attributes>,
}

pub(in crate::adapters::local_operations) struct SetAside {
    pub originals: Originals,
    pub name: OsString,
    pub identity: LocalFileIdentity,
    pub attributes: Option<Attributes>,
}

impl SetAside {
    fn from_owned(owned: SetAsideOf<OwnedFd>) -> Self {
        Self {
            originals: Originals::from_owned(owned.originals),
            name: owned.name,
            identity: owned.identity,
            attributes: owned.attributes,
        }
    }

    fn as_ref(&self) -> SetAsideRef<'_, BorrowedFd<'_>> {
        let entry = self.entry();
        SetAsideRef {
            originals_name: &self.originals.name,
            originals_dir: entry.dir,
            name: entry.name,
            identity: self.identity,
            attributes: self.attributes,
        }
    }

    pub(in crate::adapters::local_operations) fn entry(&self) -> Entry<'_> {
        self.originals.entry(&self.name)
    }

    pub(in crate::adapters::local_operations) fn kept(&self) -> OsString {
        self.originals.kept(&self.name)
    }
}

pub(in crate::adapters::local_operations) fn open_beneath(
    fs: &dyn FsOps,
    dir: BorrowedFd<'_>,
    relative: &Path,
) -> Result<OwnedFd, PlaceError> {
    native_fs::retry_local_open(|| {
        fs.open_at(
            at(dir, relative.as_os_str()),
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            Some(
                ResolveFlags::BENEATH
                    | ResolveFlags::NO_SYMLINKS
                    | ResolveFlags::NO_MAGICLINKS
                    | ResolveFlags::NO_XDEV,
            ),
        )
    })
    .map_err(|error| match error {
        Errno::XDEV => PlaceError::CrossDevice,
        error => PlaceError::Io(error),
    })
}

pub(in crate::adapters::local_operations) fn move_aside(
    fs: &dyn FsOps,
    from: Entry<'_>,
    to: Entry<'_>,
    expected: LocalFileIdentity,
    attributes: Option<Attributes>,
) -> Result<(LocalFileIdentity, Option<Attributes>), PlaceError> {
    move_aside_with(&OpsFs(fs), from.into(), to.into(), (expected, attributes))
}

pub(super) type Expected = (LocalFileIdentity, Option<Attributes>);

pub(super) fn move_aside_with<F: AsideFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to: PlaceEntry<'_, F::Dir<'_>>,
    expected: Expected,
) -> Result<(LocalFileIdentity, Option<Attributes>), PlaceError> {
    let current = unchanged_identity_with(fs, from, expected)?;
    let attributes = expected.1.or_else(|| current.kept_attributes());
    let link_target = symlink_target_if_renewed(fs, from, to.dir, &current);
    let pin = pin_if_unproven(fs, from, &current);
    let target = ExpectedTarget {
        identity: current.identity,
        attributes,
        link_target: link_target.as_deref(),
    };
    let moved = renamed_aside(Placing { fs, from, to }, target, pin.as_ref())?;
    Ok((moved, expected.1))
}

fn unchanged_identity_with<F: PlacementFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    (expected, attributes): Expected,
) -> Result<EntryStat, PlaceError> {
    let unchanged = |current: &EntryStat| {
        let traits = fs.identity_at(from.dir);
        let checked = native_fs::checked_attributes(expected, attributes, current);
        native_fs::unchanged(traits, expected, checked, current)
    };
    match fs.stat(from, false) {
        Ok(current) if unchanged(&current) => Ok(current),
        Ok(_) | Err(Errno::NOENT) => Err(PlaceError::Changed),
        Err(error) => Err(PlaceError::Io(error)),
    }
}

fn pin_if_unproven<F: AsideFs>(
    fs: &F,
    entry: PlaceEntry<'_, F::Dir<'_>>,
    current: &EntryStat,
) -> Option<F::OwnedDir> {
    let traits = fs.identity_at(entry.dir);
    let unproven = current.identity.birth.is_none_or(|birth| birth == (0, 0))
        || (current.is_directory() && !traits.folder_births);
    if traits.numbers != InodeNumbers::Renewed || !unproven {
        return None;
    }
    let handle = fs.open_pin(entry).ok()?;
    let opened = fs.stat_dir(F::borrow_dir(&handle)).ok()?;
    let same_attrs = current.is_directory()
        || (opened.size == current.size
            && opened.mtime == current.mtime
            && (!traits.made_up_births || opened.ctime == current.ctime));
    (opened.identity == current.identity && same_attrs).then_some(handle)
}

fn confirm_pinned<F: AsideFs>(
    fs: &F,
    to: PlaceEntry<'_, F::Dir<'_>>,
    expected: ExpectedTarget<'_>,
    pin: Option<&F::OwnedDir>,
) -> Result<LocalFileIdentity, PlaceError> {
    let pin = pin.ok_or(PlaceError::Unconfirmed)?;
    let after = fs.stat(to, false).map_err(|_| PlaceError::Unconfirmed)?;
    let pinned = fs
        .stat_dir(F::borrow_dir(pin))
        .map_err(|_| PlaceError::Unconfirmed)?;
    if after.identity != pinned.identity {
        return Err(PlaceError::Unconfirmed);
    }
    if let Some(attributes) = expected.attributes
        && (after.size != attributes.size || after.mtime != attributes.mtime)
    {
        return Err(PlaceError::Unconfirmed);
    }
    if let Some(target) = expected.link_target
        && fs.readlink(to).ok().as_deref() != Some(target)
    {
        return Err(PlaceError::Unconfirmed);
    }
    Ok(after.identity)
}

fn renamed_aside<F: AsideFs>(
    placing: Placing<'_, '_, '_, '_, '_, F>,
    expected: ExpectedTarget<'_>,
    pin: Option<&F::OwnedDir>,
) -> Result<LocalFileIdentity, PlaceError> {
    let Placing { fs, from, to } = placing;
    let placed = match fs.rename(from, to, RenameFlags::empty()) {
        Ok(()) => Placed::Renamed,
        Err(Errno::XDEV) => return Err(PlaceError::CrossDevice),
        Err(error) if may_have_lost_reply(error) => {
            resolve(&placing, Some(expected.identity), error)?;
            Placed::Renamed
        }
        Err(error) => return Err(PlaceError::Io(error)),
    };
    match verified(fs, to, Some(expected), Ok(placed)) {
        Ok((_, Some(identity))) => Ok(identity),
        Ok((_, None)) => Ok(expected.identity),
        Err(PlaceError::Unconfirmed) => confirm_pinned(fs, to, expected, pin),
        Err(error) => Err(error),
    }
}

pub(in crate::adapters::local_operations) fn set_aside(
    fs: &dyn FsOps,
    entry: Entry<'_>,
    expected: LocalFileIdentity,
    attributes: Option<Attributes>,
) -> Result<SetAside, RenameFailure> {
    set_aside_with(&OpsFs(fs), entry.into(), (expected, attributes)).map(SetAside::from_owned)
}

pub(super) fn set_aside_with<'a, F: AsideFs>(
    fs: &F,
    entry: PlaceEntry<'a, F::Dir<'a>>,
    expected: Expected,
) -> Result<SetAsideOf<F::OwnedDir>, RenameFailure> {
    let originals = OriginalsOf::create_with(fs, entry.dir).map_err(RenameFailure::Place)?;
    let moved = with_owner_write_with(fs, entry, expected, || {
        move_aside_with(fs, entry, originals.place_entry::<F>(entry.name), expected)
    });
    match moved {
        Ok((identity, attributes)) => Ok(SetAsideOf {
            originals,
            name: entry.name.to_os_string(),
            identity,
            attributes,
        }),
        Err(error @ PlaceError::Unconfirmed) => Err(RenameFailure::Stranded {
            temporary: originals.kept(entry.name),
            error,
        }),
        Err(error) => {
            let _ = originals.remove_with(fs, entry.dir);
            Err(RenameFailure::Place(error))
        }
    }
}

pub(in crate::adapters::local_operations) fn put_back(
    fs: &dyn FsOps,
    dir: BorrowedFd<'_>,
    aside: &SetAside,
    name: &OsStr,
) -> Result<(), PlaceError> {
    put_back_with(&OpsFs(fs), dir, aside.as_ref(), name)
}

pub(super) fn put_back_with<'a, 'b, F: AsideFs>(
    fs: &F,
    dir: F::Dir<'a>,
    aside: SetAsideRef<'b, F::Dir<'b>>,
    name: &'a OsStr,
) -> Result<(), PlaceError> {
    place_back_with(
        fs,
        PlaceEntry::new(aside.originals_dir, aside.name),
        PlaceEntry::new(dir, name),
        (aside.identity, aside.attributes),
    )?;
    let _ = fs.remove_originals_dir(dir, aside.originals_name, aside.originals_dir);
    Ok(())
}

pub(in crate::adapters::local_operations) fn place_back(
    fs: &dyn FsOps,
    from: Entry<'_>,
    to: Entry<'_>,
    identity: LocalFileIdentity,
    attributes: Option<Attributes>,
) -> Result<Placed, PlaceError> {
    place_back_with(&OpsFs(fs), from.into(), to.into(), (identity, attributes))
}

pub(in crate::adapters::local_operations) fn place_back_with<F: AsideFs>(
    fs: &F,
    from: PlaceEntry<'_, F::Dir<'_>>,
    to: PlaceEntry<'_, F::Dir<'_>>,
    (identity, attributes): Expected,
) -> Result<Placed, PlaceError> {
    let current = fs.stat(from, false).ok();
    if let Some(current) = &current {
        let traits = fs.identity_at(from.dir);
        let checked = native_fs::checked_attributes(identity, attributes, current);
        if !native_fs::unchanged(traits, identity, checked, current) {
            return Err(PlaceError::Changed);
        }
    }
    let link_target = current
        .as_ref()
        .and_then(|stat| symlink_target_if_renewed(fs, from, to.dir, stat));
    let pin = current
        .as_ref()
        .and_then(|stat| pin_if_unproven(fs, from, stat));
    let expected_id = current.as_ref().map_or(identity, |stat| stat.identity);
    let expected = ExpectedTarget {
        identity: expected_id,
        attributes: attributes.or_else(|| current.as_ref().and_then(EntryStat::kept_attributes)),
        link_target: link_target.as_deref(),
    };
    with_owner_write_with(fs, from, (expected_id, None), || {
        let placed = ladder(fs, from, to, Some(expected_id))?;
        match verified(fs, to, Some(expected), Ok(placed)) {
            Ok((placed, _)) => Ok(placed),
            Err(PlaceError::Unconfirmed) => {
                confirm_pinned(fs, to, expected, pin.as_ref()).map(|_| placed)
            }
            Err(error) => Err(error),
        }
    })
}

pub(super) fn with_owner_write_with<F: AsideFs, T>(
    fs: &F,
    folder: PlaceEntry<'_, F::Dir<'_>>,
    (expected, attributes): Expected,
    moved: impl Fn() -> Result<T, PlaceError>,
) -> Result<T, PlaceError> {
    let refused = match moved() {
        Err(refused @ PlaceError::Io(Errno::ACCESS)) => refused,
        result => return result,
    };
    let Ok(opened) = fs.open_dir(folder) else {
        return Err(refused);
    };
    let locked = fs.stat_dir(F::borrow_dir(&opened)).ok().filter(|stat| {
        stat.mode & 0o200 == 0
            && native_fs::unchanged(fs.identity_at(folder.dir), expected, attributes, stat)
    });
    let Some(locked) = locked else {
        return Err(refused);
    };
    if fs
        .chmod_dir(F::borrow_dir(&opened), locked.mode | 0o200)
        .is_err()
    {
        return Err(refused);
    }
    let result = moved();
    let _ = fs.chmod_dir(F::borrow_dir(&opened), locked.mode);
    result
}
