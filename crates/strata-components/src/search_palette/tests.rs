// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{Color, Cx, El, Env, Key, KeyEvent, Mods, PointerButton, Runtime, Tx};
use strata_kit::icons::IconName;
use strata_kit::look::{Look, LookParams};

use super::model::{Follow, Model};
use super::*;
use crate::contract::{OwnedGlyph, Point, ThumbKey};
use crate::thumbnails::{GLYPH, Step, THUMB, ThumbnailStore};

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
    return_focus: Option<&'static str>,
    show_view: bool,
    heard: Vec<PaletteIntent>,
}

impl Host {
    fn new(palette: PaletteState, text_size: u16) -> Self {
        Self {
            look: Look::fallback(false).with_params(&LookParams {
                text_size,
                ..LookParams::default()
            }),
            palette,
            thumbs: None,
            middle_click: true,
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
        .reduced_motion(true)
        .on_intent(|h: &mut Host, intent, _| h.heard.push(intent));
    if let Some(target) = h.return_focus {
        p = p.return_focus_on_open(target);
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

fn find(rt: &Runtime<Host>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
}

fn find_a11y(
    rt: &Runtime<Host>,
    key: &str,
) -> (Option<String>, Option<String>, Option<String>, bool) {
    let mut stack = vec![rt.accessibility_json()];
    while let Some(v) = stack.pop() {
        if v["key"] == key {
            let no_label = v["children"]
                .as_array()
                .into_iter()
                .flatten()
                .all(|c| c["role"] != "label");
            return (
                v["role"].as_str().map(str::to_owned),
                v["name"].as_str().map(str::to_owned),
                v["description"].as_str().map(str::to_owned),
                no_label,
            );
        }
        stack.extend(v["children"].as_array().into_iter().flatten().cloned());
    }
    panic!("missing a11y {key}");
}

#[test]
fn palette_phases_superseded_errors_highlight_intents_and_scroll_follow() {
    let mut tx = Tx::default();
    let mut s = PaletteState::new();
    let mode = search();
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

    // Loading -> non-done empty stays loading -> done empty shows NoResults; jump empty states.
    let (mut s, g) = typed("zz");
    let _ = s.deliver(Answer::new(g, Vec::new()), &mut tx);
    assert_eq!(s.phase(), Some(Phase::Loading("Searching…".into())));
    let _ = s.deliver(Answer::new(g, Vec::new()).done(), &mut tx);
    assert_eq!(
        s.phase(),
        Some(Phase::NoResults("No matching files or folders".into()))
    );

    let mut jmp = PaletteState::new();
    let g = query(&jmp.open(PaletteMode::jump())).generation;
    let _ = jmp.deliver(Answer::new(g, Vec::new()).done(), &mut tx);
    assert_eq!(
        jmp.phase(),
        Some(Phase::NoResults("No folder history yet".into()))
    );
    let g = query(&jmp.set_query("zz")).generation;
    let _ = jmp.deliver(Answer::new(g, Vec::new()).done(), &mut tx);
    assert_eq!(
        jmp.phase(),
        Some(Phase::NoResults("No matching folders".into()))
    );

    // Superseded answer dropped, stale Enter blocked, closed drops answers.
    let (mut s, old) = typed("no");
    let _ = s.deliver(Answer::new(old, items(&["notes"])), &mut tx);
    let new = query(&s.set_query("not")).generation;
    assert_eq!(s.open_highlighted(false, &mut tx), Polled::default());
    assert!(
        !s.deliver(Answer::new(old, items(&["noise"])).done(), &mut tx)
            .changed
    );
    let _ = s.deliver(Answer::new(new, items(&["notes", "nothing"])), &mut tx);
    assert_eq!(s.items().len(), 2);
    let _ = s.close();
    assert!(!s.deliver(Answer::new(new, items(&["x"])), &mut tx).changed);

    // Fail, unavailable, count announcements, partial causes.
    let (mut s, g) = typed("a");
    assert!(!s.fail(g + 1, "stale") && s.fail(g, "Read failed"));
    assert!(!s.busy() && s.phase() == Some(Phase::Error("Read failed".into())));
    let g = query(&s.set_query("ab")).generation;
    let _ = s.deliver(Answer::new(g, items(&["a", "b"])), &mut tx);
    assert_eq!(s.announced(), Some(2));
    let _ = s.deliver(
        Answer::new(g, items(&["a", "b", "c"]))
            .done()
            .partial("Unreadable: ~/x"),
        &mut tx,
    );
    assert_eq!(
        (s.announced(), s.partial()),
        (Some(3), Some("Unreadable: ~/x"))
    );
    let _ = s.deliver(Answer::new(g, items(&["a"])).done(), &mut tx);
    assert_eq!(s.partial(), None);

    let mut u = PaletteState::new();
    let g = query(&u.open(search())).generation;
    assert!(u.unavailable("No local search locations available."));
    assert!(
        !u.deliver(Answer::new(g, items(&["a"])).done(), &mut tx)
            .changed
    );
    assert!(!u.busy() && matches!(u.phase(), Some(Phase::Unavailable(_))));
    let _ = u.close();
    let _ = u.open(search());
    assert!(matches!(u.phase(), Some(Phase::Idle(_))));

    // Highlight stepping, id preservation across same/trimmed query, menu, reveal, open, toggle.
    let (mut s, g) = typed("a");
    assert!(!s.step(1));
    let _ = s.deliver(Answer::new(g, items(&["a", "b", "c"])), &mut tx);
    assert!(s.step(1) && s.step(1) && s.step(1) && s.highlighted() == Some(2));
    let _ = s.deliver(Answer::new(g, items(&["new", "a", "b", "c"])), &mut tx);
    assert_eq!(s.highlighted_item().unwrap().id, "c");
    let g = query(&s.set_query("a ")).generation;
    assert!(s.step(-1));
    let _ = s.deliver(Answer::new(g, items(&["new", "a", "b", "c"])), &mut tx);
    assert_eq!(s.highlighted_item().unwrap().id, "b");
    let g = query(&s.set_query("ab")).generation;
    assert!(s.step(1));
    let _ = s.deliver(Answer::new(g, items(&["new", "a"])), &mut tx);
    assert_eq!(s.highlighted(), Some(0));

    let p = s.menu("a", Point::new(3.0, 4.0));
    assert!(
        s.highlighted() == Some(1)
            && matches!(&p.intents[..], [PaletteIntent::ResultMenu { id, .. }] if id == "a")
    );
    assert_eq!(
        s.reveal("a", &mut tx).intents,
        [
            PaletteIntent::Reveal { id: "a".into() },
            PaletteIntent::Closed { by: By::Reveal }
        ]
    );
    let (mut s, g) = typed("a");
    let _ = s.deliver(Answer::new(g, items(&["a", "b"])).done(), &mut tx);
    assert!(s.step(1));
    assert_eq!(
        s.open_highlighted(false, &mut tx).intents,
        [
            PaletteIntent::Open {
                id: "b".into(),
                new_tab: false,
                via: Via::Key
            },
            PaletteIntent::Closed { by: By::Open },
        ]
    );
    assert!(!s.is_open() && s.items().is_empty());

    let mut t = PaletteState::new();
    let _ = t.toggle(search());
    assert_eq!(
        t.toggle(PaletteMode::jump()).intents,
        [PaletteIntent::Closed { by: By::Toggle }]
    );
    let _ = t.toggle(PaletteMode::jump());
    assert_eq!(
        t.mode().map(|m| m.field_label.as_str()),
        Some("Jump to a folder…")
    );

    // Scroll follow decisions.
    let mode = search();
    let mut m = Model::default();
    let g = m.request("a", &mode).generation;
    assert_eq!(
        m.arrive(Answer::new(g, items(&["b0", "b1", "b2", "b3"])), &mode),
        Some(Follow::Stay)
    );
    let above = Answer::new(g, items(&["a0", "b0", "b1", "b2", "b3"]));
    assert_eq!(m.arrive(above.clone(), &mode), Some(Follow::Keep));
    assert_eq!(m.arrive(above, &mode), Some(Follow::Stay));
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
    assert_eq!(m.arrive(Answer::new(g2 + 1, Vec::new()), &mode), None);
}

#[test]
fn mounted_memoization_a11y_middle_click_return_focus_footer_and_icons() {
    // 1. Row memoization & option a11y.
    let (palette, g) = typed("a");
    let mut rt = Runtime::new(
        Host::new(palette, 13),
        host_view,
        (960.0, 640.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    let builds = |rt: &mut Runtime<Host>, f: &mut dyn FnMut(&mut Host)| {
        let before = ROW_BUILDS.with(Cell::get);
        rt.update(|h, _| f(h));
        rt.frame(1.0 / 60.0);
        ROW_BUILDS.with(Cell::get) - before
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

    let key1 = option_key("p", 1);
    let opt = find(&rt, &key1);
    let texts: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.starts_with(&format!("{}/", opt.path)))
        .filter_map(|e| e.text)
        .collect();
    assert_eq!(texts, ["a", "/home/u/a"]);
    let (_, name, _, no_label) = find_a11y(&rt, &key1);
    assert!(name.as_deref() == Some("/home/u/a") && no_label);

    // 2. Middle click on/off.
    for middle_click in [false, true] {
        let (mut p, g) = typed("re");
        let _ = p.deliver(
            Answer::new(g, items(&["report.md", "readme.md"])),
            &mut Tx::default(),
        );
        let mut h = Host::new(p, 13);
        h.middle_click = middle_click;
        let mut rt = Runtime::new(h, host_view, (960.0, 640.0), Env::new(false, 1.0));
        rt.frame(0.0);
        let [x, y, w, h] = find(&rt, &option_key("p", 1)).visible;
        rt.button_down(x + w / 2.0, y + h / 2.0, PointerButton::Middle);
        rt.button_up(x + w / 2.0, y + h / 2.0, PointerButton::Middle);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.palette.is_open(), !middle_click);
        assert_eq!(
            rt.state.heard.contains(&PaletteIntent::Open {
                id: "readme.md".into(),
                new_tab: true,
                via: Via::Middle
            }),
            middle_click
        );
    }

    // 3. Delayed return_focus_on_open waits until newly mounted view shows.
    let mut h = Host::new(PaletteState::new(), 13);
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
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.palette.is_open());
    rt.update(|h, _| h.show_view = true);
    rt.frame(1.0 / 60.0);
    let mut focused = None;
    rt.update(|_, tx| focused = tx.focused().map(str::to_owned));
    assert_eq!(focused.as_deref(), Some("files"));

    // 4. Footer hints wrap on narrow viewports, partial note a11y (no tooltip), oversized hint caps.
    let make_mode = |last: &str| {
        let mut m = search();
        m.hints = vec![
            Hint::text("↑ / ↓  navigate"),
            Hint::icon(IconName::Enter, "open"),
            Hint::icon(IconName::FolderOpen, last),
        ];
        m
    };
    let mount_footer = |size, mode: PaletteMode, partial: Option<&str>| {
        let mut p = PaletteState::new();
        let _ = p.open(mode);
        let g = query(&p.set_query("strata")).generation;
        let mut ans = Answer::new(g, items(&["s1", "s2", "s3", "s4"])).done();
        if let Some(c) = partial {
            ans = ans.partial(c);
        }
        let _ = p.deliver(ans, &mut Tx::default());
        let mut rt = Runtime::new(Host::new(p, 13), host_view, size, Env::new(false, 1.0));
        rt.frame(0.0);
        rt
    };
    let mode = make_mode("Alt+Enter  open containing folder");
    let mut wide = mount_footer((1200.0, 760.0), mode.clone(), Some("Unreadable: ~/x"));
    assert!((find(&wide, "p-footer").rect[3] - FOOTER_HEIGHT).abs() <= 0.5);
    let wp = find(&wide, "p-partial");
    assert!(wp.help.is_none());
    let [px, py, pw, ph] = wp.visible;
    wide.pointer_move(px + pw / 2.0, py + ph / 2.0);
    wide.frame(1.0 / 60.0);
    let delay = wide.help_delay;
    wide.frame(delay + 0.1);
    assert_eq!(wide.help_tooltip(), None);
    let (role, name, desc, _) = find_a11y(&wide, "p-partial");
    assert_eq!(
        (role.as_deref(), name.as_deref(), desc.as_deref()),
        (
            Some("note"),
            Some(mode.partial.as_str()),
            Some("Unreadable: ~/x")
        )
    );

    let narrow = mount_footer((380.0, 300.0), mode, Some("Unreadable: ~/x"));
    let (nf, nr) = (
        find(&narrow, "p-footer").rect,
        find(&narrow, &results_key("p")).rect,
    );
    assert!(nf[3] > FOOTER_HEIGHT && nr[1] + nr[3] <= nf[1] + 0.5);

    let big_mode =
        make_mode("Alt+Enter  open containing folder in a brand new dedicated workspace window");
    let big = mount_footer((420.0, 300.0), big_mode, None);
    let f_pre = format!("{}/", find(&big, "p-footer").path);
    let hints: Vec<_> = big
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.path.starts_with(&f_pre) && e.text.is_some())
        .collect();
    assert!(!hints[0].text_cut && !hints[1].text_cut && hints[2].text_cut);

    // 5. Custom icon colors, badges, emoji vs thumbnail precedence, and live update_items.
    let red = Color {
        r: 0.86,
        g: 0.24,
        b: 0.24,
        a: 1.0,
    };
    let green = Color {
        r: 0.20,
        g: 0.68,
        b: 0.36,
        a: 1.0,
    };
    let (mut p, g) = typed("item");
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
    let _ = p.deliver(Answer::new(g, list).done(), &mut Tx::default());
    let mut host = Host::new(p, 13);
    host.thumbs = Some(ThumbnailStore::default());
    let mut rt = Runtime::new(host, host_view, (900.0, 600.0), Env::new(false, 1.0));
    rt.frame(0.0);
    let row = |rt: &Runtime<Host>, i: usize| -> Vec<rune::ElementInfo> {
        let needle = format!("/p-option-{i}/");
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
    assert_eq!(
        (parts.len(), parts[0].text_color, parts[1].text_color),
        (2, Some(red), Some(rt.state.look.ink_on(red)))
    );
    let r1 = row(&rt, 1);
    assert!(
        r1.iter().any(|e| e.text.as_deref() == Some("🚀"))
            && !r1.iter().any(|e| e.key.as_deref() == Some(THUMB))
    );
    assert!(row(&rt, 2).iter().any(|e| e.key.as_deref() == Some(THUMB)));
    rt.update(|h, _| {
        h.palette.set_highlighted(Some(1));
        assert!(h.palette.update_items(|i, item| if i == 0 {
            item.glyph = Some(OwnedGlyph::Emoji("🔥".into()));
            item.color = Some(green);
        }));
    });
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.palette.highlighted() == Some(1)
            && row(&rt, 0).iter().any(|e| e.text.as_deref() == Some("🔥"))
    );
}
