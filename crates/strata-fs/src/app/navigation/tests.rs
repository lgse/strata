// SPDX-License-Identifier: MIT

use std::{ffi::OsString, fmt::Debug};

use super::*;
use crate::{
    model::{EntryKind, MetadataValue},
    services::DirectoryChange,
};

mod change_batch;
mod columns_and_loading;
mod metadata_and_monitor;
mod selection_and_visual;
mod sorting;

const ABC: [&str; 3] = ["alpha", "bravo", "charlie"];
type Focus = Option<(usize, Option<usize>)>;

fn loc(p: &str) -> Location {
    Location::local(p)
}

fn named(path: &str, name: &str) -> FileEntry {
    FileEntry {
        thumbnail_path: None,
        location: loc(path),
        native_name: OsString::from(name),
        display_name: name.into(),
        kind: EntryKind::Directory,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        is_hidden: false,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        recent_uri: None,
    }
}

fn entry(path: &str) -> FileEntry {
    named(path, "child")
}
fn hidden(path: &str, name: &str) -> FileEntry {
    FileEntry {
        is_hidden: true,
        ..named(path, name)
    }
}
fn file(path: &str, name: &str) -> FileEntry {
    FileEntry {
        kind: EntryKind::File,
        ..named(path, name)
    }
}
fn child(parent: &str, name: &str) -> FileEntry {
    named(&format!("{parent}/{name}"), name)
}
fn children(parent: &str, ns: &[&str]) -> Vec<FileEntry> {
    ns.iter().map(|n| child(parent, n)).collect()
}

fn hidden_bravo() -> Vec<FileEntry> {
    vec![
        named("/home/alpha", "alpha"),
        hidden("/home/bravo", "bravo"),
        named("/home/charlie", "charlie"),
    ]
}

fn list(s: &mut NavigationState, root: &str, entries: Vec<FileEntry>) {
    s.navigate(loc(root), RequestId(1));
    s.apply_batch(RequestId(1), entries);
}

fn loaded(root: &str, entries: Vec<FileEntry>) -> NavigationState {
    let mut s = NavigationState::default();
    list(&mut s, root, entries);
    s
}

fn loaded_lc(root: &str, entries: Vec<FileEntry>) -> NavigationState {
    let mut s = NavigationState::default();
    s.navigate(loc(root), RequestId(1));
    s.select_first_on_load(0);
    s.apply_batch(RequestId(1), entries);
    s
}

fn abc(lc: bool) -> NavigationState {
    if lc {
        loaded_lc("/fixture", children("/fixture", &ABC))
    } else {
        loaded("/fixture", children("/fixture", &ABC))
    }
}

fn open_first(s: &mut NavigationState, depth: usize, path: &str, req: u64) {
    assert!(s.select(depth, 0) && s.descend(depth, loc(path), RequestId(req)));
}

fn desc() -> ViewPreferences {
    ViewPreferences {
        sort_direction: SortDirection::Descending,
        ..Default::default()
    }
}

fn names<'a>(es: impl IntoIterator<Item = &'a FileEntry>) -> Vec<String> {
    es.into_iter().map(|e| e.display_name.clone()).collect()
}
fn shared(es: &[FileEntry]) -> Vec<Arc<FileEntry>> {
    es.iter().cloned().map(Arc::new).collect()
}
fn unshared(es: Vec<Arc<FileEntry>>) -> Vec<FileEntry> {
    es.into_iter().map(Arc::unwrap_or_clone).collect()
}
fn owned(ns: &[&str]) -> Vec<String> {
    ns.iter().map(|s| (*s).into()).collect()
}
fn col_names(s: &NavigationState, d: usize) -> Vec<String> {
    names(s.columns[d].entries.iter().map(|e| &**e))
}
fn sel_names(s: &NavigationState) -> Vec<String> {
    names(&s.selected_entries())
}
fn cmd_names(s: &NavigationState, d: usize) -> Vec<String> {
    names(&s.command_entries(d))
}
fn scanned(s: &NavigationState, d: usize) -> Vec<usize> {
    s.columns[d].selected_locations.scan(&s.columns[d].entries)
}
fn foc_pos(s: &NavigationState) -> Option<usize> {
    s.focused_entry().map(|(_, p, _)| p)
}
fn foc_name(s: &NavigationState) -> Option<String> {
    s.focused_entry().map(|(_, _, e)| e.display_name)
}
fn fill_focus(s: &NavigationState, d: usize) -> (Vec<usize>, Focus) {
    (s.selected_positions(d), s.active_focus())
}
fn extend(s: &mut NavigationState, dir: i32) -> Option<Vec<usize>> {
    s.extend_selection(dir).map(|(_, _, r)| r)
}

fn steps<I: Copy + Debug, O: PartialEq + Debug>(
    s: &mut NavigationState,
    f: impl Fn(&mut NavigationState, I) -> O,
    cases: &[(I, O)],
) {
    for (i, (inp, exp)) in cases.iter().enumerate() {
        assert_eq!(&f(s, *inp), exp, "step {i}: {inp:?}");
    }
}
