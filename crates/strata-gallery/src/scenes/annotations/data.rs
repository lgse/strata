// SPDX-License-Identifier: MIT

use std::borrow::Cow;
use std::cmp::Ordering;

use rune::Color;
use strata_components::columns::{ColumnSources, SubtleBadge};
use strata_components::contract::{EntryId, EntryKind, EntrySource, ListEntry, ListSource};
use strata_components::header::HeaderPillStyle;
use strata_components::list_table::SortDir;
use strata_components::thumbnails::ResolvedChip;
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_plugin_ir::{AnnotationTone, ItemBadgeStyle};

/// All 8 Sketch Page 2 annotation states demonstrated in the gallery.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StateKind {
    Conflict,
    Modified,
    Staged,
    New,
    Renamed,
    FolderChanged,
    RepoClean,
    Ignored,
    Clean,
}

/// Static specification of one of the 8 Sketch Page 2 chip states.
#[derive(Clone, Copy, Debug)]
pub struct StateSpec {
    pub kind: StateKind,
    pub key: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub column_label: &'static str,
    pub sample_name: &'static str,
    pub sample_icon: &'static str,
    pub is_dir: bool,
    pub tone: AnnotationTone,
    pub icon: Option<IconName>,
    pub force_dot: bool,
    pub has_badge: bool,
    pub dimmed: bool,
    pub name_tinted: bool,
    pub sort_rank: i32,
}

/// The 8 Sketch Page 2 chip states in display order.
pub const MATRIX_STATES: [StateSpec; 8] = [
    StateSpec {
        kind: StateKind::Conflict,
        key: "conflict",
        title: "Conflict",
        subtitle: "danger · exclamation",
        column_label: "Conflict",
        sample_name: "Cargo.lock",
        sample_icon: "file_code",
        is_dir: false,
        tone: AnnotationTone::Danger,
        icon: Some(IconName::Exclamation),
        force_dot: false,
        has_badge: true,
        dimmed: false,
        name_tinted: true,
        sort_rank: 70,
    },
    StateSpec {
        kind: StateKind::Modified,
        key: "modified",
        title: "Modified",
        subtitle: "warning · pencil",
        column_label: "Modified",
        sample_name: "README.md",
        sample_icon: "file_text",
        is_dir: false,
        tone: AnnotationTone::Warning,
        icon: Some(IconName::Rename),
        force_dot: false,
        has_badge: true,
        dimmed: false,
        name_tinted: true,
        sort_rank: 60,
    },
    StateSpec {
        kind: StateKind::Staged,
        key: "staged",
        title: "Staged",
        subtitle: "info · check",
        column_label: "Staged",
        sample_name: "lib.rs",
        sample_icon: "file_code",
        is_dir: false,
        tone: AnnotationTone::Info,
        icon: Some(IconName::Check),
        force_dot: false,
        has_badge: true,
        dimmed: false,
        name_tinted: true,
        sort_rank: 50,
    },
    StateSpec {
        kind: StateKind::New,
        key: "new",
        title: "New",
        subtitle: "success · plus",
        column_label: "New",
        sample_name: "annotations.rs",
        sample_icon: "file_code",
        is_dir: false,
        tone: AnnotationTone::Success,
        icon: Some(IconName::Plus),
        force_dot: false,
        has_badge: true,
        dimmed: false,
        name_tinted: true,
        sort_rank: 40,
    },
    StateSpec {
        kind: StateKind::Renamed,
        key: "renamed",
        title: "Renamed",
        subtitle: "info · arrow-right",
        column_label: "Renamed",
        sample_name: "porcelain.luau",
        sample_icon: "file_code",
        is_dir: false,
        tone: AnnotationTone::Info,
        icon: Some(IconName::Forward),
        force_dot: false,
        has_badge: true,
        dimmed: false,
        name_tinted: true,
        sort_rank: 30,
    },
    StateSpec {
        kind: StateKind::FolderChanged,
        key: "folder-changed",
        title: "Folder with changes",
        subtitle: "worst-child · dot",
        column_label: "Modified",
        sample_name: "crates",
        sample_icon: "folder",
        is_dir: true,
        tone: AnnotationTone::Warning,
        icon: None,
        force_dot: true,
        has_badge: true,
        dimmed: false,
        name_tinted: true,
        sort_rank: 60,
    },
    StateSpec {
        kind: StateKind::RepoClean,
        key: "repo-clean",
        title: "Repository, clean",
        subtitle: "neutral · git-branch",
        column_label: "",
        sample_name: "strata-docs",
        sample_icon: "folder",
        is_dir: true,
        tone: AnnotationTone::Neutral,
        icon: Some(IconName::GitBranch),
        force_dot: false,
        has_badge: true,
        dimmed: false,
        name_tinted: false,
        sort_rank: 20,
    },
    StateSpec {
        kind: StateKind::Ignored,
        key: "ignored",
        title: "Ignored",
        subtitle: "muted · dimmed, no chip",
        column_label: "Ignored",
        sample_name: "target",
        sample_icon: "folder",
        is_dir: true,
        tone: AnnotationTone::Muted,
        icon: None,
        force_dot: false,
        has_badge: false,
        dimmed: true,
        name_tinted: false,
        sort_rank: 10,
    },
];

/// The 5 semantic tones shown in the `DOT STYLE` palette comparison.
pub const DOT_PALETTE: [(&str, &str, AnnotationTone); 5] = [
    ("danger", "Danger", AnnotationTone::Danger),
    ("warning", "Warning", AnnotationTone::Warning),
    ("info", "Info", AnnotationTone::Info),
    ("success", "Success", AnnotationTone::Success),
    ("neutral", "Neutral", AnnotationTone::Neutral),
];

/// An entry in the showcase listing along with its annotation metadata.
#[derive(Clone, Debug)]
pub struct AnnotatedItem {
    pub id: EntryId,
    pub name: &'static str,
    pub kind: EntryKind,
    pub icon: &'static str,
    pub hidden: bool,
    pub size_label: &'static str,
    pub state: StateKind,
}

/// Entry ID pre-selected in the List & Icons views to demonstrate selected-row contrast.
pub const SELECTED_LIST_ID: EntryId = EntryId::new(2);
/// Entry ID of the active-path repository folder in the parent column of Columns view.
pub const OPEN_REPO_ID: EntryId = EntryId::new(102);
/// Entry ID pre-selected in the child column of Columns view (Modified, tint suppressed).
pub const SELECTED_COLUMN_ID: EntryId = EntryId::new(202);

/// Entries for the main List and Icons views covering all 8 states plus hidden+dimmed & clean.
pub const REPO_ITEMS: [AnnotatedItem; 10] = [
    AnnotatedItem {
        id: EntryId::new(1),
        name: "Cargo.lock",
        kind: EntryKind::File,
        icon: "file_code",
        hidden: false,
        size_label: "184 kB",
        state: StateKind::Conflict,
    },
    AnnotatedItem {
        id: SELECTED_LIST_ID,
        name: "README.md",
        kind: EntryKind::File,
        icon: "file_text",
        hidden: false,
        size_label: "12.4 kB",
        state: StateKind::Modified,
    },
    AnnotatedItem {
        id: EntryId::new(3),
        name: "crates",
        kind: EntryKind::Folder,
        icon: "folder",
        hidden: false,
        size_label: "14 items",
        state: StateKind::FolderChanged,
    },
    AnnotatedItem {
        id: EntryId::new(4),
        name: "lib.rs",
        kind: EntryKind::File,
        icon: "file_code",
        hidden: false,
        size_label: "6.8 kB",
        state: StateKind::Staged,
    },
    AnnotatedItem {
        id: EntryId::new(5),
        name: "annotations.rs",
        kind: EntryKind::File,
        icon: "file_code",
        hidden: false,
        size_label: "9.1 kB",
        state: StateKind::New,
    },
    AnnotatedItem {
        id: EntryId::new(6),
        name: "porcelain.luau",
        kind: EntryKind::File,
        icon: "file_code",
        hidden: false,
        size_label: "14.2 kB",
        state: StateKind::Renamed,
    },
    AnnotatedItem {
        id: EntryId::new(7),
        name: "strata-docs",
        kind: EntryKind::Folder,
        icon: "folder",
        hidden: false,
        size_label: "8 items",
        state: StateKind::RepoClean,
    },
    AnnotatedItem {
        id: EntryId::new(8),
        name: "Cargo.toml",
        kind: EntryKind::File,
        icon: "file_text",
        hidden: false,
        size_label: "3.2 kB",
        state: StateKind::Clean,
    },
    AnnotatedItem {
        id: EntryId::new(9),
        name: "target",
        kind: EntryKind::Folder,
        icon: "folder",
        hidden: false,
        size_label: "42 items",
        state: StateKind::Ignored,
    },
    AnnotatedItem {
        id: EntryId::new(10),
        name: ".env",
        kind: EntryKind::File,
        icon: "file_text",
        hidden: true,
        size_label: "412 B",
        state: StateKind::Ignored,
    },
];

/// Parent column entries (`projects/`) showing clean child repos (`SubtleBadge`) + active repo.
pub const PARENT_COL_ITEMS: [AnnotatedItem; 4] = [
    AnnotatedItem {
        id: EntryId::new(101),
        name: "strata-docs",
        kind: EntryKind::Folder,
        icon: "folder",
        hidden: false,
        size_label: "8 items",
        state: StateKind::RepoClean,
    },
    AnnotatedItem {
        id: OPEN_REPO_ID,
        name: "strata",
        kind: EntryKind::Folder,
        icon: "folder",
        hidden: false,
        size_label: "10 items",
        state: StateKind::FolderChanged,
    },
    AnnotatedItem {
        id: EntryId::new(103),
        name: "dotfiles",
        kind: EntryKind::Folder,
        icon: "folder",
        hidden: false,
        size_label: "19 items",
        state: StateKind::RepoClean,
    },
    AnnotatedItem {
        id: EntryId::new(104),
        name: "scratch",
        kind: EntryKind::Folder,
        icon: "folder",
        hidden: false,
        size_label: "3 items",
        state: StateKind::Clean,
    },
];

/// Child column entries (`strata/`) showing semantic name tinting, selected-row suppression & dimming.
pub const CHILD_COL_ITEMS: [AnnotatedItem; 7] = [
    AnnotatedItem {
        id: EntryId::new(201),
        name: "Cargo.lock",
        kind: EntryKind::File,
        icon: "file_code",
        hidden: false,
        size_label: "184 kB",
        state: StateKind::Conflict,
    },
    AnnotatedItem {
        id: SELECTED_COLUMN_ID,
        name: "README.md",
        kind: EntryKind::File,
        icon: "file_text",
        hidden: false,
        size_label: "12.4 kB",
        state: StateKind::Modified,
    },
    AnnotatedItem {
        id: EntryId::new(203),
        name: "crates",
        kind: EntryKind::Folder,
        icon: "folder",
        hidden: false,
        size_label: "14 items",
        state: StateKind::FolderChanged,
    },
    AnnotatedItem {
        id: EntryId::new(204),
        name: "lib.rs",
        kind: EntryKind::File,
        icon: "file_code",
        hidden: false,
        size_label: "6.8 kB",
        state: StateKind::Staged,
    },
    AnnotatedItem {
        id: EntryId::new(205),
        name: "annotations.rs",
        kind: EntryKind::File,
        icon: "file_code",
        hidden: false,
        size_label: "9.1 kB",
        state: StateKind::New,
    },
    AnnotatedItem {
        id: EntryId::new(206),
        name: "Cargo.toml",
        kind: EntryKind::File,
        icon: "file_text",
        hidden: false,
        size_label: "3.2 kB",
        state: StateKind::Clean,
    },
    AnnotatedItem {
        id: EntryId::new(207),
        name: "target",
        kind: EntryKind::Folder,
        icon: "folder",
        hidden: false,
        size_label: "42 items",
        state: StateKind::Ignored,
    },
];

/// Maps a semantic `AnnotationTone` to its unselected text/name foreground token in `Look`.
pub fn tone_fg(look: &Look, tone: AnnotationTone) -> Color {
    let c = &look.kit.c;
    match tone {
        AnnotationTone::Danger => c.danger.fg,
        AnnotationTone::Warning => c.warning.fg,
        AnnotationTone::Info => c.info.fg,
        AnnotationTone::Success => c.success.fg,
        AnnotationTone::Accent => c.text_accent,
        AnnotationTone::Neutral => c.text_muted,
        AnnotationTone::Muted => c.text_faint,
    }
}

/// Maps a semantic `AnnotationTone` to its chip/dot fill token in `Look`.
pub fn tone_chip_fill(look: &Look, tone: AnnotationTone) -> Color {
    let c = &look.kit.c;
    match tone {
        AnnotationTone::Danger => c.danger.fg,
        AnnotationTone::Warning => c.warning.fg,
        AnnotationTone::Info => c.info.fg,
        AnnotationTone::Success => c.success.fg,
        AnnotationTone::Accent => c.bg_accent,
        AnnotationTone::Neutral => c.icon_muted,
        AnnotationTone::Muted => c.icon_faint,
    }
}

/// Maps a semantic `AnnotationTone` to its `HeaderPillStyle` tokens in `Look`.
pub fn tone_header_pill(look: &Look, tone: AnnotationTone) -> HeaderPillStyle {
    let kit = &look.kit;
    let c = &kit.c;
    match tone {
        AnnotationTone::Danger => HeaderPillStyle {
            fill: c.danger.bg,
            border: c.danger.border,
            fg: c.danger.fg,
        },
        AnnotationTone::Warning => HeaderPillStyle {
            fill: c.warning.bg,
            border: c.warning.border,
            fg: c.warning.fg,
        },
        AnnotationTone::Info => HeaderPillStyle {
            fill: c.info.bg,
            border: c.info.border,
            fg: c.info.fg,
        },
        AnnotationTone::Success => HeaderPillStyle {
            fill: c.success.bg,
            border: c.success.border,
            fg: c.success.fg,
        },
        AnnotationTone::Accent => HeaderPillStyle {
            fill: kit.alpha(c.bg_accent, 0.16),
            border: kit.alpha(c.bg_accent, 0.42),
            fg: c.text_accent,
        },
        AnnotationTone::Neutral => HeaderPillStyle::neutral(look),
        AnnotationTone::Muted => HeaderPillStyle {
            fill: c.layer_01,
            border: c.border_muted,
            fg: c.text_faint,
        },
    }
}

/// Returns the static `StateSpec` for `kind`, or `None` for unannotated `Clean` entries.
pub fn spec_of(kind: StateKind) -> Option<&'static StateSpec> {
    MATRIX_STATES.iter().find(|s| s.kind == kind)
}

/// Looks up an item's metadata across the List/Icons and Columns fixtures.
pub fn item_by_id(id: EntryId) -> Option<&'static AnnotatedItem> {
    REPO_ITEMS
        .iter()
        .chain(PARENT_COL_ITEMS.iter())
        .chain(CHILD_COL_ITEMS.iter())
        .find(|item| item.id == id)
}

/// Resolves a `StateKind` into a `ResolvedChip` using `look` tokens and the active `ItemBadgeStyle`.
pub fn resolve_chip(look: &Look, kind: StateKind, style: ItemBadgeStyle) -> Option<ResolvedChip> {
    let spec = spec_of(kind)?;
    if !spec.has_badge {
        return None;
    }
    let fill = tone_chip_fill(look, spec.tone);
    let dot = spec.force_dot || style == ItemBadgeStyle::Dot;
    Some(ResolvedChip {
        fill,
        ink: look.ink_on(fill),
        icon: if dot {
            None
        } else {
            spec.icon.map(|name| look.icon(name))
        },
        dot,
        cutout: None,
    })
}

/// Resolves a `StateKind` into a Columns-view `SubtleBadge` (for clean child repos without name tint).
pub fn resolve_subtle_badge(
    look: &Look,
    kind: StateKind,
    style: ItemBadgeStyle,
) -> Option<SubtleBadge> {
    let spec = spec_of(kind)?;
    if !spec.has_badge || spec.name_tinted {
        return None;
    }
    let dot = spec.force_dot || style == ItemBadgeStyle::Dot;
    Some(SubtleBadge {
        icon: if dot {
            None
        } else {
            spec.icon.map(|name| look.icon(name))
        },
        dot,
        color: None,
    })
}

/// Resolves a `StateKind` into a Columns-view semantic `name_color` token (when tinted).
pub fn resolve_name_color(look: &Look, kind: StateKind) -> Option<Color> {
    let spec = spec_of(kind)?;
    spec.name_tinted.then(|| tone_fg(look, spec.tone))
}

/// Which column the List view is currently sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortField {
    #[default]
    GitStatus,
    Name,
}

impl SortField {
    pub fn column_id(self) -> &'static str {
        match self {
            SortField::GitStatus => "git-status",
            SortField::Name => "name",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SortField::GitStatus => "Git status",
            SortField::Name => "Name",
        }
    }
}

/// Builds a `ListSource` from `REPO_ITEMS`, sorted by `(field, dir)`.
pub fn build_repo_source(field: SortField, dir: SortDir) -> ListSource {
    let mut items: Vec<&AnnotatedItem> = REPO_ITEMS.iter().collect();
    items.sort_by(|a, b| compare_items(a, b, field, dir));
    ListSource::new(items.into_iter().map(to_list_entry).collect())
}

fn compare_items(a: &AnnotatedItem, b: &AnnotatedItem, field: SortField, dir: SortDir) -> Ordering {
    let primary = match field {
        SortField::GitStatus => {
            let ra = spec_of(a.state).map_or(20, |s| s.sort_rank);
            let rb = spec_of(b.state).map_or(20, |s| s.sort_rank);
            let ord = ra.cmp(&rb);
            match dir {
                SortDir::Ascending => ord,
                SortDir::Descending => ord.reverse(),
            }
        }
        SortField::Name => {
            let ord = a.name.to_lowercase().cmp(&b.name.to_lowercase());
            match dir {
                SortDir::Ascending => ord,
                SortDir::Descending => ord.reverse(),
            }
        }
    };
    primary
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        .then_with(|| a.id.cmp(&b.id))
}

fn to_list_entry(item: &AnnotatedItem) -> ListEntry {
    let mut entry = ListEntry::new(item.id, item.name, item.kind, item.icon);
    entry.hidden = item.hidden;
    entry
}

/// Two-column Miller fixture (`projects/` -> `strata/`) for the Columns view showcase.
#[derive(Debug)]
pub struct DemoColumns {
    pub parent: ListSource,
    pub child: ListSource,
    pub version: u64,
}

impl Default for DemoColumns {
    fn default() -> Self {
        Self {
            parent: ListSource::new(PARENT_COL_ITEMS.iter().map(to_list_entry).collect()),
            child: ListSource::new(CHILD_COL_ITEMS.iter().map(to_list_entry).collect()),
            version: 1,
        }
    }
}

impl ColumnSources for DemoColumns {
    fn len(&self) -> usize {
        2
    }

    fn source(&self, depth: usize) -> &dyn EntrySource {
        match depth {
            0 => &self.parent,
            _ => &self.child,
        }
    }

    fn version(&self, _depth: usize) -> u64 {
        self.version
    }

    fn title(&self, depth: usize) -> &str {
        match depth {
            0 => "projects",
            _ => "strata",
        }
    }

    fn open_child(&self, depth: usize) -> Option<EntryId> {
        (depth == 0).then_some(OPEN_REPO_ID)
    }

    fn badge(&self, depth: usize, index: usize) -> Option<Cow<'_, str>> {
        let items = match depth {
            0 => PARENT_COL_ITEMS.as_slice(),
            _ => CHILD_COL_ITEMS.as_slice(),
        };
        items.get(index).map(|it| Cow::Borrowed(it.size_label))
    }
}
