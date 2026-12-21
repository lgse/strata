// SPDX-License-Identifier: MIT

use rune::Color;
use strata_kit::icons::IconName;

use super::intent::Section;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ItemId {
    /// A built-in place: `home`, `trash`, `downloads`, …
    Place(String),
    /// A pinned folder.
    Pin(String),
    /// A volume, mount or network share under DEVICES.
    Device(String),
    /// A row of a host-contributed [`CustomSection`].
    Custom { section: String, id: String },
}

impl ItemId {
    /// The id inside.
    pub fn id(&self) -> &str {
        match self {
            ItemId::Place(id)
            | ItemId::Pin(id)
            | ItemId::Device(id)
            | ItemId::Custom { id, .. } => id,
        }
    }

    /// The row's key under the sidebar's `key`.
    pub fn key(&self, key: &str) -> String {
        match self {
            ItemId::Place(id) => format!("{key}-place-{id}"),
            ItemId::Pin(id) => format!("{key}-pin-{id}"),
            ItemId::Device(id) => format!("{key}-device-{id}"),
            ItemId::Custom { section, id } => format!("{key}-custom-{section}/{id}"),
        }
    }
}

/// A row's icon: a semantic one, a standalone named catalog icon, or a folder's custom badge.
#[derive(Clone, Debug, PartialEq)]
pub enum RowIcon {
    /// A semantic icon from [`IconName`].
    Name(IconName),
    /// A standalone named icon from the Lucide/catalog icon sets (not wrapped in a folder badge).
    Named(String),
    Catalog(String),
    /// An emoji sequence drawn inside a filled folder.
    Emoji(String),
}

/// What a built-in place is, where it matters to the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    /// A folder: Home, Desktop, Documents, …
    Folder,
    Trash {
        /// Trash holds items: it draws [`IconName::TrashFull`].
        full: bool,
    },
    /// Network, Recent and the like: places that aren't folders.
    Other,
}

/// A built-in place.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Place {
    pub id: String,
    pub label: String,
    pub icon: RowIcon,
    /// The folder's saved colour (folder customization), as the user chose it.
    pub tint: Option<Color>,
    pub kind: PlaceKind,
    /// Files dropped on the row go into the place ([`super::SidebarIntent::DropInto`]).
    pub accepts_drops: bool,
    /// The `g` chord's keycap, shown while [`super::SidebarState::keycaps`] is on.
    pub keycap: Option<String>,
    /// The row's accessible description: Strata gives its location.
    pub description: Option<String>,
}

impl Place {
    /// A folder place that takes drops.
    pub fn folder(id: impl Into<String>, label: impl Into<String>, icon: IconName) -> Place {
        Place {
            id: id.into(),
            label: label.into(),
            icon: RowIcon::Name(icon),
            tint: None,
            kind: PlaceKind::Folder,
            accepts_drops: true,
            keycap: None,
            description: None,
        }
    }

    /// The Trash, empty or not, which takes drops.
    pub fn trash(label: impl Into<String>, full: bool) -> Place {
        Place {
            kind: PlaceKind::Trash { full },
            ..Place::folder("trash", label, IconName::Trash)
        }
    }

    /// A place that isn't a folder (Network, Recent): it takes no drops.
    pub fn other(id: impl Into<String>, label: impl Into<String>, icon: IconName) -> Place {
        Place {
            kind: PlaceKind::Other,
            accepts_drops: false,
            ..Place::folder(id, label, icon)
        }
    }

    pub fn tint(mut self, tint: Option<Color>) -> Place {
        self.tint = tint;
        self
    }

    pub fn icon(mut self, icon: RowIcon) -> Place {
        self.icon = icon;
        self
    }

    pub fn keycap(mut self, keycap: impl Into<String>) -> Place {
        self.keycap = Some(keycap.into());
        self
    }

    pub fn accepts_drops(mut self, accepts: bool) -> Place {
        self.accepts_drops = accepts;
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Place {
        self.description = Some(description.into());
        self
    }

    pub fn item(&self) -> ItemId {
        ItemId::Place(self.id.clone())
    }
}

/// A pinned folder.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Pin {
    pub id: String,
    pub label: String,
    pub icon: RowIcon,
    pub tint: Option<Color>,
    pub accepts_drops: bool,
    pub keycap: Option<String>,
    /// The row's accessible description: Strata gives its location.
    pub description: Option<String>,
    /// The pinned remote location is in an error/disconnected state: draws a corner danger chip.
    pub error: bool,
}

impl Pin {
    /// A local folder pin, which takes drops.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Pin {
        Pin {
            id: id.into(),
            label: label.into(),
            icon: RowIcon::Name(IconName::Folder),
            tint: None,
            accepts_drops: true,
            keycap: None,
            description: None,
            error: false,
        }
    }

    /// A remote pin (SMB, SFTP): its row takes no drops.
    pub fn remote(id: impl Into<String>, label: impl Into<String>) -> Pin {
        Pin {
            icon: RowIcon::Name(IconName::Network),
            accepts_drops: false,
            ..Pin::new(id, label)
        }
    }

    pub fn tint(mut self, tint: Option<Color>) -> Pin {
        self.tint = tint;
        self
    }

    pub fn icon(mut self, icon: RowIcon) -> Pin {
        self.icon = icon;
        self
    }

    pub fn keycap(mut self, keycap: impl Into<String>) -> Pin {
        self.keycap = Some(keycap.into());
        self
    }

    pub fn accepts_drops(mut self, accepts: bool) -> Pin {
        self.accepts_drops = accepts;
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Pin {
        self.description = Some(description.into());
        self
    }

    pub fn error(mut self, error: bool) -> Pin {
        self.error = error;
        self
    }

    pub fn item(&self) -> ItemId {
        ItemId::Pin(self.id.clone())
    }
}

/// A section the user made: its heading, and the pins listed under it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PinSection {
    /// The host's id for the section ([`Section::Custom`]).
    pub id: u32,
    /// What the heading shows.
    pub label: String,
    /// The heading's accessible name and rail tooltip: the name as the user typed it.
    pub name: String,
    pub pins: Vec<Pin>,
}

impl PinSection {
    /// A section whose heading shows and is named `label`.
    pub fn new(id: u32, label: impl Into<String>, pins: Vec<Pin>) -> PinSection {
        let label = label.into();
        PinSection {
            id,
            name: label.clone(),
            label,
            pins,
        }
    }

    pub fn name(mut self, name: impl Into<String>) -> PinSection {
        self.name = name.into();
        self
    }

    pub fn section(&self) -> Section {
        Section::Custom(self.id)
    }
}

/// How a device row's release button reads, from what the volume or mount allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// It can eject: "Eject".
    Eject,
    /// It can only unmount: "Unmount".
    Unmount,
    /// Its drive can power off: "Safely Remove".
    SafelyRemove,
}

/// An encrypted device's state, which names its lock button after its action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockState {
    /// Locked: an "Unlock" button with a lock icon.
    Locked,
    /// Unlocked: a "Lock" button with an open-lock icon.
    Unlocked,
}

/// Storage usage for a mounted device row, drawn as a slim bar beneath its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceUsage {
    pub used: u64,
    pub total: u64,
}

impl DeviceUsage {
    pub fn new(used: u64, total: u64) -> Option<Self> {
        (total > 0).then(|| Self {
            used: used.min(total),
            total,
        })
    }

    /// Used share in `0.0..=1.0`.
    pub fn fraction(self) -> f32 {
        (self.used as f64 / self.total.max(1) as f64).clamp(0.0, 1.0) as f32
    }
}

/// A row under DEVICES.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Device {
    pub id: String,
    /// The Strata label, else the system name.
    pub label: String,
    pub icon: IconName,
    pub mounted: bool,
    /// Its mount path when mounted, else its device path: the row's accessible description.
    pub description: String,
    /// The release button, or none (a fixed disk, a network share).
    pub release: Option<Release>,
    /// The lock button, on encrypted devices only.
    pub lock: Option<LockState>,
    /// A release is running: the row stays, disabled, with a spinner in the release column.
    pub pending: bool,
    /// Files dropped on the row go to the device's root.
    pub accepts_drops: bool,
    /// Starts a new drive group: draws a subtle inset divider above this row.
    pub divider_before: bool,
    /// Storage usage shown as an inline bar under the full-sidebar row.
    pub usage: Option<DeviceUsage>,
}

impl Device {
    /// A mounted device that takes drops, with no buttons.
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        icon: IconName,
        description: impl Into<String>,
    ) -> Device {
        Device {
            id: id.into(),
            label: label.into(),
            icon,
            mounted: true,
            description: description.into(),
            release: None,
            lock: None,
            pending: false,
            accepts_drops: true,
            divider_before: false,
            usage: None,
        }
    }

    pub fn mounted(mut self, mounted: bool) -> Device {
        self.mounted = mounted;
        self.accepts_drops &= mounted;
        self
    }

    pub fn release(mut self, release: Release) -> Device {
        self.release = Some(release);
        self
    }

    pub fn lock(mut self, lock: LockState) -> Device {
        self.lock = Some(lock);
        self
    }

    pub fn pending(mut self, pending: bool) -> Device {
        self.pending = pending;
        self
    }

    pub fn accepts_drops(mut self, accepts: bool) -> Device {
        self.accepts_drops = accepts;
        self
    }

    pub fn divider_before(mut self, divider_before: bool) -> Device {
        self.divider_before = divider_before;
        self
    }

    pub fn usage(mut self, used: u64, total: u64) -> Device {
        self.usage = DeviceUsage::new(used, total);
        self
    }

    pub fn item(&self) -> ItemId {
        ItemId::Device(self.id.clone())
    }
}

/// A compact trailing status indicator on a [`CustomItem`] (full sidebar only).
#[derive(Clone, Debug, PartialEq)]
pub struct CustomBadge {
    pub text: Option<String>,
    pub dot: bool,
    pub color: Color,
}

impl CustomBadge {
    pub fn new(color: Color) -> Self {
        Self {
            text: None,
            dot: false,
            color,
        }
    }

    pub fn dot(color: Color) -> Self {
        Self {
            text: None,
            dot: true,
            color,
        }
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn with_dot(mut self, dot: bool) -> Self {
        self.dot = dot;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CustomItem {
    pub id: String,
    pub label: String,
    pub icon: RowIcon,
    pub tint: Option<Color>,
    pub disabled: bool,
    pub badge: Option<CustomBadge>,
    /// Accessible description (full mode) and secondary detail in rail tooltips when disabled.
    pub description: Option<String>,
}

impl CustomItem {
    pub fn new(id: impl Into<String>, label: impl Into<String>, icon: RowIcon) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon,
            tint: None,
            disabled: false,
            badge: None,
            description: None,
        }
    }

    pub fn tint(mut self, tint: Option<Color>) -> Self {
        self.tint = tint;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn badge(mut self, badge: CustomBadge) -> Self {
        self.badge = Some(badge);
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn item(&self, section: &str) -> ItemId {
        ItemId::Custom {
            section: section.to_owned(),
            id: self.id.clone(),
        }
    }
}

/// A host-contributed collapsible section rendered below DEVICES.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomSection {
    pub id: String,
    pub title: String,
    pub items: Vec<CustomItem>,
    pub empty_text: Option<String>,
    pub error_text: Option<String>,
    pub hide_when_empty: bool,
}

impl CustomSection {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            items: Vec::new(),
            empty_text: None,
            error_text: None,
            hide_when_empty: false,
        }
    }

    pub fn items(mut self, items: Vec<CustomItem>) -> Self {
        self.items = items;
        self
    }

    pub fn empty_text(mut self, text: impl Into<String>) -> Self {
        self.empty_text = Some(text.into());
        self
    }

    pub fn error_text(mut self, text: impl Into<String>) -> Self {
        self.error_text = Some(text.into());
        self
    }

    pub fn hide_when_empty(mut self, hide: bool) -> Self {
        self.hide_when_empty = hide;
        self
    }

    pub fn is_visible(&self) -> bool {
        !self.hide_when_empty || !self.items.is_empty() || self.error_text.is_some()
    }
}

/// Everything the sidebar lists this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct SidebarData<'a> {
    pub places: &'a [Place],
    pub pins: &'a [Pin],
    /// The sections the user made, between PINNED and DEVICES. Each shows even with no pins.
    pub sections: &'a [PinSection],
    pub devices: &'a [Device],
    pub current: Option<&'a ItemId>,
    /// What the sidebar says, in the host's language.
    pub labels: SidebarLabels<'a>,
}

#[derive(Clone, Copy, Debug)]
pub struct SidebarLabels<'a> {
    pub pinned: &'a str,
    pub devices: &'a str,
    pub rows: fn(usize) -> String,
    /// The device rows' buttons and their pending release.
    pub device: DeviceLabels<'a>,
}

/// No words: a host that leaves them out gets unnamed headings, never English.
impl Default for SidebarLabels<'_> {
    fn default() -> Self {
        Self {
            pinned: "",
            devices: "",
            rows: |_| String::new(),
            device: DeviceLabels::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceLabels<'a> {
    /// The release button of a device that can eject.
    pub eject: &'a str,
    /// The release button of a device that can only unmount.
    pub unmount: &'a str,
    /// The release button of a device whose drive can power off.
    pub safely_remove: &'a str,
    /// The lock button of a locked device.
    pub unlock: &'a str,
    /// The lock button of an unlocked device.
    pub lock: &'a str,
    /// A row whose release is running.
    pub releasing: &'a str,
}

impl DeviceLabels<'_> {
    pub(crate) fn release(&self, release: Release) -> &str {
        match release {
            Release::Eject => self.eject,
            Release::Unmount => self.unmount,
            Release::SafelyRemove => self.safely_remove,
        }
    }
}

impl SidebarData<'_> {
    /// The index of the open pin in `pins`, one section's.
    pub(crate) fn current_in(&self, pins: &[Pin]) -> Option<usize> {
        match self.current {
            Some(ItemId::Pin(id)) => pins.iter().position(|p| &p.id == id),
            _ => None,
        }
    }
}
