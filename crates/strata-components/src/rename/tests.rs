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
const PANE: &str = "files-pane";
const FOOTER: &str = "footer";
const LONG_ERR: &str = "An existing file can’t become a folder in a narrow files pane";
const DT: f64 = 1.0 / 60.0;

fn opened(name: &str) -> RenameState {
    let mut st = RenameState::new();
    let _ = st.begin(KEY, EntryId::new(7), name, EntryKind::File, Initial::Stem);
    st
}
fn ended(st: &mut RenameState, p: Polled) -> RenameIntent {
    assert!(!st.is_open() && p.changed && p.intents.len() == 1);
    p.intents.into_iter().next().unwrap()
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

struct App {
    listing: ListSource,
    coll: CollectionState,
    look: Look,
    rename: RenameState,
    other: TextEdit,
    heard: Vec<RenameIntent>,
    host_menu: bool,
    menu_at: Option<rune::PointerPress>,
    coll_heard: Vec<String>,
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
            host_menu: false,
            menu_at: None,
            coll_heard: Vec::new(),
            returns: None,
            tile: None,
            field_menu: true,
            bounded_w: None,
        }
    }
}

fn editor(s: &App) -> RenameEditor<App> {
    let mut ed = RenameEditor::new(|s: &App| &s.rename, |s: &mut App| &mut s.rename)
        .validate(|_: &App, _, n: &str| {
            if n.contains("//") {
                Some("Enter a name".into())
            } else if n.contains("bad/") {
                Some(LONG_ERR.into())
            } else {
                None
            }
        })
        .field_menu(s.field_menu)
        .on_intent(|s: &mut App, intent, _: &mut Tx| {
            if let RenameIntent::FieldMenu { at, .. } = &intent
                && s.host_menu
            {
                s.rename.menu_opened();
                s.menu_at = Some(rune::PointerPress { x: at.x, y: at.y });
            }
            s.heard.push(intent);
        });
    if let Some(k) = s.returns {
        ed = ed.focus_return(k);
    }
    if s.bounded_w.is_some() {
        ed = ed.message_boundary(PANE);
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
    .on_press(|s: &mut App, p, _| s.coll_heard.push(format!("press {:?}", p.button)))
    .on_intent(|s: &mut App, i, _| s.coll_heard.push(format!("{i:?}")));
    match s.tile {
        Some(sz) => list.lines(GridLines::new(TileMetrics::new(&s.look, sz, 2, false))),
        None => list,
    }
}

fn mount_app(app: App, size: (f32, f32)) -> Runtime<App> {
    let mut rt = Runtime::new(
        app,
        |s: &App, _: &mut Cx<App>| {
            let list = collection(s).build(s);
            let mut layer: Vec<El> = editor(s).message(s, &s.look).into_iter().collect();
            if let Some(pw) = s.bounded_w {
                return rune_kit::root(
                    col()
                        .w_full()
                        .h_full()
                        .child(col().key(PANE).w(pw).grow(1.0).min_h(0.0).child(list))
                        .child(rune::el().key(FOOTER).w_full().h(32.0)),
                    layer,
                );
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
                    let _ = s.rename.menu_closed();
                })
                .build(&s.look.kit, &mut layer);
            rune_kit::root(page.child(menu), layer)
        },
        size,
        Env::new(false, 1.0),
    );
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
        rt.frame(DT);
    }
}
fn send(rt: &mut Runtime<App>, key: Key, mods: Mods, n: usize) {
    rt.key(KeyEvent { key, mods });
    frames(rt, n);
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
fn rect(rt: &Runtime<App>, k: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .expect(k)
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
fn tap(rt: &mut Runtime<App>, k: &str) {
    let [x, y, w, h] = rect(rt, k);
    click_at(rt, x + w / 2.0, y + h / 2.0, PointerButton::Primary);
}
fn last(rt: &Runtime<App>) -> Option<&RenameIntent> {
    rt.state.heard.last()
}

#[test]
fn state_machine_selection_commits_hold_and_keys() {
    use {EntryKind as K, Initial as I};
    for (name, kind, mode, want) in [
        ("Notes.md", K::File, I::Stem, "Notes"),
        (".bashrc", K::File, I::Stem, ".bashrc"),
        ("link.d", K::Symlink(LinkTarget::Folder), I::Stem, "link.d"),
        ("new.txt", K::File, I::All, "new.txt"),
    ] {
        let (a, b) = initial_selection(name, kind, mode);
        assert_eq!(&name[a..b], want);
    }

    let id7 = EntryId::new(7);
    let mut st = opened("Notes.md");
    assert!(
        st.edit.focused && st.renaming_in(KEY) == Some(id7) && st.renaming_in("other").is_none()
    );
    st.edit.text = "notes/todo.txt".into();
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
        let mut st = opened("Notes.md");
        st.edit.text = text.into();
        if invalid {
            st.validated(Some("Enter a name".into()));
        }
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

    let (src, coll) = (listing(10), CollectionState::new());
    let mut st = opened("Notes.md");
    let _ = st.tick(KEY, &src, &coll);
    st.hold(true);
    st.edit.focused = false;
    assert!(st.tick(KEY, &src, &coll).intents.is_empty() && st.is_open());
    st.hold(false);
    let p = st.tick(KEY, &src, &coll);
    assert_eq!(ended(&mut st, p).by(), Some(By::Blur));

    let (none, shift) = (
        Mods::default(),
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    let mut st = opened("Notes.md");
    assert!(
        st.key(
            &KeyEvent {
                key: Key::Enter,
                mods: Mods { ctrl: true, ..none }
            },
            false
        )
        .is_none()
    );
    let p = st
        .key(
            &KeyEvent {
                key: Key::Tab,
                mods: shift,
            },
            false,
        )
        .unwrap();
    assert_eq!(ended(&mut st, p).by(), Some(By::Previous));
    let mut st = opened("Notes.md");
    st.edit
        .ime(&rune::Ime::Preedit("か".into(), None, Vec::new()));
    assert!(
        [Key::Enter, Key::Escape, Key::Tab]
            .into_iter()
            .all(|k| st.key(&KeyEvent::from(k), false).is_none())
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
fn mounted_focus_scroll_relist_reflow_pointer_menus_and_callout() {
    let mut rt = mount(20);
    begin(&mut rt, 1);
    assert_eq!(focused(&rt).as_deref(), Some(keys::FIELD));
    send(&mut rt, Key::Text("x".into()), Mods::default(), 2);
    tap(&mut rt, "other");
    assert!(
        last(&rt)
            == Some(&RenameIntent::Rename {
                id: EntryId::new(1),
                name: "x.md".into(),
                by: By::Blur
            })
            && focused(&rt).as_deref() == Some("other")
    );
    begin(&mut rt, 1);
    send(&mut rt, Key::Escape, Mods::default(), 3);
    assert!(!rt.state.rename.is_open() && focused(&rt).as_deref() == Some(KEY));

    // Host-keyed focus return: sibling default vs explicit focus_return.
    for (returns, lands) in [(None, Some(BAR)), (Some(HOST), Some(HOST))] {
        let mut rt = Runtime::new(
            App {
                returns,
                ..App::new(20)
            },
            |s: &App, _| {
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
                let h = col()
                    .key(HOST)
                    .focusable(true)
                    .on_key(|_: &mut App, _: &KeyEvent, _: &mut Tx| false)
                    .w(300.0)
                    .h_full()
                    .child(rune_kit::Button::new("Filter").build(&s.look.kit).key(BAR))
                    .child(list);
                rune_kit::root(h, Vec::new())
            },
            (400.0, 300.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        frames(&mut rt, 2);
        begin(&mut rt, 1);
        send(&mut rt, Key::Escape, Mods::default(), 3);
        assert_eq!(focused(&rt).as_deref(), lands);
    }

    // Scroll out -> By::Scrolled; tile reflow keeps edit; remove -> By::Listing.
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
    rt.update(|s, _| s.listing.retain(|e| e.id != EntryId::new(120)));
    frames(&mut rt, 3);
    assert_eq!(last(&rt).and_then(RenameIntent::by), Some(By::Listing));

    // Pointer guards, paste strip, IME commit, host menu + field_menu(false), validation callout clamping.
    let mut rt = mount(20);
    rt.state.coll.controllers.pointer =
        Some(Box::new(crate::collection::pointer::PointerIntent::new()));
    begin(&mut rt, 3);
    let ([bx, by, _, bh], [fx, fy, fw, fh]) = (rect(&rt, keys::EDITOR), rect(&rt, keys::FIELD));
    click_at(&mut rt, bx + 1.0, by + bh / 2.0, PointerButton::Primary);
    click_at(&mut rt, fx + fw / 2.0, fy + fh / 2.0, PointerButton::Middle);
    assert!(rt.state.coll_heard.is_empty() && rt.state.rename.has_keyboard());
    click_at(&mut rt, bx + 1.0, by + bh / 2.0, PointerButton::Secondary);
    assert!(rt.popup_menu().is_none() && matches!(last(&rt), Some(RenameIntent::FieldMenu { .. })));

    begin(&mut rt, 12);
    rt.paste("a\nb\tc");
    frames(&mut rt, 2);
    assert_eq!(rt.state.rename.edit.text, "a b\tc.txt");
    begin(&mut rt, 1);
    rt.ime(rune::Ime::Commit("か".into()));
    frames(&mut rt, 1);
    rt.ime(rune::Ime::Preedit("き".into(), Some((0, 3)), Vec::new()));
    frames(&mut rt, 1);
    send(&mut rt, Key::Escape, Mods::default(), 1);
    assert!(rt.state.rename.is_open());
    tap(&mut rt, "other");
    assert_eq!(
        last(&rt),
        Some(&RenameIntent::Rename {
            id: EntryId::new(1),
            name: "かき.md".into(),
            by: By::Blur
        })
    );

    rt.state.host_menu = true;
    begin(&mut rt, 1);
    let [x, y, w, h] = rect(&rt, keys::FIELD);
    click_at(&mut rt, x + w / 2.0, y + h / 2.0, PointerButton::Secondary);
    assert!(matches!(last(&rt), Some(RenameIntent::FieldMenu { .. })) && rt.state.rename.is_open());
    send(&mut rt, Key::Escape, Mods::default(), 3);
    assert!(rt.state.rename.has_keyboard());
    tap(&mut rt, "other");
    assert_eq!(last(&rt).and_then(RenameIntent::by), Some(By::Blur));
    rt.state.host_menu = false;
    rt.state.field_menu = false;
    rt.state.heard.clear();
    begin(&mut rt, 1);
    let [x, y, w, h] = rect(&rt, keys::FIELD);
    click_at(&mut rt, x + w / 2.0, y + h / 2.0, PointerButton::Secondary);
    assert!(rt.state.heard.is_empty() && rt.popup_menu().is_some());

    let mut rt = mount_app(
        App {
            bounded_w: Some(180.0),
            ..App::new(25)
        },
        (520.0, 340.0),
    );
    begin(&mut rt, 25);
    for c in ["b", "a", "d", "/"] {
        send(&mut rt, Key::Text(c.into()), Mods::default(), 1);
    }
    frames(&mut rt, 4);
    let (pane, f2, m2, ft2) = (
        rect(&rt, PANE),
        rect(&rt, keys::FIELD),
        rect(&rt, keys::MESSAGE),
        rect(&rt, FOOTER),
    );
    assert!(
        rt.state.rename.error() == Some(LONG_ERR)
            && rt.accessibility_json().to_string().contains("\"status\"")
            && m2[1] + m2[3] <= f2[1]
            && m2[1] + m2[3] <= ft2[1]
            && m2[0] >= pane[0]
            && m2[0] + m2[2] <= pane[0] + pane[2]
    );
}
