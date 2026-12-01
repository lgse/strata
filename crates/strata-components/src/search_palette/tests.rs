// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{Cx, El, Env, Runtime, Tx};
use strata_kit::look::Look;

use super::*;

thread_local! {
    /// Result rows built on this thread (`view.rs` counts them under test).
    pub(super) static ROW_BUILDS: Cell<usize> = const { Cell::new(0) };
}

fn search() -> PaletteMode {
    PaletteMode::search(&["/home/u"])
}

fn query(p: &Polled) -> PaletteQuery {
    p.intents
        .iter()
        .find_map(|i| match i {
            PaletteIntent::Query(q) => Some(q.clone()),
            _ => None,
        })
        .expect("a query")
}

fn item(id: &str) -> PaletteItem {
    PaletteItem::new(id, id, format!("/home/u/{id}"))
}

fn items(ids: &[&str]) -> Vec<PaletteItem> {
    ids.iter().map(|id| item(id)).collect()
}

fn ids(s: &PaletteState) -> Vec<&str> {
    s.items().iter().map(|it| it.id.as_str()).collect()
}

/// An open search palette with `text` typed, and its query's generation.
fn typed(text: &str) -> (PaletteState, u64) {
    let mut s = PaletteState::new();
    let _ = s.open(search());
    let g = query(&s.set_query(text)).generation;
    (s, g)
}

#[test]
fn opening_asks_for_the_empty_query_and_each_edit_asks_again() {
    let mut s = PaletteState::new();
    let first = query(&s.open(search()));
    assert_eq!(first.text, "");
    let second = query(&s.set_query("no"));
    assert_eq!(second.text, "no");
    assert!(second.generation > first.generation);
}

#[test]
fn an_empty_search_query_is_idle_with_the_first_words_then_the_cleared_ones() {
    let mut s = PaletteState::new();
    let g = query(&s.open(search())).generation;
    let mode = search();
    let idle = mode.idle.clone().unwrap();
    assert_eq!(s.phase(), Some(Phase::Idle(idle.first.clone())));
    assert!(s.busy(), "the walk runs");
    let _ = s.deliver(Answer::new(g, items(&["x"])).done(), &mut Tx::default());
    assert_eq!(
        s.phase(),
        Some(Phase::Idle(idle.first.clone())),
        "no results for ''"
    );
    assert!(!s.busy());
    let g = query(&s.set_query("no")).generation;
    let _ = s.deliver(Answer::new(g, items(&["notes"])).done(), &mut Tx::default());
    assert_eq!(s.phase(), Some(Phase::Results));
    let _ = s.set_query("");
    assert_eq!(s.phase(), Some(Phase::Idle(idle.cleared)));
    assert!(
        s.items().is_empty(),
        "clearing the query clears the results at once"
    );
}

#[test]
fn a_query_loads_then_shows_results_or_no_results() {
    let (mut s, g) = typed("zz");
    assert_eq!(s.phase(), Some(Phase::Loading("Searching…".into())));
    let _ = s.deliver(Answer::new(g, Vec::new()), &mut Tx::default());
    assert_eq!(
        s.phase(),
        Some(Phase::Loading("Searching…".into())),
        "an empty batch with more to come still searches"
    );
    let _ = s.deliver(Answer::new(g, Vec::new()).done(), &mut Tx::default());
    assert_eq!(
        s.phase(),
        Some(Phase::NoResults("No matching files or folders".into()))
    );
}

#[test]
fn the_jump_lists_its_empty_query_and_names_its_two_empty_states() {
    let mut s = PaletteState::new();
    let g = query(&s.open(PaletteMode::jump())).generation;
    let _ = s.deliver(Answer::new(g, Vec::new()).done(), &mut Tx::default());
    assert_eq!(
        s.phase(),
        Some(Phase::NoResults("No folder history yet".into()))
    );
    let g = query(&s.set_query("zz")).generation;
    let _ = s.deliver(Answer::new(g, Vec::new()).done(), &mut Tx::default());
    assert_eq!(
        s.phase(),
        Some(Phase::NoResults("No matching folders".into()))
    );
    let g = query(&s.set_query("")).generation;
    let _ = s.deliver(
        Answer::new(g, items(&["a", "b"])).done(),
        &mut Tx::default(),
    );
    assert_eq!(s.phase(), Some(Phase::Results), "an empty jump query lists");
}

#[test]
fn an_answer_for_a_superseded_query_is_dropped_and_the_old_results_stay_until_the_new_land() {
    let (mut s, old) = typed("no");
    let _ = s.deliver(Answer::new(old, items(&["notes"])), &mut Tx::default());
    let new = query(&s.set_query("not")).generation;
    assert_eq!(
        ids(&s),
        ["notes"],
        "the shown results stay while the new query runs"
    );
    assert_eq!(
        s.open_highlighted(false, &mut Tx::default()),
        Polled::default(),
        "Enter does not open a result of the query before"
    );
    let late = s.deliver(
        Answer::new(old, items(&["noise", "nothing"])).done(),
        &mut Tx::default(),
    );
    assert!(!late.changed, "a superseded answer changes nothing");
    assert_eq!(ids(&s), ["notes"]);
    let _ = s.deliver(
        Answer::new(new, items(&["notes", "nothing"])),
        &mut Tx::default(),
    );
    assert_eq!(ids(&s), ["notes", "nothing"]);
    let _ = s.close();
    assert!(
        !s.deliver(Answer::new(new, items(&["x"])), &mut Tx::default())
            .changed,
        "closed"
    );
}

#[test]
fn a_new_query_highlights_its_first_result_and_arrows_stop_at_the_ends() {
    let (mut s, g) = typed("a");
    let _ = s.deliver(
        Answer::new(g, items(&["a", "b", "c"])).done(),
        &mut Tx::default(),
    );
    assert_eq!(s.highlighted(), Some(0));
    assert!(s.step(1));
    assert_eq!(s.highlighted(), Some(1));
    assert!(s.step(1) && s.step(1));
    assert_eq!(s.highlighted(), Some(2), "Down stops at the last");
    assert!(s.step(-1) && s.step(-1) && s.step(-1));
    assert_eq!(s.highlighted(), Some(0), "Up stops at the first");
    let (mut empty, _) = typed("zz");
    assert!(!empty.step(1), "nothing to move through");
}

#[test]
fn a_same_query_batch_keeps_the_highlight_on_its_result() {
    let (mut s, g) = typed("a");
    let _ = s.deliver(Answer::new(g, items(&["a", "b", "c"])), &mut Tx::default());
    assert!(s.step(1) && s.step(1));
    assert_eq!(s.highlighted_item().unwrap().id, "c");
    let _ = s.deliver(
        Answer::new(g, items(&["new", "a", "b", "c"])),
        &mut Tx::default(),
    );
    assert_eq!(
        s.highlighted_item().unwrap().id,
        "c",
        "by id, at its new place"
    );
    let _ = s.deliver(Answer::new(g, items(&["new", "a"])), &mut Tx::default());
    assert_eq!(s.highlighted(), Some(1), "gone: its old place, clamped");
    // Strata compares the trimmed text: a trailing space is the same query.
    let g = query(&s.set_query("a ")).generation;
    assert!(s.step(-1));
    let _ = s.deliver(Answer::new(g, items(&["new", "a"])), &mut Tx::default());
    assert_eq!(s.highlighted(), Some(0), "the same trimmed query keeps it");
    let g = query(&s.set_query("ab")).generation;
    assert!(s.step(1));
    let _ = s.deliver(Answer::new(g, items(&["new", "a"])), &mut Tx::default());
    assert_eq!(
        s.highlighted(),
        Some(0),
        "a changed query starts on the first"
    );
}

#[test]
fn enter_opens_the_highlighted_result_and_closes() {
    let (mut s, g) = typed("a");
    let _ = s.deliver(
        Answer::new(g, items(&["a", "b"])).done(),
        &mut Tx::default(),
    );
    assert!(s.step(1));
    let mut tx = Tx::default();
    let p = s.open_highlighted(false, &mut tx);
    assert_eq!(
        p.intents,
        [
            PaletteIntent::Open {
                id: "b".into(),
                new_tab: false,
                via: Via::Key
            },
            PaletteIntent::Closed { by: By::Open }
        ]
    );
    assert!(!s.is_open());
    assert!(s.items().is_empty());
}

#[test]
fn enter_with_nothing_to_open_does_nothing() {
    let (mut s, _) = typed("zz");
    let mut tx = Tx::default();
    assert_eq!(s.open_highlighted(false, &mut tx), Polled::default());
    assert!(s.is_open());
}

#[test]
fn the_toggle_closes_whatever_mode_is_open() {
    let mut s = PaletteState::new();
    let _ = s.toggle(search());
    let p = s.toggle(PaletteMode::jump());
    assert_eq!(p.intents, [PaletteIntent::Closed { by: By::Toggle }]);
    assert!(!s.is_open());
    let _ = s.toggle(PaletteMode::jump());
    assert_eq!(
        s.mode().map(|m| m.field_label.as_str()),
        Some("Jump to a folder…")
    );
}

#[test]
fn a_failed_query_says_so_until_the_next_edit() {
    let (mut s, g) = typed("a");
    assert!(!s.fail(g + 1, "nope"), "another generation");
    assert!(s.fail(g, "The index could not be read."));
    assert_eq!(
        s.phase(),
        Some(Phase::Error("The index could not be read.".into()))
    );
    assert!(!s.busy());
    let _ = s.set_query("ab");
    assert_eq!(s.phase(), Some(Phase::Loading("Searching…".into())));
}

#[test]
fn an_unavailable_palette_drops_every_answer_until_it_closes() {
    let mut s = PaletteState::new();
    let g = query(&s.open(search())).generation;
    assert!(s.unavailable("No local search locations available."));
    assert!(
        !s.deliver(Answer::new(g, items(&["a"])).done(), &mut Tx::default())
            .changed
    );
    assert_eq!(
        s.phase(),
        Some(Phase::Unavailable(
            "No local search locations available.".into()
        ))
    );
    assert!(!s.busy());
    let _ = s.close();
    let _ = s.open(search());
    assert!(matches!(s.phase(), Some(Phase::Idle(_))));
}

#[test]
fn the_count_is_announced_at_the_first_results_and_when_done() {
    let (mut s, g) = typed("a");
    let _ = s.deliver(Answer::new(g, Vec::new()), &mut Tx::default());
    assert_eq!(s.announced(), None);
    let _ = s.deliver(Answer::new(g, items(&["a", "b"])), &mut Tx::default());
    assert_eq!(s.announced(), Some(2));
    let _ = s.deliver(Answer::new(g, items(&["a", "b", "c"])), &mut Tx::default());
    assert_eq!(s.announced(), Some(2), "not every batch");
    let _ = s.deliver(
        Answer::new(g, items(&["a", "b", "c", "d"])).done(),
        &mut Tx::default(),
    );
    assert_eq!(s.announced(), Some(4));
    let _ = s.set_query("ab");
    assert_eq!(s.announced(), None, "a new query starts over");
}

#[test]
fn partial_causes_follow_the_shown_answer() {
    let (mut s, g) = typed("a");
    let _ = s.deliver(
        Answer::new(g, items(&["a"]))
            .done()
            .partial("Unreadable: ~/x"),
        &mut Tx::default(),
    );
    assert_eq!(s.partial(), Some("Unreadable: ~/x"));
    let _ = s.deliver(Answer::new(g, items(&["a"])).done(), &mut Tx::default());
    assert_eq!(s.partial(), None, "complete results clear it");
}

#[test]
fn a_right_click_highlights_its_result_and_asks_for_the_menu() {
    let (mut s, g) = typed("a");
    let _ = s.deliver(
        Answer::new(g, items(&["a", "b"])).done(),
        &mut Tx::default(),
    );
    let p = s.menu("b", crate::contract::Point::new(3.0, 4.0));
    assert_eq!(s.highlighted(), Some(1));
    assert!(matches!(
        &p.intents[..],
        [PaletteIntent::ResultMenu { id, .. }] if id == "b"
    ));
    let mut tx = Tx::default();
    let p = s.reveal("b", &mut tx);
    assert_eq!(
        p.intents,
        [
            PaletteIntent::Reveal { id: "b".into() },
            PaletteIntent::Closed { by: By::Reveal }
        ]
    );
}

struct Host {
    look: Look,
    palette: PaletteState,
}

fn host_view(h: &Host, _cx: &mut Cx<Host>) -> El {
    let mut layer = Vec::new();
    SearchPalette::new("p", |h: &Host| &h.palette, |h: &mut Host| &mut h.palette)
        .build(&h.look, h, &mut layer);
    rune_kit::root(rune::col().w_full().h_full(), layer)
}

fn builds(rt: &mut Runtime<Host>, f: impl FnOnce(&mut Host)) -> usize {
    let before = ROW_BUILDS.with(Cell::get);
    rt.update(|h, _| f(h));
    rt.frame(1.0 / 60.0);
    ROW_BUILDS.with(Cell::get) - before
}

#[test]
fn rows_build_again_only_when_their_result_or_highlight_changes() {
    let mut palette = PaletteState::new();
    let g = query(&palette.open(search())).generation;
    let _ = palette.set_query("a");
    let g = g + 1;
    let host = Host {
        look: Look::fallback(false),
        palette,
    };
    let mut rt = Runtime::new(host, host_view, (960.0, 640.0), Env::new(false, 1.0));
    rt.frame(0.0);
    let first = builds(&mut rt, |h| {
        let _ = h.palette.deliver(
            Answer::new(g, items(&["a", "b", "c", "d"])),
            &mut Tx::default(),
        );
    });
    assert_eq!(first, 4);
    let grown = builds(&mut rt, |h| {
        let _ = h.palette.deliver(
            Answer::new(g, items(&["new", "a", "b", "c", "d", "e"])),
            &mut Tx::default(),
        );
    });
    assert_eq!(
        grown, 2,
        "only the new rows; the highlight stays on a, unchanged"
    );
    let stepped = builds(&mut rt, |h| assert!(h.palette.step(1)));
    assert_eq!(stepped, 2, "the row left and the row reached");
    let mut changed = items(&["new", "a", "b", "c", "d", "e"]);
    changed[3].matched = std::iter::once(0..1).collect();
    let restyled = builds(&mut rt, |h| {
        let _ = h
            .palette
            .deliver(Answer::new(g, changed), &mut Tx::default());
    });
    assert_eq!(restyled, 1, "a result whose match changed");
}

mod perf;

#[test]
fn answers_scroll_as_strata_restores_them() {
    use super::model::{Follow, Model};
    let mode = search();
    let mut m = Model::default();
    let g = m.request("a", &mode).generation;
    let first = Answer::new(g, items(&["b0", "b1", "b2", "b3"]));
    assert_eq!(
        m.arrive(first, &mode),
        Some(Follow::Stay),
        "a new list mounts at its top"
    );
    let above = Answer::new(g, items(&["a0", "b0", "b1", "b2", "b3"]));
    assert_eq!(
        m.arrive(above.clone(), &mode),
        Some(Follow::Keep),
        "untouched: keep the offset"
    );
    assert_eq!(
        m.arrive(above, &mode),
        Some(Follow::Stay),
        "nothing changed"
    );
    assert!(m.step(1) && m.step(1));
    let pushed = Answer::new(g, items(&["a0", "a1", "a2", "b0", "b1", "b2", "b3"]));
    assert_eq!(
        m.arrive(pushed, &mode),
        Some(Follow::Reveal(5)),
        "moved: keep b2 in view"
    );
    let g = m.request("ab", &mode).generation;
    let other = Answer::new(g, items(&["c0", "c1"]));
    assert_eq!(
        m.arrive(other, &mode),
        Some(Follow::Top),
        "a new query goes to the top"
    );
    assert_eq!(m.arrive(Answer::new(g + 1, Vec::new()), &mode), None);
}

fn option_node(rt: &Runtime<Host>, index: usize) -> (String, Vec<String>) {
    let key = option_key("p", index);
    let mut stack = vec![rt.accessibility_json()];
    let mut option = None;
    while let Some(v) = stack.pop() {
        if v["key"] == key.as_str() {
            option = Some(v);
            break;
        }
        stack.extend(v["children"].as_array().into_iter().flatten().cloned());
    }
    let option = option.expect("the option");
    let name = option["name"].as_str().unwrap_or_default().to_owned();
    let mut stack = vec![option];
    let mut labels = Vec::new();
    while let Some(v) = stack.pop() {
        if v["role"] == "label" {
            labels.push(v["name"].as_str().unwrap_or_default().to_owned());
        }
        stack.extend(v["children"].as_array().into_iter().flatten().cloned());
    }
    (name, labels)
}

/// The texts drawn inside the option at `index`, in tree order.
fn option_texts(rt: &Runtime<Host>, index: usize) -> Vec<String> {
    let key = option_key("p", index);
    let elements = rt.elements();
    let option = elements
        .iter()
        .find(|e| e.key.as_deref() == Some(key.as_str()))
        .expect("the option");
    elements
        .iter()
        .filter(|e| e.path.starts_with(&format!("{}/", option.path)))
        .filter_map(|e| e.text.clone())
        .collect()
}

#[test]
fn an_option_draws_its_name_over_its_path_and_says_the_path_once() {
    let mut palette = PaletteState::new();
    let g = query(&palette.open(search())).generation;
    let _ = palette.set_query("re");
    let host = Host {
        look: Look::fallback(false),
        palette,
    };
    let mut rt = Runtime::new(host, host_view, (960.0, 640.0), Env::new(false, 1.0));
    rt.update(|h, _| {
        let _ = h.palette.deliver(
            Answer::new(g + 1, items(&["report.md", "readme.md"])),
            &mut Tx::default(),
        );
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(
        option_node(&rt, 1),
        ("/home/u/readme.md".to_owned(), Vec::new()),
        "the option says its full path, once"
    );
    assert_eq!(
        option_texts(&rt, 1),
        ["readme.md", "/home/u/readme.md"],
        "the option draws its name over its full path"
    );
}

/// A host that turns the middle click off, and hears every intent.
struct QuietHost {
    look: Look,
    palette: PaletteState,
    heard: Vec<PaletteIntent>,
}

fn quiet_view(h: &QuietHost, _cx: &mut Cx<QuietHost>) -> El {
    let mut layer = Vec::new();
    SearchPalette::new(
        "p",
        |h: &QuietHost| &h.palette,
        |h: &mut QuietHost| &mut h.palette,
    )
    .middle_click_opens(false)
    .on_intent(|h: &mut QuietHost, intent, _| h.heard.push(intent))
    .build(&h.look, h, &mut layer);
    rune_kit::root(rune::col().w_full().h_full(), layer)
}

#[test]
fn a_middle_click_opens_nothing_when_the_host_turns_it_off() {
    let mut palette = PaletteState::new();
    let g = query(&palette.open(search())).generation;
    let _ = palette.set_query("re");
    let host = QuietHost {
        look: Look::fallback(false),
        palette,
        heard: Vec::new(),
    };
    let mut rt = Runtime::new(host, quiet_view, (960.0, 640.0), Env::new(false, 1.0));
    rt.update(|h, _| {
        let _ = h.palette.deliver(
            Answer::new(g + 1, items(&["report.md", "readme.md"])),
            &mut Tx::default(),
        );
    });
    rt.frame(1.0 / 60.0);
    let row = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(option_key("p", 1).as_str()))
        .expect("the second option");
    let [x, y, w, h] = row.visible;
    rt.button_down(x + w / 2.0, y + h / 2.0, rune::PointerButton::Middle);
    rt.button_up(x + w / 2.0, y + h / 2.0, rune::PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    let state = &rt.state.palette;
    assert!(state.is_open(), "the palette stays open");
    assert_eq!(state.edit.text, "re", "its query stays");
    assert_eq!(state.highlighted(), Some(0), "its highlight stays");
    assert!(
        !rt.state
            .heard
            .iter()
            .any(|intent| matches!(intent, PaletteIntent::Open { .. })),
        "nothing opens: {:?}",
        rt.state.heard
    );
}

#[test]
fn a_middle_click_opens_in_a_new_tab_by_default() {
    let mut palette = PaletteState::new();
    let g = query(&palette.open(search())).generation;
    let _ = palette.set_query("re");
    let host = QuietHost {
        look: Look::fallback(false),
        palette,
        heard: Vec::new(),
    };
    fn default_view(h: &QuietHost, _cx: &mut Cx<QuietHost>) -> El {
        let mut layer = Vec::new();
        SearchPalette::new(
            "p",
            |h: &QuietHost| &h.palette,
            |h: &mut QuietHost| &mut h.palette,
        )
        .on_intent(|h: &mut QuietHost, intent, _| h.heard.push(intent))
        .build(&h.look, h, &mut layer);
        rune_kit::root(rune::col().w_full().h_full(), layer)
    }
    let mut rt = Runtime::new(host, default_view, (960.0, 640.0), Env::new(false, 1.0));
    rt.update(|h, tx| {
        let _ = h
            .palette
            .deliver(Answer::new(g + 1, items(&["report.md", "readme.md"])), tx);
    });
    rt.frame(1.0 / 60.0);
    let row = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(option_key("p", 1).as_str()))
        .expect("the second option");
    let [x, y, w, h] = row.visible;
    rt.button_down(x + w / 2.0, y + h / 2.0, rune::PointerButton::Middle);
    rt.button_up(x + w / 2.0, y + h / 2.0, rune::PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.palette.is_open());
    assert!(rt.state.heard.contains(&PaletteIntent::Open {
        id: "readme.md".into(),
        new_tab: true,
        via: Via::Middle,
    }));
}

struct DelayedViewHost {
    look: Look,
    palette: PaletteState,
    show_view: bool,
}

fn delayed_view(h: &DelayedViewHost, _cx: &mut Cx<DelayedViewHost>) -> El {
    let mut layer = Vec::new();
    SearchPalette::new(
        "p",
        |h: &DelayedViewHost| &h.palette,
        |h: &mut DelayedViewHost| &mut h.palette,
    )
    .return_focus_on_open("files")
    .reduced_motion(true)
    .build(&h.look, h, &mut layer);
    let mut base = rune::col().w_full().h_full().child(
        rune::el()
            .key("opener")
            .label("Opener")
            .size(40.0, 20.0)
            .focusable(true),
    );
    if h.show_view {
        base = base.child(
            rune::el()
                .key("files")
                .label("Files")
                .size(200.0, 200.0)
                .focusable(true),
        );
    }
    rune_kit::root(base, layer)
}

#[test]
fn return_focus_on_open_waits_until_a_newly_mounted_view_shows() {
    let host = DelayedViewHost {
        look: Look::fallback(false),
        palette: PaletteState::new(),
        show_view: false,
    };
    let mut rt = Runtime::new(host, delayed_view, (960.0, 640.0), Env::new(false, 1.0));
    rt.update(|_, tx| tx.focus("opener", true));
    rt.frame(1.0 / 60.0);
    rt.update(|h, tx| {
        let g = query(&h.palette.open(search())).generation;
        let _ = h.palette.set_query("re");
        let _ = h
            .palette
            .deliver(Answer::new(g + 1, items(&["report.md"])), tx);
    });
    rt.frame(1.0 / 60.0);
    rt.key(rune::KeyEvent {
        key: rune::Key::Enter,
        mods: rune::Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.palette.is_open());

    rt.update(|h, _| h.show_view = true);
    rt.frame(1.0 / 60.0);
    let mut focused = None;
    rt.update(|_, tx| focused = tx.focused().map(str::to_owned));
    assert_eq!(focused.as_deref(), Some("files"));
}

fn strata_search_mode() -> PaletteMode {
    use strata_kit::icons::IconName;
    let mut mode = search();
    mode.hints = vec![
        Hint::text("↑ / ↓  navigate"),
        Hint::icon(IconName::Enter, "open"),
        Hint::icon(IconName::FolderOpen, "Alt+Enter  open containing folder"),
    ];
    mode
}

fn mount_palette_with_text_size(
    size: (f32, f32),
    text_size: u16,
    mode: PaletteMode,
    partial: Option<&str>,
) -> Runtime<Host> {
    let mut palette = PaletteState::new();
    let _ = palette.open(mode);
    let g = query(&palette.set_query("strata")).generation;
    let mut answer = Answer::new(
        g,
        items(&["strata-docs", "strata-notes", "strata-plan", "strata-spec"]),
    )
    .done();
    if let Some(causes) = partial {
        answer = answer.partial(causes);
    }
    let _ = palette.deliver(answer, &mut Tx::default());
    let params = strata_kit::look::LookParams {
        text_size,
        ..strata_kit::look::LookParams::default()
    };
    let host = Host {
        look: Look::fallback(false).with_params(&params),
        palette,
    };
    let mut rt = Runtime::new(host, host_view, size, Env::new(false, 1.0));
    rt.frame(0.0);
    rt
}

fn element_by_key(rt: &Runtime<Host>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element with key {key:?}"))
}

fn footer_hint_texts(rt: &Runtime<Host>) -> Vec<rune::ElementInfo> {
    let elements = rt.elements();
    let footer = elements
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("p-footer"))
        .expect("footer");
    let partial_prefix = elements
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("p-partial"))
        .map(|e| format!("{}/", e.path));
    let footer_prefix = format!("{}/", footer.path);
    elements
        .into_iter()
        .filter(|e| {
            !e.exiting
                && e.path.starts_with(&footer_prefix)
                && partial_prefix
                    .as_deref()
                    .is_none_or(|p| !e.path.starts_with(p))
                && e.text.is_some()
        })
        .collect()
}

fn assert_contained(inner: [f32; 4], outer: [f32; 4], label: &str) {
    assert!(
        inner[0] >= outer[0] - 0.5
            && inner[1] >= outer[1] - 0.5
            && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5
            && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5,
        "{label}: {inner:?} escaped {outer:?}"
    );
}

fn rects_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] + a[2] > b[0] + 0.5
        && b[0] + b[2] > a[0] + 0.5
        && a[1] + a[3] > b[1] + 0.5
        && b[1] + b[3] > a[1] + 0.5
}

fn assert_hints_untruncated_and_contained(
    rt: &Runtime<Host>,
    wide_hints: &[rune::ElementInfo],
    tag: &str,
) -> (Vec<rune::ElementInfo>, [f32; 4], [f32; 4]) {
    let dialog = element_by_key(rt, "p-dialog").rect;
    let footer = element_by_key(rt, "p-footer").rect;
    let results = element_by_key(rt, &results_key("p")).rect;
    let hints = footer_hint_texts(rt);
    assert_eq!(hints.len(), wide_hints.len(), "{tag}: hint count");
    for (wide_h, narrow_h) in wide_hints.iter().zip(&hints) {
        assert_eq!(wide_h.text, narrow_h.text);
        assert!(
            !narrow_h.text_cut,
            "{tag}: hint {:?} must not truncate (wide_w={}, narrow_w={})",
            narrow_h.text, wide_h.rect[2], narrow_h.rect[2]
        );
        assert!(
            narrow_h.rect[2] + 0.5 >= wide_h.rect[2],
            "{tag}: hint {:?} shrunk below natural width: {} < {}",
            narrow_h.text,
            narrow_h.rect[2],
            wide_h.rect[2]
        );
        assert_contained(narrow_h.rect, footer, &format!("{tag} hint in footer"));
        assert_contained(narrow_h.rect, dialog, &format!("{tag} hint in dialog"));
    }
    for i in 0..hints.len() {
        for j in (i + 1)..hints.len() {
            assert!(
                !rects_overlap(hints[i].rect, hints[j].rect),
                "{tag}: hints {:?} and {:?} overlapped",
                hints[i].text,
                hints[j].text
            );
        }
    }
    assert_contained(footer, dialog, &format!("{tag} footer in dialog"));
    assert_contained(results, dialog, &format!("{tag} results in dialog"));
    assert!(
        results[1] + results[3] <= footer[1] + 0.5,
        "{tag}: results viewport {results:?} should stay above footer {footer:?}"
    );
    assert!(
        results[3] >= 2.0 * rt.state.look.row.palette,
        "{tag}: results viewport should keep usable height, got {} (row={})",
        results[3],
        rt.state.look.row.palette
    );
    (hints, footer, results)
}

#[test]
fn footer_hints_wrap_without_truncating_in_narrow_window_and_stay_single_row_when_wide() {
    let mode = strata_search_mode();

    // At 1200x760, all hints stay on one row at FOOTER_HEIGHT and untruncated.
    let wide_13 = mount_palette_with_text_size((1200.0, 760.0), 13, mode.clone(), None);
    let wide_footer = element_by_key(&wide_13, "p-footer").rect;
    let wide_hints_13 = footer_hint_texts(&wide_13);
    assert_eq!(wide_hints_13.len(), 3);
    assert!(
        (wide_footer[3] - FOOTER_HEIGHT).abs() <= 0.5,
        "wide footer should stay at FOOTER_HEIGHT ({FOOTER_HEIGHT}), got {}",
        wide_footer[3]
    );
    let wide_y = wide_hints_13[0].rect[1];
    for hint in &wide_hints_13 {
        assert!(!hint.text_cut, "wide hint {:?} must not be cut", hint.text);
        assert!(
            (hint.rect[1] - wide_y).abs() <= 1.0,
            "wide hint {:?} should share one row: y={} vs {}",
            hint.text,
            hint.rect[1],
            wide_y
        );
    }

    // At 420x300 default Inter text size, hints stay completely untruncated.
    let narrow_420_13 = mount_palette_with_text_size((420.0, 300.0), 13, mode.clone(), None);
    assert_hints_untruncated_and_contained(&narrow_420_13, &wide_hints_13, "420x300 text_size=13");

    // When hint advances exceed the narrow row width (e.g. wider system font advances / text_size=15
    // at 420x300, or a narrower 380x300 window at default text_size=13), hints wrap cleanly onto a
    // second row instead of shrinking into unreadable stubs.
    let wide_15 = mount_palette_with_text_size((1200.0, 760.0), 15, mode.clone(), None);
    let wide_hints_15 = footer_hint_texts(&wide_15);
    assert!(
        wide_hints_15
            .iter()
            .all(|h| (h.rect[1] - wide_hints_15[0].rect[1]).abs() <= 1.0),
        "wide text_size=15 hints should still stay on one row"
    );

    for (tag, size, text_size, baseline) in [
        (
            "420x300 text_size=15",
            (420.0, 300.0),
            15_u16,
            &wide_hints_15,
        ),
        (
            "380x300 text_size=13",
            (380.0, 300.0),
            13_u16,
            &wide_hints_13,
        ),
    ] {
        let narrow = mount_palette_with_text_size(size, text_size, mode.clone(), None);
        let (hints, footer, _) = assert_hints_untruncated_and_contained(&narrow, baseline, tag);
        assert!(
            hints
                .iter()
                .any(|h| h.rect[1] > hints[0].rect[1] + hints[0].rect[3] * 0.5),
            "{tag}: narrow hints should wrap onto more than one row: {:?}",
            hints.iter().map(|h| h.rect).collect::<Vec<_>>()
        );
        assert!(
            footer[3] > FOOTER_HEIGHT,
            "{tag}: wrapped footer should grow past FOOTER_HEIGHT, got {}",
            footer[3]
        );
    }
}

#[test]
fn footer_partial_notice_stays_positioned_and_contained_in_wide_and_narrow_windows() {
    let mode = strata_search_mode();
    let wide =
        mount_palette_with_text_size((1200.0, 760.0), 13, mode.clone(), Some("Unreadable: ~/x"));
    let wide_footer = element_by_key(&wide, "p-footer").rect;
    let wide_partial = element_by_key(&wide, "p-partial");
    let wide_hints = footer_hint_texts(&wide);
    let last_wide_hint = wide_hints.last().expect("last hint");

    assert!(
        (wide_footer[3] - FOOTER_HEIGHT).abs() <= 0.5,
        "wide footer with partial should stay at FOOTER_HEIGHT, got {}",
        wide_footer[3]
    );
    assert!(
        (wide_partial.rect[1] - wide_hints[0].rect[1]).abs() <= 2.0,
        "wide partial notice should sit on the same row as hints"
    );
    assert!(
        wide_partial.rect[0] > last_wide_hint.rect[0] + last_wide_hint.rect[2] + FOOTER_GAP,
        "wide partial notice should be pushed to the trailing end by the spacer"
    );
    assert_contained(wide_partial.rect, wide_footer, "wide partial in footer");

    let wide_15 =
        mount_palette_with_text_size((1200.0, 760.0), 15, mode.clone(), Some("Unreadable: ~/x"));
    let wide_hints_15 = footer_hint_texts(&wide_15);
    let wide_partial_15 = element_by_key(&wide_15, "p-partial");

    for (tag, text_size, base_hints, base_partial) in [
        (
            "420x300 partial text_size=13",
            13_u16,
            &wide_hints,
            &wide_partial,
        ),
        (
            "420x300 partial text_size=15",
            15_u16,
            &wide_hints_15,
            &wide_partial_15,
        ),
    ] {
        let narrow = mount_palette_with_text_size(
            (420.0, 300.0),
            text_size,
            mode.clone(),
            Some("Unreadable: ~/x"),
        );
        let (hints, footer, _) = assert_hints_untruncated_and_contained(&narrow, base_hints, tag);
        let partial = element_by_key(&narrow, "p-partial");
        let dialog = element_by_key(&narrow, "p-dialog").rect;
        let partial_prefix = format!("{}/", partial.path);
        let partial_text = narrow
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.path.starts_with(&partial_prefix) && e.text.is_some())
            .expect("partial text");
        assert!(
            !partial_text.text_cut,
            "{tag}: narrow partial notice text must not truncate"
        );
        assert_contained(partial.rect, footer, &format!("{tag} partial in footer"));
        assert_contained(partial.rect, dialog, &format!("{tag} partial in dialog"));
        assert!(
            partial.rect[2] + 0.5 >= base_partial.rect[2],
            "{tag}: narrow partial notice shrunk below natural width: {} < {}",
            partial.rect[2],
            base_partial.rect[2]
        );
        assert!(
            footer[3] > FOOTER_HEIGHT,
            "{tag}: wrapped footer with partial should grow past FOOTER_HEIGHT, got {}",
            footer[3]
        );
        for hint in &hints {
            assert!(
                !rects_overlap(hint.rect, partial.rect),
                "{tag}: hint {:?} overlapped partial notice",
                hint.text
            );
        }
    }
}

#[test]
fn oversized_single_footer_hint_caps_to_row_without_shrinking_other_hints() {
    use strata_kit::icons::IconName;
    let mut mode = search();
    mode.hints = vec![
        Hint::text("↑ / ↓  navigate"),
        Hint::icon(IconName::Enter, "open"),
        Hint::icon(
            IconName::FolderOpen,
            "Alt+Enter  open containing folder in a brand new dedicated workspace window with details",
        ),
    ];

    let wide = mount_palette_with_text_size((1200.0, 760.0), 13, mode.clone(), None);
    let wide_hints = footer_hint_texts(&wide);

    let narrow = mount_palette_with_text_size((420.0, 300.0), 13, mode, None);
    let narrow_dialog = element_by_key(&narrow, "p-dialog").rect;
    let narrow_footer = element_by_key(&narrow, "p-footer").rect;
    let narrow_hints = footer_hint_texts(&narrow);

    // The first two short hints stay completely untruncated at their natural widths.
    for i in 0..2 {
        assert!(!narrow_hints[i].text_cut);
        assert!(
            narrow_hints[i].rect[2] + 0.5 >= wide_hints[i].rect[2],
            "short hint {:?} shrunk: {} < {}",
            narrow_hints[i].text,
            narrow_hints[i].rect[2],
            wide_hints[i].rect[2]
        );
        assert_contained(narrow_hints[i].rect, narrow_footer, "short hint in footer");
    }
    // Only the oversized hint caps to the footer width and truncates cleanly inside bounds.
    assert!(
        narrow_hints[2].text_cut,
        "hint wider than the entire row should elide instead of overflowing"
    );
    assert_contained(
        narrow_hints[2].rect,
        narrow_footer,
        "oversized hint in footer",
    );
    assert_contained(
        narrow_hints[2].rect,
        narrow_dialog,
        "oversized hint in dialog",
    );
}

#[test]
fn palette_rows_render_custom_color_bundled_icon_emoji_and_refresh_on_update_items() {
    use crate::contract::{OwnedGlyph, ThumbKey};
    use crate::thumbnails::{GLYPH, Step, THUMB, ThumbnailStore};
    use rune::Color;
    use strata_kit::icons::IconName;

    struct CustomHost {
        look: Look,
        palette: PaletteState,
        thumbs: ThumbnailStore,
    }

    fn custom_view(h: &CustomHost, _cx: &mut Cx<CustomHost>) -> El {
        let mut layer = Vec::new();
        SearchPalette::new(
            "p",
            |h: &CustomHost| &h.palette,
            |h: &mut CustomHost| &mut h.palette,
        )
        .thumbnails(|h: &CustomHost| &h.thumbs, Step::new(32))
        .reduced_motion(true)
        .build(&h.look, h, &mut layer);
        rune_kit::root(rune::el().w_full().h_full(), layer)
    }

    let look = Look::fallback(false);
    let custom_red = Color {
        r: 0.86,
        g: 0.24,
        b: 0.24,
        a: 1.0,
    };
    let custom_green = Color {
        r: 0.20,
        g: 0.68,
        b: 0.36,
        a: 1.0,
    };

    let mut palette = PaletteState::new();
    let _ = palette.open(search());
    let g = query(&palette.set_query("item")).generation;
    let list = vec![
        PaletteItem::new("folder-color", "folder-color", "/home/u/folder-color")
            .icon(IconName::Folder)
            .icon_key("strata-folder")
            .color(custom_red),
        PaletteItem::new("folder-badge", "folder-badge", "/home/u/folder-badge")
            .icon(IconName::Folder)
            .icon_key("strata-folder")
            .color(custom_red)
            .glyph(OwnedGlyph::Icon("strata-star".into())),
        PaletteItem::new("folder-emoji", "folder-emoji", "/home/u/folder-emoji")
            .icon(IconName::Folder)
            .icon_key("strata-folder")
            .color(custom_green)
            .glyph(OwnedGlyph::Emoji("❤".into())),
        PaletteItem::new("file-emoji", "file-emoji.png", "/home/u/file-emoji.png")
            .icon(IconName::File)
            .icon_key("strata-image")
            .glyph(OwnedGlyph::Emoji("🚀".into()))
            .thumb(ThumbKey::new(11)),
        PaletteItem::new("file-tint", "file-tint.png", "/home/u/file-tint.png")
            .icon(IconName::File)
            .icon_key("strata-image")
            .color(custom_red)
            .thumb(ThumbKey::new(12)),
    ];
    let _ = palette.deliver(Answer::new(g, list).done(), &mut Tx::default());

    let mut rt = Runtime::new(
        CustomHost {
            look,
            palette,
            thumbs: ThumbnailStore::default(),
        },
        custom_view,
        (900.0, 600.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);

    let row_children = |rt: &Runtime<CustomHost>, index: usize| -> Vec<rune::ElementInfo> {
        let needle = format!("/p-option-{index}/");
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting && e.path.contains(&needle))
            .collect()
    };

    // Row 0: folder with custom color renders a single tinted glyph element.
    let r0 = row_children(&rt, 0);
    let r0_glyph = r0
        .iter()
        .find(|e| e.key.as_deref() == Some(GLYPH))
        .expect("row 0 glyph");
    assert_eq!(
        r0_glyph.text_color,
        Some(custom_red),
        "folder with custom color renders with the custom tint"
    );

    // Row 1: folder with custom bundled icon mounts a folder badge (2 icon children under GLYPH).
    let r1 = row_children(&rt, 1);
    let r1_glyph_path = format!(
        "{}/",
        r1.iter()
            .find(|e| e.key.as_deref() == Some(GLYPH))
            .expect("row 1 glyph")
            .path
    );
    let r1_badge_children: Vec<_> = r1
        .iter()
        .filter(|e| e.path.starts_with(&r1_glyph_path))
        .collect();
    assert_eq!(
        r1_badge_children.len(),
        2,
        "folder with custom bundled icon renders filled folder + badge mark"
    );
    assert_eq!(
        r1_badge_children[0].text_color,
        Some(custom_red),
        "folder badge base uses custom fill color"
    );
    assert_eq!(
        r1_badge_children[1].text_color,
        Some(rt.state.look.ink_on(custom_red)),
        "folder badge mark uses contrasting ink on the custom fill color"
    );

    // Row 2: folder with text-default emoji qualifies and renders the emoji inside the badge.
    let r2 = row_children(&rt, 2);
    assert!(
        r2.iter().any(|e| e.text.as_deref() == Some("❤\u{fe0f}")),
        "folder with custom emoji renders qualified emoji text"
    );

    // Row 3: file with custom emoji renders emoji text and suppresses its thumbnail.
    let r3 = row_children(&rt, 3);
    assert!(
        r3.iter().any(|e| e.text.as_deref() == Some("🚀")),
        "file with custom emoji renders emoji text"
    );
    assert!(
        !r3.iter().any(|e| e.key.as_deref() == Some(THUMB)),
        "custom glyph suppresses file thumbnail in search palette"
    );

    // Row 4: file with custom color only keeps its thumbnail mounted.
    let r4 = row_children(&rt, 4);
    assert!(
        r4.iter().any(|e| e.key.as_deref() == Some(THUMB)),
        "custom color alone keeps file thumbnail in search palette"
    );

    // Live in-place update via update_items invalidates row memos without disturbing highlight.
    rt.update(|h, _| {
        h.palette.set_highlighted(Some(1));
        let changed = h.palette.update_items(|i, item| {
            if i == 0 {
                item.glyph = Some(OwnedGlyph::Emoji("🔥".into()));
                item.color = Some(custom_green);
            }
        });
        assert!(
            changed,
            "update_items reports changed when glyph/color move"
        );
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.palette.highlighted(), Some(1));
    let r0_after = row_children(&rt, 0);
    assert!(
        r0_after.iter().any(|e| e.text.as_deref() == Some("🔥")),
        "update_items invalidates row memo and renders updated emoji"
    );
}

#[test]
fn partial_results_indicator_exposes_a11y_label_and_description_without_hover_tooltip() {
    let causes = "Unreadable: ~/secret";
    let mode = strata_search_mode();
    let expected_label = mode.partial.clone();
    let mut rt = mount_palette_with_text_size((1200.0, 760.0), 13, mode, Some(causes));
    let partial = element_by_key(&rt, "p-partial");
    let [x, y, w, h] = partial.visible;
    assert!(w > 0.0 && h > 0.0, "partial-results indicator is visible");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    let delay = rt.help_delay;
    rt.frame(delay + 0.1);
    assert_eq!(
        rt.help_tooltip(),
        None,
        "hovering the labelled partial-results indicator must not open a tooltip"
    );
    assert_eq!(
        partial.help, None,
        "labelled partial-results indicator must not attach a tooltip"
    );

    let mut stack = vec![rt.accessibility_json()];
    let mut node = None;
    while let Some(v) = stack.pop() {
        if v["key"] == "p-partial" {
            node = Some(v);
            break;
        }
        stack.extend(v["children"].as_array().into_iter().flatten().cloned());
    }
    let node = node.expect("p-partial accessibility node");
    assert_eq!(node["role"], "note");
    assert_eq!(node["name"], expected_label);
    assert_eq!(node["description"], causes);
}
