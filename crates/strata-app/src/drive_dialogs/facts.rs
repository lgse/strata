// SPDX-License-Identifier: MIT

//! Storage target descriptors and off-UI-thread drive fact gathering.

use std::{path::PathBuf, rc::Rc};

use gio::prelude::*;
use rune::Tx;
use strata_desktop::services::package_manager::PackageManager;

use crate::{
    App,
    drive_ops::{self, FilesystemType},
};

/// A storage volume or mount targeted by Drive Properties, Set label…, or Format….
#[derive(Clone)]
pub(crate) struct DriveTarget {
    pub(crate) name: String,
    pub(crate) label_id: Option<String>,
    pub(crate) block_device: Option<PathBuf>,
    pub(crate) mount_root: Option<gio::File>,
    pub(crate) eligible_format: bool,
    pub(crate) volume: Option<gio::Volume>,
}

impl DriveTarget {
    pub(crate) fn from_volume(volume: &gio::Volume, label_id: Option<String>) -> Self {
        let mount_root = volume.get_mount().map(|mount| mount.root());
        let block_device = drive_ops::block_device_for_volume(volume).or_else(|| {
            mount_root
                .as_ref()
                .and_then(|root| root.path())
                .as_deref()
                .and_then(drive_ops::block_device_for_path)
        });
        Self {
            name: volume.name().to_string(),
            label_id,
            block_device,
            mount_root,
            eligible_format: drive_ops::is_eligible(Some(volume)),
            volume: Some(volume.clone()),
        }
    }

    pub(crate) fn from_mount(mount: &gio::Mount, label_id: Option<String>) -> Self {
        let volume = mount.volume();
        let mount_root = Some(mount.root());
        let block_device = volume
            .as_ref()
            .and_then(drive_ops::block_device_for_volume)
            .or_else(|| {
                mount_root
                    .as_ref()
                    .and_then(|root| root.path())
                    .as_deref()
                    .and_then(drive_ops::block_device_for_path)
            });
        Self {
            name: mount.name().to_string(),
            label_id,
            block_device,
            mount_root,
            eligible_format: drive_ops::is_eligible(volume.as_ref()),
            volume,
        }
    }

    pub(crate) fn facts_request(&self) -> DriveFactsRequest {
        DriveFactsRequest {
            device: self.block_device.clone(),
            mount_root: self.mount_root.clone(),
        }
    }
}

pub(crate) type ReleaseHandler = Rc<dyn Fn(&mut App, &mut Tx)>;

/// The release action a device row offers, so Drive Properties names and runs it identically.
#[derive(Clone)]
pub(crate) struct PropertiesRelease {
    pub(crate) label: &'static str,
    pub(crate) run: ReleaseHandler,
}

pub(crate) struct DriveFactsRequest {
    pub(crate) device: Option<PathBuf>,
    pub(crate) mount_root: Option<gio::File>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DriveFacts {
    pub(crate) filesystem: Option<String>,
    pub(crate) mounted: bool,
    pub(crate) mount_point: Option<PathBuf>,
    pub(crate) total_bytes: Option<u64>,
    pub(crate) usage: Option<(u64, u64)>,
}

pub(crate) enum FormatFacts {
    Ready(DriveFacts),
    MissingTools {
        tools: Vec<FilesystemType>,
        manager: Option<PackageManager>,
    },
}

pub(crate) fn gather_drive_facts(request: DriveFactsRequest) -> DriveFacts {
    gather_drive_facts_with(request, drive_ops::fstab_type_for_device)
}

/// `fstab` reads the filesystem type an unmounted volume declares when the
/// device itself cannot be probed, as for a network or FUSE fstab entry.
pub(crate) fn gather_drive_facts_with(
    request: DriveFactsRequest,
    fstab: fn(&std::path::Path) -> Option<String>,
) -> DriveFacts {
    let device = request.device.as_deref();
    let mount_root = request.mount_root.or_else(|| {
        device
            .and_then(drive_ops::mounted_path_for_device)
            .map(gio::File::for_path)
    });
    let filesystem = device
        .and_then(drive_ops::filesystem_label_for_device)
        .or_else(|| {
            mount_root
                .as_ref()
                .and_then(|root| {
                    root.query_filesystem_info("filesystem::type", gio::Cancellable::NONE)
                        .ok()
                })
                .and_then(|info| {
                    info.attribute_string("filesystem::type")
                        .map(|name| name.to_string())
                })
        })
        .or_else(|| {
            device
                .and_then(fstab)
                .and_then(|fstype| drive_ops::fstab_display_name(&fstype))
        });
    let mount_point = mount_root.as_ref().and_then(|root| root.path());
    DriveFacts {
        filesystem,
        mounted: mount_root.is_some(),
        usage: mount_point.as_deref().and_then(drive_ops::usage_for_path),
        mount_point,
        total_bytes: device.and_then(drive_ops::device_size_bytes),
    }
}

pub(crate) fn gather_format_facts(request: DriveFactsRequest) -> FormatFacts {
    let tools: Vec<_> = FilesystemType::ALL
        .into_iter()
        .filter(|fs| !fs.available())
        .collect();
    if tools.is_empty() {
        FormatFacts::Ready(gather_drive_facts(request))
    } else {
        FormatFacts::MissingTools {
            tools,
            manager: PackageManager::detect(),
        }
    }
}
