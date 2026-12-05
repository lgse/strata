// SPDX-License-Identifier: MIT

use super::*;

pub(super) struct Mount<'fs, 'dir, F: PlacementFs> {
    fs: &'fs F,
    dir: F::Dir<'dir>,
    key: Cell<Option<F::MountId>>,
    probed_links: Cell<bool>,
}

impl<'fs, 'dir, F: PlacementFs> Mount<'fs, 'dir, F> {
    pub(super) fn new(fs: &'fs F, dir: F::Dir<'dir>) -> Self {
        Self {
            fs,
            dir,
            key: Cell::new(None),
            probed_links: Cell::new(false),
        }
    }

    pub(super) fn key(&self) -> F::MountId {
        if let Some(key) = self.key.get() {
            return key;
        }
        let key = self.fs.mount_id(self.dir);
        self.key.set(Some(key));
        key
    }

    pub(super) fn capabilities(&self) -> MountCapabilities {
        self.fs.mount_capabilities(self.key())
    }

    pub(super) fn numbers_kept(&self) -> bool {
        self.fs.identity_at(self.dir).numbers == InodeNumbers::Kept
    }

    pub(super) fn learn(&self, mut learn: impl FnMut(&mut MountCapabilities)) {
        self.fs.learn_mount_capability(self.key(), &mut learn);
    }

    pub(super) fn probe(&self, links: bool, folders: bool) -> Result<Probed, Errno> {
        let renames = self.capabilities().no_replace.is_none();
        self.probed_links.set(self.probed_links.get() || links);
        let probed = self.fs.probe_mount(self.dir, renames, links, folders)?;
        self.learn(|capabilities| {
            if probed.links_keep_numbers {
                capabilities.links_keep_numbers = true;
                capabilities.identity =
                    mount_profile::with_links(capabilities.family, capabilities.identity, true);
            }
            if let Some(value) = probed.no_replace {
                capabilities.no_replace = Some(value);
            }
            if let Some(value) = probed.hard_links {
                capabilities.hard_links = Some(value);
            }
            if let Some(value) = probed.rename_over_file {
                capabilities.rename_over_file = Some(value);
            }
            if let Some(value) = probed.rename_over_empty_directory {
                capabilities.rename_over_empty_directory = Some(value);
            }
        });
        Ok(probed)
    }

    pub(super) fn allows_reserved_name(&self, directory: bool) -> bool {
        let settled = |capabilities: MountCapabilities| {
            capabilities.no_replace.is_some() && capabilities.hard_links.is_some()
        };
        if !settled(self.capabilities()) && !self.probed_links.get() {
            let _ = self.probe(true, false);
        }
        let capabilities = self.capabilities();
        let file_overwrite_blocked = !directory
            && !self.uploads_reservations_late()
            && capabilities.rename_over_file == Some(false);
        !file_overwrite_blocked
            && capabilities.no_replace == Some(false)
            && match capabilities.hard_links {
                Some(false) => true,
                // The link rung only gives up on a file whose own link was refused.
                Some(true) => !directory,
                None => false,
            }
    }

    pub(super) fn renames_over(&self, name: &OsStr) -> bool {
        units(name.as_encoded_bytes()) <= LONGEST_NAME_NTFS_3G_RENAMES_OVER
            || !self.known().cuts_long_names_renamed_over
    }

    /// Whether a folder may be renamed over an empty placeholder at `name`.
    pub(super) fn renames_folder_over(&self, name: &OsStr) -> bool {
        !self.known().renames_folders_in_steps && self.renames_over(name)
    }

    /// Whether an empty file reserving a name may be uploaded after the file renamed over
    /// it, emptying that file, as a FUSE daemon over remote storage may (rclone, #2639).
    pub(super) fn uploads_reservations_late(&self) -> bool {
        self.known().renames_folders_in_steps
    }

    fn known(&self) -> MountCapabilities {
        self.fs.known_mount(self.dir, self.key())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::adapters::local_operations) struct Probed {
    pub no_replace: Option<bool>,
    pub hard_links: Option<bool>,
    pub rename_over_file: Option<bool>,
    pub rename_over_empty_directory: Option<bool>,
    pub links_keep_numbers: bool,
}

#[cfg(test)]
pub(in crate::adapters::local_operations) fn probe(
    fs: &dyn FsOps,
    dir: BorrowedFd<'_>,
    renames: bool,
    links: bool,
    folders: bool,
) -> Result<Probed, Errno> {
    probe_with(&OpsFs(fs), dir, renames, links, folders)
}

pub(in crate::adapters::local_operations) fn probe_with<F: PlacementFs>(
    fs: &F,
    dir: F::Dir<'_>,
    renames: bool,
    links: bool,
    folders: bool,
) -> Result<Probed, Errno> {
    let mut probed = Probed::default();
    let (mut current, mut identity) = match create_probe_file(fs, dir) {
        Ok(created) => created,
        Err(PlaceError::Io(error)) => return Err(error),
        Err(_) => return Ok(probed),
    };
    if renames && let Ok((renamed, supported)) = probe_rename(fs, dir, &current) {
        probed.no_replace = supported;
        if supported == Some(true) {
            current = renamed;
            identity = refresh_probe_file_identity(fs, dir, &current, identity);
        }
    }
    if links {
        probe_links(fs, (dir, &current), identity, &mut probed);
        let no_replace_refused = probed.no_replace == Some(false)
            || (!renames && fs.mount_capabilities(fs.mount_id(dir)).no_replace == Some(false));
        if probed.hard_links == Some(false) && no_replace_refused {
            probed.rename_over_file = probe_rename_over_file(fs, dir, &mut current, &mut identity);
        }
    }
    remove_probe_file(fs, PlaceEntry::new(dir, &current), identity);
    if folders {
        probed.rename_over_empty_directory = probe_folders(fs, dir);
    }
    Ok(probed)
}

fn refresh_probe_file_identity<F: PlacementFs>(
    fs: &F,
    dir: F::Dir<'_>,
    name: &OsStr,
    previous: LocalFileIdentity,
) -> LocalFileIdentity {
    let cached = fs.mount_capabilities(fs.mount_id(dir));
    if cached.family.is_some() && cached.identity.numbers == InodeNumbers::Kept {
        return previous;
    }
    match fs.stat(PlaceEntry::new(dir, name), true) {
        Ok(stat)
            if stat.identity != previous
                && stat.kind == FileType::RegularFile
                && stat.size == 0
                && fs.identity_at(dir).numbers != InodeNumbers::Kept =>
        {
            stat.identity
        }
        _ => previous,
    }
}

fn create_probe_file<F: PlacementFs>(
    fs: &F,
    dir: F::Dir<'_>,
) -> Result<(OsString, LocalFileIdentity), PlaceError> {
    reserve_hidden_name_with(fs, HiddenName::Probe, |name| {
        let entry = PlaceEntry::new(dir, name);
        let created = fs
            .create_exclusive(entry, Mode::from_raw_mode(0o600))
            .map_err(file_creation_error)?;
        match fs.stat_file(&created) {
            Ok(stat) => Ok(stat.identity),
            Err(error) => {
                drop(created);
                remove_unverified_probe_file(fs, entry);
                Err(PlaceError::Io(error))
            }
        }
    })
}

fn probe_rename_over_file<F: PlacementFs>(
    fs: &F,
    dir: F::Dir<'_>,
    current: &mut OsString,
    identity: &mut LocalFileIdentity,
) -> Option<bool> {
    if !is_our_probe_file(fs, PlaceEntry::new(dir, current), *identity) {
        return None;
    }
    let Ok((target, target_identity)) = create_probe_file(fs, dir) else {
        return None;
    };
    let target_entry = PlaceEntry::new(dir, &target);
    match fs.rename(
        PlaceEntry::new(dir, current),
        target_entry,
        RenameFlags::empty(),
    ) {
        Ok(()) => {
            *current = target;
            *identity = refresh_probe_file_identity(fs, dir, current, *identity);
            Some(true)
        }
        Err(Errno::PERM) => remove_probe_file(fs, target_entry, target_identity).then_some(false),
        Err(_) => {
            remove_probe_file(fs, target_entry, target_identity);
            None
        }
    }
}

fn probe_rename<F: PlacementFs>(
    fs: &F,
    dir: F::Dir<'_>,
    current: &OsStr,
) -> Result<(OsString, Option<bool>), PlaceError> {
    reserve_hidden_name_with(fs, HiddenName::Probe, |name| {
        match fs.rename(
            PlaceEntry::new(dir, current),
            PlaceEntry::new(dir, name),
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => Ok(Some(true)),
            Err(Errno::EXIST) => Err(PlaceError::Exists),
            Err(error) if error == Errno::INVAL || is_unsupported(error) => Ok(Some(false)),
            Err(_) => Ok(None),
        }
    })
}

fn probe_links<F: PlacementFs>(
    fs: &F,
    (dir, current): (F::Dir<'_>, &OsStr),
    identity: LocalFileIdentity,
    probed: &mut Probed,
) {
    let linked = reserve_hidden_name_with(fs, HiddenName::Probe, |name| {
        match fs.link(PlaceEntry::new(dir, current), PlaceEntry::new(dir, name)) {
            Ok(()) => Ok(Some(true)),
            Err(Errno::EXIST) => Err(PlaceError::Exists),
            Err(error) if matches!(error, Errno::PERM | Errno::ACCESS) || is_unsupported(error) => {
                Ok(Some(false))
            }
            Err(_) => Ok(None),
        }
    });
    let Ok((linked, supported)) = linked else {
        return;
    };
    probed.hard_links = supported;
    if supported != Some(true) {
        return;
    }
    let linked_entry = PlaceEntry::new(dir, &linked);
    probed.hard_links = match fs.stat(linked_entry, true) {
        Ok(stat) => {
            remove_probe_file(fs, linked_entry, stat.identity);
            probed.links_keep_numbers = stat.identity == identity && stat.nlink == 2;
            // A link that reports another inode cannot prove a placement.
            Some(stat.identity == identity)
        }
        Err(_) => {
            remove_unverified_probe_file(fs, linked_entry);
            None
        }
    };
}

fn probe_folders<F: PlacementFs>(fs: &F, dir: F::Dir<'_>) -> Option<bool> {
    let mkdir = |name: &OsStr| {
        let entry = PlaceEntry::new(dir, name);
        fs.mkdir(entry, Mode::from_raw_mode(0o700))
            .map_err(creation_error)?;
        match fs.stat(entry, false) {
            Ok(stat) => Ok(stat.identity),
            Err(error) => {
                let _ = fs.unlink(entry, AtFlags::REMOVEDIR);
                Err(PlaceError::Io(error))
            }
        }
    };
    let (moved, moved_identity) = reserve_hidden_name_with(fs, HiddenName::Probe, mkdir).ok()?;
    let Ok((target, target_identity)) = reserve_hidden_name_with(fs, HiddenName::Probe, mkdir)
    else {
        remove_placeholder(fs, PlaceEntry::new(dir, &moved), moved_identity);
        return None;
    };
    let result = match fs.rename(
        PlaceEntry::new(dir, &moved),
        PlaceEntry::new(dir, &target),
        RenameFlags::empty(),
    ) {
        Ok(()) => {
            let target_entry = PlaceEntry::new(dir, &target);
            let identity = refresh_probe_dir_identity(fs, target_entry, moved_identity);
            remove_placeholder(fs, target_entry, identity);
            return Some(true);
        }
        Err(Errno::NOTEMPTY | Errno::EXIST)
            if placeholder_is_ours(fs, PlaceEntry::new(dir, &target), target_identity) =>
        {
            Some(false)
        }
        Err(_) => None,
    };
    remove_placeholder(fs, PlaceEntry::new(dir, &moved), moved_identity);
    remove_placeholder(fs, PlaceEntry::new(dir, &target), target_identity);
    result
}

fn refresh_probe_dir_identity<F: PlacementFs>(
    fs: &F,
    entry: PlaceEntry<'_, F::Dir<'_>>,
    previous: LocalFileIdentity,
) -> LocalFileIdentity {
    let cached = fs.mount_capabilities(fs.mount_id(entry.dir));
    if cached.family.is_some() && cached.identity.numbers == InodeNumbers::Kept {
        return previous;
    }
    match fs.stat(entry, true) {
        Ok(stat)
            if stat.identity != previous
                && stat.is_directory()
                && fs.identity_at(entry.dir).numbers != InodeNumbers::Kept =>
        {
            stat.identity
        }
        _ => previous,
    }
}

fn is_our_probe_file<F: PlacementFs>(
    fs: &F,
    entry: PlaceEntry<'_, F::Dir<'_>>,
    made: LocalFileIdentity,
) -> bool {
    fs.stat(entry, true).is_ok_and(|current| {
        current.identity == made && current.kind == FileType::RegularFile && current.size == 0
    })
}

fn remove_unverified_probe_file<F: PlacementFs>(fs: &F, entry: PlaceEntry<'_, F::Dir<'_>>) {
    if let Ok(stat) = fs.stat(entry, true)
        && stat.kind == FileType::RegularFile
        && stat.size == 0
    {
        remove_probe_file(fs, entry, stat.identity);
    }
}

fn remove_probe_file<F: PlacementFs>(
    fs: &F,
    entry: PlaceEntry<'_, F::Dir<'_>>,
    made: LocalFileIdentity,
) -> bool {
    is_our_probe_file(fs, entry, made) && fs.unlink(entry, AtFlags::empty()).is_ok()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::adapters::local_operations) enum Feasibility {
    Yes,
    No,
}

fn placeable(capabilities: MountCapabilities, directory: bool) -> Option<bool> {
    let fallback = if directory {
        capabilities.rename_over_empty_directory
    } else {
        capabilities.hard_links
    };
    match (capabilities.no_replace, fallback, capabilities.hard_links) {
        (Some(true), _, _) | (_, Some(true), _) => Some(true),
        (Some(false), _, Some(false)) if directory || capabilities.renames_folders_in_steps => {
            Some(true)
        }
        (Some(false), _, Some(false)) => capabilities.rename_over_file,
        (Some(false), Some(false), Some(true)) => Some(false),
        _ => None,
    }
}

pub(in crate::adapters::local_operations) fn links_hold(
    fs: &dyn FsOps,
    dir: BorrowedFd<'_>,
) -> bool {
    links_hold_with(&OpsFs(fs), dir)
}

pub(super) fn links_hold_with<F: PlacementFs>(fs: &F, dir: F::Dir<'_>) -> bool {
    let mount = Mount::new(fs, dir);
    if mount.capabilities().hard_links.is_none() {
        let _ = mount.probe(true, false);
    }
    mount.capabilities().hard_links == Some(true)
}

pub(in crate::adapters::local_operations) fn stages_folders(
    fs: &dyn FsOps,
    dir: BorrowedFd<'_>,
) -> bool {
    stages_folders_with(&OpsFs(fs), dir)
}

pub(super) fn stages_folders_with<F: PlacementFs>(fs: &F, dir: F::Dir<'_>) -> bool {
    let known = Mount::new(fs, dir).known();
    !known.renames_folders_in_steps && placeable(known, true) != Some(false)
}

pub(in crate::adapters::local_operations) fn can_set_aside(
    fs: &dyn FsOps,
    dir: BorrowedFd<'_>,
    directory: bool,
) -> Result<Feasibility, PlaceError> {
    can_set_aside_with(&OpsFs(fs), dir, directory)
}

pub(super) fn can_set_aside_with<F: PlacementFs>(
    fs: &F,
    dir: F::Dir<'_>,
    directory: bool,
) -> Result<Feasibility, PlaceError> {
    let mount = Mount::new(fs, dir);
    let known = match placeable(mount.known(), directory) {
        Some(known) => known,
        None => {
            mount.probe(true, directory).map_err(PlaceError::Io)?;
            placeable(mount.known(), directory) == Some(true)
        }
    };
    Ok(if known {
        Feasibility::Yes
    } else {
        Feasibility::No
    })
}
