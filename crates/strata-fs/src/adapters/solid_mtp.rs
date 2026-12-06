// SPDX-License-Identifier: MIT

use std::{
    fs,
    path::{Component, Path, PathBuf},
};

const SOLID_UDEV_DEVICES_PREFIX: &str = "/org/kde/solid/udev/sys/devices/";
const MAX_PARENT_WALK: usize = 2;

enum BusDevRead {
    Found(u16, u16),
    Invalid,
    Absent,
}

struct RawUdi<'a>(&'a str);

struct RelativeUdi<'a>(&'a str);

impl<'a> RawUdi<'a> {
    fn parse(uri: &'a str) -> Option<Self> {
        let scheme = uri.get(..3)?;
        if !scheme.eq_ignore_ascii_case("mtp") {
            return None;
        }
        let rest = &uri[3..];
        rest.strip_prefix(":///udi=")
            .or_else(|| rest.strip_prefix("://udi="))
            .or_else(|| rest.strip_prefix(":udi="))
            .map(Self)
    }

    fn relative_path(self) -> Option<PathBuf> {
        if self.0.contains(['?', '#']) {
            return None;
        }
        let decoded_bytes = glib::Uri::unescape_bytes(self.0, None).ok()?;
        let decoded = std::str::from_utf8(&decoded_bytes).ok()?;
        if decoded.contains('\0') {
            return None;
        }
        let relative = decoded
            .trim_end_matches('/')
            .strip_prefix(SOLID_UDEV_DEVICES_PREFIX)?;
        RelativeUdi(relative)
            .is_clean()
            .then(|| PathBuf::from(relative))
    }
}

impl RelativeUdi<'_> {
    fn is_clean(&self) -> bool {
        if self.0.is_empty() {
            return false;
        }
        if self
            .0
            .split('/')
            .any(|segment| matches!(segment, "" | "." | ".."))
        {
            return false;
        }
        Path::new(self.0)
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    }
}

pub fn is_solid_mtp_uri(uri: &str) -> bool {
    RawUdi::parse(uri).is_some()
}

pub fn translate_solid_mtp_uri(uri: &str) -> Option<String> {
    translate_solid_mtp_uri_in(uri, Path::new("/sys"))
}

pub(crate) fn translate_solid_mtp_uri_in(uri: &str, sysfs_root: &Path) -> Option<String> {
    let relative = RawUdi::parse(uri)?.relative_path()?;
    let devices_root = fs::canonicalize(sysfs_root.join("devices")).ok()?;
    let candidate = fs::canonicalize(devices_root.join(relative)).ok()?;
    if !candidate.starts_with(&devices_root) || candidate == devices_root {
        return None;
    }
    let (bus, dev) = read_usb_bus_dev(&candidate, &devices_root)?;
    Some(format!("mtp://[usb:{bus:03},{dev:03}]/"))
}

fn read_usb_bus_dev(candidate: &Path, devices_root: &Path) -> Option<(u16, u16)> {
    let mut current = candidate;
    for depth in 0..=MAX_PARENT_WALK {
        if current == devices_root || !current.starts_with(devices_root) {
            return None;
        }
        match read_bus_dev_at(current) {
            BusDevRead::Found(bus, dev) => return Some((bus, dev)),
            BusDevRead::Invalid => return None,
            BusDevRead::Absent => {}
        }
        if depth == MAX_PARENT_WALK {
            return None;
        }
        current = current.parent()?;
    }
    None
}

fn read_bus_dev_at(dir: &Path) -> BusDevRead {
    let bus_path = dir.join("busnum");
    let dev_path = dir.join("devnum");
    if !bus_path.exists() && !dev_path.exists() {
        return BusDevRead::Absent;
    }
    match (read_positive_u16(&bus_path), read_positive_u16(&dev_path)) {
        (Some(bus), Some(dev)) => BusDevRead::Found(bus, dev),
        _ => BusDevRead::Invalid,
    }
}

fn read_positive_u16(path: &Path) -> Option<u16> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value = trimmed.parse::<u16>().ok()?;
    (value > 0).then_some(value)
}

#[cfg(test)]
mod tests;
