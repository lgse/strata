// SPDX-License-Identifier: MIT

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DrawerRules {
    pub hide_below: f32,
    pub manual_min: f32,
    /// The least automatic width in Icons and List (Strata's `MIN_WIDTH`).
    pub auto_min: f32,
    /// The widest automatic width in Icons and List (Strata's `MAX_WIDTH`).
    pub auto_max: f32,
    /// The automatic width's share of the split in Icons and List: 90% of half.
    pub auto_share: f32,
    /// What Icons and List keep for the files beside the preview: one standard column.
    pub files_min: f32,
    pub standard_column: f32,
    /// The divider's line.
    pub line: f32,
    /// The grip inside the preview's leading edge that moves the divider.
    pub grip: f32,
    pub step: f32,
}

impl DrawerRules {
    /// Strata's rules.
    pub const STRATA: DrawerRules = DrawerRules {
        hide_below: 240.0,
        manual_min: 300.0,
        auto_min: 240.0,
        auto_max: 3000.0,
        auto_share: 0.45,
        files_min: 300.0,
        standard_column: 300.0,
        line: 1.0,
        grip: 6.0,
        step: 8.0,
    };
}

impl Default for DrawerRules {
    fn default() -> Self {
        Self::STRATA
    }
}

/// The view beside the drawer, which decides its automatic width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arrangement {
    /// C2 ColumnsView: the drawer fills the space right of the navigated columns.
    Columns(ColumnsFit),
    /// C3 IconsGrid.
    Icons,
    /// C4 ListTable.
    List,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ColumnsFit {
    /// The columns from the root through the focused one, as the strip shows them.
    pub navigated: f32,
    /// The least width of the files side that keeps the focused column fully visible.
    pub keep_focused: f32,
    pub keep_focused_standard: f32,
    /// Trailing columns the empty slot lends its width to (a focused folder's child column).
    pub trailing: f32,
    /// One standard column: the Columns minimum.
    pub standard_column: f32,
}

impl ColumnsFit {
    pub fn new(rules: &DrawerRules, navigated: f32, keep_focused: f32) -> Self {
        ColumnsFit {
            navigated,
            keep_focused,
            keep_focused_standard: keep_focused,
            trailing: 0.0,
            standard_column: rules.standard_column,
        }
    }
    pub fn keep_focused_standard(mut self, w: f32) -> Self {
        self.keep_focused_standard = w;
        self
    }
    pub fn trailing(mut self, w: f32) -> Self {
        self.trailing = w;
        self
    }
    pub fn standard_column(mut self, w: f32) -> Self {
        self.standard_column = w;
        self
    }
}

/// The solved widths, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Solved {
    /// The preview's width while it shows: the automatic or manual width, within its range.
    pub width: f32,
    pub pane: f32,
    pub empty_slot: f32,
    pub fits: bool,
    /// The divider's range: the least manual width and the widest the files allow.
    pub min: f32,
    pub max: f32,
}

pub fn solve(
    rules: &DrawerRules,
    arrangement: &Arrangement,
    available: f32,
    manual: Option<f32>,
) -> Solved {
    let room = (available - rules.line).max(0.0);
    let (occupied, keep, keep_standard, trailing, columns_min) = match arrangement {
        Arrangement::Columns(fit) => (
            fit.navigated,
            fit.keep_focused,
            fit.keep_focused_standard,
            fit.trailing,
            Some(fit.standard_column),
        ),
        Arrangement::Icons | Arrangement::List => (
            room - room * rules.auto_share,
            rules.files_min,
            rules.files_min,
            0.0,
            None,
        ),
    };
    let manual_floor =
        columns_min.map_or(rules.manual_min, |standard| standard.max(rules.manual_min));
    let floor = match (manual, columns_min) {
        (Some(_), _) => manual_floor,
        (None, Some(standard)) => standard.max(rules.hide_below),
        (None, None) => rules.auto_min.max(rules.hide_below),
    };
    let standard_max = (room - keep_standard).max(0.0);
    let max = (room - keep).max(floor.min(standard_max));
    let min = floor.min(max);
    let free = (room - occupied).max(0.0);
    let desired = match columns_min {
        Some(_) => manual.map_or(free, |m| free.max(m)),
        None => manual.unwrap_or_else(|| free.min(rules.auto_max)),
    };
    let width = desired.clamp(min, max.max(min)).round();
    Solved {
        width,
        pane: width.max(rules.hide_below),
        empty_slot: if width > 0.0 {
            (width + rules.line - trailing).max(0.0)
        } else {
            0.0
        },
        fits: standard_max >= rules.hide_below,
        min: manual_floor,
        max: max.max(manual_floor),
    }
}

/// Width reserved for the preview drawer in Columns (divider line plus minimum drawer width).
pub fn columns_reserved_width(
    rules: &DrawerRules,
    standard_column: f32,
    manual: Option<f32>,
) -> f32 {
    let manual_floor = standard_column.max(rules.manual_min);
    let floor = match manual {
        Some(width) => width.max(manual_floor),
        None => standard_column.max(rules.hide_below),
    };
    rules.line + floor
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RightPane {
    pub width: f32,
    pub preview_shown: bool,
    pub empty_slot: f32,
}

/// [`RightPane`] for `state` in a split `available` points wide.
pub fn right_pane(
    state: &super::DrawerState,
    rules: &DrawerRules,
    fit: &ColumnsFit,
    available: f32,
) -> RightPane {
    let solved = solve(
        rules,
        &Arrangement::Columns(*fit),
        available,
        state.manual_width(),
    );
    RightPane {
        width: solved.width,
        preview_shown: state.is_open() && solved.fits,
        empty_slot: solved.empty_slot,
    }
}
