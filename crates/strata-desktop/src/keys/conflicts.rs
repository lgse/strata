// SPDX-License-Identifier: MIT

use super::{
    Binding, CUSTOM_ACTIONS, Command, CommandKind, DIRECT_IN_TENXER, Digits, Group, Key, Keymap,
    Map, Modifiers, SHORTCUT_MODIFIERS, alias,
    bindings::{
        ACTIONS_NUMBERS, ADD_TO_SHELF, ARROW_SCOPE, BACKSPACE, CHOOSE_FOLDER, COMPLETE,
        CONTEXT_MENU, COPY, COPY_PATH, CUT, DELETE_PERMANENTLY, DOWN, END_KEY, ENTER, ESCAPE,
        EXTEND_DOWN, EXTEND_LEFT, EXTEND_PAGE_DOWN, EXTEND_PAGE_UP, EXTEND_RIGHT, EXTEND_TO_FIRST,
        EXTEND_TO_LAST, EXTEND_UP, EXTRACT_PICKED, FILTER, FILTER_SLASH, FIND_IN_PREVIEW,
        FOCUS_NEXT, FOCUS_PREVIOUS, GO_PROMPT, HIDDEN_FILES, HISTORY_BACK, HISTORY_FORWARD,
        HOME_FOLDER, HOME_KEY, JUMP_TO_FOLDER, LEFT, LOCATION, MEDIA_MUTE, MEDIA_NEXT,
        MEDIA_PLAY_PAUSE, MEDIA_PREVIOUS, MEDIA_SEEK_BACK, MEDIA_SEEK_BACK_PAGE, MEDIA_SEEK_END,
        MEDIA_SEEK_FORWARD, MEDIA_SEEK_FORWARD_PAGE, MEDIA_SEEK_START, MEDIA_VOLUME_DOWN,
        MEDIA_VOLUME_STEP_DOWN, MEDIA_VOLUME_STEP_UP, MEDIA_VOLUME_UP, MOVE_TO_TRASH, NEW_FOLDER,
        NEW_FOLDER_WITH_SELECTION, NEXT_SEARCH_SOURCE, OPEN_CONTAINING_FOLDER, OPEN_IN_NEW_TAB,
        OPEN_IN_NEW_WINDOW, OPEN_SHELF, PAGE_DOWN, PAGE_DOWN_KEY, PAGE_UP, PAGE_UP_KEY,
        PARENT_FOLDER, PASTE, PDF_ZOOM_RESET, PIN_NUMBERS, PREVIEW, PREVIOUS_MATCH,
        PREVIOUS_SEARCH_SOURCE, PROPERTIES, REDO, REFERENCE, REFERENCE_CATEGORIES, REFERENCE_LIST,
        REFERENCE_SEARCH, REFRESH, RENAME, RIGHT, SCROLL_PREVIEW_DOWN, SCROLL_PREVIEW_UP, SEARCH,
        SELECT_ALL, SELECTION_TOGGLE, SETTINGS, SIDEBAR, SIDEBAR_FOCUS, SPACE, TAB_CHORD_NUMBERS,
        TAB_CLOSE, TAB_MOVE_LEFT, TAB_MOVE_RIGHT, TAB_NEW, TAB_NEXT, TAB_NUMBERS, TAB_PREVIOUS,
        TAB_REOPEN, TENXER_DELETE_CONFIRM, TENXER_MEDIA_MUTE, TENXER_MEDIA_NEXT,
        TENXER_MEDIA_PREVIOUS, TENXER_MODE, TERMINAL, TEXT_LARGER, TEXT_RESET, TEXT_SMALLER,
        THUMBNAILS_LARGER, THUMBNAILS_RESET, THUMBNAILS_SMALLER, UNDO, UP, VIEW_COLUMNS,
        VIEW_ICONS, VIEW_LIST,
    },
    digit_value, direct_commands, registry,
};

/// What the checker cannot read from the table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub type_to_search: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    /// The key is saved but works only in some places.
    Warning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Duplicate(Command),
    ShadowsChordGroup(Group),
    /// A Sort step with Shift, which reverses a step.
    ShiftedSortStep,
    SortStepCannotReverse,
    /// A plain printable key in the default map while type-to-search types it.
    TypeToSearchShadowed,
    TextFieldLimit(FieldLimit),
    ContextOverlap(Command),
    ReservedByFileList,
    /// A key an input method needs while a text field has focus.
    InputMethodKey,
    ChooserMnemonic,
    FixedKey(Fixed),
    /// No press reaches the command with the binding where it acts.
    NeverMatches,
    /// Nothing runs the command in this map, whatever its key.
    NoPath,
}

/// A role that keeps its keys whatever the keymap says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixed {
    /// Space selects the item under the 10xer cursor.
    SelectionToggle,
    MediaKeys,
    /// Backspace opens the parent folder and deletes in text fields.
    Backspace,
    Digits(Digits),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldLimit {
    /// A plain printable key, which a focused text field or popover types.
    Typing,
    /// A key text fields bind themselves, such as Ctrl+A.
    FieldKey,
}

impl Kind {
    pub const fn severity(self) -> Severity {
        match self {
            Self::Duplicate(_)
            | Self::ShadowsChordGroup(_)
            | Self::ShiftedSortStep
            | Self::ReservedByFileList
            | Self::InputMethodKey
            | Self::FixedKey(_)
            | Self::NeverMatches
            | Self::NoPath => Severity::Error,
            Self::SortStepCannotReverse
            | Self::TypeToSearchShadowed
            | Self::TextFieldLimit(_)
            | Self::ContextOverlap(_)
            | Self::ChooserMnemonic => Severity::Warning,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub kind: Kind,
    /// The alternate the finding is about.
    pub binding: Binding,
}

impl Finding {
    pub fn new(kind: Kind, binding: Binding) -> Self {
        Self {
            severity: kind.severity(),
            kind,
            binding,
        }
    }

    pub fn inactive(self) -> bool {
        matches!(
            self.kind,
            Kind::TypeToSearchShadowed | Kind::NeverMatches | Kind::NoPath
        )
    }
}

pub fn check(
    keymap: &Keymap,
    map: Map,
    command: Command,
    candidate: Binding,
    policy: Policy,
) -> Vec<Finding> {
    let candidate = candidate.normalized();
    if no_path(command, map) {
        return vec![Finding::new(Kind::NoPath, candidate)];
    }
    let mut findings = Findings {
        binding: candidate,
        found: Vec::new(),
    };
    let mine = Side {
        command,
        place: Place::of(command, map),
        binding: candidate,
        map,
    };
    if never_matches(mine) {
        findings.add(Kind::NeverMatches);
    }
    compare_with_table(keymap, mine, &mut findings);
    if let Some(fixed) = fixed_key(mine) {
        findings.add(Kind::FixedKey(fixed));
    }
    match mine.place {
        Place::Top(scope) => top_level_findings(mine, scope, policy, &mut findings),
        Place::Step(Group::Sort) => {
            if let Some(kind) = sort_step(candidate) {
                findings.add(kind);
            }
        }
        Place::Step(_) | Place::Inert => {}
    }
    findings.found
}

/// One candidate's findings, each kind once.
struct Findings {
    binding: Binding,
    found: Vec<Finding>,
}

impl Findings {
    fn add(&mut self, kind: Kind) {
        let finding = Finding::new(kind, self.binding);
        if !self.found.contains(&finding) {
            self.found.push(finding);
        }
    }
}

/// The findings only a top-level command's surface gives.
fn top_level_findings(mine: Side, scope: Scope, policy: Policy, findings: &mut Findings) {
    let candidate = mine.binding;
    let shipped = mine.command.defaults(mine.map).contains(&candidate);
    let in_list_views = matches!(scope, Scope::Window | Scope::Chooser);
    let in_text_fields = acts_in_text_fields(mine.command, mine.map);
    if let Some(limit) = text_field_limit(mine, in_text_fields, shipped) {
        findings.add(Kind::TextFieldLimit(limit));
    }
    if type_to_search_shadows(mine, scope, policy, shipped) {
        findings.add(Kind::TypeToSearchShadowed);
    }
    if in_list_views && SELECTION_KEYS.iter().any(|key| overlaps(*key, candidate)) {
        findings.add(Kind::ReservedByFileList);
    }
    if in_text_fields && needs_input_method(candidate, shipped) {
        findings.add(Kind::InputMethodKey);
    }
    if in_list_views && is_mnemonic(candidate) {
        findings.add(Kind::ChooserMnemonic);
    }
}

fn text_field_limit(mine: Side, in_text_fields: bool, shipped: bool) -> Option<FieldLimit> {
    let typed_in_fields = mine.binding.is_typed() && in_text_fields;
    let added = mine.is_alias() || !shipped;
    if typed_in_fields && added {
        Some(FieldLimit::Typing)
    } else if mine.is_alias()
        && TEXT_FIELD_KEYS
            .iter()
            .any(|key| overlaps(*key, mine.binding))
    {
        Some(FieldLimit::FieldKey)
    } else {
        None
    }
}

/// Added plain printable keys yield to type-to-search on every surface.
fn type_to_search_shadows(mine: Side, scope: Scope, policy: Policy, shipped: bool) -> bool {
    let searching = mine.map == Map::Default && policy.type_to_search;
    if !searching || !mine.binding.is_typed() {
        return false;
    }
    let listing_key = mine.command != FILTER_SLASH && mine.binding.key() != Key::space;
    !shipped || (scope == Scope::Window && listing_key)
}

fn needs_input_method(candidate: Binding, shipped: bool) -> bool {
    let switches = IM_SWITCH_KEYS.iter().any(|key| overlaps(*key, candidate));
    switches || (shipped && starts_a_syllable(candidate))
}

/// Every finding for every binding of `map`'s table.
pub fn audit(keymap: &Keymap, map: Map, policy: Policy) -> Vec<(Command, Finding)> {
    audit_where(keymap, map, policy, |_, _| true)
}

pub fn audit_added(keymap: &Keymap, map: Map, policy: Policy) -> Vec<(Command, Finding)> {
    audit_where(keymap, map, policy, |command, binding| {
        !command.defaults(map).contains(&binding)
    })
}

fn audit_where(
    keymap: &Keymap,
    map: Map,
    policy: Policy,
    include: impl Fn(Command, Binding) -> bool,
) -> Vec<(Command, Finding)> {
    let mut findings = Vec::new();
    for command in registry() {
        for binding in keymap.bindings(map, command) {
            if include(command, *binding) {
                findings.extend(
                    check(keymap, map, command, *binding, policy)
                        .into_iter()
                        .map(|finding| (command, finding)),
                );
            }
        }
    }
    findings
}

pub fn never_fires(map: Map, command: Command, binding: Binding, typing: bool) -> bool {
    let binding = binding.normalized();
    let side = Side {
        command,
        place: Place::of(command, map),
        binding,
        map,
    };
    no_path(command, map)
        || never_matches(side)
        || (typing
            && map == Map::Default
            && binding.is_typed()
            && !command.defaults(map).contains(&binding))
}

/// Which of two commands on one key acts, for a [`Kind::Duplicate`] finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The other command reads the key first; this binding never fires.
    Loses,
    /// This binding reads the key first, and the other command stops working.
    Wins,
    /// The stage order decides, which the checker does not model.
    Either,
}

/// The outcome of `command` and `other` both holding `binding` in `map`.
pub fn duplicate_outcome(map: Map, command: Command, binding: Binding, other: Command) -> Outcome {
    let binding = binding.normalized();
    let side = |command| Side {
        command,
        place: Place::of(command, map),
        binding,
        map,
    };
    let (mine, theirs) = (side(command), side(other));
    match (mine.place, theirs.place) {
        (Place::Step(_), Place::Top(_)) if reads_before_steps(other) => Outcome::Loses,
        (Place::Top(_), Place::Step(_)) if reads_before_steps(command) => Outcome::Wins,
        (Place::Top(_), Place::Top(_))
            if media_reads_first(theirs, command) || runs_first(other, command, map) =>
        {
            Outcome::Loses
        }
        (Place::Top(_), Place::Top(_))
            if media_reads_first(mine, other) || runs_first(command, other, map) =>
        {
            Outcome::Wins
        }
        _ => Outcome::Either,
    }
}

/// Where a command's bindings are matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// Only while its 10xer chord is armed.
    Step(Group),
    Top(Scope),
    /// A chord trigger in the default map, which has no chords.
    Inert,
}

impl Place {
    fn of(command: Command, map: Map) -> Self {
        match command.kind() {
            CommandKind::Step(group) if map == Map::Tenxer => Self::Step(group),
            CommandKind::Trigger(_) if map == Map::Default => Self::Inert,
            _ => Self::Top(
                SCOPES
                    .iter()
                    .find(|(scoped, _)| *scoped == command)
                    .map_or(Scope::Window, |(_, scope)| *scope),
            ),
        }
    }
}

/// The surface that matches a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    /// The window dispatcher, which also serves the file chooser's listing.
    Window,
    Preview,
    Reference,
    Search,
    Chooser,
    Completion,
    TrashDialog,
}

/// Commands one surface matches; every other command is the window's.
const SCOPES: &[(Command, Scope)] = &[
    (TENXER_MEDIA_MUTE, Scope::Preview),
    (TENXER_MEDIA_PREVIOUS, Scope::Preview),
    (TENXER_MEDIA_NEXT, Scope::Preview),
    (MEDIA_SEEK_BACK_PAGE, Scope::Preview),
    (MEDIA_SEEK_FORWARD_PAGE, Scope::Preview),
    (MEDIA_SEEK_START, Scope::Preview),
    (MEDIA_SEEK_END, Scope::Preview),
    (MEDIA_VOLUME_STEP_UP, Scope::Preview),
    (MEDIA_VOLUME_STEP_DOWN, Scope::Preview),
    (FIND_IN_PREVIEW, Scope::Preview),
    (EXTRACT_PICKED, Scope::Preview),
    (PDF_ZOOM_RESET, Scope::Preview),
    (PREVIOUS_MATCH, Scope::Preview),
    (REFERENCE_CATEGORIES, Scope::Reference),
    (REFERENCE_SEARCH, Scope::Reference),
    (REFERENCE_LIST, Scope::Reference),
    (OPEN_CONTAINING_FOLDER, Scope::Search),
    (NEXT_SEARCH_SOURCE, Scope::Search),
    (PREVIOUS_SEARCH_SOURCE, Scope::Search),
    (CHOOSE_FOLDER, Scope::Chooser),
    (COMPLETE, Scope::Completion),
    (TENXER_DELETE_CONFIRM, Scope::TrashDialog),
];

/// Preview commands only a media preview runs.
const MEDIA: [Command; 9] = [
    TENXER_MEDIA_MUTE,
    TENXER_MEDIA_PREVIOUS,
    TENXER_MEDIA_NEXT,
    MEDIA_SEEK_BACK_PAGE,
    MEDIA_SEEK_FORWARD_PAGE,
    MEDIA_SEEK_START,
    MEDIA_SEEK_END,
    MEDIA_VOLUME_STEP_UP,
    MEDIA_VOLUME_STEP_DOWN,
];

const LISTING_TOO: [Command; 2] = [TENXER_MEDIA_PREVIOUS, TENXER_MEDIA_NEXT];

const EVERY_SURFACE: [Command; 3] = [TEXT_LARGER, TEXT_SMALLER, TEXT_RESET];

/// What a tabbed window's tab strip takes before its panes see the key.
const TAB_STRIP: [Command; 7] = [
    TAB_NEW,
    TAB_CLOSE,
    TAB_REOPEN,
    TAB_NEXT,
    TAB_PREVIOUS,
    TAB_MOVE_LEFT,
    TAB_MOVE_RIGHT,
];

fn under_tab_strip(place: Place) -> bool {
    !matches!(
        place,
        Place::Inert | Place::Top(Scope::Chooser | Scope::Search | Scope::TrashDialog)
    )
}

const CHOOSER_FIRST: &[(Command, Tables)] = &[
    (TENXER_MODE, Tables::Both),
    (CONTEXT_MENU, Tables::Both),
    (ESCAPE, Tables::Both),
    (RENAME, Tables::Default),
    (PROPERTIES, Tables::Both),
    (SEARCH, Tables::Both),
    (FILTER, Tables::Default),
    (LOCATION, Tables::Both),
    (SIDEBAR_FOCUS, Tables::Both),
    (SIDEBAR, Tables::Both),
];

const CHOOSER_SHARED: &[(Command, Tables)] = &[
    (THUMBNAILS_LARGER, Tables::Default),
    (THUMBNAILS_SMALLER, Tables::Default),
    (THUMBNAILS_RESET, Tables::Both),
    (PREVIEW, Tables::Default),
    (NEW_FOLDER, Tables::Both),
    (SELECT_ALL, Tables::Both),
    (REFRESH, Tables::Both),
    (HIDDEN_FILES, Tables::Default),
    (MOVE_TO_TRASH, Tables::Default),
    (DELETE_PERMANENTLY, Tables::Default),
    (VIEW_COLUMNS, Tables::Both),
    (VIEW_ICONS, Tables::Both),
    (VIEW_LIST, Tables::Both),
    (HISTORY_BACK, Tables::Default),
    (HISTORY_FORWARD, Tables::Default),
    (PARENT_FOLDER, Tables::Both),
    (HOME_FOLDER, Tables::Both),
];

fn chooser_declines(command: Command) -> bool {
    [OPEN_IN_NEW_TAB, OPEN_IN_NEW_WINDOW, COPY_PATH].contains(&command)
        || DIRECT_IN_TENXER.contains(&command)
}

const CHOOSER_REFUSES: [Command; 5] = [COPY, CUT, PASTE, ADD_TO_SHELF, OPEN_SHELF];

const TENXER_PASSES: &[Command] = &[
    LOCATION,
    SIDEBAR,
    SIDEBAR_FOCUS,
    CONTEXT_MENU,
    PROPERTIES,
    COPY,
    CUT,
    PASTE,
    OPEN_SHELF,
    HOME_FOLDER,
    COPY_PATH,
    VIEW_COLUMNS,
    VIEW_ICONS,
    VIEW_LIST,
    THUMBNAILS_LARGER,
    THUMBNAILS_SMALLER,
    THUMBNAILS_RESET,
    NEW_FOLDER,
    NEW_FOLDER_WITH_SELECTION,
    REFRESH,
    SEARCH,
    SETTINGS,
    UNDO,
    REDO,
    FOCUS_NEXT,
    FOCUS_PREVIOUS,
    TAB_CLOSE,
    TAB_REOPEN,
    TAB_NEXT,
    TAB_PREVIOUS,
    TAB_MOVE_LEFT,
    TAB_MOVE_RIGHT,
    MEDIA_PLAY_PAUSE,
    MEDIA_SEEK_BACK,
    MEDIA_SEEK_FORWARD,
    MEDIA_VOLUME_UP,
    MEDIA_VOLUME_DOWN,
    MEDIA_MUTE,
    MEDIA_PREVIOUS,
    MEDIA_NEXT,
];

const KNOWN_OVERLAPS: &[(Command, Command)] = &[(PAGE_UP, TAB_PREVIOUS), (PAGE_DOWN, TAB_NEXT)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tables {
    Both,
    /// Stages that read the default table in both modes.
    Default,
}

impl Tables {
    fn include(self, map: Map) -> bool {
        self == Self::Both || map == Map::Default
    }
}

const SHIFT: Modifiers = Modifiers::SHIFT_MASK;
const SUPER: Modifiers = Modifiers::SUPER_MASK;
const SHIFT_SUPER: Modifiers = SHIFT.union(SUPER);
const DELETE_HELD: Modifiers = Modifiers::CONTROL_MASK
    .union(Modifiers::ALT_MASK)
    .union(SUPER);

const TOLERATED: &[(Command, Modifiers, Tables)] = &[
    (REFRESH, SHORTCUT_MODIFIERS, Tables::Both),
    (REFERENCE, SHORTCUT_MODIFIERS, Tables::Default),
    (PROPERTIES, SUPER, Tables::Both),
    (CHOOSE_FOLDER, SUPER, Tables::Both),
    (PREVIEW, SHIFT_SUPER, Tables::Default),
    (OPEN_IN_NEW_TAB, SHIFT, Tables::Both),
    (PAGE_UP, SUPER, Tables::Default),
    (PAGE_DOWN, SUPER, Tables::Default),
    (GO_PROMPT, SHIFT, Tables::Both),
    (MOVE_TO_TRASH, DELETE_HELD, Tables::Default),
    (DELETE_PERMANENTLY, DELETE_HELD, Tables::Default),
    (COMPLETE, SHIFT, Tables::Both),
];

/// Modifiers tolerated only when matching one of the command's shipped defaults.
const TOLERATED_ON_DEFAULTS: &[(Command, Modifiers, Tables)] = &[
    (HISTORY_BACK, SHIFT, Tables::Default),
    (HISTORY_FORWARD, SHIFT, Tables::Default),
    (PARENT_FOLDER, SHIFT, Tables::Both),
    (HOME_FOLDER, SHIFT, Tables::Both),
];

/// Commands a stage matches while a text field has focus.
const IN_TEXT_FIELDS: &[Command] = &[
    ESCAPE,
    ENTER,
    FOCUS_NEXT,
    FOCUS_PREVIOUS,
    UP,
    DOWN,
    LEFT,
    RIGHT,
    COMPLETE,
    TEXT_LARGER,
    TEXT_SMALLER,
    TEXT_RESET,
    THUMBNAILS_RESET,
    TENXER_MODE,
    SETTINGS,
    TAB_NEW,
    TAB_CLOSE,
    TAB_REOPEN,
    TAB_NEXT,
    TAB_PREVIOUS,
    TAB_MOVE_LEFT,
    TAB_MOVE_RIGHT,
    REFERENCE_CATEGORIES,
    REFERENCE_SEARCH,
    REFERENCE_LIST,
    PREVIOUS_MATCH,
    OPEN_CONTAINING_FOLDER,
    NEXT_SEARCH_SOURCE,
    PREVIOUS_SEARCH_SOURCE,
    LOCATION,
    SIDEBAR_FOCUS,
    SIDEBAR,
    NEW_FOLDER,
    NEW_FOLDER_WITH_SELECTION,
    REFRESH,
    SEARCH,
    VIEW_COLUMNS,
    VIEW_ICONS,
    VIEW_LIST,
    REFERENCE,
    HOME_FOLDER,
    JUMP_TO_FOLDER,
    ARROW_SCOPE,
];

const IN_DEFAULT_TEXT_FIELDS: &[Command] = &[
    TERMINAL,
    RENAME,
    FILTER,
    HIDDEN_FILES,
    THUMBNAILS_LARGER,
    THUMBNAILS_SMALLER,
    FIND_IN_PREVIEW,
    PREVIEW,
];

const READ_UNBOUND: &[(Command, Map)] = &[(COPY_PATH, Map::Tenxer)];

const SELECTION_KEYS: [Binding; 9] = [
    SELECTION_TOGGLE,
    EXTEND_UP,
    EXTEND_DOWN,
    EXTEND_LEFT,
    EXTEND_RIGHT,
    EXTEND_PAGE_UP,
    EXTEND_PAGE_DOWN,
    EXTEND_TO_FIRST,
    EXTEND_TO_LAST,
];

const TEXT_FIELD_KEYS: [Binding; 14] = [
    Binding::ctrl(Key::a),
    Binding::ctrl_shift(Key::a),
    Binding::ctrl(Key::c),
    Binding::ctrl(Key::x),
    Binding::ctrl(Key::v),
    Binding::ctrl(Key::z),
    Binding::ctrl_shift(Key::z),
    Binding::ctrl(Key::BackSpace),
    Binding::ctrl(Key::Delete),
    Binding::ctrl(Key::period),
    Binding::ctrl(Key::semicolon),
    Binding::shift(Key::Delete),
    Binding::ctrl(Key::Insert),
    Binding::shift(Key::Insert),
];

const IM_SWITCH_KEYS: [Binding; 2] = [Binding::ctrl(Key::space), Binding::new(Key::space, SUPER)];

/// One binding of one command, in the table being checked.
#[derive(Clone, Copy, Debug)]
struct Side {
    command: Command,
    place: Place,
    binding: Binding,
    map: Map,
}

impl Side {
    /// A structural command's binding other than its canonical key.
    fn is_alias(self) -> bool {
        self.command
            .canonical()
            .is_some_and(|canonical| canonical != self.binding)
    }

    /// The binding with the modifiers some surface also accepts held.
    fn widened(self) -> Binding {
        let tolerated = if self.command.canonical().is_none() {
            self.tolerated_by_surfaces()
        } else if self.tolerates_any_modifiers() {
            SHORTCUT_MODIFIERS
        } else {
            Modifiers::empty()
        };
        self.binding
            .ignoring(tolerated.difference(self.binding.modifiers()))
    }

    fn tolerates_any_modifiers(self) -> bool {
        let untyped_alias = self.is_alias() && !self.binding.is_typed();
        // `ESCAPE_ANY` reads physical Escape with any modifiers.
        let physical_escape = self.command == ESCAPE && self.binding.key() == Key::Escape;
        untyped_alias || physical_escape
    }

    fn tolerated_by_surfaces(self) -> Modifiers {
        let from = |entries: &[(Command, Modifiers, Tables)]| {
            entries
                .iter()
                .filter(|(command, _, tables)| *command == self.command && tables.include(self.map))
                .fold(Modifiers::empty(), |held, (_, modifiers, _)| {
                    held.union(*modifiers)
                })
        };
        let on_all = from(TOLERATED);
        if self.command.defaults(self.map).contains(&self.binding) {
            on_all.union(from(TOLERATED_ON_DEFAULTS))
        } else {
            on_all
        }
    }
}

fn compare_with_table(keymap: &Keymap, mine: Side, findings: &mut Findings) {
    for other in registry().filter(|other| *other != mine.command && !no_path(*other, mine.map)) {
        let place = Place::of(other, mine.map);
        for binding in entry(keymap, mine.map, other) {
            let theirs = Side {
                command: other,
                place,
                binding,
                map: mine.map,
            };
            if never_matches(theirs) {
                continue;
            }
            if let Some(kind) = conflict(mine, theirs) {
                findings.add(kind);
            }
        }
    }
}

fn entry(keymap: &Keymap, map: Map, command: Command) -> Vec<Binding> {
    let mut bindings = keymap.bindings(map, command).to_vec();
    if command != alias::FALLBACK {
        return bindings;
    }
    if let Some(canonical) = command.canonical()
        && !bindings.contains(&canonical)
    {
        bindings.push(canonical);
    }
    bindings
}

fn conflict(mine: Side, theirs: Side) -> Option<Kind> {
    let exact = overlaps(mine.binding, theirs.binding);
    if !exact && !overlaps(mine.widened(), theirs.widened()) {
        return None;
    }
    let clash = Clash {
        mine,
        theirs,
        exact,
    };
    let other = theirs.command;
    match (mine.place, theirs.place) {
        (Place::Inert, _) | (_, Place::Inert) => None,
        (Place::Step(group), Place::Step(theirs)) => {
            (group == theirs).then_some(clash.duplicate_or_overlap())
        }
        (Place::Step(group), Place::Top(_)) => step_against(exact, group, other, other),
        (Place::Top(_), Place::Step(group)) => step_against(exact, group, mine.command, other),
        (Place::Top(scope), Place::Top(theirs_scope)) => clash.top_level(scope, theirs_scope),
    }
}

#[derive(Clone, Copy)]
struct Clash {
    mine: Side,
    theirs: Side,
    exact: bool,
}

impl Clash {
    fn duplicate_or_overlap(self) -> Kind {
        if self.exact {
            Kind::Duplicate(self.theirs.command)
        } else {
            Kind::ContextOverlap(self.theirs.command)
        }
    }

    /// Two top-level commands, on the surfaces `scope` and `theirs_scope`.
    fn top_level(self, scope: Scope, theirs_scope: Scope) -> Option<Kind> {
        let (command, other) = (self.mine.command, self.theirs.command);
        if self.exact && self.media_reads_first() {
            return Some(Kind::Duplicate(other));
        }
        let same_surface = scope == theirs_scope;
        let across_surfaces = self.exact && !same_surface;
        if across_surfaces && self.either_runs_first() {
            return Some(Kind::Duplicate(other));
        }
        let aliased = self.mine.is_alias() || self.theirs.is_alias();
        if !self.shared(scope, theirs_scope) && !aliased {
            return None;
        }
        let same_key_here = self.exact && same_surface;
        if !same_key_here || known_overlap(command, other) {
            return Some(Kind::ContextOverlap(other));
        }
        Some(match (other.kind(), is_trigger(command)) {
            (CommandKind::Trigger(group), false) => Kind::ShadowsChordGroup(group),
            _ => Kind::Duplicate(other),
        })
    }

    fn media_reads_first(self) -> bool {
        media_reads_first(self.mine, self.theirs.command)
            || media_reads_first(self.theirs, self.mine.command)
    }

    fn either_runs_first(self) -> bool {
        let (command, other, map) = (self.mine.command, self.theirs.command, self.mine.map);
        runs_first(command, other, map) || runs_first(other, command, map)
    }

    /// Whether either command also reads keys on the other's surface.
    fn shared(self, scope: Scope, theirs_scope: Scope) -> bool {
        let (command, other, map) = (self.mine.command, self.theirs.command, self.mine.map);
        scope == theirs_scope
            || also_on(command, theirs_scope, map)
            || also_on(other, scope, map)
            || zoom_and_text_size(command, other)
    }
}

/// A chord step against a top-level command on the same key.
fn step_against(exact: bool, group: Group, top: Command, other: Command) -> Option<Kind> {
    if !exact {
        // A tolerated variant of the step, such as Shift with the Go prompt's.
        reads_before_steps(top).then_some(Kind::ContextOverlap(other))
    } else if reads_before_steps(top) {
        Some(Kind::Duplicate(other))
    } else {
        // A focused document resets its zoom over the Go chord the preview arms.
        (group == Group::Go && top == PDF_ZOOM_RESET).then_some(Kind::ContextOverlap(other))
    }
}

fn reads_before_steps(command: Command) -> bool {
    TAB_STRIP.contains(&command)
        || EVERY_SURFACE.contains(&command)
        || [REFERENCE, TENXER_MODE, SETTINGS, ESCAPE].contains(&command)
}

/// Whether `first` takes the key before `second`'s surface sees it.
fn runs_first(first: Command, second: Command, map: Map) -> bool {
    let second_place = Place::of(second, map);
    reads_on_every_surface(first, second, second_place)
        || reference_reads_first(first, second, second_place)
        || (second == CHOOSE_FOLDER && chooser_reads_first(first, map))
}

/// Text size and the tab strip read before the surfaces under them.
fn reads_on_every_surface(first: Command, second: Command, second_place: Place) -> bool {
    let text_size = EVERY_SURFACE.contains(&first) && second != PDF_ZOOM_RESET;
    let tab_strip = TAB_STRIP.contains(&first) && under_tab_strip(second_place);
    text_size || tab_strip
}

fn reference_reads_first(first: Command, second: Command, second_place: Place) -> bool {
    let reference = second_place == Place::Top(Scope::Reference);
    if first == REFERENCE {
        reference || MEDIA.contains(&second)
    } else {
        first == ESCAPE && reference
    }
}

/// Whether `first` takes the key before the file chooser's folder accept.
fn chooser_reads_first(first: Command, map: Map) -> bool {
    listed(CHOOSER_FIRST, first, map) || (map == Map::Tenxer && tenxer_claims_in_chooser(first))
}

/// Whether the 10xer stage claims a window command's key in a chooser.
fn tenxer_claims_in_chooser(command: Command) -> bool {
    let window_command = Place::of(command, Map::Tenxer) == Place::Top(Scope::Window);
    let claimed = !TENXER_PASSES.contains(&command) || CHOOSER_REFUSES.contains(&command);
    window_command && claimed && !chooser_declines(command)
}

/// Whether `command`, outside `scope`, also reads keys there.
fn also_on(command: Command, scope: Scope, map: Map) -> bool {
    match scope {
        Scope::Window => map == Map::Tenxer && LISTING_TOO.contains(&command),
        // The window's commands still run while the preview owns the keys.
        Scope::Preview => Place::of(command, map) == Place::Top(Scope::Window),
        Scope::Chooser => {
            listed(CHOOSER_FIRST, command, map)
                || listed(CHOOSER_SHARED, command, map)
                || (map == Map::Tenxer
                    && Place::of(command, map) == Place::Top(Scope::Window)
                    && !chooser_declines(command))
        }
        _ => false,
    }
}

/// A focused document resets its zoom before text size reads the key.
fn zoom_and_text_size(first: Command, second: Command) -> bool {
    [(first, second), (second, first)]
        .iter()
        .any(|(zoom, text)| *zoom == PDF_ZOOM_RESET && EVERY_SURFACE.contains(text))
}

fn listed(table: &[(Command, Tables)], command: Command, map: Map) -> bool {
    table
        .iter()
        .any(|(listed, tables)| *listed == command && tables.include(map))
}

fn is_trigger(command: Command) -> bool {
    matches!(command.kind(), CommandKind::Trigger(_))
}

fn known_overlap(first: Command, second: Command) -> bool {
    KNOWN_OVERLAPS
        .iter()
        .any(|pair| *pair == (first, second) || *pair == (second, first))
}

pub fn no_path(command: Command, map: Map) -> bool {
    command.defaults(map).is_empty()
        && !is_trigger(command)
        && !direct_commands(map).contains(&command)
        && !READ_UNBOUND.contains(&(command, map))
        && !(map == Map::Default && CUSTOM_ACTIONS.contains(&command))
}

fn never_matches(side: Side) -> bool {
    // The focused 10xer listing keeps typed keys from what its stage leaves to
    // later ones, the folder accept included. Thumbnail size reads first.
    let typed_past_tenxer_stage = side.map == Map::Tenxer
        && side.binding.is_typed()
        && (side.command == CHOOSE_FOLDER
            || (TENXER_PASSES.contains(&side.command)
                && ![THUMBNAILS_LARGER, THUMBNAILS_SMALLER, THUMBNAILS_RESET]
                    .contains(&side.command)));
    side.place == Place::Inert || shift_is_consumed(side.binding) || typed_past_tenxer_stage
}

fn fixed_key(side: Side) -> Option<Fixed> {
    if under_tab_strip(side.place) && in_digits(side.binding, TAB_NUMBERS) {
        return Some(Fixed::Digits(TAB_NUMBERS));
    }
    match side.place {
        Place::Step(group) => step_digits(group)
            .filter(|digits| in_digits(side.binding, *digits))
            .map(Fixed::Digits),
        Place::Top(scope) => fixed_top_level_key(side, scope),
        Place::Inert => None,
    }
}

/// The digit range an armed chord reads besides its steps.
fn step_digits(group: Group) -> Option<Digits> {
    match group {
        Group::Go => Some(PIN_NUMBERS),
        Group::Actions => Some(ACTIONS_NUMBERS),
        Group::Tabs => Some(TAB_CHORD_NUMBERS),
        Group::Shelf | Group::CopyAs | Group::Sort | Group::BookmarkSet | Group::BookmarkGo => None,
    }
}

fn fixed_top_level_key(side: Side, scope: Scope) -> Option<Fixed> {
    let binding = side.binding;
    let tenxer_listing = scope == Scope::Window && side.map == Map::Tenxer;
    if scope != Scope::TrashDialog && overlaps(binding, BACKSPACE_HELD) {
        Some(Fixed::Backspace)
    } else if tenxer_listing && overlaps(binding, SPACE) {
        Some(Fixed::SelectionToggle)
    } else if MEDIA.contains(&side.command) && media_key_first(side) {
        Some(Fixed::MediaKeys)
    } else {
        None
    }
}

fn media_key_first(side: Side) -> bool {
    let seeks_after = |commands: &[Command]| commands.contains(&side.command);
    overlaps(side.binding, SPACE)
        || ([PAGE_UP_KEY, PAGE_DOWN_KEY].contains(&side.binding)
            && seeks_after(&[
                MEDIA_SEEK_START,
                MEDIA_SEEK_END,
                MEDIA_VOLUME_STEP_UP,
                MEDIA_VOLUME_STEP_DOWN,
            ]))
        || (side.binding == HOME_KEY
            && seeks_after(&[MEDIA_SEEK_END, MEDIA_VOLUME_STEP_UP, MEDIA_VOLUME_STEP_DOWN]))
        || (side.binding == END_KEY && seeks_after(&[MEDIA_VOLUME_STEP_UP, MEDIA_VOLUME_STEP_DOWN]))
}

fn media_reads_first(first: Side, media: Command) -> bool {
    if first.map != Map::Tenxer || !MEDIA.contains(&media) {
        return false;
    }
    let typed = first.binding.is_typed();
    let seeks = !LISTED_BEFORE_SEEKING.contains(&media);
    if [UP, DOWN].contains(&first.command) {
        !typed
    } else if first.command == LEFT {
        first.is_alias() || seeks
    } else if first.command == RIGHT {
        !typed && seeks
    } else {
        [
            ESCAPE,
            FOCUS_NEXT,
            FOCUS_PREVIOUS,
            PREVIEW,
            SCROLL_PREVIEW_DOWN,
            SCROLL_PREVIEW_UP,
            TENXER_MODE,
        ]
        .contains(&first.command)
    }
}

/// Media commands a media preview reads before it seeks on left and right.
const LISTED_BEFORE_SEEKING: [Command; 3] =
    [TENXER_MEDIA_MUTE, TENXER_MEDIA_PREVIOUS, TENXER_MEDIA_NEXT];

/// Backspace's roles also accept Shift and Super held.
const BACKSPACE_HELD: Binding = BACKSPACE.ignoring(SHIFT_SUPER);

fn in_digits(binding: Binding, digits: Digits) -> bool {
    let compared = SHORTCUT_MODIFIERS
        .difference(digits.ignored())
        .difference(binding.ignored);
    digit_value(binding.key).is_some_and(|digit| digits.contains(digit))
        && binding.modifiers & compared == digits.modifiers() & compared
}

fn shift_is_consumed(binding: Binding) -> bool {
    binding.modifiers().contains(SHIFT) && is_symbol(binding.key())
}

fn is_symbol(key: Key) -> bool {
    key.to_unicode().is_some_and(|character| {
        !character.is_control() && !character.is_alphanumeric() && character != ' '
    })
}

fn sort_step(binding: Binding) -> Option<Kind> {
    if binding.modifiers().contains(SHIFT) {
        Some(Kind::ShiftedSortStep)
    } else if digit_value(binding.key()).is_some() || is_symbol(binding.key()) {
        Some(Kind::SortStepCannotReverse)
    } else {
        None
    }
}

fn acts_in_text_fields(command: Command, map: Map) -> bool {
    IN_TEXT_FIELDS.contains(&command)
        || (map == Map::Default && IN_DEFAULT_TEXT_FIELDS.contains(&command))
}

/// Zhuyin, Array30 and Boshiamy start syllables on these without Shift.
fn starts_a_syllable(binding: Binding) -> bool {
    const KEYS: [Key; 8] = [
        Key::minus,
        Key::comma,
        Key::period,
        Key::slash,
        Key::semicolon,
        Key::apostrophe,
        Key::bracketleft,
        Key::bracketright,
    ];
    binding.modifiers().is_empty()
        && (digit_value(binding.key()).is_some() || KEYS.contains(&binding.key()))
}

fn is_mnemonic(binding: Binding) -> bool {
    binding.modifiers().contains(Modifiers::ALT_MASK)
        && !binding
            .modifiers()
            .intersects(Modifiers::CONTROL_MASK | SUPER)
        && binding
            .key()
            .to_unicode()
            .is_some_and(|character| character.is_ascii_alphabetic())
}

fn overlaps(first: Binding, second: Binding) -> bool {
    let same_key = match (digit_value(first.key), digit_value(second.key)) {
        (Some(first), Some(second)) => first == second,
        (None, None) => first.key == second.key,
        _ => false,
    };
    let compared = SHORTCUT_MODIFIERS
        .difference(first.ignored)
        .difference(second.ignored);
    same_key && first.modifiers & compared == second.modifiers & compared
}

#[cfg(test)]
mod tests;
