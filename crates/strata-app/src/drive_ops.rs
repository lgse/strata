// SPDX-License-Identifier: MIT

//! Storage metadata, removable-only formatting, and filesystem label validation.
//! Display labels belong to Strata preferences, not the filesystem.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use gio::prelude::*;
use strata_components::dialog::Measure;
use strata_core::{i18n::tr, util::ui_thread};
use strata_desktop::services::package_manager::PackageManager;
use strata_fs::{
    adapters::{MountTable, filesystem_usage, mount_watch},
    services::io_error_detail,
};

use crate::{
    App,
    error_dialog::{self, Error},
    missing_tools::MissingTool,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FilesystemType {
    Fat32,
    Ntfs,
    Exfat,
}

impl FilesystemType {
    pub(crate) const ALL: [Self; 3] = [Self::Fat32, Self::Ntfs, Self::Exfat];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Fat32 => "FAT32",
            Self::Ntfs => "NTFS",
            Self::Exfat => "exFAT",
        }
    }

    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::Fat32 => "fat32",
            Self::Ntfs => "ntfs",
            Self::Exfat => "exfat",
        }
    }

    pub(crate) fn max_label_len(self) -> usize {
        match self {
            Self::Fat32 => 11,
            Self::Ntfs => 32,
            Self::Exfat => 11,
        }
    }

    /// The unit `max_label_len` counts, as libblockdev checks it before UDisks wipes.
    pub(crate) fn label_measure(self) -> Measure {
        match self {
            Self::Fat32 => Measure::Bytes,
            Self::Ntfs | Self::Exfat => Measure::Utf16,
        }
    }

    pub(crate) fn label_fits(self, label: &str) -> bool {
        self.label_measure().of(label) <= self.max_label_len()
    }

    pub(crate) fn label_character_error(self, label: &str) -> Option<String> {
        let forbidden = match self {
            Self::Fat32 => "*?.,;:/\\|+=<>[]\"",
            Self::Exfat => "*?:/\\|<>\"",
            Self::Ntfs => "",
        };
        label.chars().find_map(|character| {
            if character.is_ascii_control() {
                Some(tr("Labels cannot contain control characters."))
            } else if forbidden.contains(character) {
                Some(
                    rust_i18n::t!(
                        "%{filesystem} labels cannot contain “%{character}”.",
                        filesystem = self.label(),
                        character = character
                    )
                    .into_owned(),
                )
            } else {
                None
            }
        })
    }

    /// Combined validation error for the Format Drive label input.
    pub(crate) fn label_error(self, label: &str) -> Option<String> {
        if !self.label_fits(label) {
            Some(tr("Filesystem label is too long."))
        } else {
            self.label_character_error(label)
        }
    }

    /// Candidate executables, in preference order.
    fn mkfs_candidates(self) -> &'static [&'static str] {
        match self {
            Self::Fat32 => &["mkfs.fat"],
            Self::Ntfs => &["mkfs.ntfs", "mkntfs"],
            Self::Exfat => &["mkfs.exfat"],
        }
    }

    fn format_options(self, label: &str, quick: bool) -> glib::Variant {
        let options = glib::VariantDict::new(None);
        options.insert("update-partition-type", true);
        if !label.is_empty() {
            options.insert("label", label);
        }
        if !quick {
            options.insert("erase", "zero");
        }
        if self == Self::Fat32 {
            options.insert("mkfs-args", vec!["-F", "32"]);
        }
        options.end()
    }

    fn udisks_type(self) -> &'static str {
        match self {
            Self::Fat32 => "vfat",
            Self::Ntfs => "ntfs",
            Self::Exfat => "exfat",
        }
    }

    fn resolve_mkfs(self) -> Option<PathBuf> {
        self.mkfs_candidates().iter().find_map(|cmd| tool_path(cmd))
    }

    pub(crate) fn format_tool_name(self) -> &'static str {
        match self {
            Self::Fat32 => "mkfs.fat",
            Self::Ntfs => "mkfs.ntfs or mkntfs",
            Self::Exfat => "mkfs.exfat",
        }
    }

    pub(crate) fn available(self) -> bool {
        self.resolve_mkfs().is_some()
    }

    pub(crate) fn required_tool(self) -> MissingTool<'static> {
        use PackageManager::{Apt, Dnf, Pacman, Zypper};
        let packages: &[(PackageManager, &str)] = match self {
            Self::Fat32 => &[
                (Pacman, "dosfstools"),
                (Apt, "dosfstools"),
                (Dnf, "dosfstools"),
                (Zypper, "dosfstools"),
            ],
            Self::Ntfs => &[
                (Pacman, "ntfsprogs"),
                (Apt, "ntfs-3g"),
                (Dnf, "ntfsprogs"),
                (Zypper, "ntfs-3g"),
            ],
            Self::Exfat => &[
                (Pacman, "exfatprogs"),
                (Apt, "exfatprogs"),
                (Dnf, "exfatprogs"),
                (Zypper, "exfatprogs"),
            ],
        };
        MissingTool {
            name: self.format_tool_name(),
            packages,
        }
    }
}

/// Eligible targets are removable drives only. Network shares, internal
/// fixed disks, and volumes without a drive association are excluded.
pub(crate) fn is_eligible(volume: Option<&gio::Volume>) -> bool {
    if let Some(volume) = volume
        && let Some(drive) = volume.drive()
    {
        return drive.is_removable() || drive.is_media_removable();
    }
    false
}

#[derive(Debug)]
pub(crate) enum DriveOpError {
    CommandFailed(String),
    DeviceNotFound,
    Cancelled,
    InvalidLabel(String),
    Io(std::io::Error),
}

impl std::fmt::Display for DriveOpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CommandFailed(msg) => write!(f, "{msg}"),
            Self::DeviceNotFound => f.write_str("Could not identify the drive's block device"),
            Self::Cancelled => f.write_str("Operation cancelled"),
            Self::InvalidLabel(msg) => write!(f, "Invalid label: {msg}"),
            Self::Io(error) => write!(f, "I/O error: {error}"),
        }
    }
}

impl DriveOpError {
    pub(crate) fn user_message(&self) -> String {
        match self {
            Self::CommandFailed(message) => message.clone(),
            Self::DeviceNotFound => tr("Could not identify the drive's block device"),
            Self::Cancelled => tr("Operation cancelled"),
            Self::InvalidLabel(reason) => {
                rust_i18n::t!("Invalid label: %{reason}", reason = reason).into_owned()
            }
            Self::Io(error) => {
                rust_i18n::t!("I/O error: %{error}", error = io_error_detail(error)).into_owned()
            }
        }
    }
}

impl std::error::Error for DriveOpError {}

impl From<std::io::Error> for DriveOpError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<glib::Error> for DriveOpError {
    fn from(error: glib::Error) -> Self {
        if gio::DBusError::remote_error(&error)
            .is_some_and(|name| name == "org.freedesktop.UDisks2.Error.NotAuthorizedDismissed")
            || error.matches(gio::IOErrorEnum::Cancelled)
            || error.matches(gio::IOErrorEnum::FailedHandled)
        {
            Self::Cancelled
        } else {
            Self::CommandFailed(error.message().to_string())
        }
    }
}

/// Locate an executable through `PATH` plus the usual sbin directories.
pub(crate) fn tool_path(cmd: &str) -> Option<PathBuf> {
    ui_thread::assert_off();
    if cmd.contains('/') {
        let path = PathBuf::from(cmd);
        return is_executable(&path).then_some(path);
    }
    if let Some(dirs) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&dirs) {
            let candidate = dir.join(cmd);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    for dir in ["/sbin", "/usr/sbin", "/usr/local/sbin"] {
        let candidate = Path::new(dir).join(cmd);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && path
            .metadata()
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

pub(crate) fn block_device_for_volume(volume: &gio::Volume) -> Option<PathBuf> {
    volume
        .identifier(gio::VOLUME_IDENTIFIER_KIND_UNIX_DEVICE.as_str())
        .map(|device| PathBuf::from(device.as_str()))
}

pub(crate) fn usage_for_path(path: &Path) -> Option<(u64, u64)> {
    filesystem_usage(path)
}

pub(crate) fn block_device_from_mount_table(table: &MountTable, path: &Path) -> Option<PathBuf> {
    table
        .source_for(path)
        .filter(|source| source.starts_with("/dev"))
        .map(Path::to_owned)
}

pub(crate) fn block_device_for_path(path: &Path) -> Option<PathBuf> {
    block_device_from_mount_table(&mount_watch::latest(), path)
}

pub(crate) fn mounted_path_from_table(table: &MountTable, device: &Path) -> Option<PathBuf> {
    let device = device
        .canonicalize()
        .unwrap_or_else(|_| device.to_path_buf());
    table.sources().find_map(|(point, source)| {
        if !source.starts_with("/dev") {
            return None;
        }
        let source = source.canonicalize().unwrap_or_else(|_| source.to_owned());
        (source == device).then(|| point.to_owned())
    })
}

pub(crate) fn mounted_path_for_device(device: &Path) -> Option<PathBuf> {
    mounted_path_from_table(&mount_watch::latest(), device)
}

/// Human-readable filesystem name for a block device via `lsblk`.
pub(crate) fn filesystem_label_for_device(device: &Path) -> Option<String> {
    let raw = tool_path("lsblk").and_then(|exe| {
        Command::new(exe)
            .args(["-n", "-o", "FSTYPE", &device.to_string_lossy()])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
    })?;
    parse_lsblk_fstype(&raw)
}

pub(crate) fn parse_lsblk_fstype(stdout: &str) -> Option<String> {
    filesystem_display_name(stdout.trim())
}

pub(crate) fn fstab_type_for_device(device: &Path) -> Option<String> {
    ui_thread::assert_off();
    let (points, _) = gio_unix::MountPoint::mount_points();
    points
        .into_iter()
        .find(|point| point.device_path() == device)
        .map(|point| point.fs_type().to_string())
}

/// `auto` and `none` name no filesystem.
pub(crate) fn fstab_display_name(fstype: &str) -> Option<String> {
    match fstype.trim() {
        "auto" | "none" => None,
        declared => filesystem_display_name(declared),
    }
}

pub(crate) fn filesystem_display_name(fstype: &str) -> Option<String> {
    match fstype {
        "vfat" | "fat" | "msdos" => Some("FAT32".to_owned()),
        "ntfs" => Some("NTFS".to_owned()),
        "exfat" => Some("exFAT".to_owned()),
        "ext4" => Some("ext4".to_owned()),
        "btrfs" => Some("btrfs".to_owned()),
        "" => None,
        other => Some(other.to_owned()),
    }
}

/// Total size in bytes for a block device, via `lsblk`. Works whether or
/// not the volume is mounted.
pub(crate) fn device_size_bytes(device: &Path) -> Option<u64> {
    let exe = tool_path("lsblk")?;
    let output = Command::new(exe)
        .args(["-b", "-n", "-o", "SIZE", &device.to_string_lossy()])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_lsblk_size_bytes(&String::from_utf8_lossy(&output.stdout))
}

pub(crate) fn parse_lsblk_size_bytes(stdout: &str) -> Option<u64> {
    stdout.split_whitespace().next()?.parse::<u64>().ok()
}

/// Unmount the volume when mounted: the format tool needs exclusive
/// access to the block device.
async fn unmount_for_exclusive_access(
    volume: &gio::Volume,
    operation: &gio::MountOperation,
) -> Result<PathBuf, DriveOpError> {
    let device = block_device_for_volume(volume).ok_or(DriveOpError::DeviceNotFound)?;
    let Some(mount) = volume.get_mount() else {
        return Ok(device);
    };
    mount
        .unmount_with_operation_future(gio::MountUnmountFlags::NONE, Some(operation))
        .await
        .map_err(DriveOpError::from)?;
    Ok(device)
}

/// Format the volume's block device via UDisks2 `Block.Format`.
pub(crate) async fn format_volume(
    volume: gio::Volume,
    operation: gio::MountOperation,
    fs_type: FilesystemType,
    label: String,
    quick: bool,
) -> Result<(), DriveOpError> {
    if !is_eligible(Some(&volume)) {
        return Err(DriveOpError::DeviceNotFound);
    }
    if let Some(message) = fs_type.label_error(&label) {
        return Err(DriveOpError::InvalidLabel(message));
    }
    let device = unmount_for_exclusive_access(&volume, &operation).await?;
    gio::spawn_blocking(move || {
        let connection = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE)?;
        format_device(
            &device,
            fs_type,
            &label,
            quick,
            |path, interface, method, parameters| {
                connection
                    .call_sync(
                        Some("org.freedesktop.UDisks2"),
                        path,
                        interface,
                        method,
                        Some(parameters),
                        None,
                        gio::DBusCallFlags::NONE,
                        i32::MAX,
                        gio::Cancellable::NONE,
                    )
                    .map_err(DriveOpError::from)
            },
        )
    })
    .await
    .map_err(|_| DriveOpError::CommandFailed(tr("Formatting task did not complete")))?
}

pub(crate) fn format_device(
    device: &Path,
    fs_type: FilesystemType,
    label: &str,
    quick: bool,
    mut call: impl FnMut(&str, &str, &str, &glib::Variant) -> Result<glib::Variant, DriveOpError>,
) -> Result<(), DriveOpError> {
    let device = device.to_str().ok_or(DriveOpError::DeviceNotFound)?;
    let spec = glib::VariantDict::new(None);
    spec.insert("path", device);
    let options = glib::VariantDict::new(None).end();
    let resolved = call(
        "/org/freedesktop/UDisks2/Manager",
        "org.freedesktop.UDisks2.Manager",
        "ResolveDevice",
        &glib::Variant::tuple_from_iter([spec.end(), options]),
    )?;
    let (paths,) = resolved
        .get::<(Vec<glib::variant::ObjectPath>,)>()
        .ok_or(DriveOpError::DeviceNotFound)?;
    let [path] = paths.as_slice() else {
        return Err(DriveOpError::DeviceNotFound);
    };
    // UDisks updates the partition type and reprobes the new filesystem together.
    call(
        path.as_str(),
        "org.freedesktop.UDisks2.Block",
        "Format",
        &glib::Variant::tuple_from_iter([
            fs_type.udisks_type().to_variant(),
            fs_type.format_options(label, quick),
        ]),
    )?;
    Ok(())
}

/// Report the outcome: stay quiet on cancellation and success, and show
/// everything else through the error dialog.
pub(crate) fn report_result(app: &mut App, display_name: &str, result: Result<(), DriveOpError>) {
    match result {
        Ok(()) | Err(DriveOpError::Cancelled) => {}
        Err(error) => error_dialog::show(
            app,
            Error::new(
                rust_i18n::t!(
                    "Unable to update %{display_name}",
                    display_name = display_name
                )
                .into_owned(),
                error.user_message(),
            ),
        ),
    }
}

#[cfg(test)]
mod tests;
