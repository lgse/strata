// SPDX-License-Identifier: MIT

#[cfg(any(test, feature = "test-support"))]
use std::cell::RefCell;
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    rc::Rc,
};

use super::{Binding, KeyPress, Match, Modifiers, Shown, active::active, bindings};

mod matcher;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Map {
    Default,
    Tenxer,
}

impl Map {
    pub fn active() -> Self {
        let tenxer = active().is_some_and(|settings| settings.tenxer_mode());
        if tenxer { Self::Tenxer } else { Self::Default }
    }
}

/// A fixed chord group. Its trigger and steps rebind; the group does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Go,
    CopyAs,
    Sort,
    Actions,
    Basket,
    Tabs,
    BookmarkSet,
    BookmarkGo,
}

impl Group {
    /// The trigger's id and the prefix of each step's id.
    #[cfg(any(test, feature = "test-support"))]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Go => "go",
            Self::CopyAs => "copy_as",
            Self::Sort => "sort",
            Self::Actions => "actions",
            Self::Basket => "basket",
            Self::Tabs => "tabs",
            Self::BookmarkSet => "bookmark_set",
            Self::BookmarkGo => "bookmark_go",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Single,
    Trigger(Group),
    /// Matches only while its group's trigger is pending.
    Step(Group),
    Structural,
}

#[derive(Debug)]
pub struct Spec {
    pub id: &'static str,
    pub kind: Kind,
    /// Ordered bindings; the first is the one menus show.
    pub default: &'static [Binding],
    pub tenxer: &'static [Binding],
}

/// A rebindable action. Two commands are the same when their ids are.
#[derive(Clone, Copy)]
pub struct Command(&'static Spec);

impl PartialEq for Command {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl Eq for Command {}

impl Hash for Command {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.id.hash(state);
    }
}

impl std::fmt::Debug for Command {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Command({})", self.0.id)
    }
}

impl Command {
    pub const fn new(spec: &'static Spec) -> Self {
        Self(spec)
    }

    /// The stable name settings files store.
    pub fn id(self) -> &'static str {
        self.0.id
    }

    pub fn parse(id: &str) -> Option<Self> {
        registry().find(|command| command.id() == id)
    }

    pub fn defaults(self, map: Map) -> &'static [Binding] {
        match map {
            Map::Default => self.0.default,
            Map::Tenxer => self.0.tenxer,
        }
    }

    pub fn kind(self) -> Kind {
        self.0.kind
    }

    /// The key a structural command's alternates are read as.
    pub fn canonical(self) -> Option<Binding> {
        (self.0.kind == Kind::Structural)
            .then(|| self.0.default.first().copied())
            .flatten()
    }

    /// The bindings the active map's table holds, primary first.
    pub fn bindings(self) -> Vec<Binding> {
        self.bindings_in(Map::active())
    }

    pub fn bindings_in(self, map: Map) -> Vec<Binding> {
        active_keymap().bindings(map, self).to_vec()
    }

    /// The binding a menu shows, from the active map.
    pub fn primary(self) -> Option<Binding> {
        self.bindings().first().copied()
    }

    /// Also matches while any of `modifiers` is held, for each binding.
    pub const fn ignoring(self, modifiers: Modifiers) -> Matcher {
        Matcher::new(self).ignoring(modifiers)
    }

    /// Also matches while any of `modifiers` is held, only for this command's shipped defaults.
    pub const fn ignoring_defaults(self, modifiers: Modifiers) -> Matcher {
        Matcher::new(self).ignoring_defaults(modifiers)
    }

    pub const fn in_map(self, map: Map) -> Matcher {
        Matcher::new(self).in_map(map)
    }

    pub const fn alternates(self) -> Matcher {
        Matcher::new(self).alternates()
    }

    pub const fn or_alternates(self) -> Matcher {
        Matcher::new(self).or_alternates()
    }

    pub const fn alternate(self, index: usize) -> Alternate {
        Alternate {
            command: self,
            index,
        }
    }

    pub const fn shown(self) -> Shown {
        Shown::Command(self)
    }
}

impl From<Command> for Matcher {
    fn from(command: Command) -> Self {
        Self::new(command)
    }
}

impl Match for Command {
    fn matches(&self, press: &KeyPress) -> bool {
        Matcher::new(*self).matches(press)
    }
}

/// A command matched in a fixed map, or with extra modifiers tolerated.
#[derive(Clone, Copy, Debug)]
pub struct Matcher {
    command: Command,
    map: Option<Map>,
    ignored: Modifiers,
    ignored_defaults: Modifiers,
    alternates: Alternates,
}

/// Whether a structural matcher also compares the alternates as pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Alternates {
    No,
    Only,
    Also,
}

impl Matcher {
    const fn new(command: Command) -> Self {
        Self {
            command,
            map: None,
            ignored: Modifiers::empty(),
            ignored_defaults: Modifiers::empty(),
            alternates: Alternates::No,
        }
    }

    pub const fn ignoring(self, modifiers: Modifiers) -> Self {
        Self {
            ignored: self.ignored.union(modifiers),
            ..self
        }
    }

    /// Also matches while any of `modifiers` is held, only for this command's shipped defaults.
    pub const fn ignoring_defaults(self, modifiers: Modifiers) -> Self {
        Self {
            ignored_defaults: self.ignored_defaults.union(modifiers),
            ..self
        }
    }

    pub const fn in_map(self, map: Map) -> Self {
        Self {
            map: Some(map),
            ..self
        }
    }

    pub const fn alternates(self) -> Self {
        Self {
            alternates: Alternates::Only,
            ..self
        }
    }

    pub const fn or_alternates(self) -> Self {
        Self {
            alternates: Alternates::Also,
            ..self
        }
    }

    fn ignored_for(&self, map: Map, binding: Binding) -> Modifiers {
        if self.command.defaults(map).contains(&binding) {
            self.ignored.union(self.ignored_defaults)
        } else {
            self.ignored
        }
    }

    fn matches_structural(
        &self,
        press: &KeyPress,
        map: Map,
        canonical: Binding,
        entry: &[Binding],
    ) -> bool {
        let others = || entry.iter().filter(move |binding| **binding != canonical);
        if self.alternates != Alternates::No
            && others().any(|binding| binding.matches_pressed(press))
        {
            return true;
        }
        if self.alternates == Alternates::Only {
            return false;
        }
        let read = canonical.ignoring(self.ignored_for(map, canonical));
        if press.aliased() {
            return read.matches_read(press);
        }
        let has_ignored = !self.ignored.is_empty() || !self.ignored_defaults.is_empty();
        ((entry.contains(&canonical) || self.command == super::alias::FALLBACK)
            && read.matches_read(press))
            || (has_ignored
                && press.aliasing.allows(false)
                && others()
                    .filter(|binding| !binding.is_typed())
                    .any(|binding| {
                        let ignored = self.ignored_for(map, *binding);
                        !ignored.is_empty()
                            && binding
                                .ignoring(ignored.difference(binding.modifiers()))
                                .matches(press)
                    }))
    }
}

impl Match for Matcher {
    fn matches(&self, press: &KeyPress) -> bool {
        let keymap = active_keymap();
        let map = self.map.unwrap_or_else(Map::active);
        let entry = keymap.bindings(map, self.command);
        match self.command.canonical() {
            Some(canonical) => self.matches_structural(press, map, canonical, entry),
            // A binding's own modifiers stay required: Ctrl+R for a command
            // that tolerates any modifier still needs Ctrl. A plain printable
            // key a user added yields to a text field, popover or
            // type-to-search that owns typing, as structural alternates do.
            None => entry.iter().any(|binding| {
                let is_default = self.command.defaults(map).contains(binding);
                let ignored = if is_default {
                    self.ignored.union(self.ignored_defaults)
                } else {
                    self.ignored
                };
                (press.aliasing != super::alias::Aliasing::Untyped
                    || !binding.is_typed()
                    || is_default)
                    && binding
                        .ignoring(ignored.difference(binding.modifiers()))
                        .matches(press)
            }),
        }
    }
}

/// One alternate of a command, by its position in a map's entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alternate {
    command: Command,
    index: usize,
}

impl Alternate {
    pub(super) const fn command(self) -> Command {
        self.command
    }

    pub fn bindings_in(self, map: Map) -> Vec<Binding> {
        let keymap = active_keymap();
        let entry = keymap.bindings(map, self.command);
        if !keymap.overrides(map, self.command) {
            entry.get(self.index).copied().into_iter().collect()
        } else if self.index == 0 {
            entry.to_vec()
        } else {
            Vec::new()
        }
    }

    pub const fn shown(self) -> Shown {
        Shown::Alternate(self)
    }
}

pub fn registry() -> impl Iterator<Item = Command> {
    bindings::entries().filter_map(|entry| match entry {
        bindings::Entry::Command(command) => Some(command),
        bindings::Entry::Binding(_) | bindings::Entry::Digits(_) | bindings::Entry::Letters(_) => {
            None
        }
    })
}

#[derive(Debug)]
pub struct Keymap {
    default: HashMap<Command, Vec<Binding>>,
    tenxer: HashMap<Command, Vec<Binding>>,
}

impl Keymap {
    pub fn defaults() -> Self {
        let table = |map| {
            registry()
                .map(|command| (command, command.defaults(map).to_vec()))
                .collect()
        };
        Self {
            default: table(Map::Default),
            tenxer: table(Map::Tenxer),
        }
    }

    pub fn with(mut self, map: Map, command: Command, bindings: Vec<Binding>) -> Self {
        let table = match map {
            Map::Default => &mut self.default,
            Map::Tenxer => &mut self.tenxer,
        };
        table.insert(command, bindings);
        self
    }

    pub fn overridden<'a>(
        self,
        map: Map,
        entries: impl IntoIterator<Item = (&'a str, &'a toml::Value)>,
        mut rejected: impl FnMut(Rejected<'a>),
    ) -> Self {
        let mut keymap = self;
        for (id, value) in entries {
            if value.is_table() {
                rejected(Rejected::Table(id));
                continue;
            }
            let Some(command) = Command::parse(id) else {
                rejected(Rejected::UnknownCommand(id));
                continue;
            };
            let Some(accelerators) = value.as_array() else {
                rejected(Rejected::NotAList(id));
                continue;
            };
            let bindings = accelerators
                .iter()
                .map(|accelerator| {
                    accelerator
                        .as_str()
                        .and_then(Binding::parse)
                        .ok_or(accelerator)
                })
                .collect::<Result<Vec<_>, _>>();
            match bindings {
                Ok(parsed) => {
                    let mut bindings = Vec::with_capacity(parsed.len());
                    for binding in parsed {
                        if !bindings.contains(&binding) {
                            bindings.push(binding);
                        }
                    }
                    keymap = keymap.with(map, command, bindings);
                }
                Err(accelerator) => rejected(Rejected::Accelerator(id, accelerator)),
            }
        }
        keymap
    }

    pub fn bindings(&self, map: Map, command: Command) -> &[Binding] {
        let table = match map {
            Map::Default => &self.default,
            Map::Tenxer => &self.tenxer,
        };
        table.get(&command).map_or(&[], Vec::as_slice)
    }

    /// Whether `map`'s entry for `command` differs from the shipped one.
    pub fn overrides(&self, map: Map, command: Command) -> bool {
        self.bindings(map, command) != command.defaults(map)
    }
}

/// A saved keymap entry that cannot apply.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rejected<'a> {
    UnknownCommand(&'a str),
    /// An unquoted dotted id such as `go.home`, which TOML reads as a table.
    Table(&'a str),
    NotAList(&'a str),
    Accelerator(&'a str, &'a toml::Value),
}

thread_local! {
    static DEFAULT_KEYMAP: Rc<Keymap> = Rc::new(Keymap::defaults());
    #[cfg(any(test, feature = "test-support"))]
    static TEST_KEYMAP: RefCell<Option<Rc<Keymap>>> = const { RefCell::new(None) };
}

pub fn active_keymap() -> Rc<Keymap> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(keymap) = TEST_KEYMAP.with(|keymap| keymap.borrow().clone()) {
        return keymap;
    }
    active().map_or_else(
        || DEFAULT_KEYMAP.with(Rc::clone),
        |settings| settings.keymap(),
    )
}

#[cfg(any(test, feature = "test-support"))]
pub fn use_keymap(keymap: Keymap) -> KeymapGuard {
    KeymapGuard(TEST_KEYMAP.with(|active| active.replace(Some(Rc::new(keymap)))))
}

#[cfg(any(test, feature = "test-support"))]
#[must_use = "the keymap reverts when the guard drops"]
pub struct KeymapGuard(Option<Rc<Keymap>>);

#[cfg(any(test, feature = "test-support"))]
impl Drop for KeymapGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        TEST_KEYMAP.with(|active| active.replace(previous));
    }
}
