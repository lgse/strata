// SPDX-License-Identifier: MIT

use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    io::{Read, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::SystemTime,
};

use rustix::io::Errno;

use crate::{
    model::Location,
    services::{
        ArchiveMembers, RenameCause, RenamedItem, SkippedItem, SpecialKind, TransferReport,
    },
};

use super::super::copy_engine::holds_no_links;
use super::{
    ArchiveError, COPY_BUF, archive_failed, archive_io_failed, archive_read_failed,
    check_archive_cancelled,
    destination::{
        ExtractNameResolver, ExtractionDestination, Unmade, archive_stem, clamped_archive_path,
        creation_failed, hard_link_failed, names_archive_root, process_umask,
        sanitized_archive_path, symlink_failed,
    },
};

#[cfg(test)]
mod tests;

/// Linux `PATH_MAX` less its terminating NUL; longer symlink targets are refused.
pub(super) const MAX_SYMLINK_TARGET_BYTES: u64 = 4095;

/// Bounds the per-member state a session keeps. Far above the preview's entry limit, which
/// ordinary source trees and backups exceed.
const MAX_EXTRACTED_MEMBERS: usize = 1_000_000;

pub(super) enum MemberContent<'a> {
    Directory,
    File(&'a mut dyn Read, Option<u64>),
    Symlink(&'a [u8]),
    /// Only earlier extracted members may be link targets.
    HardLink(&'a Path),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MemberMetadata {
    pub(super) mode: Option<u32>,
    pub(super) modified: Option<SystemTime>,
}

impl MemberMetadata {
    pub(super) const NONE: Self = Self {
        mode: None,
        modified: None,
    };
}

/// Result of an extract that may stop after writing some members.
#[derive(Debug)]
pub(super) enum ArchiveOutcome<T> {
    Completed(T),
    Cancelled {
        completed: Vec<Location>,
        failed: Vec<Location>,
        not_attempted: Vec<Location>,
    },
}

enum Placement {
    Made(PathBuf),
    LeftOut(PathBuf),
}

/// Member paths are relative to the staging folder.
enum InterruptedMember {
    NotAttempted(PathBuf),
    Failed(PathBuf),
}

struct Staging {
    name: OsString,
    directory: ExtractionDestination,
}

#[derive(Clone, Copy)]
pub(super) struct ExtractTo<'a> {
    pub(super) dir: &'a Path,
    pub(super) members: Option<&'a ArchiveMembers>,
}

impl<'a, P: AsRef<Path> + ?Sized> From<&'a P> for ExtractTo<'a> {
    fn from(dir: &'a P) -> Self {
        Self {
            dir: dir.as_ref(),
            members: None,
        }
    }
}

/// Picked members as sanitized archive paths, placed relative to the folder they were picked in.
struct Picked<'a> {
    members: &'a ArchiveMembers,
    occurrences: HashMap<String, usize>,
    folder: PathBuf,
    paths: HashSet<PathBuf>,
}

impl<'a> Picked<'a> {
    fn new(members: &'a ArchiveMembers) -> Result<Self, ArchiveError> {
        let folder = members.folder.trim_matches('/');
        // The preview shows `.` and `..` components as folders, though they name none on disk.
        let in_folder = |name: &str| match folder {
            "" => clamped_archive_path(name),
            folder => clamped_archive_path(format!("{folder}/{name}")),
        };
        Ok(Self {
            members,
            occurrences: HashMap::new(),
            folder: match folder {
                "" => PathBuf::new(),
                folder => clamped_archive_path(folder)?,
            },
            paths: members
                .folders
                .iter()
                .chain(members.files.keys())
                .map(|name| in_folder(name))
                .collect::<Result<_, _>>()?,
        })
    }

    // Match the preview's unsanitized components first: distinct rows may
    // otherwise become the same name when the destination is sanitized.
    fn selects(&mut self, name: &str, directory: bool) -> bool {
        let mut parts = name.split('/').filter(|part| !part.is_empty());
        for parent in self
            .members
            .folder
            .split('/')
            .filter(|part| !part.is_empty())
        {
            if parts.next() != Some(parent) {
                return false;
            }
        }
        let Some(leaf) = parts.next() else {
            return false;
        };
        if directory || parts.next().is_some() {
            return self.members.folders.contains(leaf);
        }
        let Some(chosen) = self.members.files.get(leaf) else {
            return false;
        };
        let index = self.occurrences.entry(leaf.to_owned()).or_default();
        let selected = chosen.contains(index);
        *index += 1;
        selected
    }

    fn holds(&self, member: &Path) -> bool {
        member.ancestors().any(|path| self.paths.contains(path))
    }
}

pub(super) struct ExtractionSession<'a> {
    destination: &'a Path,
    archive_name: &'a str,
    directory: ExtractionDestination,
    staging: Option<Staging>,
    resolver: ExtractNameResolver,
    progress: &'a AtomicUsize,
    cancelled: &'a AtomicBool,
    roots: Vec<PathBuf>,
    seen_roots: HashSet<PathBuf>,
    completed: Vec<PathBuf>,
    member_count: usize,
    /// Directory-only leftovers can be discarded after a failed password attempt.
    has_content: bool,
    interrupted: Option<InterruptedMember>,
    written: u64,
    available_bytes: Option<u64>,
    records_hard_link_targets: bool,
    /// Native archive identity must survive conflict renames for later hard links.
    created_names: HashMap<PathBuf, PathBuf>,
    skipped_links: HashSet<PathBuf>,
    skipped: Vec<PathBuf>,
    directories: Vec<(PathBuf, MemberMetadata)>,
    picked: Option<Picked<'a>>,
    report: &'a mut TransferReport,
}

impl<'a> ExtractionSession<'a> {
    pub(super) fn open(
        to: ExtractTo<'a>,
        archive_name: &'a str,
        progress: &'a AtomicUsize,
        cancelled: &'a AtomicBool,
        report: &'a mut TransferReport,
    ) -> Result<Self, ArchiveError> {
        let directory = ExtractionDestination::open(to.dir)?;
        let available_bytes = directory.available_bytes()?;
        let mut session = Self::from_open(
            to.dir,
            archive_name,
            directory,
            progress,
            cancelled,
            available_bytes,
            report,
        );
        session.picked = to.members.map(Picked::new).transpose()?;
        Ok(session)
    }

    fn from_open(
        destination: &'a Path,
        archive_name: &'a str,
        directory: ExtractionDestination,
        progress: &'a AtomicUsize,
        cancelled: &'a AtomicBool,
        available_bytes: Option<u64>,
        report: &'a mut TransferReport,
    ) -> Self {
        Self {
            destination,
            archive_name,
            resolver: ExtractNameResolver::new(&directory),
            directory,
            staging: None,
            progress,
            cancelled,
            roots: Vec::new(),
            seen_roots: HashSet::new(),
            completed: Vec::new(),
            member_count: 0,
            has_content: false,
            interrupted: None,
            written: 0,
            available_bytes,
            records_hard_link_targets: false,
            created_names: HashMap::new(),
            skipped_links: HashSet::new(),
            skipped: Vec::new(),
            directories: Vec::new(),
            picked: None,
            report,
        }
    }

    /// Decide once per header, in listing order, before opening the member body.
    pub(super) fn selected(&mut self, name: &str, directory: bool) -> bool {
        self.picked
            .as_mut()
            .is_none_or(|picked| picked.selects(name, directory))
    }

    pub(super) fn skip_member(&self) {
        self.progress.fetch_add(1, Ordering::Relaxed);
    }

    fn placed<'p>(&self, member: &'p Path) -> Option<&'p Path> {
        let Some(picked) = &self.picked else {
            return Some(member);
        };
        let placed = member.strip_prefix(&picked.folder).ok()?;
        (picked.holds(member) && !placed.as_os_str().is_empty()).then_some(placed)
    }

    /// Avoid retaining every member name in formats without hard links.
    pub(super) fn record_hard_link_targets(&mut self) {
        self.records_hard_link_targets = true;
    }

    #[cfg(test)]
    pub(super) fn open_with_available_bytes(
        destination: &'a Path,
        archive_name: &'a str,
        progress: &'a AtomicUsize,
        cancelled: &'a AtomicBool,
        available_bytes: Option<u64>,
        report: &'a mut TransferReport,
    ) -> Result<Self, ArchiveError> {
        Ok(Self::from_open(
            destination,
            archive_name,
            ExtractionDestination::open(destination)?,
            progress,
            cancelled,
            available_bytes,
            report,
        ))
    }

    /// Allows a decoder to stop before opening/decrypting another member.
    pub(super) fn check_cancelled(&self) -> Result<(), ArchiveError> {
        check_archive_cancelled(self.cancelled)
    }

    /// Partial extractions, like sequential formats, check space per member.
    pub(super) fn preflight_claimed_size(&self, claimed: u128) -> Result<(), ArchiveError> {
        if self.picked.is_some() {
            return Ok(());
        }
        match self.remaining() {
            Some(available) if claimed > u128::from(available) => {
                Err(archive_failed(rust_i18n::t!(
                    "Archive declared size (%{claimed}) exceeds the free space at the destination (%{available})",
                    claimed = crate::i18n::file_size(u64::try_from(claimed).unwrap_or(u64::MAX)),
                    available = crate::i18n::file_size(available)
                )))
            }
            _ => Ok(()),
        }
    }

    fn remaining(&self) -> Option<u64> {
        self.available_bytes
            .map(|available| available.saturating_sub(self.written))
    }

    fn ensure_member_fits(&self, name: &str, declared: u64) -> Result<(), ArchiveError> {
        match self.remaining() {
            Some(available) if declared > available => Err(archive_failed(rust_i18n::t!(
                "Archive member “%{name}” declared %{declared}, but only %{available} is free at the destination",
                name = name,
                declared = crate::i18n::file_size(declared),
                available = crate::i18n::file_size(available)
            ))),
            _ => Ok(()),
        }
    }

    fn ensure_staging(&mut self) -> Result<(), ArchiveError> {
        if self.staging.is_none() {
            let (name, directory) = self.directory.create_staging()?;
            self.staging = Some(Staging { name, directory });
        }
        Ok(())
    }

    fn hard_link_target(&self, name: &str, target: &Path) -> Result<Option<PathBuf>, ArchiveError> {
        let target_path = sanitized_archive_path(target).ok();
        if let Some(created) = target_path
            .as_ref()
            .and_then(|path| self.created_names.get(path))
        {
            return Ok(Some(created.clone()));
        }
        if target_path
            .is_some_and(|path| self.skipped_links.contains(&path) || self.placed(&path).is_none())
        {
            return Ok(None);
        }
        Err(archive_failed(rust_i18n::t!(
            "Archive member “%{name}” is a hard link to “%{target}”, which was not extracted",
            name = name,
            target = target.display()
        )))
    }

    /// On error the decoder must stop and call `finish`.
    pub(super) fn extract_member(
        &mut self,
        name: impl AsRef<OsStr>,
        content: MemberContent<'_>,
        metadata: MemberMetadata,
    ) -> Result<(), ArchiveError> {
        if matches!(content, MemberContent::Directory) && names_archive_root(name.as_ref()) {
            return Ok(());
        }
        let member = sanitized_archive_path(&name)?;
        let Some(path) = self.placed(&member) else {
            self.skip_member();
            return Ok(());
        };
        if self.member_count >= MAX_EXTRACTED_MEMBERS {
            return Err(archive_failed(rust_i18n::t!(
                "Archive has too many items to extract"
            )));
        }
        self.member_count += 1;
        let name = name.as_ref().to_string_lossy();
        if let Err(error) = self.check_cancelled() {
            self.interrupted = Some(InterruptedMember::NotAttempted(self.resolver.known(path)));
            return Err(error);
        }
        if let MemberContent::File(_, Some(declared)) = &content {
            self.ensure_member_fits(&name, *declared)?;
        }
        // Checked before staging exists, so a refused first member leaves nothing behind.
        let hard_link_target = match &content {
            MemberContent::Symlink(target) => {
                validate_link_target(&name, target)?;
                None
            }
            MemberContent::HardLink(target) => Some(self.hard_link_target(&name, target)?),
            _ => None,
        };
        self.ensure_staging()?;
        let staging = &self
            .staging
            .as_ref()
            .expect("staging exists after ensure_staging")
            .directory;
        let resolver = &mut self.resolver;
        let is_directory = matches!(content, MemberContent::Directory);
        let placement = match content {
            MemberContent::Directory => {
                let created = resolver.folder(staging, path)?;
                self.directories.push((created.clone(), metadata));
                Placement::Made(created)
            }
            MemberContent::Symlink(target)
                if staging.names().holds_link_to(OsStr::from_bytes(target)) =>
            {
                let link = |placed: &_| {
                    staging.create_symlink(placed, OsStr::from_bytes(target), metadata.modified)
                };
                match resolver.leaf(staging, path, link) {
                    Ok((placed, ())) => Placement::Made(resolver.made(placed)),
                    Err(Unmade::Unheld(refusal)) => {
                        if holds_no_links(refusal) {
                            staging.names().refuse_links();
                        }
                        Placement::LeftOut(resolver.requested(staging, path)?)
                    }
                    // A target the mount cannot store is refused like the link.
                    Err(Unmade::Refused(Errno::INVAL | Errno::ILSEQ)) => {
                        Placement::LeftOut(resolver.requested(staging, path)?)
                    }
                    Err(unmade) => {
                        return Err(unmade.worded(|error| symlink_failed(path, error)).into());
                    }
                }
            }
            MemberContent::Symlink(_) => Placement::LeftOut(resolver.requested(staging, path)?),
            MemberContent::HardLink(_) => match hard_link_target.flatten() {
                Some(target) => {
                    let linked = resolver.leaf(staging, path, |placed| {
                        staging.create_hard_link(placed, &target)
                    });
                    match linked {
                        Ok((placed, ())) => Placement::Made(resolver.made(placed)),
                        Err(unmade) => {
                            // A mount that cannot hold hard links gets a copy instead.
                            let unmade = match unmade {
                                unheld @ Unmade::Unheld(_) => match staging.open_extracted(&target)
                                {
                                    Ok(Some((mut source, size))) => {
                                        self.member_count = self.member_count.saturating_sub(1);
                                        return self.extract_member(
                                            &member,
                                            MemberContent::File(&mut source, Some(size)),
                                            metadata,
                                        );
                                    }
                                    Ok(None) => unheld,
                                    Err(reason) => {
                                        Unmade::Failed(hard_link_failed(path, &target, &reason))
                                    }
                                },
                                unmade => unmade,
                            };
                            return Err(unmade
                                .worded(|error| hard_link_failed(path, &target, error))
                                .into());
                        }
                    }
                }
                None => Placement::LeftOut(resolver.requested(staging, path)?),
            },
            MemberContent::File(reader, declared_size) => {
                let (placed, mut file) = resolver
                    .leaf(staging, path, |placed| {
                        staging.create_file(placed, metadata.mode)
                    })
                    .map_err(|unmade| unmade.worded(|error| creation_failed(path, error)))?;
                let result = copy_member(
                    &name,
                    reader,
                    &mut file,
                    self.cancelled,
                    declared_size,
                    self.available_bytes
                        .map(|available| available.saturating_sub(self.written)),
                )
                .and_then(|copied| match metadata.modified {
                    Some(modified) => staging
                        .set_file_times(&file, modified)
                        .map(|()| copied)
                        .map_err(|error| {
                            archive_failed(rust_i18n::t!(
                                "Could not restore the modification time of “%{path}”: %{error}",
                                path = name,
                                error = crate::services::io_error_detail(&error.into())
                            ))
                        }),
                    None => Ok(copied),
                });
                match result {
                    Ok(copied) => {
                        self.written = self.written.saturating_add(copied);
                        Placement::Made(resolver.made(placed))
                    }
                    Err(error) => {
                        drop(file);
                        let created = placed.path;
                        let removed = staging.remove_file(&created);
                        if removed.is_err() {
                            self.has_content = true;
                        }
                        if error == ArchiveError::Cancelled {
                            self.interrupted = Some(if removed.is_ok() {
                                InterruptedMember::NotAttempted(created)
                            } else {
                                InterruptedMember::Failed(created)
                            });
                        }
                        return Err(error);
                    }
                }
            }
        };
        let created = match placement {
            Placement::Made(created) => created,
            Placement::LeftOut(requested) => {
                // A hard link to a link left out is left out with it.
                if self.records_hard_link_targets {
                    self.skipped_links.insert(member);
                }
                if let Some(folder) = requested.parent() {
                    self.note_root(folder);
                }
                self.skipped.push(requested);
                self.progress.fetch_add(1, Ordering::Relaxed);
                return Ok(());
            }
        };
        if !is_directory {
            self.has_content = true;
            if self.records_hard_link_targets {
                self.created_names.insert(member, created.clone());
            }
        }
        self.note_root(&created);
        self.completed.push(created);
        self.progress.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn note_root(&mut self, path: &Path) {
        if let Some(root) = path.components().next() {
            let root = PathBuf::from(root.as_os_str());
            if self.seen_roots.insert(root.clone()) {
                self.roots.push(root);
            }
        }
    }

    pub(super) fn finish(
        mut self,
        result: Result<(), ArchiveError>,
        remaining: impl FnOnce() -> Vec<String>,
    ) -> Result<ArchiveOutcome<Option<String>>, ArchiveError> {
        // Taking the staging folder disarms the `Drop` publication.
        let staging = self.staging.take();
        let directory = &self.directory;
        let destination = self.destination;
        let archive_name = self.archive_name;
        let reported = Reported {
            renamed: self.resolver.take_renamed(),
            skipped: std::mem::take(&mut self.skipped),
        };
        let report = &mut *self.report;
        // Reported only where the output it names was kept.
        let mut kept_in = |folder: &Result<Option<String>, String>, reported: Reported| {
            if let Ok(Some(folder)) = folder {
                reported.in_folder(report, directory, destination, archive_name, folder);
            }
        };
        match result {
            Ok(()) => {
                let Some(staging) = staging else {
                    return Ok(ArchiveOutcome::Completed(None));
                };
                let (top_level, nested): (Vec<_>, Vec<_>) =
                    merge_repeated_directories(std::mem::take(&mut self.directories))
                        .into_iter()
                        .partition(|(path, _)| path.components().count() == 1);
                // Nested directories never move on their own during publication.
                if let Err(error) = restore_directory_metadata(&staging.directory, nested) {
                    let kept =
                        keep_or_remove(directory, Some(&staging), archive_name, self.has_content);
                    kept_in(&kept, reported);
                    return Err(ArchiveError::Failed(failure_message(error, kept)));
                }
                let (name, is_folder) = match self.roots.as_slice() {
                    [] => {
                        remove_empty(directory, &staging)?;
                        reported.add_to(report, |path| destination.join(path));
                        return Ok(ArchiveOutcome::Completed(None));
                    }
                    [root] => {
                        let leaf = directory
                            .publish_single_root(&staging.directory, root)
                            .map_err(|error| staging_kept(&error, &staging))?;
                        remove_empty(directory, &staging)?;
                        reported.add_to(report, |path| {
                            let mut names = path.iter();
                            match names.next() {
                                Some(top) if top == root.as_os_str() => {
                                    destination.join(&leaf).join(names.as_path())
                                }
                                _ => destination.join(path),
                            }
                        });
                        (leaf, false)
                    }
                    roots if self.picked.is_some() => {
                        let published = publish_roots(directory, &staging, roots, top_level)?;
                        reported.add_to(report, |path| {
                            let mut names = path.iter();
                            let top = names.next().map(Path::new);
                            match top.and_then(|root| published.get(root)) {
                                Some(leaf) => destination.join(leaf).join(names.as_path()),
                                None => destination.join(path),
                            }
                        });
                        return Ok(ArchiveOutcome::Completed(None));
                    }
                    _ => {
                        let folder = directory
                            .publish_staging_as_folder(&staging.name, archive_name)
                            .map_err(|error| staging_kept(&error, &staging))?;
                        reported.in_folder(report, directory, destination, archive_name, &folder);
                        (OsString::from(folder), true)
                    }
                };
                // Cross-parent directory moves may need owner write access to `..`.
                let published = top_level
                    .into_iter()
                    .map(|(path, metadata)| {
                        let path = if is_folder {
                            Path::new(&name).join(path)
                        } else {
                            PathBuf::from(&name)
                        };
                        (path, metadata)
                    })
                    .collect();
                let name = name.to_string_lossy().into_owned();
                restore_directory_metadata(directory, published).map_err(|error| {
                    ArchiveError::Failed(crate::i18n::join_sentences(
                        &error,
                        &entries_remain_in(&name),
                    ))
                })?;
                Ok(ArchiveOutcome::Completed(Some(name)))
            }
            Err(ArchiveError::Cancelled) => {
                let kept =
                    keep_or_remove(directory, staging.as_ref(), archive_name, self.has_content);
                kept_in(&kept, reported);
                let kept = kept.map_err(ArchiveError::Failed)?;
                let base = |relative: &Path| match &kept {
                    Some(folder) => Location::local(destination.join(folder).join(relative)),
                    None => Location::local(destination.join(relative)),
                };
                let mut completed = Vec::new();
                let mut failed = Vec::new();
                let mut not_attempted = Vec::new();
                if kept.is_some() || staging.is_none() {
                    completed.extend(self.completed.iter().map(|path| base(path)));
                } else {
                    not_attempted.extend(self.completed.iter().map(|path| base(path)));
                }
                match self.interrupted.take() {
                    Some(InterruptedMember::NotAttempted(path)) => not_attempted.push(base(&path)),
                    Some(InterruptedMember::Failed(path)) => failed.push(base(&path)),
                    None => {}
                }
                not_attempted.extend(remaining().into_iter().filter_map(|name| {
                    let member = sanitized_archive_path(&name).ok()?;
                    Some(base(&self.resolver.known(self.placed(&member)?)))
                }));
                Ok(ArchiveOutcome::Cancelled {
                    completed,
                    failed,
                    not_attempted,
                })
            }
            Err(
                error @ (ArchiveError::PasswordRequired(_) | ArchiveError::IncorrectPassword(_)),
            ) => {
                let discarded = staging
                    .as_ref()
                    .map_or(Ok(()), |staging| directory.remove_staging(&staging.name));
                // Output that cannot be discarded would make the retry take a
                // numbered name, so report an ordinary failure instead.
                match discarded {
                    Ok(()) => Err(error),
                    Err(removal) => {
                        let kept = keep_or_remove(
                            directory,
                            staging.as_ref(),
                            archive_name,
                            self.has_content,
                        );
                        kept_in(&kept, reported);
                        Err(ArchiveError::Failed(failure_message(
                            crate::i18n::join_sentences(&error.to_string(), &removal),
                            kept,
                        )))
                    }
                }
            }
            Err(ArchiveError::Failed(message)) => {
                let kept =
                    keep_or_remove(directory, staging.as_ref(), archive_name, self.has_content);
                kept_in(&kept, reported);
                Err(ArchiveError::Failed(failure_message(message, kept)))
            }
        }
    }
}

struct Reported {
    renamed: Vec<(PathBuf, PathBuf, RenameCause)>,
    skipped: Vec<PathBuf>,
}

impl Reported {
    fn add_to(self, report: &mut TransferReport, place: impl Fn(&Path) -> PathBuf) {
        report.renamed.extend(
            self.renamed
                .into_iter()
                .map(|(requested, saved_as, cause)| RenamedItem {
                    requested: Location::local(place(&requested)),
                    saved_as: Location::local(place(&saved_as)),
                    cause,
                }),
        );
        report
            .skipped
            .extend(self.skipped.iter().map(|path| SkippedItem {
                location: Location::local(place(path)),
                kind: SpecialKind::Symlink,
            }));
    }

    fn in_folder(
        self,
        report: &mut TransferReport,
        directory: &ExtractionDestination,
        destination: &Path,
        archive_name: &str,
        folder: &str,
    ) {
        if let Some(cause) = directory.folder_name(archive_name).cause {
            report.renamed.push(RenamedItem {
                requested: Location::local(destination.join(archive_stem(archive_name))),
                saved_as: Location::local(destination.join(folder)),
                cause,
            });
        }
        self.add_to(report, |path| destination.join(folder).join(path));
    }
}

impl Drop for ExtractionSession<'_> {
    fn drop(&mut self) {
        if let Some(staging) = self.staging.take() {
            let _ = keep_or_remove(
                &self.directory,
                Some(&staging),
                self.archive_name,
                self.has_content,
            );
        }
    }
}

fn failure_message(message: String, kept: Result<Option<String>, String>) -> String {
    match kept {
        Ok(Some(folder)) => crate::i18n::join_sentences(&message, &entries_remain_in(&folder)),
        Ok(None) => message,
        Err(error) => crate::i18n::join_sentences(&message, &error),
    }
}

/// Restore each directory once: an earlier restrictive mode could block a later restore.
fn merge_repeated_directories(
    directories: Vec<(PathBuf, MemberMetadata)>,
) -> Vec<(PathBuf, MemberMetadata)> {
    let mut positions: HashMap<PathBuf, usize> = HashMap::new();
    let mut merged: Vec<(PathBuf, MemberMetadata)> = Vec::new();
    for (path, metadata) in directories {
        match positions.get(&path) {
            Some(&position) => {
                let earlier = &mut merged[position].1;
                *earlier = MemberMetadata {
                    mode: metadata.mode.or(earlier.mode),
                    modified: metadata.modified.or(earlier.modified),
                };
            }
            None => {
                positions.insert(path.clone(), merged.len());
                merged.push((path, metadata));
            }
        }
    }
    merged.retain(|(_, metadata)| *metadata != MemberMetadata::NONE);
    merged
}

/// Deepest-first restoration keeps ancestors traversable; rollback reverses that order.
fn restore_directory_metadata(
    destination: &ExtractionDestination,
    mut directories: Vec<(PathBuf, MemberMetadata)>,
) -> Result<(), String> {
    directories.sort_by_key(|(path, _)| std::cmp::Reverse(path.components().count()));
    let umask = process_umask();
    for (index, (path, metadata)) in directories.iter().enumerate() {
        if let Err(error) = destination.apply_directory_metadata(path, *metadata, umask) {
            for (path, _) in directories[..=index].iter().rev() {
                destination.reset_directory_mode(path, umask);
            }
            return Err(error);
        }
    }
    Ok(())
}

fn validate_link_target(name: &str, target: &[u8]) -> Result<(), ArchiveError> {
    if target.is_empty() || target.len() as u64 > MAX_SYMLINK_TARGET_BYTES || target.contains(&0) {
        return Err(archive_failed(rust_i18n::t!(
            "Archive member “%{name}” has an invalid symbolic link target",
            name = name
        )));
    }
    Ok(())
}

/// Moves each picked root into the destination on its own, returning where each landed.
fn publish_roots(
    directory: &ExtractionDestination,
    staging: &Staging,
    roots: &[PathBuf],
    top_level: Vec<(PathBuf, MemberMetadata)>,
) -> Result<HashMap<PathBuf, OsString>, ArchiveError> {
    let mut published = HashMap::with_capacity(roots.len());
    for root in roots {
        let leaf = directory
            .publish_single_root(&staging.directory, root)
            .map_err(|error| staging_kept(&error, staging))?;
        published.insert(root.clone(), leaf);
    }
    remove_empty(directory, staging)?;
    let metadata = top_level
        .into_iter()
        .filter_map(|(path, metadata)| {
            let leaf = published.get(&path)?;
            Some((PathBuf::from(leaf), metadata))
        })
        .collect();
    restore_directory_metadata(directory, metadata).map_err(ArchiveError::Failed)?;
    Ok(published)
}

fn remove_empty(parent: &ExtractionDestination, staging: &Staging) -> Result<(), ArchiveError> {
    match parent.remove_empty_staging(&staging.name) {
        Ok(true) => Ok(()),
        Ok(false) => Err(staging_kept(
            &crate::i18n::tr("Some extracted entries were not published"),
            staging,
        )),
        Err(error) => Err(archive_failed(error)),
    }
}

fn keep_or_remove(
    parent: &ExtractionDestination,
    staging: Option<&Staging>,
    archive_name: &str,
    has_content: bool,
) -> Result<Option<String>, String> {
    let Some(staging) = staging else {
        return Ok(None);
    };
    let removed = if has_content {
        parent.remove_empty_staging(&staging.name)
    } else {
        parent.remove_directory_only_staging(&staging.name)
    };
    let kept = removed.and_then(|removed| {
        if removed {
            Ok(None)
        } else {
            parent
                .publish_staging_as_folder(&staging.name, archive_name)
                .map(Some)
        }
    });
    kept.map_err(|error| staging_kept_message(&error, staging))
}

fn staging_kept_message(error: &str, staging: &Staging) -> String {
    crate::i18n::join_sentences(error, &entries_remain_in(&staging.name.to_string_lossy()))
}

fn entries_remain_in(folder: &str) -> String {
    rust_i18n::t!("Extracted entries remain in “%{folder}”.", folder = folder).into_owned()
}

fn staging_kept(error: &str, staging: &Staging) -> ArchiveError {
    ArchiveError::Failed(staging_kept_message(error, staging))
}

fn declared_size_exceeded(name: &str, declared: u64) -> ArchiveError {
    archive_failed(rust_i18n::t!(
        "Archive member “%{name}” declared %{declared} but produced more",
        name = name,
        declared = crate::i18n::count_u64("bytes", declared)
    ))
}

fn declared_size_short(name: &str, declared: u64, actual: u64) -> ArchiveError {
    archive_failed(rust_i18n::t!(
        "Archive member “%{name}” declared %{declared} but produced %{actual}",
        name = name,
        declared = crate::i18n::count_u64("bytes", declared),
        actual = crate::i18n::count_u64("bytes", actual)
    ))
}

fn destination_full(name: &str, available: u64) -> ArchiveError {
    archive_failed(rust_i18n::t!(
        "Not enough free space at the destination to extract “%{name}” (%{available} available)",
        name = name,
        available = crate::i18n::file_size(available)
    ))
}

/// An extra byte past either limit is probed before it can be written.
fn copy_member(
    name: &str,
    mut reader: impl Read,
    writer: &mut (impl Write + ?Sized),
    cancelled: &AtomicBool,
    declared_size: Option<u64>,
    remaining_disk: Option<u64>,
) -> Result<u64, ArchiveError> {
    let mut buf = vec![0u8; COPY_BUF];
    let mut copied = 0u64;
    loop {
        check_archive_cancelled(cancelled)?;
        let declared_remaining = declared_size.map(|declared| declared.saturating_sub(copied));
        let disk_remaining = remaining_disk.map(|disk| disk.saturating_sub(copied));
        let allowed = match (declared_remaining, disk_remaining) {
            (Some(declared), Some(disk)) => declared.min(disk),
            (Some(limit), None) | (None, Some(limit)) => limit,
            (None, None) => u64::MAX,
        };
        if allowed == 0 {
            let mut probe = [0u8; 1];
            let probed = match reader.read(&mut probe) {
                Err(error) if error.kind() == std::io::ErrorKind::FileTooLarge => 1,
                result => result.map_err(archive_read_failed)?,
            };
            if probed == 0 {
                break;
            }
            return Err(match declared_size {
                Some(declared) if declared_remaining == Some(0) => {
                    declared_size_exceeded(name, declared)
                }
                _ => destination_full(
                    name,
                    remaining_disk
                        .expect("should know free space when the declared size is not exhausted"),
                ),
            });
        }
        let cap = buf
            .len()
            .min(usize::try_from(allowed).unwrap_or(usize::MAX));
        let n = reader.read(&mut buf[..cap]).map_err(archive_read_failed)?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|error| archive_io_failed(&error))?;
        copied = copied.saturating_add(n as u64);
    }
    if let Some(declared) = declared_size
        && copied != declared
    {
        return Err(declared_size_short(name, declared, copied));
    }
    Ok(copied)
}
