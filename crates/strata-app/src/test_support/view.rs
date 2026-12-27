// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::{Key, KeyEvent, Mods, WheelEvent};
use serde_json::Value;
use strata_components::{collection::element::row_key, contract::EntryId};
use strata_core::model::Location;

use super::{PATIENCE, hosted_after, hosted_on, send_key};
use crate::{App, host::offscreen::Offscreen, slots::Entry};

fn settings_file() -> PathBuf {
    strata_core::storage::config_directory().join("settings.toml")
}

/// Saves `mode` as the view to show, and `more` after it: lines of `settings.toml`.
fn save_mode(mode: &str, more: &str) {
    let file = settings_file();
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("settings folder");
    let saved =
        format!("mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"{mode}\"\n{more}");
    std::fs::write(file, saved).expect("settings");
}

/// Runs the test `name` of `module` in a window whose saved `browser_mode` is `mode`.
pub(crate) fn hosted_in(module: &str, mode: &'static str, name: &str, run: impl FnOnce(Offscreen)) {
    hosted_with(module, mode, String::new(), name, run);
}

/// [`hosted_in`], with `more` saved too: lines of `settings.toml`.
pub(crate) fn hosted_with(
    module: &str,
    mode: &'static str,
    more: String,
    name: &str,
    run: impl FnOnce(Offscreen),
) {
    hosted_after(module, name, move || save_mode(mode, &more), run);
}

/// A test on a window made of the table `parts`, with `mode` saved as the view to show.
pub(crate) fn hosted_over_in(
    (module, name): (&str, &str),
    mode: &'static str,
    parts: fn() -> Vec<Entry<App>>,
    run: impl FnOnce(Offscreen),
) {
    let host = |ui, settings| Offscreen::with_parts(parts().leak(), ui, settings);
    hosted_on((module, name, &[]), move || save_mode(mode, ""), host, run);
}

/// Runs the test `name` of `module` in `mode` with a custom [`strata_fs::services::FileSource`].
pub(crate) fn hosted_in_with_source(
    (module, name): (&str, &str),
    mode: &'static str,
    source: impl FnOnce() -> std::rc::Rc<dyn strata_fs::services::FileSource>,
    run: impl FnOnce(Offscreen),
) {
    hosted_on_with_source_and_settings((module, name), mode, String::new(), source, run);
}

/// [`hosted_in_with_source`], with extra `settings.toml` lines saved too.
pub(crate) fn hosted_on_with_source_and_settings(
    (module, name): (&str, &str),
    mode: &'static str,
    more: String,
    source: impl FnOnce() -> std::rc::Rc<dyn strata_fs::services::FileSource>,
    run: impl FnOnce(Offscreen),
) {
    hosted_on(
        (module, name, &[]),
        move || save_mode(mode, &more),
        |ui, settings| Offscreen::with_source(source(), ui, settings),
        run,
    );
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Shape {
    pub(crate) described: &'static str,
    pub(crate) list: &'static str,
    pub(crate) entry: &'static str,
}

/// A view as assistive technology hears it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    /// The group around the list: its name and description.
    pub(crate) pane: Option<[String; 2]>,
    /// The list: its name and description.
    pub(crate) list: Option<[String; 2]>,
    /// Each entry's name and description.
    pub(crate) entries: Vec<[String; 2]>,
    pub(crate) selected: Vec<String>,
    /// The list's active descendant: where the keyboard is.
    pub(crate) focused: Option<String>,
    /// The list itself has the keyboard.
    pub(crate) keyboard: bool,
    /// The labels the list draws outside its entries: a status in place of entries.
    pub(crate) texts: Vec<String>,
}

impl Seen {
    pub(crate) fn names(&self) -> Vec<&str> {
        self.entries.iter().map(|[name, _]| name.as_str()).collect()
    }
}

pub(crate) fn text(node: &Value, field: &str) -> String {
    node[field].as_str().unwrap_or_default().to_owned()
}

fn heard(node: &Value) -> [String; 2] {
    [text(node, "name"), text(node, "description")]
}

fn find<'a>(node: &'a Value, wanted: &dyn Fn(&Value) -> bool, found: &mut Vec<&'a Value>) {
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if wanted(child) {
            found.push(child);
        }
        find(child, wanted, found);
    }
}

pub(crate) fn all<'a>(node: &'a Value, wanted: &dyn Fn(&Value) -> bool) -> Vec<&'a Value> {
    let mut found = Vec::new();
    find(node, wanted, &mut found);
    found
}

fn has_state(node: &Value, state: &str) -> bool {
    let states = node["states"].as_array();
    states.is_some_and(|states| states.iter().any(|held| held == state))
}

pub(super) fn keyed_as_entry(node: &Value) -> bool {
    let key = node["key"].as_str().unwrap_or_default();
    let id = key
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .parse();
    id.is_ok_and(|id| row_key(EntryId::new(id)) == key)
}

/// The labels under `node` that are not in an entry: what the list draws besides its rows.
fn outside_entries(node: &Value, shape: Shape) -> Vec<&Value> {
    let mut found = Vec::new();
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if child["role"] == shape.entry && keyed_as_entry(child) {
            continue;
        }
        if child["role"] == "label" {
            found.push(child);
        }
        found.extend(outside_entries(child, shape));
    }
    found
}

fn pane_and_list(tree: &Value, shape: Shape) -> Option<(&Value, &Value)> {
    let pane = all(tree, &|node| node["description"] == shape.described)
        .into_iter()
        .next()?;
    let list = all(pane, &|node| node["role"] == shape.list)
        .into_iter()
        .next()?;
    Some((pane, list))
}

pub(crate) fn seen(host: &Offscreen, shape: Shape) -> Seen {
    let tree = host.tree();
    let Some((pane, list)) = pane_and_list(&tree, shape) else {
        return Seen::default();
    };
    let entries = all(list, &|node| {
        node["role"] == shape.entry && keyed_as_entry(node)
    });
    let active = &list["activeDescendant"];
    Seen {
        pane: Some(heard(pane)),
        list: Some(heard(list)),
        entries: entries.iter().map(|entry| heard(entry)).collect(),
        selected: entries
            .iter()
            .filter(|entry| has_state(entry, "selected"))
            .map(|entry| text(entry, "name"))
            .collect(),
        focused: entries
            .iter()
            .find(|entry| entry["key"] == *active)
            .map(|entry| text(entry, "name")),
        keyboard: has_state(list, "focused"),
        texts: outside_entries(list, shape)
            .iter()
            .map(|label| text(label, "name"))
            .collect(),
    }
}

/// Turns the host until neither GLib nor Rune has anything ready, landing each motion.
pub(crate) fn idle(host: &mut Offscreen) {
    while host.turn() {
        host.settle_all();
    }
}

pub(crate) fn wait(
    host: &mut Offscreen,
    shape: Shape,
    what: &str,
    done: impl Fn(&Seen) -> bool,
) -> Seen {
    let reached = host.run_until(PATIENCE, |host| done(&seen(host, shape)));
    let seen = seen(host, shape);
    assert!(reached, "waited for {what}; the tree shows {seen:#?}");
    seen
}

fn shown_in(folder: &Path) -> usize {
    let entries = std::fs::read_dir(folder).expect("a folder to read");
    entries
        .filter_map(Result::ok)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .count()
}

pub(crate) fn open(host: &mut Offscreen, shape: Shape, folder: &Path) -> Seen {
    let location = Location::local(folder);
    host.app().open(location.clone());
    let count = shown_in(folder);
    // Rows far outside the viewport are not in the tree, so count what the browser loaded.
    let loaded = host.run_until(PATIENCE, |host| {
        let browser = host.app().browser();
        browser.active_location().as_ref() == Some(&location)
            && browser.active_depth().is_some_and(|depth| {
                browser.with_column_entries(depth, |entries| {
                    entries.iter().filter(|entry| !entry.is_hidden).count()
                }) == Some(count)
            })
    });
    assert!(loaded, "waited for the folder's whole listing");
    idle(host);
    seen(host, shape)
}

/// Feeds the host a key with its modifiers held, as a keyboard sends one.
pub(crate) fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    idle(host);
}

pub(crate) fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

/// What the browser holds: the names it has selected, and its focused entry's.
pub(crate) fn browser_holds(host: &Offscreen) -> (Vec<String>, Option<String>) {
    let browser = host.app().browser();
    let selected = browser.selected_entries();
    let selected = selected.into_iter().map(|entry| entry.display_name);
    let focused = browser.focused_entry().map(|entry| entry.display_name);
    (selected.collect(), focused)
}

pub(crate) fn assert_browser_agrees(host: &Offscreen, shape: Shape, after: &str) {
    let seen = seen(host, shape);
    assert_eq!(
        browser_holds(host),
        (seen.selected, seen.focused),
        "after {after}"
    );
}

pub(crate) fn field(host: &Offscreen) -> Option<(String, bool)> {
    let tree = host.tree();
    let fields = all(&tree, &|node| node["role"] == "text-input");
    let field = fields.first()?;
    Some((text(field, "value"), has_state(field, "focused")))
}

/// The middle of the entry named `name`, in window points.
fn middle_of(host: &Offscreen, shape: Shape, name: &str) -> (f32, f32) {
    let tree = host.tree();
    let entries = all(&tree, &|node| {
        node["role"] == shape.entry && node["name"] == name && keyed_as_entry(node)
    });
    let bounds = &entries.first().expect("the entry")["bounds"];
    let at = |index: usize| bounds[index].as_f64().expect("a bound");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let middle = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
    middle
}

/// A point of the view's list below its entries, in window points.
fn blank_of(host: &Offscreen, shape: Shape) -> (f32, f32) {
    let tree = host.tree();
    let (_, list) = pane_and_list(&tree, shape).expect("the view's list");
    let bounds = &list["bounds"];
    let at = |index: usize| bounds[index].as_f64().expect("a bound");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let blank = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) - 8.0) as f32);
    blank
}

/// A right-click at `(x, y)`, and the name of the menu it opens.
pub(crate) fn right_click_at(host: &mut Offscreen, (x, y): (f32, f32)) -> Option<String> {
    let runtime = host.runtime();
    runtime.secondary_down(x, y);
    runtime.secondary_up(x, y);
    idle(host);
    open_menu(host)
}

/// The entries in view. Rune also mounts rows outside it, as many as its idle frames got to.
pub(crate) fn drawn(host: &Offscreen) -> Vec<String> {
    let tree = host.tree();
    let edge = |node: &Value, index: usize| node["bounds"][index].as_f64().expect("a bound");
    let window = edge(&tree, 1)..edge(&tree, 1) + edge(&tree, 3);
    let entries = all(&tree, &keyed_as_entry);
    entries
        .iter()
        .filter(|entry| {
            let top = edge(entry, 1);
            top < window.end && top + edge(entry, 3) > window.start
        })
        .map(|entry| text(entry, "name"))
        .collect()
}

pub(crate) fn top_of_first(host: &Offscreen) -> Option<f64> {
    let tree = host.tree();
    let entries = all(&tree, &keyed_as_entry);
    entries.first()?["bounds"][1].as_f64()
}

/// Where the first entry is drawn now: its centre, to point a wheel at.
fn first_entry_centre(host: &Offscreen) -> (f32, f32) {
    let tree = host.tree();
    let entries = all(&tree, &keyed_as_entry);
    let bounds = &entries.first().expect("an entry")["bounds"];
    let at = |index: usize| bounds[index].as_f64().expect("a bound");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let centre = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
    centre
}

/// The entry drawn nearest the window's middle: its name, and its own middle.
pub(crate) fn middle_entry(host: &Offscreen) -> (String, (f32, f32)) {
    let tree = host.tree();
    let at = |node: &Value, index: usize| node["bounds"][index].as_f64().expect("a bound");
    let half = at(&tree, 3) / 2.0;
    let centre = |node: &Value| at(node, 1) + at(node, 3) / 2.0;
    let entry = all(&tree, &keyed_as_entry)
        .into_iter()
        .min_by(|a, b| {
            (centre(a) - half)
                .abs()
                .total_cmp(&(centre(b) - half).abs())
        })
        .expect("an entry");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let middle = (
        (at(entry, 0) + at(entry, 2) / 2.0) as f32,
        centre(entry) as f32,
    );
    (text(entry, "name"), middle)
}

/// Turns the wheel `turns` times by `dy` points, over where the first entry is drawn now.
pub(crate) fn wheel(host: &mut Offscreen, dy: f32, turns: usize) {
    let (x, y) = first_entry_centre(host);
    for _ in 0..turns {
        host.runtime().wheel(x, y, dy);
        idle(host);
    }
}

pub(crate) fn wheel_held(host: &mut Offscreen, dy: f32, mods: Mods) {
    let (x, y) = first_entry_centre(host);
    host.runtime()
        .wheel_event(WheelEvent::new(0.0, dy).at(x, y).mods(mods));
    idle(host);
}

/// The name of the menu that is open: what it acts on (`menus.rs`).
pub(crate) fn open_menu(host: &Offscreen) -> Option<String> {
    let tree = host.tree();
    let menus = all(&tree, &|node| node["role"] == "menu");
    menus.first().map(|menu| text(menu, "name"))
}

/// A double click on the entry named `name`, as a pointer opens it.
pub(crate) fn double_click(host: &mut Offscreen, shape: Shape, name: &str) {
    let (x, y) = middle_of(host, shape, name);
    let runtime = host.runtime();
    runtime.pointer_move(x, y);
    for _ in 0..2 {
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
    }
    idle(host);
}

/// A right-click on the entry named `name`, and the name of the menu it opens.
pub(crate) fn right_click(host: &mut Offscreen, shape: Shape, name: &str) -> Option<String> {
    let at = middle_of(host, shape, name);
    right_click_at(host, at)
}

pub(crate) fn right_click_blank(host: &mut Offscreen, shape: Shape) -> Option<String> {
    let at = blank_of(host, shape);
    right_click_at(host, at)
}

/// A click on the open menu's item named `name`.
pub(crate) fn choose(host: &mut Offscreen, name: &str) {
    let tree = host.tree();
    let items = all(&tree, &|node| {
        node["role"]
            .as_str()
            .is_some_and(|role| role.starts_with("menu-item"))
            && node["name"] == name
    });
    let bounds = &items.first().expect("the menu item")["bounds"];
    let at = |index: usize| bounds[index].as_f64().expect("a bound");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let (x, y) = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
    let runtime = host.runtime();
    runtime.pointer_move(x, y);
    runtime.pointer_down(x, y);
    runtime.pointer_up(x, y);
    idle(host);
}
