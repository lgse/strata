// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use std::{
    ffi::{OsStr, OsString},
    future::Future,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Component, Path, PathBuf},
};

use gio::prelude::*;

use crate::{
    adapters::{
        gio_file_for_location,
        volume::{MountTable, REMOTE_QUERY_TIMEOUT, restore_volume_relation},
    },
    model::Location,
    services::VolumeRelation,
};

const MAX_RESTORE_PATH_BYTES: usize = 4096;

#[derive(Clone, Debug, Eq, PartialEq)]
enum RestoreTargetErrorKind {
    /// English catalog key describing why the restore was refused.
    Reason(&'static str),
    /// System error text, shown verbatim.
    System(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RestoreTargetError {
    kind: RestoreTargetErrorKind,
}

impl RestoreTargetError {
    fn new(reason: &'static str) -> Self {
        Self {
            kind: RestoreTargetErrorKind::Reason(reason),
        }
    }

    fn system(message: String) -> Self {
        Self {
            kind: RestoreTargetErrorKind::System(message),
        }
    }

    pub(crate) fn message(&self) -> &str {
        match &self.kind {
            RestoreTargetErrorKind::Reason(reason) => reason,
            RestoreTargetErrorKind::System(message) => message,
        }
    }

    pub fn user_message(&self) -> String {
        match &self.kind {
            RestoreTargetErrorKind::Reason(reason) => crate::i18n::tr(reason),
            RestoreTargetErrorKind::System(message) => message.clone(),
        }
    }
}

impl std::fmt::Display for RestoreTargetError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RestorePlan {
    pub(crate) source_path: PathBuf,
    pub(crate) destination: PathBuf,
    pub(crate) allowed_root: PathBuf,
    pub(crate) trash_info: Option<PathBuf>,
}

#[derive(Clone)]
pub(crate) struct RestoreContext {
    pub(crate) home_trash_root: PathBuf,
    pub(crate) uid: u32,
    pub(crate) mounts: MountTable,
}

impl RestoreContext {
    pub(crate) async fn current() -> Self {
        Self {
            home_trash_root: glib::user_data_dir().join("Trash"),
            uid: rustix::process::getuid().as_raw(),
            mounts: super::volume::mount_watch::fresh().await,
        }
    }
}

pub(crate) fn decode_trashinfo_path(encoded: &str) -> Option<PathBuf> {
    decode_trashinfo_path_bytes(encoded.trim().as_bytes())
}

pub(crate) fn decode_trashinfo_path_bytes(encoded: &[u8]) -> Option<PathBuf> {
    let encoded = encoded.trim_ascii();
    if encoded.is_empty() {
        return None;
    }
    let encoded = encoded
        .strip_prefix(b"file://")
        .map(|rest| rest.strip_prefix(b"//").unwrap_or(rest))
        .unwrap_or(encoded);
    let decoded = percent_decode(encoded)?;
    if decoded.is_empty() || decoded.contains(&0) || decoded.len() > MAX_RESTORE_PATH_BYTES {
        return None;
    }
    Some(PathBuf::from(OsString::from_vec(decoded)))
}

pub(crate) fn plan_restore_from_known_paths(
    source_path: &Path,
    orig_path: &Path,
    trash_root: &Path,
    trash_info: Option<PathBuf>,
    context: &RestoreContext,
) -> Result<RestorePlan, RestoreTargetError> {
    let (destination, allowed_root) =
        resolve_restore_destination(orig_path, source_path, trash_root, context)?;
    if !destination.starts_with(&allowed_root) {
        return Err(escaped_restore_error());
    }
    if restore_volume_relation(
        &Location::local(source_path),
        &Location::local(&destination),
    ) != VolumeRelation::Same
    {
        return Err(escaped_restore_error());
    }
    if context.mounts.mount_point_for(&destination) != Some(allowed_root.as_path()) {
        return Err(RestoreTargetError::new(
            "The original location crosses a bind mount or subvolume boundary and cannot be restored",
        ));
    }
    let trash_tree = trash_tree_root(trash_root);
    if path_is_within(&destination, &trash_tree) {
        return Err(RestoreTargetError::new(
            "The original location must not be inside the trash directory",
        ));
    }
    let trash_tree = trash_tree
        .canonicalize()
        .unwrap_or_else(|_| trash_tree.clone());
    if path_is_within(&destination, &trash_tree) {
        return Err(RestoreTargetError::new(
            "The original location must not be inside the trash directory",
        ));
    }
    if !destination.parent().map(Path::is_dir).unwrap_or(false) {
        return Err(RestoreTargetError::new(
            "The original location's parent folder no longer exists",
        ));
    }
    Ok(RestorePlan {
        source_path: source_path.to_path_buf(),
        destination,
        allowed_root,
        trash_info,
    })
}

pub(crate) async fn plan_restore_for_location(
    source: &Location,
    original_target: Option<&Location>,
    trash_info: Option<&Path>,
    physical_path: Option<&Path>,
    context: &RestoreContext,
) -> Result<RestorePlan, RestoreTargetError> {
    // GVfs volume-trash basenames do not identify the physical entry; target-uri does.
    let known_files = physical_path
        .and_then(trash_item_from_files_path)
        .or_else(|| source.native_path().and_then(trash_item_from_files_path));
    let gio_item = if known_files.is_none() && trash_info.is_none() {
        Some(with_lookup_timeout(query_gio_trash_item(source)).await?)
    } else {
        None
    };
    let source = source.clone();
    let original_target = original_target.cloned();
    let trash_info = trash_info.map(Path::to_path_buf);
    let gio_orig = gio_item.as_ref().map(|item| item.orig_path.clone());
    let gio_deletion_date = gio_item
        .as_ref()
        .and_then(|item| item.deletion_date.clone());
    let gio_target = gio_item.and_then(|item| item.target_path);
    let known_files = known_files.map(|item| item.source_path);
    let context = context.clone();
    with_lookup_timeout(async move {
        gio::spawn_blocking(move || {
            let orig_path = if let Some(path) = original_target
                .as_ref()
                .and_then(Location::native_path)
                .map(Path::to_path_buf)
            {
                path
            } else if let Some(path) = gio_orig {
                path
            } else {
                orig_path_from_known(&source, trash_info.as_deref(), known_files.as_deref())?
            };
            let discovered = known_files
                .as_deref()
                .and_then(trash_item_from_files_path)
                .or_else(|| gio_target.as_deref().and_then(trash_item_from_files_path))
                .map_or_else(
                    || {
                        discover_trash_item(
                            &source,
                            TrashDiscoveryHint {
                                known_info: trash_info.as_deref(),
                                orig_path: Some(&orig_path),
                                deletion_date: gio_deletion_date.as_deref(),
                            },
                            &context,
                        )
                    },
                    Ok,
                )?;
            plan_restore_from_known_paths(
                &discovered.source_path,
                &orig_path,
                &discovered.trash_root,
                discovered.trash_info,
                &context,
            )
        })
        .await
        .map_err(|_| RestoreTargetError::new("Restore lookup failed"))?
    })
    .await
}

/// Bounds concurrent lookups; cancellation drops their active futures.
pub async fn restore_destinations_for_locations(
    items: Vec<(Location, Option<PathBuf>)>,
) -> Vec<Result<PathBuf, RestoreTargetError>> {
    let context = RestoreContext::current().await;
    resolve_batch(items, |(location, physical_path)| {
        let context = &context;
        async move {
            plan_restore_for_location(&location, None, None, physical_path.as_deref(), context)
                .await
                .map(|plan| plan.destination)
        }
    })
    .await
}

const MAX_RESTORE_LOOKUPS: usize = 8;

async fn resolve_batch<T, R, F: Future<Output = R>>(
    items: Vec<T>,
    resolve: impl Fn(T) -> F,
) -> Vec<R> {
    let mut results = (0..items.len()).map(|_| None).collect::<Vec<_>>();
    let mut queued = items.into_iter().enumerate();
    let mut active = Vec::new();
    std::future::poll_fn(|cx| {
        loop {
            while active.len() < MAX_RESTORE_LOOKUPS {
                let Some((index, item)) = queued.next() else {
                    break;
                };
                active.push((index, Box::pin(resolve(item))));
            }
            if active.is_empty() {
                return std::task::Poll::Ready(());
            }
            let mut completed = false;
            let mut slot = 0;
            while slot < active.len() {
                match active[slot].1.as_mut().poll(cx) {
                    std::task::Poll::Ready(result) => {
                        let (index, _) = active.swap_remove(slot);
                        results[index] = Some(result);
                        completed = true;
                    }
                    std::task::Poll::Pending => slot += 1,
                }
            }
            if !completed {
                return std::task::Poll::Pending;
            }
        }
    })
    .await;
    results
        .into_iter()
        .map(|result| result.expect("every restore lookup completed"))
        .collect()
}

async fn with_lookup_timeout<T>(
    work: impl Future<Output = Result<T, RestoreTargetError>>,
) -> Result<T, RestoreTargetError> {
    futures_lite::future::or(work, async {
        glib::timeout_future(REMOTE_QUERY_TIMEOUT).await;
        Err(RestoreTargetError::new(
            "Timed out looking up the original location",
        ))
    })
    .await
}

fn resolve_restore_destination(
    orig_path: &Path,
    source_path: &Path,
    trash_root: &Path,
    context: &RestoreContext,
) -> Result<(PathBuf, PathBuf), RestoreTargetError> {
    if orig_path.as_os_str().is_empty()
        || orig_path.as_os_str().as_bytes().contains(&0)
        || orig_path.as_os_str().len() > MAX_RESTORE_PATH_BYTES
        || orig_path
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::Prefix(_)))
    {
        return Err(RestoreTargetError::new("The original location is invalid"));
    }
    let allowed_root = context
        .mounts
        .mount_point_for(source_path)
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            RestoreTargetError::new(
                "Unable to determine the trash volume because the mount table is unavailable",
            )
        })?;
    let absolute = if orig_path.is_absolute() {
        orig_path.to_path_buf()
    } else {
        topdir_for_trash_root(trash_root)
            .ok_or_else(|| RestoreTargetError::new("The original location is invalid"))?
            .join(orig_path)
    };
    let normalized = lexically_normalize(&absolute)
        .ok_or_else(|| RestoreTargetError::new("The original location is invalid"))?;
    let destination = canonical_restore_destination(&normalized)?;
    if destination.file_name().is_none() {
        return Err(RestoreTargetError::new("The original location is invalid"));
    }
    let allowed_root = allowed_root
        .canonicalize()
        .map_err(|_| escaped_restore_error())?;
    Ok((destination, allowed_root))
}

struct DiscoveredTrashItem {
    trash_root: PathBuf,
    source_path: PathBuf,
    trash_info: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default)]
struct TrashDiscoveryHint<'a> {
    known_info: Option<&'a Path>,
    orig_path: Option<&'a Path>,
    deletion_date: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Default)]
struct TrashItemLookup<'a> {
    expected_name: Option<&'a OsStr>,
    deletion_date: Option<&'a str>,
}

enum OrigMatch {
    Found(DiscoveredTrashItem),
    NotFound,
    Ambiguous,
}

fn discover_trash_item(
    source: &Location,
    hint: TrashDiscoveryHint<'_>,
    context: &RestoreContext,
) -> Result<DiscoveredTrashItem, RestoreTargetError> {
    if let Some(info) = hint.known_info
        && let Some(trash_root) = trash_root_from_info_path(info)
    {
        let source_path = source
            .native_path()
            .map(Path::to_path_buf)
            .or_else(|| files_path_for_info_path(info))
            .ok_or_else(|| RestoreTargetError::new("The original location is unavailable"))?;
        return Ok(DiscoveredTrashItem {
            trash_root,
            source_path,
            trash_info: Some(info.to_path_buf()),
        });
    }
    if let Some(discovered) = source.native_path().and_then(trash_item_from_files_path) {
        return Ok(discovered);
    }

    let name = source.file_name().ok_or_else(|| {
        RestoreTargetError::new("Unable to determine where this item was deleted from")
    })?;
    let encoded_path = gvfs_encoded_trash_path(source)?;
    let deletion_date = normalize_deletion_date(hint.deletion_date);
    let roots = candidate_trash_roots(context, hint.orig_path);

    if let Some(orig_path) = hint.orig_path {
        let lookup = TrashItemLookup {
            expected_name: Some(name.as_os_str()),
            deletion_date,
        };
        match discover_by_orig_path(&roots, orig_path, lookup, encoded_path.as_deref()) {
            OrigMatch::Found(item) => return Ok(item),
            OrigMatch::Ambiguous => {
                return Err(RestoreTargetError::new(
                    "Unable to determine where this item was deleted from",
                ));
            }
            OrigMatch::NotFound => {}
        }
    }
    discover_by_name(&roots, &name, hint, encoded_path.as_deref())
}

fn discover_by_orig_path(
    roots: &[PathBuf],
    orig_path: &Path,
    lookup: TrashItemLookup<'_>,
    encoded_path: Option<&Path>,
) -> OrigMatch {
    let mut matches = roots
        .iter()
        .filter_map(|trash_root| find_trash_item_by_orig_path(trash_root, orig_path, lookup))
        .filter(|item| encoded_path.is_none_or(|encoded| same_trash_entry_path(item, encoded)))
        .collect::<Vec<_>>();
    match matches.len() {
        0 => OrigMatch::NotFound,
        1 => OrigMatch::Found(matches.remove(0)),
        _ => OrigMatch::Ambiguous,
    }
}

fn discover_by_name(
    roots: &[PathBuf],
    name: &OsStr,
    hint: TrashDiscoveryHint<'_>,
    encoded_path: Option<&Path>,
) -> Result<DiscoveredTrashItem, RestoreTargetError> {
    let deletion_date = normalize_deletion_date(hint.deletion_date);
    let mut named = Vec::new();
    for trash_root in roots {
        let source_path = trash_root.join("files").join(name);
        if std::fs::symlink_metadata(&source_path).is_err() {
            continue;
        }
        let item = DiscoveredTrashItem {
            trash_info: info_path_for_files_path(&source_path),
            trash_root: trash_root.clone(),
            source_path,
        };
        if encoded_path.is_some_and(|encoded| !same_trash_entry_path(&item, encoded)) {
            continue;
        }
        if !named_candidate_matches_metadata(&item, hint.orig_path, deletion_date) {
            continue;
        }
        named.push(item);
    }
    if named.len() == 1 {
        return Ok(named.remove(0));
    }
    Err(RestoreTargetError::new(
        "Unable to determine where this item was deleted from",
    ))
}

fn named_candidate_matches_metadata(
    item: &DiscoveredTrashItem,
    orig_path: Option<&Path>,
    deletion_date: Option<&str>,
) -> bool {
    if orig_path.is_none() && deletion_date.is_none() {
        return true;
    }
    let Some(info_path) = item.trash_info.as_deref() else {
        return false;
    };
    if let Some(meta) = read_trashinfo(info_path) {
        let orig_ok = orig_path.is_none_or(|wanted| {
            lexically_normalize(wanted).is_some_and(|wanted| {
                absolute_original(&item.trash_root, meta.orig_path.clone()).as_deref()
                    == Some(wanted.as_path())
            })
        });
        let date_ok =
            deletion_date.is_none_or(|wanted| meta.deletion_date.as_deref() == Some(wanted));
        return orig_ok && date_ok;
    }
    matches!(
        std::fs::symlink_metadata(info_path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && deletion_date.is_none()
    )
}

fn gvfs_encoded_trash_path(source: &Location) -> Result<Option<PathBuf>, RestoreTargetError> {
    if source.uri_value().is_none() {
        return Ok(None);
    }
    let file = gio_file_for_location(source);
    if !file
        .parent()
        .is_some_and(|parent| parent.uri().as_str() == "trash:///")
    {
        return Ok(None);
    }
    let Some(basename) = file.basename().map(PathBuf::into_os_string) else {
        return Ok(None);
    };
    let bytes = basename.as_bytes();
    if !bytes.starts_with(b"\\") {
        return Ok(None);
    }
    decode_gvfs_volume_trash_path(&bytes[1..])
        .map(Some)
        .ok_or_else(|| {
            RestoreTargetError::new("Unable to determine where this item was deleted from")
        })
}

fn decode_gvfs_volume_trash_path(bytes: &[u8]) -> Option<PathBuf> {
    let mut path = PathBuf::from("/");
    let mut segment = Vec::new();
    let mut escaped = false;
    for &byte in bytes {
        if escaped {
            segment.push(byte);
            escaped = false;
        } else if byte == b'`' {
            escaped = true;
        } else if byte == b'\\' {
            push_gvfs_segment(&mut path, &segment)?;
            segment.clear();
        } else {
            segment.push(byte);
        }
    }
    if escaped {
        return None;
    }
    push_gvfs_segment(&mut path, &segment)?;
    lexically_normalize(&path)
}

fn push_gvfs_segment(path: &mut PathBuf, raw: &[u8]) -> Option<()> {
    let text = std::str::from_utf8(raw).ok()?;
    let unescaped = glib::Uri::unescape_bytes(text, Some("/")).ok()?;
    let bytes = unescaped.as_ref();
    if bytes.is_empty() || bytes.contains(&0) || bytes == b"." || bytes == b".." {
        return None;
    }
    path.push(OsStr::from_bytes(bytes));
    Some(())
}

fn same_trash_entry_path(candidate: &DiscoveredTrashItem, encoded_path: &Path) -> bool {
    if candidate.source_path == encoded_path {
        return true;
    }
    let Some(encoded_root) = trash_root_from_files_path(encoded_path) else {
        return false;
    };
    encoded_path.file_name() == candidate.source_path.file_name()
        && matches!(
            (candidate.trash_root.canonicalize(), encoded_root.canonicalize()),
            (Ok(left), Ok(right)) if left == right
        )
}

fn orig_path_from_known(
    location: &Location,
    known_info: Option<&Path>,
    physical_path: Option<&Path>,
) -> Result<PathBuf, RestoreTargetError> {
    if let Some(info) = known_info
        && let Some(path) = orig_path_from_trashinfo(info)
    {
        return Ok(path);
    }
    for path in [location.native_path(), physical_path]
        .into_iter()
        .flatten()
    {
        if let Some(info) = info_path_for_files_path(path)
            && let Some(orig) = orig_path_from_trashinfo(&info)
        {
            return Ok(orig);
        }
    }
    Err(RestoreTargetError::new(
        "The original location is unavailable",
    ))
}

struct GioTrashItem {
    orig_path: PathBuf,
    target_path: Option<PathBuf>,
    deletion_date: Option<String>,
}

async fn query_gio_trash_item(location: &Location) -> Result<GioTrashItem, RestoreTargetError> {
    let file = gio_file_for_location(location);
    let info = file
        .query_info_future(
            "trash::orig-path,standard::target-uri,trash::deletion-date",
            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
            glib::Priority::DEFAULT,
        )
        .await
        .map_err(|error| RestoreTargetError::system(crate::services::gio_error_message(&error)))?;
    let Some(original) = info.attribute_byte_string("trash::orig-path") else {
        return Err(RestoreTargetError::new(
            "The original location is unavailable",
        ));
    };
    let orig_path = PathBuf::from(original.as_str());
    if orig_path.as_os_str().is_empty() {
        return Err(RestoreTargetError::new(
            "The original location is unavailable",
        ));
    }
    let target_path = info
        .attribute_string(gio::FILE_ATTRIBUTE_STANDARD_TARGET_URI)
        .and_then(|target| glib::filename_from_uri(&target).ok())
        .and_then(|(path, hostname)| {
            hostname
                .is_none_or(|host| host.eq_ignore_ascii_case("localhost"))
                .then_some(path)
        });
    let deletion_date = info
        .attribute_string("trash::deletion-date")
        .map(|date| date.trim().to_owned())
        .filter(|date| !date.is_empty());
    Ok(GioTrashItem {
        orig_path,
        target_path,
        deletion_date,
    })
}

fn trash_item_from_files_path(path: &Path) -> Option<DiscoveredTrashItem> {
    let trash_root = trash_root_from_files_path(path)?;
    Some(DiscoveredTrashItem {
        trash_info: info_path_for_files_path(path),
        trash_root,
        source_path: path.to_path_buf(),
    })
}

struct TrashInfoMetadata {
    orig_path: PathBuf,
    deletion_date: Option<String>,
}

fn read_trashinfo(info_path: &Path) -> Option<TrashInfoMetadata> {
    let contents = super::local_operations::trash::read_trashinfo_at(info_path)?;
    let orig_path = contents
        .lines()
        .find_map(|line| line.strip_prefix("Path="))
        .and_then(decode_trashinfo_path)?;
    let deletion_date = contents
        .lines()
        .find_map(|line| line.strip_prefix("DeletionDate="))
        .map(str::trim)
        .filter(|date| !date.is_empty())
        .map(str::to_owned);
    Some(TrashInfoMetadata {
        orig_path,
        deletion_date,
    })
}

fn orig_path_from_trashinfo(info_path: &Path) -> Option<PathBuf> {
    read_trashinfo(info_path).map(|meta| meta.orig_path)
}

fn normalize_deletion_date(date: Option<&str>) -> Option<&str> {
    date.map(str::trim).filter(|date| !date.is_empty())
}

fn valid_trash_entry_name(name: &OsStr) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes != b"."
        && bytes != b".."
        && !bytes.contains(&b'/')
        && !bytes.contains(&0)
}

fn trash_item_if_matching(
    trash_root: &Path,
    file_name: &OsStr,
    wanted: &Path,
    deletion_date: Option<&str>,
) -> Option<DiscoveredTrashItem> {
    if !valid_trash_entry_name(file_name) {
        return None;
    }
    let mut info_name = file_name.as_bytes().to_vec();
    info_name.extend_from_slice(b".trashinfo");
    let info_path = trash_root.join("info").join(OsStr::from_bytes(&info_name));
    let meta = read_trashinfo(&info_path)?;
    if absolute_original(trash_root, meta.orig_path).as_deref() != Some(wanted) {
        return None;
    }
    if deletion_date.is_some_and(|wanted_date| meta.deletion_date.as_deref() != Some(wanted_date)) {
        return None;
    }
    let source_path = trash_root.join("files").join(file_name);
    std::fs::symlink_metadata(&source_path).ok()?;
    Some(DiscoveredTrashItem {
        trash_root: trash_root.to_path_buf(),
        source_path,
        trash_info: Some(info_path),
    })
}

fn find_trash_item_by_orig_path(
    trash_root: &Path,
    orig_path: &Path,
    lookup: TrashItemLookup<'_>,
) -> Option<DiscoveredTrashItem> {
    let wanted = lexically_normalize(orig_path)?;
    let deletion_date = normalize_deletion_date(lookup.deletion_date);
    if let Some(expected_name) = lookup.expected_name {
        return trash_item_if_matching(trash_root, expected_name, &wanted, deletion_date);
    }
    let infos = std::fs::read_dir(trash_root.join("info")).ok()?;
    let mut matched = None;
    for info in infos.flatten() {
        let info_path = info.path();
        let Some(name) = info_path.file_name() else {
            continue;
        };
        let Some(file_name) = name.as_bytes().strip_suffix(b".trashinfo") else {
            continue;
        };
        let Some(item) = trash_item_if_matching(
            trash_root,
            OsStr::from_bytes(file_name),
            &wanted,
            deletion_date,
        ) else {
            continue;
        };
        if matched.is_some() {
            return None;
        }
        matched = Some(item);
    }
    matched
}

pub(crate) fn absolute_original(trash_root: &Path, recorded: PathBuf) -> Option<PathBuf> {
    let path = if recorded.is_absolute() {
        recorded
    } else {
        topdir_for_trash_root(trash_root)?.join(recorded)
    };
    lexically_normalize(&path)
}

pub(crate) fn candidate_trash_roots(
    context: &RestoreContext,
    orig_path: Option<&Path>,
) -> Vec<PathBuf> {
    let mut roots = vec![context.home_trash_root.clone()];
    let mounts: Vec<&Path> = if let Some(orig) = orig_path.filter(|path| path.is_absolute()) {
        context.mounts.mount_point_for(orig).into_iter().collect()
    } else {
        context.mounts.trash_scan_mounts().collect()
    };
    for mount in mounts {
        let per_user = mount.join(format!(".Trash-{}", context.uid));
        roots.extend(
            valid_shared_trash_dir(mount, context.uid)
                .into_iter()
                .chain([per_user])
                .filter(|root| owned_folder(root, context.uid)),
        );
    }
    roots.sort();
    roots.dedup();
    roots
}

fn owned_folder(path: &Path, uid: u32) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && meta.uid() == uid)
}

fn valid_shared_trash_dir(mount: &Path, uid: u32) -> Option<PathBuf> {
    let trash = mount.join(".Trash");
    let meta = std::fs::symlink_metadata(&trash).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    if meta.mode() & 0o1000 == 0 {
        return None;
    }
    Some(trash.join(uid.to_string()))
}

fn shared_trash_dir(trash_root: &Path) -> Option<&Path> {
    trash_root
        .parent()
        .filter(|parent| parent.file_name() == Some(OsStr::new(".Trash")))
}

fn trash_tree_root(trash_root: &Path) -> PathBuf {
    shared_trash_dir(trash_root)
        .unwrap_or(trash_root)
        .to_path_buf()
}

pub(crate) fn trash_root_from_files_path(path: &Path) -> Option<PathBuf> {
    let files = path.parent()?;
    if files.file_name()? != "files" {
        return None;
    }
    files.parent().map(Path::to_path_buf)
}

/// The Trash spec anchors relative `Path=` above `.Trash` in the shared layout.
fn topdir_for_trash_root(trash_root: &Path) -> Option<&Path> {
    match shared_trash_dir(trash_root) {
        Some(shared) => shared.parent(),
        None => trash_root.parent(),
    }
}

fn trash_root_from_info_path(path: &Path) -> Option<PathBuf> {
    let info = path.parent()?;
    if info.file_name()? != "info" {
        return None;
    }
    info.parent().map(Path::to_path_buf)
}

fn info_path_for_files_path(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?;
    let trash_root = trash_root_from_files_path(path)?;
    let mut info_name = name.as_bytes().to_vec();
    info_name.extend_from_slice(b".trashinfo");
    Some(trash_root.join("info").join(OsStr::from_bytes(&info_name)))
}

fn files_path_for_info_path(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?;
    let file_name = name.as_bytes().strip_suffix(b".trashinfo")?;
    let trash_root = trash_root_from_info_path(path)?;
    Some(trash_root.join("files").join(OsStr::from_bytes(file_name)))
}

fn percent_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        match input[index] {
            b'%' => {
                let hex = input.get(index + 1..index + 3)?;
                let value = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                decoded.push(value);
                index += 3;
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    Some(decoded)
}

fn lexically_normalize(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir => normalized.push(Component::RootDir),
            Component::CurDir => {}
            Component::ParentDir | Component::Prefix(_) => return None,
            Component::Normal(part) => {
                if part.as_bytes().is_empty() || part.as_bytes().contains(&0) {
                    return None;
                }
                normalized.push(part);
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return None;
    }
    Some(normalized)
}

fn canonical_restore_destination(path: &Path) -> Result<PathBuf, RestoreTargetError> {
    let file_name = path
        .file_name()
        .ok_or_else(|| RestoreTargetError::new("The original location is invalid"))?;
    let parent = path
        .parent()
        .ok_or_else(|| RestoreTargetError::new("The original location is invalid"))?;
    if std::fs::symlink_metadata(parent).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(symlinked_parent_error());
    }
    let mut existing = parent.to_path_buf();
    let mut missing = Vec::new();
    while !existing.as_os_str().is_empty() && !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        missing.push(name.to_os_string());
        match existing.parent() {
            Some(parent) => existing = parent.to_path_buf(),
            None => break,
        }
    }
    let mut canonical = if existing.exists() {
        existing
            .canonicalize()
            .map_err(|_| escaped_restore_error())?
    } else {
        existing
    };
    for name in missing.into_iter().rev() {
        if name.as_bytes() == b".." || name.as_bytes() == b"." || name.as_bytes().contains(&0) {
            return Err(RestoreTargetError::new("The original location is invalid"));
        }
        canonical.push(name);
    }
    canonical.push(file_name);
    Ok(canonical)
}

fn path_is_within(path: &Path, root: &Path) -> bool {
    path == root || path.starts_with(root)
}

fn escaped_restore_error() -> RestoreTargetError {
    RestoreTargetError::new(
        "The original location is outside the trash volume and cannot be restored.",
    )
}

fn symlinked_parent_error() -> RestoreTargetError {
    RestoreTargetError::new("The original location's parent is a symlink and cannot be restored.")
}
