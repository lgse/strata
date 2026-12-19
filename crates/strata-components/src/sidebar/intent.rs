// SPDX-License-Identifier: MIT

use rune::PointerPress;

use super::data::ItemId;
use super::drag::Landing;
use super::state::Step;
use crate::contract::dnd::{DropHover, Dropped};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Pointer,
    Keyboard,
}

/// A collapsible section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Pinned,
    Devices,
    /// A section the user made, by the host's id for it: its pins list like PINNED's.
    Custom(u32),
}

impl Section {
    pub(crate) fn id(self) -> String {
        match self {
            Section::Pinned => "pinned".into(),
            Section::Devices => "devices".into(),
            Section::Custom(id) => format!("custom-{id}"),
        }
    }

    /// The heading's key under the sidebar's `key`.
    pub fn heading_key(self, key: &str) -> String {
        format!("{key}-heading-{}", self.id())
    }
}

/// A place between two pins of `section`, or at either end of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap {
    pub section: Section,
    pub index: usize,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// A place in the sidebar a drag can be over. Only one shows an indicator at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropSite {
    /// The sidebar outside any target: the drag is over the sidebar.
    Background,
    /// A pin gap, by its section and its index in the section's full list.
    Gap(Section, usize),
    /// A row's body.
    Item(ItemId),
}

/// What the sidebar asks the host to do.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SidebarIntent {
    /// Open a row's location.
    Open {
        item: ItemId,
        via: Via,
    },
    OpenInNewTab {
        item: ItemId,
    },
    ContextMenu {
        item: Option<ItemId>,
        point: PointerPress,
    },
    /// A secondary press on a section's heading.
    SectionMenu {
        section: Section,
        point: PointerPress,
    },
    MovePlace {
        from: usize,
        to: usize,
        landing: Landing,
    },
    MovePin {
        /// PINNED, or the section the user made that the pin moved within.
        section: Section,
        id: String,
        from: usize,
        to: usize,
        landing: Landing,
    },
    /// A pin dragged out of its section was dropped at `gap`, among another section's pins.
    MovePinAcross {
        item: ItemId,
        gap: Gap,
    },
    PinHover {
        serial: u64,
        uris: Option<Vec<String>>,
        local: bool,
    },
    PinDrop {
        gap: Gap,
        dropped: Dropped,
    },
    DropInto {
        item: ItemId,
        dropped: Dropped,
    },
    /// A drag's hover over a drop site changed: for spring-loading folders.
    DropHover {
        site: DropSite,
        hover: DropHover,
    },
    /// Eject or unmount a device (its [`super::Release`] says which).
    Eject(String),
    /// Unlock an encrypted device.
    Unlock(String),
    /// Lock an encrypted device.
    Lock(String),
    /// The context menu of a host-contributed section's heading.
    ContributedMenu {
        id: String,
        point: PointerPress,
    },
    ContributedToggled {
        id: String,
        collapsed: bool,
    },
    SectionToggled {
        section: Section,
        collapsed: bool,
    },
    /// The width stepped (the toggle, or [`super::Width::advance`] through the toggle).
    Stepped(Step),
    /// 10xer `h`, Left or Backspace in the sidebar: focus goes back to the files.
    LeaveToFiles,
    /// A reorderable place or pin row crossed the drag threshold.
    RowDragStart {
        item: ItemId,
    },
    RowDragMove {
        item: ItemId,
        landing: Option<Landing>,
        /// Where a pin held outside its own section would land among another's pins.
        across: Option<Gap>,
        at: [f32; 2],
    },
    RowDragEnd {
        item: ItemId,
        dropped_outside: Option<[f32; 2]>,
    },
}
