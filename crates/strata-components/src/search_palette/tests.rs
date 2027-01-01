// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{Color, Cx, El, Env, Key, KeyEvent, Mods, PointerButton, Runtime, Tx};
use strata_kit::icons::{FileCategory, IconName};
use strata_kit::look::Look;

use super::model::{Follow, Model};
use super::*;
use crate::contract::{OwnedGlyph, Point, ThumbKey};
use crate::thumbnails::{GLYPH, SYMLINK, Step, THUMB, ThumbnailStore};

mod perf;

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
        .expect("query")
}
fn items(ids: &[&str]) -> Vec<PaletteItem> {
    ids.iter()
        .map(|id| PaletteItem::new(*id, *id, format!("/home/u/{id}")))
        .collect()
}
fn typed(text: &str) -> (PaletteState, u64) {
    let mut s = PaletteState::new();
    let _ = s.open(search());
    let g = query(&s.set_query(text)).generation;
    (s, g)
}

struct Host {
    look: Look,
    palette: PaletteState,
    thumbs: Option<ThumbnailStore>,
    middle_click: bool,
    field_menu: bool,
    return_focus: Option<&'static str>,
    show_view: bool,
    heard: Vec<PaletteIntent>,
}
impl Host {
    fn new(palette: PaletteState) -> Self {
        Self {
            look: Look::fallback(false),
            palette,
            thumbs: None,
            middle_click: true,
            field_menu: true,
            return_focus: None,
            show_view: false,
            heard: Vec::new(),
        }
    }
}

fn host_view(h: &Host, _: &mut Cx<Host>) -> El {
    let mut layer = Vec::new();
    let mut p = SearchPalette::new("p", |h: &Host| &h.palette, |h: &mut Host| &mut h.palette)
        .middle_click_opens(h.middle_click)
        .field_menu(h.field_menu)
        .reduced_motion(true)
        .on_intent(|h: &mut Host, intent, _| h.heard.push(intent));
    if let Some(t) = h.return_focus {
        p = p.return_focus_on_open(t);
    }
    if h.thumbs.is_some() {
        p = p.thumbnails(|h: &Host| h.thumbs.as_ref().unwrap(), Step::new(32));
    }
    p.build(&h.look, h, &mut layer);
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

fn find(rt: &Runtime<Host>, k: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .expect(k)
}
fn find_a11y(
    rt: &Runtime<Host>,
    k: &str,
) -> (Option<String>, Option<String>, Option<String>, bool) {
    let mut stack = vec![rt.accessibility_json()];
    while let Some(v) = stack.pop() {
        if v["key"] == k {
            let no_lbl = v["children"]
                .as_array()
                .into_iter()
                .flatten()
                .all(|c| c["role"] != "label");
            return (
                v["role"].as_str().map(str::to_owned),
                v["name"].as_str().map(str::to_owned),
                v["description"].as_str().map(str::to_owned),
                no_lbl,
            );
        }
        stack.extend(v["children"].as_array().into_iter().flatten().cloned());
    }
    panic!("missing a11y {k}");
}

#[test]
fn phases_superseded_errors_highlight_intents_and_scroll_follow() {
    let (mut tx, mut s, mode) = (Tx::default(), PaletteState::new(), search());
    let idle = mode.idle.clone().unwrap();
    let g = query(&s.open(mode)).generation;
    assert!(s.busy() && s.phase() == Some(Phase::Idle(idle.first.clone())));
    let _ = s.deliver(Answer::new(g, items(&["x"])).done(), &mut tx);
    assert!(!s.busy() && s.phase() == Some(Phase::Idle(idle.first)));
    let g = query(&s.set_query("no")).generation;
    let _ = s.deliver(Answer::new(g, items(&["notes"])).done(), &mut tx);
    assert_eq!(s.phase(), Some(Phase::Results));
    let _ = s.set_query("");
    assert!(s.items().is_empty() && s.phase() == Some(Phase::Idle(idle.cleared)));

    // Superseded answer dropped & stale Enter blocked; close drops late delivery; fail & unavailable.
    let (mut s, old) = typed("no");
    let _ = s.deliver(Answer::new(old, items(&["notes"])), &mut tx);
    let new = query(&s.set_query("not")).generation;
    assert!(
        s.open_highlighted(false, &mut tx) == Polled::default()
            && !s
                .deliver(Answer::new(old, items(&["noise"])).done(), &mut tx)
                .changed
    );
    let _ = s.deliver(Answer::new(new, Vec::new()).done(), &mut tx);
    assert!(matches!(s.phase(), Some(Phase::NoResults(_))));
    let _ = s.close();
    assert!(!s.deliver(Answer::new(new, items(&["x"])), &mut tx).changed);

    let (mut s, g) = typed("a");
    assert!(
        !s.fail(g + 1, "stale")
            && s.fail(g, "Read failed")
            && !s.busy()
            && s.phase() == Some(Phase::Error("Read failed".into()))
    );
    let g = query(&s.set_query("ab")).generation;
    let _ = s.deliver(
        Answer::new(g, items(&["a", "b", "c"]))
            .done()
            .partial("Unreadable: ~/x"),
        &mut tx,
    );
    assert!(
        (s.announced(), s.partial()) == (Some(3), Some("Unreadable: ~/x"))
            && s.unavailable("No local search locations available.")
            && !s
                .deliver(Answer::new(g, items(&["a"])).done(), &mut tx)
                .changed
            && matches!(s.phase(), Some(Phase::Unavailable(_)))
    );

    // Highlight preservation across trimmed query, menu/reveal intents, scroll follow.
    let (mut s, g) = typed("a");
    let _ = s.deliver(Answer::new(g, items(&["a", "b", "c"])), &mut tx);
    assert!(s.step(1) && s.step(1));
    let _ = s.deliver(Answer::new(g, items(&["new", "a", "b", "c"])), &mut tx);
    assert_eq!(s.highlighted_item().unwrap().id, "c");
    let g = query(&s.set_query("a ")).generation;
    assert!(s.step(-1));
    let _ = s.deliver(Answer::new(g, items(&["new", "a", "b", "c"])), &mut tx);
    let p = s.menu("a", Point::new(3.0, 4.0));
    assert!(
        s.highlighted_item().unwrap().id == "a"
            && matches!(&p.intents[..], [PaletteIntent::ResultMenu { id, .. }] if id == "a")
            && s.reveal("a", &mut tx).intents
                == [
                    PaletteIntent::Reveal { id: "a".into() },
                    PaletteIntent::Closed { by: By::Reveal }
                ]
    );

    let (mode, mut m) = (search(), Model::default());
    let g = m.request("a", &mode).generation;
    let _ = m.arrive(Answer::new(g, items(&["b0", "b1", "b2", "b3"])), &mode);
    let above = Answer::new(g, items(&["a0", "b0", "b1", "b2", "b3"]));
    assert_eq!(
        (m.arrive(above.clone(), &mode), m.arrive(above, &mode)),
        (Some(Follow::Keep), Some(Follow::Stay))
    );
    assert!(m.step(1) && m.step(1));
    assert_eq!(
        m.arrive(
            Answer::new(g, items(&["a0", "a1", "a2", "b0", "b1", "b2", "b3"])),
            &mode
        ),
        Some(Follow::Reveal(5))
    );
    let g2 = m.request("ab", &mode).generation;
    assert_eq!(
        m.arrive(Answer::new(g2, items(&["c0"])), &mode),
        Some(Follow::Top)
    );
}

#[test]
fn mounted_memoization_a11y_middle_click_return_focus_footer_and_icons() {
    let (palette, g) = typed("a");
    let mut rt = Runtime::new(
        Host::new(palette),
        host_view,
        (960.0, 640.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let builds = |rt: &mut Runtime<Host>, f: &mut dyn FnMut(&mut Host)| {
        let b = ROW_BUILDS.with(Cell::get);
        rt.update(|h, _| f(h));
        rt.frame(1.0 / 60.0);
        ROW_BUILDS.with(Cell::get) - b
    };
    assert_eq!(
        builds(&mut rt, &mut |h| {
            let _ = h.palette.deliver(
                Answer::new(g, items(&["a", "b", "c", "d"])),
                &mut Tx::default(),
            );
        }),
        4
    );
    assert_eq!(
        builds(&mut rt, &mut |h| {
            let _ = h.palette.deliver(
                Answer::new(g, items(&["new", "a", "b", "c", "d", "e"])),
                &mut Tx::default(),
            );
        }),
        2
    );
    assert_eq!(builds(&mut rt, &mut |h| assert!(h.palette.step(1))), 2);
    let mut changed = items(&["new", "a", "b", "c", "d", "e"]);
    changed[3].matched = std::iter::once(0..1).collect();
    assert_eq!(
        builds(&mut rt, &mut |h| {
            let _ = h
                .palette
                .deliver(Answer::new(g, changed.clone()), &mut Tx::default());
        }),
        1
    );
    let (_, name, _, no_lbl) = find_a11y(&rt, &option_key("p", "a"));
    assert!(name.as_deref() == Some("/home/u/a") && no_lbl);

    // Middle click on/off.
    for middle in [false, true] {
        let (mut p, g) = typed("re");
        let _ = p.deliver(
            Answer::new(g, items(&["report.md", "readme.md"])),
            &mut Tx::default(),
        );
        let mut h = Host::new(p);
        h.middle_click = middle;
        let mut rt = Runtime::new(h, host_view, (960.0, 640.0), Env::new(false, 1.0));
        rt.frame(0.0);
        let [x, y, w, h] = find(&rt, &option_key("p", "readme.md")).visible;
        rt.button_down(x + w / 2.0, y + h / 2.0, PointerButton::Middle);
        rt.button_up(x + w / 2.0, y + h / 2.0, PointerButton::Middle);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            (
                rt.state.palette.is_open(),
                rt.state.heard.contains(&PaletteIntent::Open {
                    id: "readme.md".into(),
                    new_tab: true,
                    via: Via::Middle
                })
            ),
            (!middle, middle)
        );
    }

    // Delayed return_focus_on_open waits until newly mounted view shows.
    let mut h = Host::new(PaletteState::new());
    h.return_focus = Some("files");
    let mut rt = Runtime::new(h, host_view, (960.0, 640.0), Env::new(false, 1.0));
    rt.update(|h, tx| {
        tx.focus("opener", true);
        let g = query(&h.palette.open(search())).generation;
        let _ = h.palette.set_query("re");
        let _ = h
            .palette
            .deliver(Answer::new(g + 1, items(&["report.md"])), tx);
    });
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.palette.is_open());
    rt.update(|h, _| h.show_view = true);
    rt.frame(1.0 / 60.0);
    let mut foc = None;
    rt.update(|_, tx| foc = tx.focused().map(str::to_owned));
    assert_eq!(foc.as_deref(), Some("files"));

    // Partial note a11y + narrow footer wrap + custom icon/thumb precedence & live update_items.
    let mut m = search();
    m.hints = vec![
        Hint::text("↑ / ↓  navigate"),
        Hint::icon(IconName::Enter, "open"),
        Hint::icon(IconName::FolderOpen, "Alt+Enter  open containing folder"),
    ];
    let mut p = PaletteState::new();
    let _ = p.open(m.clone());
    let g = query(&p.set_query("item")).generation;
    let red = Color {
        r: 0.86,
        g: 0.24,
        b: 0.24,
        a: 1.0,
    };
    let list = vec![
        PaletteItem::new("fb", "fb", "/u/fb")
            .icon(IconName::Folder)
            .icon_key("strata-folder")
            .color(red)
            .glyph(OwnedGlyph::Icon("strata-star".into())),
        PaletteItem::new("ie", "ie.png", "/u/ie.png")
            .icon(IconName::File)
            .icon_key("strata-image")
            .glyph(OwnedGlyph::Emoji("🚀".into()))
            .thumb(ThumbKey::new(11)),
        PaletteItem::new("it", "it.png", "/u/it.png")
            .icon(IconName::File)
            .icon_key("strata-image")
            .thumb(ThumbKey::new(12)),
    ];
    let _ = p.deliver(
        Answer::new(g, list).done().partial("Unreadable: ~/x"),
        &mut Tx::default(),
    );
    let mut host = Host::new(p);
    host.thumbs = Some(ThumbnailStore::default());
    let mut rt = Runtime::new(host, host_view, (380.0, 300.0), Env::new(false, 1.0));
    rt.frame(0.0);
    let (role, name, desc, _) = find_a11y(&rt, "p-partial");
    assert!(
        (role.as_deref(), name.as_deref(), desc.as_deref())
            == (
                Some("note"),
                Some(m.partial.as_str()),
                Some("Unreadable: ~/x")
            )
            && find(&rt, "p-footer").rect[3] > FOOTER_HEIGHT
    );
    let row = |rt: &Runtime<Host>, i: usize| -> Vec<rune::ElementInfo> {
        let needle = format!("/{}/", option_key("p", &rt.state.palette.items()[i].id));
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting && e.path.contains(&needle))
            .collect()
    };
    let r0 = row(&rt, 0);
    let g0 = format!(
        "{}/",
        r0.iter()
            .find(|e| e.key.as_deref() == Some(GLYPH))
            .unwrap()
            .path
    );
    let parts: Vec<_> = r0.iter().filter(|e| e.path.starts_with(&g0)).collect();
    assert!(
        (parts.len(), parts[0].text_color, parts[1].text_color)
            == (2, Some(red), Some(rt.state.look.ink_on(red)))
            && row(&rt, 1).iter().any(|e| e.text.as_deref() == Some("🚀"))
            && !row(&rt, 1).iter().any(|e| e.key.as_deref() == Some(THUMB))
            && row(&rt, 2).iter().any(|e| e.key.as_deref() == Some(THUMB))
    );
    let links = |rt: &Runtime<Host>| -> Vec<usize> {
        (0..3)
            .filter(|i| {
                row(rt, *i)
                    .iter()
                    .any(|e| e.key.as_deref() == Some(SYMLINK))
            })
            .collect()
    };
    assert!(links(&rt).is_empty());
    rt.update(|h, _| {
        assert!(h.palette.update_items(|i, item| item.symlink = i != 1));
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(links(&rt), [0, 2]);
    rt.update(|h, _| {
        h.palette.set_highlighted(Some(1));
        assert!(h.palette.update_items(|i, item| if i == 0 {
            item.glyph = Some(OwnedGlyph::Emoji("🔥".into()));
        }));
    });
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.palette.highlighted() == Some(1)
            && row(&rt, 0).iter().any(|e| e.text.as_deref() == Some("🔥"))
    );
}

fn rclick(rt: &mut Runtime<Host>, key: &str) {
    let [x, y, w, h] = find(rt, key).visible;
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.secondary_down(x + w / 2.0, y + h / 2.0);
    rt.secondary_up(x + w / 2.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
}

#[test]
fn field_menu_and_context_menu_keys_keep_result_row_right_click_separate() {
    let shift_f10 = KeyEvent {
        key: Key::Function(10),
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    };
    let assert_field = |rt: &Runtime<Host>, emit: bool| {
        let field = rt
            .state
            .heard
            .iter()
            .any(|i| matches!(i, PaletteIntent::FieldMenu { .. }));
        let result = rt
            .state
            .heard
            .iter()
            .any(|i| matches!(i, PaletteIntent::ResultMenu { .. }));
        assert_eq!(
            (field, result, rt.popup_menu().is_some()),
            (emit, false, !emit)
        );
    };
    for field_menu in [true, false] {
        let (mut p, g) = typed("re");
        let _ = p.deliver(
            Answer::new(g, items(&["report.md", "readme.md"])),
            &mut Tx::default(),
        );
        let mut h = Host::new(p);
        h.field_menu = field_menu;
        let mut rt = Runtime::new(h, host_view, (960.0, 640.0), Env::new(false, 1.0));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.palette.highlighted(), Some(0));

        rclick(&mut rt, &field_key("p"));
        assert_field(&rt, field_menu);

        for ev in [KeyEvent::from(Key::ContextMenu), shift_f10.clone()] {
            rt.state.heard.clear();
            let _ = rt.resolve_popup(None);
            rt.frame(1.0 / 60.0);
            rt.key(ev);
            rt.frame(1.0 / 60.0);
            assert_field(&rt, field_menu);
        }

        rt.state.heard.clear();
        let _ = rt.resolve_popup(None);
        rt.frame(1.0 / 60.0);
        rclick(&mut rt, &option_key("p", "readme.md"));
        assert!(
            rt.state
                .heard
                .iter()
                .any(|i| matches!(i, PaletteIntent::ResultMenu { id, .. } if id == "readme.md"))
                && rt.popup_menu().is_none()
        );
    }
}

fn name_and_value(rt: &Runtime<Host>, k: &str) -> (Option<String>, Option<String>) {
    let mut stack = vec![rt.accessibility_json()];
    while let Some(v) = stack.pop() {
        if v["key"] == k {
            let text = |field: &str| v[field].as_str().map(str::to_owned);
            return (text("name"), text("value"));
        }
        stack.extend(v["children"].as_array().into_iter().flatten().cloned());
    }
    panic!("missing a11y {k}");
}

fn asked_sources(heard: &[PaletteIntent]) -> Vec<String> {
    heard
        .iter()
        .filter_map(|i| match i {
            PaletteIntent::Provider { id } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn provider_switcher_cycles_both_ways_names_the_source_and_describes_snippets() {
    let mut mode = search();
    mode.providers = ["Name search", "Documents", "Mail"]
        .iter()
        .enumerate()
        .map(|(i, label)| PaletteProvider {
            id: if i == 0 {
                String::new()
            } else {
                format!("acme.{i}")
            },
            label: (*label).into(),
        })
        .collect();
    mode.provider_label = "Search source".into();
    let mut state = PaletteState::new();
    let _ = state.open(mode.clone());
    let g = query(&state.set_query("budget")).generation;
    let _ = state.deliver(
        Answer::new(g, items(&["report.md"])).done(),
        &mut Tx::default(),
    );
    let mut rt = Runtime::new(
        Host::new(state),
        host_view,
        (960.0, 640.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    assert_eq!(
        name_and_value(&rt, "p-provider"),
        (Some("Search source".into()), Some("Name search".into())),
        "the switcher says the active source"
    );
    rt.key(KeyEvent::from(Key::Tab));
    rt.frame(1.0 / 60.0);
    let shift = Mods {
        shift: true,
        ..Default::default()
    };
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: shift,
    });
    rt.frame(2.0 / 60.0);
    assert_eq!(
        asked_sources(&rt.state.heard),
        ["acme.1", "acme.2"],
        "Tab asks for the next source, Shift+Tab wraps back to the last"
    );

    let mut switched = mode;
    switched.active_provider = 1;
    switched.snippets = true;
    rt.update(move |h, tx| {
        let asked = query(&h.palette.set_mode(switched));
        assert_eq!(asked.text, "budget");
        assert!(h.palette.items().is_empty());
        let _ = h.palette.deliver(
            Answer::new(
                asked.generation,
                vec![
                    PaletteItem::new("report.md", "report.md", "/home/u/report.md")
                        .snippet("quarterly budget"),
                ],
            )
            .done(),
            tx,
        );
    });
    rt.frame(3.0 / 60.0);
    assert_eq!(
        name_and_value(&rt, "p-provider").1.as_deref(),
        Some("Documents")
    );
    let (role, name, description, _) = find_a11y(&rt, &option_key("p", "report.md"));
    assert_eq!(role.as_deref(), Some("list-box-option"));
    assert_eq!(name.as_deref(), Some("/home/u/report.md"));
    assert_eq!(
        description.as_deref(),
        Some("quarterly budget"),
        "the snippet describes its row"
    );
}

#[test]
fn category_icon_colours_tint_palette_items_and_live_toggle() {
    let (mut s, g) = typed("cat");
    let red = Color {
        r: 0.86,
        g: 0.24,
        b: 0.24,
        a: 1.0,
    };
    let list = vec![
        PaletteItem::new("img", "photo.png", "/home/u/photo.png")
            .icon(IconName::File)
            .icon_key("strata-image")
            .icon_category(FileCategory::Images),
        PaletteItem::new("custom", "pic.jpg", "/home/u/pic.jpg")
            .icon(IconName::File)
            .icon_key("strata-image")
            .icon_category(FileCategory::Images)
            .color(red),
    ];
    let _ = s.deliver(Answer::new(g, list).done(), &mut Tx::default());
    let mut host = Host::new(s);
    host.look.category_icons = true;
    let expected = strata_kit::slots::category::color(&host.look, FileCategory::Images);
    let accent = host.look.kit.c.icon_accent;
    let mut rt = Runtime::new(host, host_view, (380.0, 300.0), Env::new(false, 1.0));
    rt.frame(0.0);
    let glyph_colours = |rt: &Runtime<Host>, id: &str| -> Vec<Color> {
        let needle = format!("/{}/", option_key("p", id));
        let glyph = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.path.contains(&needle) && e.key.as_deref() == Some(GLYPH))
            .expect("glyph");
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting && e.path.starts_with(&glyph.path))
            .filter_map(|e| e.text_color)
            .collect()
    };
    assert!(glyph_colours(&rt, "img").contains(&expected));
    assert!(glyph_colours(&rt, "custom").contains(&red));

    rt.update(|h, _| h.look.category_icons = false);
    rt.invalidate();
    for _ in 0..120 {
        rt.frame(1.0 / 60.0);
    }
    assert!(glyph_colours(&rt, "img").contains(&accent));
}
