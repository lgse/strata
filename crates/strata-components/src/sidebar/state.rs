// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};

use rune_kit::shell::PaneState;
use strata_kit::look::Look;
use strata_kit::slots::sidebar as slot;

use super::data::ItemId;
use super::drag::RowDrag;
use super::intent::{DropSite, Gap, Section};
use crate::contract::dnd::{DropHover, DropOffer};
use crate::scroll::{Bar, BarLook, BarMode};

fn sidebar_bar() -> Bar {
    let bar = Bar::new();
    bar.set_mode(BarMode::Always);
    bar
}

/// The narrowest full sidebar (`MIN_SIDEBAR_WIDTH`, lgse/strata `upstream/main` 35ee677ab).
pub const MIN_WIDTH: f32 = 169.0;
/// The widest full sidebar a resize reaches.
pub const MAX_WIDTH: f32 = 480.0;

/// What the sidebar shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Step {
    /// Icons and labels, resizable.
    #[default]
    Full,
    /// Icons only, with name tooltips.
    Rail,
    /// Nothing.
    Hidden,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Width {
    chosen: Step,
    auto_rail: bool,
    pub pane: PaneState,
}

impl Width {
    /// A full sidebar `width` points wide.
    pub fn new(width: f32) -> Width {
        Width {
            chosen: Step::Full,
            auto_rail: false,
            pane: PaneState::new(width).range(MIN_WIDTH, MAX_WIDTH),
        }
    }

    /// The same width, starting on `step` (a saved preference).
    pub fn with_step(mut self, step: Step) -> Width {
        self.chosen = step;
        self
    }

    /// The step the toggle last chose.
    pub fn chosen(&self) -> Step {
        self.chosen
    }

    /// What shows: the rail while the fit rule rails a sidebar chosen full.
    pub fn shown(&self) -> Step {
        match self.chosen {
            Step::Full if self.auto_rail => Step::Rail,
            step => step,
        }
    }

    /// Whether the fit rule has railed the sidebar.
    pub fn auto_rail(&self) -> bool {
        self.auto_rail
    }

    pub fn advance(&mut self) -> Step {
        self.chosen = match self.shown() {
            Step::Full => Step::Rail,
            Step::Rail => Step::Hidden,
            Step::Hidden => Step::Full,
        };
        self.auto_rail = false;
        self.chosen
    }

    pub fn choose(&mut self, step: Step) {
        self.chosen = step;
        self.auto_rail = false;
    }

    pub fn set_auto_rail(&mut self, rail: bool) {
        self.auto_rail = rail && self.chosen == Step::Full;
    }

    /// The full sidebar's width, for the host's fit sum.
    pub fn full_width(&self) -> f32 {
        self.pane.width()
    }

    /// The toggle's tooltip, without its shortcut: the next step.
    pub fn next_label(&self) -> &'static str {
        match self.shown() {
            Step::Full => "Compact sidebar",
            Step::Rail => "Hide sidebar",
            Step::Hidden => "Show sidebar",
        }
    }
}

impl Default for Width {
    fn default() -> Width {
        Width::new(slot::DEFAULT_PANE_WIDTH)
    }
}

/// What the host found about a drag's items for pinning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PinVerdict {
    /// Nobody has looked.
    #[default]
    Unchecked,
    /// The host is looking (a metadata query on a worker).
    Checking,
    /// Every item is a folder that can be pinned.
    Folders,
    /// Some item can't be pinned: a file, a trashed folder, a link, a timeout.
    Refused,
}

/// How a gap treats a drag the host hasn't checked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Unchecked {
    #[default]
    Accept,
    Wait,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinCheck {
    pub local: PinVerdict,
    pub foreign: Option<(u64, PinVerdict)>,
    pub unchecked: Unchecked,
}

impl PinCheck {
    /// The verdict for a drag offering `offer`.
    pub fn verdict(&self, offer: &DropOffer) -> PinVerdict {
        self.verdict_for(offer.local, offer.serial)
    }

    /// The verdict for a drag from this process or not, with serial `serial`.
    fn verdict_for(&self, local: bool, serial: u64) -> PinVerdict {
        if local {
            return self.local;
        }
        match self.foreign {
            Some((s, v)) if s == serial => v,
            _ => PinVerdict::Unchecked,
        }
    }

    pub fn takes(&self, verdict: PinVerdict) -> bool {
        match self.unchecked {
            Unchecked::Accept => verdict != PinVerdict::Refused,
            Unchecked::Wait => self.shows(verdict),
        }
    }

    /// Whether a gap shows its insertion line and opens for a drag with `verdict`.
    pub fn shows(&self, verdict: PinVerdict) -> bool {
        match verdict {
            PinVerdict::Folders => true,
            PinVerdict::Unchecked => self.unchecked == Unchecked::Accept,
            PinVerdict::Checking | PinVerdict::Refused => false,
        }
    }
}

/// The sidebar's state. Build it with [`SidebarState::new`] from the look, or `Default`.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SidebarState {
    pub width: Width,
    pub pinned_collapsed: bool,
    pub devices_collapsed: bool,
    pub contributed_collapsed: BTreeMap<String, bool>,
    /// Each custom section heading's laid-out box, in window points: where a menu the keyboard opens on it goes.
    pub(crate) heading_boxes: HashMap<String, [f32; 4]>,
    /// The sections the user made that are folded, by id.
    pub custom_collapsed: HashSet<u32>,
    /// The drag that reorders the built-in places.
    pub places_reorder: RowDrag,
    /// The drag that reorders the pins.
    pub pins_reorder: RowDrag,
    /// The drags that reorder the pins of the sections the user made, by section id.
    pub(crate) section_reorder: HashMap<u32, RowDrag>,
    /// Points between rows, for a section's reorder drag.
    pub(crate) row_gap: f32,
    /// Where the pin held outside its own section would land among another section's pins.
    pub(crate) pin_move: Option<Gap>,
    /// The host's verdicts on drags over the pin gaps.
    pub pin_check: PinCheck,
    /// The `g` chord is armed: rows with a keycap show it.
    pub keycaps: bool,
    pub scroll_bar: Bar,
    drop: Option<(DropSite, DropHover)>,
    /// The drag over the sidebar, as its offer said: from this process, and its serial.
    pub(crate) drag: Option<(bool, u64)>,
    /// A row press cancelled by a relist before crossing Rune's click slop: swallow its release click.
    pub(crate) cancelled_press: Option<ItemId>,
    /// Each row's laid-out box, in window points: where a menu the keyboard opens on it goes.
    pub(crate) boxes: HashMap<ItemId, [f32; 4]>,
    /// Each heading's laid-out box, in window points, for the same.
    pub(crate) headings: HashMap<Section, [f32; 4]>,
    /// Device row whose inline action buttons currently hold keyboard focus, keeping that row
    /// as the `focus_group` Tab representative until focus leaves its action buttons.
    pub(crate) action_row: Option<ItemId>,
    pub(crate) resizing: bool,
    pub(crate) last_shown: Cell<Option<Step>>,
    pub(crate) viewport_height: f32,
    pub(crate) list_height: f32,
    pub(crate) bar_shown: Cell<bool>,
}

impl Default for SidebarState {
    fn default() -> Self {
        SidebarState {
            width: Width::default(),
            pinned_collapsed: false,
            devices_collapsed: false,
            contributed_collapsed: BTreeMap::new(),
            heading_boxes: HashMap::new(),
            custom_collapsed: HashSet::new(),
            places_reorder: RowDrag::default(),
            pins_reorder: RowDrag::default(),
            section_reorder: HashMap::new(),
            row_gap: 0.0,
            pin_move: None,
            pin_check: PinCheck::default(),
            keycaps: false,
            scroll_bar: sidebar_bar(),
            drop: None,
            drag: None,
            cancelled_press: None,
            boxes: HashMap::new(),
            headings: HashMap::new(),
            action_row: None,
            resizing: false,
            last_shown: Cell::new(None),
            viewport_height: 0.0,
            list_height: 0.0,
            bar_shown: Cell::new(false),
        }
    }
}

impl SidebarState {
    /// A full sidebar at the look's `sidebar.pane.width`.
    pub fn new(look: &Look) -> SidebarState {
        SidebarState {
            width: Width::new(slot::pane_width(look)),
            places_reorder: RowDrag::new().gap(slot::row_gap(look)),
            pins_reorder: RowDrag::new().gap(slot::row_gap(look)),
            row_gap: slot::row_gap(look),
            ..SidebarState::default()
        }
    }

    pub fn row_box(&self, item: &ItemId) -> Option<[f32; 4]> {
        self.boxes.get(item).copied()
    }

    pub fn contributed_heading_box(&self, section_id: &str) -> Option<[f32; 4]> {
        self.heading_boxes.get(section_id).copied()
    }

    /// Where a drag is over the sidebar, and whether that site takes it.
    pub fn drop_over(&self) -> Option<&(DropSite, DropHover)> {
        self.drop.as_ref()
    }

    pub fn dragging(&self) -> bool {
        self.drop.is_some()
    }

    /// Whether a drag that could pin is over the sidebar. One of the sidebar's own rows is
    /// listed already: it reveals no place to pin it.
    pub(crate) fn pinning(&self) -> bool {
        self.dragging() && !self.reordering()
    }

    fn reordering(&self) -> bool {
        let lifted = |drag: &RowDrag| drag.dragging().is_some();
        lifted(&self.places_reorder)
            || lifted(&self.pins_reorder)
            || self.section_reorder.values().any(lifted)
    }

    pub fn heading_box(&self, section: Section) -> Option<[f32; 4]> {
        self.headings.get(&section).copied()
    }

    pub fn contributed_is_collapsed(&self, id: &str) -> bool {
        self.contributed_collapsed.get(id).copied().unwrap_or(false)
    }

    pub fn set_custom_collapsed(&mut self, id: impl Into<String>, collapsed: bool) {
        self.contributed_collapsed.insert(id.into(), collapsed);
    }

    pub(crate) fn toggle_contributed(&mut self, id: &str) -> bool {
        let collapsed = !self.contributed_is_collapsed(id);
        self.set_custom_collapsed(id, collapsed);
        collapsed
    }

    /// Whether `section` is folded.
    pub fn collapsed(&self, section: Section) -> bool {
        match section {
            Section::Pinned => self.pinned_collapsed,
            Section::Devices => self.devices_collapsed,
            Section::Custom(id) => self.custom_collapsed.contains(&id),
        }
    }

    pub(crate) fn toggle(&mut self, section: Section) -> bool {
        let collapsed = !self.collapsed(section);
        match section {
            Section::Pinned => self.pinned_collapsed = collapsed,
            Section::Devices => self.devices_collapsed = collapsed,
            Section::Custom(id) if collapsed => {
                self.custom_collapsed.insert(id);
            }
            Section::Custom(id) => {
                self.custom_collapsed.remove(&id);
            }
        }
        collapsed
    }

    pub(crate) fn section_drag(&self, id: u32) -> RowDrag {
        self.section_reorder.get(&id).copied().unwrap_or_default()
    }

    /// Lets go of every reorder drag: the rows changed under it.
    pub fn cancel_reorders(&mut self) {
        self.places_reorder.cancel();
        self.pins_reorder.cancel();
        for drag in self.section_reorder.values_mut() {
            drag.cancel();
        }
        self.pin_move = None;
    }

    pub fn set_drop_hover(&mut self, site: DropSite, hover: DropHover) {
        match hover {
            DropHover::Left => {
                if self.drop.as_ref().is_some_and(|(s, _)| *s == site) {
                    self.end_drag();
                }
            }
            h => self.drop = Some((site, h)),
        }
    }

    /// The drag dropped or left the window: no site holds it.
    pub fn end_drag(&mut self) {
        self.drop = None;
        self.drag = None;
    }

    /// Remembers which drag is over a gap, so the gaps read the host's verdict on it.
    pub(crate) fn note_drag(&mut self, offer: &DropOffer) {
        self.drag = Some((offer.local, offer.serial));
    }

    /// The host's verdict on the drag over the gaps.
    pub fn gap_verdict(&self) -> PinVerdict {
        match self.drag {
            Some((local, serial)) => self.pin_check.verdict_for(local, serial),
            None => PinVerdict::Unchecked,
        }
    }

    pub(crate) fn shows_bar(&self, bar_look: BarLook) -> bool {
        let trough = (self.viewport_height - bar_look.start).max(0.0);
        let track = trough - 2.0 * bar_look.ends;
        (self.list_height - self.viewport_height) > 0.5 && track >= bar_look.min_length
    }

    pub(crate) fn sync_bar_shown(&self, bar_look: BarLook) -> bool {
        let shown = self.shows_bar(bar_look);
        self.bar_shown.set(shown);
        shown
    }

    pub(crate) fn sync_bar_shown_changed(&self, bar_look: BarLook) -> bool {
        let shown = self.shows_bar(bar_look);
        self.bar_shown.replace(shown) != shown
    }
}
