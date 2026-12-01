// SPDX-License-Identifier: MIT

use rune::{
    Cx, El, Env, Key, KeyEvent, Mods, PointerButton, Runtime, TextEdit, Tx, col, text_input,
};
use strata_kit::look::Look;

use super::*;
use crate::collection::element::{Collection, CollectionState};
use crate::contract::{EntryId, EntryKind, EntrySource, LinkTarget, ListEntry, ListSource};
use crate::icons_grid::{GridLines, TileMetrics};

const KEY: &str = "files";
const HOST: &str = "strip";
const BAR: &str = "bar";
const BOUNDED_PANE: &str = "files-pane";
const BOUNDED_FOOTER: &str = "footer";
const LONG_ERR: &str = "An existing file can’t become a folder in a narrow files pane";
const FRAME: f64 = 1.0 / 60.0;

fn opened(name: &str) -> RenameState {
    let mut st = RenameState::new();
    let _ = st.begin(KEY, EntryId::new(7), name, EntryKind::File, Initial::Stem);
    st
}

fn ended(st: &mut RenameState, polled: Polled) -> RenameIntent {
    assert!(!st.is_open() && polled.changed);
    <[RenameIntent; 1]>::try_from(polled.intents).unwrap()[0].clone()
}

fn typed(name: &str, text: &str) -> RenameState {
    let mut st = opened(name);
    st.edit.text = text.into();
    st
}

fn press(st: &mut RenameState, key: Key, mods: Mods, repeat: bool) -> Option<Polled> {
    st.key(&KeyEvent { key, mods }, repeat)
}

fn send(rt: &mut Runtime<App>, key: Key, mods: Mods, n: usize) {
    rt.key(KeyEvent { key, mods });
    frames(rt, n);
}

fn listing(n: usize) -> ListSource {
    ListSource::new(
        (1..=n as u64)
            .map(|i| {
                let (name, kind) = match i {
                    1 => ("Notes.md".into(), EntryKind::File),
                    3 => ("Projects".into(), EntryKind::Folder),
                    _ => (format!("item {i:03}.txt"), EntryKind::File),
                };
                ListEntry::new(EntryId::new(i), name, kind, "text")
            })
            .collect(),
    )
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum HostMenu {
    #[default]
    None,
    Real,
    Forgetful,
    HoldOnly,
}

struct App {
    listing: ListSource,
    coll: CollectionState,
    look: Look,
    rename: RenameState,
    other: TextEdit,
    heard: Vec<RenameIntent>,
    menu: HostMenu,
    menu_at: Option<rune::PointerPress>,
    collection_heard: Vec<String>,
    returns: Option<&'static str>,
    tile: Option<f32>,
    field_menu: bool,
    bounded_w: Option<f32>,
}

impl App {
    fn new(n: usize) -> Self {
        Self {
            listing: listing(n),
            coll: CollectionState::new(),
            look: Look::fallback(false),
            rename: RenameState::new(),
            other: TextEdit::new(""),
            heard: Vec::new(),
            menu: HostMenu::None,
            menu_at: None,
            collection_heard: Vec::new(),
            returns: None,
            tile: None,
            field_menu: true,
            bounded_w: None,
        }
    }
}

fn editor(s: &App) -> RenameEditor<App> {
    let mut ed = RenameEditor::new(|s: &App| &s.rename, |s: &mut App| &mut s.rename)
        .validate(|_: &App, _, name: &str| {
            if name.contains("//") {
                Some("Enter a name".into())
            } else if name.contains("bad/") {
                Some(LONG_ERR.into())
            } else {
                None
            }
        })
        .field_menu(s.field_menu)
        .on_intent(|s: &mut App, intent, _: &mut Tx| {
            if let RenameIntent::FieldMenu { at, .. } = &intent
                && s.menu != HostMenu::None
            {
                s.rename.menu_opened();
                if s.menu != HostMenu::HoldOnly {
                    s.menu_at = Some(rune::PointerPress { x: at.x, y: at.y });
                }
            }
            s.heard.push(intent);
        });
    if let Some(k) = s.returns {
        ed = ed.focus_return(k);
    }
    if s.bounded_w.is_some() {
        ed = ed.message_boundary(BOUNDED_PANE);
    }
    ed
}

fn collection(s: &App) -> Collection<App> {
    let list = Collection::new(
        KEY,
        |s: &App| (&s.listing, &s.coll),
        |s: &mut App| (&s.listing, &mut s.coll),
        |s: &App| &s.look,
        |_: &App| 0,
    )
    .rename(|s: &App| s.rename.renaming_in(KEY), editor(s).slot())
    .on_press(|s: &mut App, p, _| s.collection_heard.push(format!("press {:?}", p.button)))
    .on_intent(|s: &mut App, i, _| s.collection_heard.push(format!("{i:?}")));
    match s.tile {
        Some(size) => list.lines(GridLines::new(TileMetrics::new(&s.look, size, 2, false))),
        None => list,
    }
}

fn view(s: &App, _: &mut Cx<App>) -> El {
    let list = collection(s).build(s);
    let mut layer: Vec<El> = editor(s).message(s, &s.look).into_iter().collect();
    if let Some(pw) = s.bounded_w {
        let page = col()
            .w_full()
            .h_full()
            .child(
                col()
                    .key(BOUNDED_PANE)
                    .w(pw)
                    .grow(1.0)
                    .min_h(0.0)
                    .child(list),
            )
            .child(rune::el().key(BOUNDED_FOOTER).w_full().h(32.0));
        return rune_kit::root(page, layer);
    }
    let page = col()
        .w_full()
        .h_full()
        .child(
            text_input(&s.other, s.look.kit.ty.ui_compact)
                .single_line()
                .key("other")
                .label_static("Other")
                .w(120.0)
                .on_edit(|s: &mut App| &mut s.other),
        )
        .child(col().w(300.0).grow(1.0).min_h(0.0).child(list));
    let menu = rune_kit::context_menu("menu", rune::el().key("menu-trigger"), s.menu_at)
        .item(rune_kit::MenuItem::new("Copy"))
        .on_close(|s: &mut App| {
            s.menu_at = None;
            if s.menu == HostMenu::Real {
                let _ = s.rename.menu_closed();
            }
        })
        .build(&s.look.kit, &mut layer);
    rune_kit::root(page.child(menu), layer)
}

fn mount_app(app: App, size: (f32, f32)) -> Runtime<App> {
    let mut rt = Runtime::new(app, view, size, Env::new(false, 1.0));
    rt.poll = Some(|s: &mut App, _, _| {
        let p = s.rename.tick(KEY, &s.listing, &s.coll);
        s.heard.extend(p.intents);
        p.changed
    });
    rt.frame(0.0);
    frames(&mut rt, 2);
    rt
}

fn mount(n: usize) -> Runtime<App> {
    mount_app(App::new(n), (400.0, 300.0))
}

fn frames(rt: &mut Runtime<App>, n: usize) {
    for _ in 0..n {
        rt.frame(FRAME);
    }
}

fn begin(rt: &mut Runtime<App>, id: u64) {
    rt.update(|s, tx| {
        let id = EntryId::new(id);
        let idx = s.listing.index_of(id).unwrap();
        let name = s.listing.entry(idx).name.to_owned();
        let p = s
            .rename
            .begin(KEY, id, &name, EntryKind::File, Initial::Stem);
        s.heard.extend(p.intents);
        s.coll.reveal(KEY, &s.listing, idx, tx);
    });
    frames(rt, 4);
}

fn rect(rt: &Runtime<App>, key: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
        .rect
}

fn focused(rt: &Runtime<App>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key)
}

fn click_at(rt: &mut Runtime<App>, x: f32, y: f32, btn: PointerButton) {
    rt.pointer_move(x, y);
    rt.button_down(x, y, btn);
    frames(rt, 1);
    rt.button_up(x, y, btn);
    frames(rt, 3);
}

fn tap(rt: &mut Runtime<App>, key: &str) {
    let [x, y, w, h] = rect(rt, key);
    click_at(rt, x + w / 2.0, y + h / 2.0, PointerButton::Primary);
}

fn right_click_field(rt: &mut Runtime<App>) {
    let [x, y, w, h] = rect(rt, keys::FIELD);
    click_at(rt, x + w / 2.0, y + h / 2.0, PointerButton::Secondary);
}

fn last(rt: &Runtime<App>) -> Option<&RenameIntent> {
    rt.state.heard.last()
}

#[test]
fn state_machine_selection_commits_hold_and_key_routing() {
    use EntryKind as K;
    use Initial as I;
    for (name, kind, mode, want) in [
        ("Notes.md", K::File, I::Stem, "Notes"),
        ("archive.tar.gz", K::File, I::Stem, "archive.tar"),
        ("README", K::File, I::Stem, "README"),
        ("a.", K::File, I::Stem, "a"),
        ("café.txt", K::File, I::Stem, "café"),
        (".bashrc", K::File, I::Stem, ".bashrc"),
        ("photos.2024", K::Folder, I::Stem, "photos.2024"),
        ("link.d", K::Symlink(LinkTarget::Folder), I::Stem, "link.d"),
        ("new file.txt", K::File, I::All, "new file.txt"),
    ] {
        let (a, b) = initial_selection(name, kind, mode);
        assert_eq!(&name[a..b], want, "{name}");
    }

    let id7 = EntryId::new(7);
    let st = opened("Notes.md");
    assert!(st.edit.focused && st.edit.selected() == "Notes");
    assert_eq!(
        (st.renaming_in(KEY), st.renaming_in("other")),
        (Some(id7), None)
    );

    let mut st = typed("Notes.md", " notes.md ");
    let p = st.commit(By::Enter);
    assert_eq!(
        ended(&mut st, p),
        RenameIntent::Rename {
            id: id7,
            name: " notes.md ".into(),
            by: By::Enter
        }
    );
    let mut st = typed("Notes.md", "notes/todo.txt");
    let p = st.commit(By::Enter);
    assert_eq!(
        ended(&mut st, p),
        RenameIntent::Move {
            id: id7,
            path: "notes/todo.txt".into(),
            by: By::Enter
        }
    );

    for (text, invalid, why) in [
        ("", true, Kept::Empty),
        ("Notes.md", false, Kept::Unchanged),
        ("a//b", true, Kept::Invalid),
    ] {
        let mut st = typed("Notes.md", text);
        if invalid {
            st.validated(Some("Enter a name".into()));
        }
        assert_eq!(st.error().is_some(), invalid && !text.is_empty());
        let p = st.commit(By::Blur);
        assert_eq!(
            ended(&mut st, p),
            RenameIntent::Keep {
                id: id7,
                why,
                by: By::Blur
            }
        );
    }

    let mut st = opened("Notes.md");
    let p = st.begin(KEY, EntryId::new(8), "Other", K::Folder, I::Stem);
    assert_eq!(
        p.intents,
        [RenameIntent::Keep {
            id: id7,
            why: Kept::Cancelled,
            by: By::Host
        }]
    );
    assert_eq!(
        (st.renaming(), st.edit.selected()),
        (Some(EntryId::new(8)), "Other")
    );
    st.menu_opened();
    st.edit.focused = false;
    assert!(st.menu_closed().changed && st.edit.focused);

    let (src, coll) = (listing(10), CollectionState::new());
    let mut st = opened("Notes.md");
    let _ = st.tick(KEY, &src, &coll);
    st.hold(true);
    st.edit.focused = false;
    assert!(st.tick(KEY, &src, &coll).intents.is_empty() && st.is_open());
    st.hold(false);
    let p = st.tick(KEY, &src, &coll);
    assert_eq!(ended(&mut st, p).by(), Some(By::Blur));

    // Key routing: plain/Shift Enter & Escape; Ctrl/Alt/Logo ignored; repeat no-op; Tab/Shift+Tab; IME yields.
    let none = Mods::default();
    let shift = Mods {
        shift: true,
        ..none
    };
    for mods in [none, shift] {
        let mut st = typed("Notes.md", "x.md");
        let p = press(&mut st, Key::Enter, mods, false).unwrap();
        assert!(matches!(
            ended(&mut st, p),
            RenameIntent::Rename { by: By::Enter, .. }
        ));
        let mut st = typed("Notes.md", "x.md");
        let p = press(&mut st, Key::Escape, mods, false).unwrap();
        assert!(matches!(
            ended(&mut st, p),
            RenameIntent::Keep {
                why: Kept::Cancelled,
                by: By::Escape,
                ..
            }
        ));
    }
    for mods in [
        Mods { ctrl: true, ..none },
        Mods { alt: true, ..none },
        Mods { logo: true, ..none },
    ] {
        let mut st = typed("Notes.md", "x.md");
        assert!(press(&mut st, Key::Enter, mods, false).is_none() && st.is_open());
    }
    let mut st = typed("Notes.md", "x.md");
    assert!(
        press(&mut st, Key::Enter, none, true)
            .unwrap()
            .intents
            .is_empty()
    );
    let p = press(&mut st, Key::Tab, none, true).unwrap();
    assert_eq!(ended(&mut st, p).by().and_then(By::step), Some(1));
    let mut st = opened("Notes.md");
    let p = press(&mut st, Key::Tab, shift, false).unwrap();
    assert_eq!(ended(&mut st, p).by(), Some(By::Previous));
    let mut st = typed("Notes.md", "x.md");
    st.edit
        .ime(&rune::Ime::Preedit("か".into(), None, Vec::new()));
    assert!(
        [Key::Enter, Key::Escape, Key::Tab]
            .into_iter()
            .all(|k| press(&mut st, k, none, false).is_none())
    );
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "the edit's scope")]
fn a_tick_with_another_collections_state_is_a_host_bug() {
    let mut st = opened("Notes.md");
    let _ = st.tick("elsewhere", &listing(3), &CollectionState::new());
}

#[test]
fn mounted_blur_focus_return_scroll_cancel_relist_and_tile_reflow() {
    let mut rt = mount(20);
    begin(&mut rt, 1);
    assert_eq!(focused(&rt).as_deref(), Some(keys::FIELD));
    send(&mut rt, Key::Text("x".into()), Mods::default(), 2);
    tap(&mut rt, "other");
    assert_eq!(
        last(&rt),
        Some(&RenameIntent::Rename {
            id: EntryId::new(1),
            name: "x.md".into(),
            by: By::Blur
        })
    );
    assert_eq!(focused(&rt).as_deref(), Some("other"));

    for k in [Key::Enter, Key::Escape] {
        let mut rt = mount(20);
        begin(&mut rt, 1);
        send(&mut rt, k, Mods::default(), 3);
        assert!(!rt.state.rename.is_open() && focused(&rt).as_deref() == Some(KEY));
    }
    let mut rt = mount(20);
    begin(&mut rt, 1);
    rt.update(|s, tx| {
        let _ = s.rename.commit(By::Host);
        tx.blur();
    });
    frames(&mut rt, 3);
    assert!(!rt.state.rename.is_open() && !rt.state.rename.edit.focused);

    // Host-keyed collection returns focus to host/sibling/explicit focus_return.
    fn hosted(s: &App, sibling: bool) -> El {
        let list = Collection::new(
            KEY,
            |s: &App| (&s.listing, &s.coll),
            |s: &mut App| (&s.listing, &mut s.coll),
            |s: &App| &s.look,
            |_: &App| 0,
        )
        .keys_by_host()
        .rename(|s: &App| s.rename.renaming_in(KEY), editor(s).slot())
        .build(s);
        let mut host = col()
            .key(HOST)
            .focusable(true)
            .on_key(|_: &mut App, _: &KeyEvent, _: &mut Tx| false)
            .w(300.0)
            .h_full();
        if sibling {
            host = host.child(rune_kit::Button::new("Filter").build(&s.look.kit).key(BAR));
        }
        rune_kit::root(host.child(list), Vec::new())
    }
    let bare: fn(&App, &mut Cx<App>) -> El = |s, _| hosted(s, false);
    let with_sib: fn(&App, &mut Cx<App>) -> El = |s, _| hosted(s, true);
    for (sibling, returns, lands) in [
        (false, None, Some(HOST)),
        (true, None, Some(BAR)),
        (true, Some(HOST), Some(HOST)),
    ] {
        let mut rt = Runtime::new(
            App {
                returns,
                ..App::new(20)
            },
            if sibling { with_sib } else { bare },
            (400.0, 300.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        frames(&mut rt, 2);
        begin(&mut rt, 1);
        send(&mut rt, Key::Escape, Mods::default(), 3);
        assert_eq!(focused(&rt).as_deref(), lands);
    }

    // Scroll out of view -> By::Scrolled; insert above or tile reflow keeps edit; remove/rename elsewhere -> By::Listing.
    let mut rt = mount(300);
    begin(&mut rt, 150);
    let [x, y, w, h] = rect(&rt, "row-150");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    for _ in 0..20 {
        rt.wheel_event(
            rune::WheelEvent::new(0.0, 200.0)
                .at(x + w / 2.0, y)
                .precise(false),
        );
        frames(&mut rt, 2);
    }
    frames(&mut rt, 5);
    assert_eq!(last(&rt).and_then(RenameIntent::by), Some(By::Scrolled));

    let mut rt = mount(5);
    begin(&mut rt, 5);
    rt.update(|s, _| {
        let mut e = s.listing.entries().to_vec();
        e.insert(
            0,
            ListEntry::new(EntryId::new(99), "a above.txt", EntryKind::File, "text"),
        );
        s.listing.replace(e);
    });
    frames(&mut rt, 5);
    assert_eq!(rt.state.rename.renaming(), Some(EntryId::new(5)));

    let mut rt = mount_app(
        App {
            tile: Some(48.0),
            ..App::new(200)
        },
        (400.0, 300.0),
    );
    rt.update(|s, _| {
        let idx = s.listing.index_of(EntryId::new(120)).unwrap();
        s.coll.selection.select_only(&s.listing, idx);
    });
    begin(&mut rt, 120);
    frames(&mut rt, 10);
    let before = rt.state.coll.per_line();
    rt.update(|s, tx| {
        s.tile = Some(256.0);
        collection(s).reflow(s, tx);
    });
    frames(&mut rt, 10);
    assert!(
        rt.state.coll.per_line() != before && rt.state.rename.renaming() == Some(EntryId::new(120))
    );

    for remove in [true, false] {
        let mut rt = mount(20);
        begin(&mut rt, 3);
        rt.update(|s, _| {
            if remove {
                s.listing.retain(|e| e.id != EntryId::new(3));
            } else {
                let mut e = s.listing.entries().to_vec();
                e[2].name = "elsewhere.txt".into();
                s.listing.replace(e);
            }
        });
        frames(&mut rt, 3);
        assert_eq!(last(&rt).and_then(RenameIntent::by), Some(By::Listing));
    }
}

#[test]
fn mounted_pointer_paste_ime_host_menus_and_validation_callout() {
    let mut rt = mount(20);
    rt.state.coll.controllers.pointer =
        Some(Box::new(crate::collection::pointer::PointerIntent::new()));
    begin(&mut rt, 3);
    let [bx, by, _, bh] = rect(&rt, keys::EDITOR);
    let [fx, fy, fw, fh] = rect(&rt, keys::FIELD);
    for (x, y) in [
        (fx + fw / 2.0, by + 1.0),
        (fx + fw / 2.0, by + bh - 1.0),
        (bx + 1.0, by + bh / 2.0),
    ] {
        click_at(&mut rt, x, y, PointerButton::Primary);
        assert!(rt.state.rename.has_keyboard());
    }
    for (x, y) in [(fx + fw / 2.0, fy + fh / 2.0), (bx + 1.0, by + bh / 2.0)] {
        click_at(&mut rt, x, y, PointerButton::Middle);
        assert!(rt.state.collection_heard.is_empty() && rt.state.rename.has_keyboard());
    }
    click_at(&mut rt, bx + 1.0, by + bh / 2.0, PointerButton::Secondary);
    assert!(rt.popup_menu().is_none() && matches!(last(&rt), Some(RenameIntent::FieldMenu { .. })));
    let [rx, ry, rw, rh] = rect(&rt, "row-6");
    click_at(&mut rt, rx + rw / 2.0, ry + rh / 2.0, PointerButton::Middle);
    assert!(!rt.state.collection_heard.is_empty());

    // Paste strips newlines/tabs; PageUp/PageDown stay in field; IME blur commits unless cancelled.
    let mut rt = mount(60);
    begin(&mut rt, 12);
    rt.paste("a\nb\tc");
    frames(&mut rt, 2);
    assert_eq!(rt.state.rename.edit.text, "abc.txt");
    for mods in [
        Mods::default(),
        Mods {
            shift: true,
            ..Mods::default()
        },
    ] {
        for k in [Key::PageUp, Key::PageDown] {
            send(&mut rt, k, mods, 4);
            assert!(rt.state.rename.has_keyboard() && rt.state.rename.edit.text == "abc.txt");
        }
    }
    for (cancelled, want) in [(false, "かき.md"), (true, "か.md")] {
        let mut rt = mount(20);
        begin(&mut rt, 1);
        rt.ime(rune::Ime::Commit("か".into()));
        frames(&mut rt, 1);
        rt.ime(rune::Ime::Preedit("き".into(), Some((0, 3)), Vec::new()));
        frames(&mut rt, 1);
        send(&mut rt, Key::Escape, Mods::default(), 1);
        assert!(rt.state.rename.is_open());
        if cancelled {
            rt.ime(rune::Ime::Preedit(String::new(), None, Vec::new()));
            frames(&mut rt, 1);
        }
        tap(&mut rt, "other");
        assert_eq!(
            last(&rt),
            Some(&RenameIntent::Rename {
                id: EntryId::new(1),
                name: want.into(),
                by: By::Blur
            })
        );
    }

    // Host menus hold edit open & release on blur; field_menu(false) uses Rune popup.
    for (mode, via_key) in [
        (HostMenu::Real, false),
        (HostMenu::Real, true),
        (HostMenu::Forgetful, false),
        (HostMenu::HoldOnly, true),
    ] {
        let mut rt = mount(20);
        rt.state.menu = mode;
        begin(&mut rt, 1);
        if via_key {
            send(&mut rt, Key::ContextMenu, Mods::default(), 3);
        } else {
            right_click_field(&mut rt);
        }
        assert!(
            matches!(last(&rt), Some(RenameIntent::FieldMenu { .. })) && rt.state.rename.is_open()
        );
        if mode != HostMenu::HoldOnly {
            assert!(!rt.state.rename.edit.focused);
            send(&mut rt, Key::Escape, Mods::default(), 3);
        }
        assert!(rt.state.rename.has_keyboard());
        tap(&mut rt, "other");
        assert_eq!(last(&rt).and_then(RenameIntent::by), Some(By::Blur));
    }
    let mut rt = mount(20);
    rt.state.field_menu = false;
    begin(&mut rt, 1);
    right_click_field(&mut rt);
    assert!(
        rt.state.heard.is_empty()
            && rt.state.collection_heard.is_empty()
            && rt.popup_menu().is_some()
    );

    // Validation status a11y, click-through to underlying row, and bounded message flip + wrap.
    let mut rt = mount(20);
    begin(&mut rt, 1);
    for c in ["a", "/", "/"] {
        send(&mut rt, Key::Text(c.into()), Mods::default(), 1);
    }
    frames(&mut rt, 2);
    assert_eq!(rt.state.rename.error(), Some("Enter a name"));
    let mut stack = vec![rt.accessibility_json()];
    let mut node = None;
    while let Some(n) = stack.pop() {
        if let Some(ch) = n.get("children").and_then(|c| c.as_array()) {
            stack.extend(ch.iter().cloned());
        }
        if n["key"] == keys::MESSAGE {
            node = Some(n);
        }
    }
    let node = node.unwrap();
    assert!(node["role"] == "status" && node.get("actions").is_none());
    tap(&mut rt, keys::MESSAGE);
    assert_eq!(
        last(&rt),
        Some(&RenameIntent::Keep {
            id: EntryId::new(1),
            why: Kept::Invalid,
            by: By::Blur
        })
    );
    assert_eq!(
        rt.state.coll.selection.selected_ids(&rt.state.listing),
        [EntryId::new(2)]
    );

    let mut rt = mount_app(
        App {
            bounded_w: Some(480.0),
            ..App::new(25)
        },
        (520.0, 340.0),
    );
    let trigger = |rt: &mut Runtime<App>, id: u64| {
        begin(rt, id);
        for c in ["b", "a", "d", "/"] {
            send(rt, Key::Text(c.into()), Mods::default(), 1);
        }
        frames(rt, 4);
        assert_eq!(rt.state.rename.error(), Some(LONG_ERR));
    };
    trigger(&mut rt, 1);
    let (f1, m1, ft1) = (
        rect(&rt, keys::FIELD),
        rect(&rt, keys::MESSAGE),
        rect(&rt, BOUNDED_FOOTER),
    );
    assert!(m1[1] >= f1[1] + f1[3] && m1[1] + m1[3] <= ft1[1]);
    rt.state.bounded_w = Some(180.0);
    rt.invalidate();
    frames(&mut rt, 2);
    trigger(&mut rt, 25);
    let (pane, f2, m2, ft2) = (
        rect(&rt, BOUNDED_PANE),
        rect(&rt, keys::FIELD),
        rect(&rt, keys::MESSAGE),
        rect(&rt, BOUNDED_FOOTER),
    );
    assert!(
        m2[1] + m2[3] <= f2[1]
            && m2[1] + m2[3] <= ft2[1]
            && m2[0] >= pane[0]
            && m2[0] + m2[2] <= pane[0] + pane[2]
            && m2[3] > m1[3]
    );
}
