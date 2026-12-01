// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::accesskit::{Action, Live};
use rune::{Cx, El, Env, Key, KeyEvent, Mods, PointerButton, Runtime, Tx};
use strata_kit::look::Look;

use super::controllers::ArchivePointer;
use super::{
    ArchiveDir, ArchiveItem, ArchivePrompt, ArchiveState, ArchiveTree, ArchiveView, PromptState,
    file_size,
};
use crate::collection::element::{
    Activation, Ctx, Effect, Hit, Intent, PointerController, PointerInput, PointerPhase, Region,
};
use crate::collection::keyboard::{Command, Target};
use crate::collection::selection::Selection;
use crate::contract::{Direction, EntryId, EntrySource, Point, Rect, UniformRows};

const DT: f64 = 1.0 / 60.0;

fn frames<S>(rt: &mut Runtime<S>, n: usize) {
    for _ in 0..n {
        rt.frame(DT);
    }
}
fn press<S>(rt: &mut Runtime<S>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    frames(rt, 3);
}

fn tree() -> ArchiveTree {
    let mut next = 7_000_000u64;
    let f = |n: &str, size| ArchiveItem::File {
        name: n.into(),
        size,
        icon: String::new(),
    };
    let d = |n: &str, children| {
        ArchiveItem::Dir(ArchiveDir {
            name: n.into(),
            children,
        })
    };
    ArchiveTree::new(
        ArchiveDir {
            name: String::new(),
            children: vec![
                d(
                    "docs",
                    vec![d("api", vec![f("index.html", 2048)]), f("guide.md", 900)],
                ),
                d("src", vec![]),
                f("README.md", 12_400),
            ],
        },
        move || {
            next += 1;
            EntryId::new(next)
        },
    )
}

#[test]
fn listing_navigation_pointer_and_key_map() {
    let mut l = super::ArchiveListing::new(tree());
    assert_eq!(
        (l.len(), l.counts(), l.size(0), l.size(2)),
        (3, (1, 2), None, Some(12_400))
    );
    let docs = l.id_at(0);
    assert!(l.open(0) && l.crumbs() == ["docs"] && l.index_of(docs).is_none());
    assert!(
        l.open(0)
            && l.depth() == 2
            && l.go_to(0) == Some(0)
            && l.index_of(docs) == Some(0)
            && !l.open(2)
    );
    assert_eq!(
        (file_size(12_400), file_size(999_960)),
        ("12.4 kB".into(), "1 MB".into())
    );

    fn walk(l: &mut super::ArchiveListing, out: &mut Vec<u64>) {
        let depth = l.depth();
        for i in 0..l.len() {
            out.push(l.id_at(i).get());
            if l.is_dir(i) {
                assert!(l.open(i));
                walk(l, out);
                l.go_to(depth);
            }
        }
    }
    let mut ids = Vec::new();
    walk(&mut l, &mut ids);
    ids.sort_unstable();
    ids.dedup();
    assert!(ids.len() == 6 && ids.iter().all(|&id| id > 7_000_000));

    let click = |p: &mut ArchivePointer,
                 sel: &mut Selection,
                 idx: usize,
                 mods: Mods,
                 clicks: u32,
                 travel: f32| {
        let g = UniformRows::new(l.len(), 24.0, 300.0);
        let at = Point::new(40.0, 24.0 * idx as f32 + 12.0);
        let hit = Hit {
            index: Some(idx),
            region: Region::Name,
        };
        let (mut down, mut up) = (
            PointerInput::new(PointerPhase::Down, PointerButton::Primary, at, hit),
            PointerInput::new(PointerPhase::Up, PointerButton::Primary, at, hit),
        );
        (down.mods, down.clicks, up.mods, up.clicks, up.travel) =
            (mods, clicks, mods, clicks, Point::new(travel, 0.0));
        let mut cx = Ctx::new(&l, &g, Rect::new(0.0, 0.0, 300.0, 72.0), 0.0, sel);
        p.pointer(&down, &mut cx);
        p.pointer(&up, &mut cx);
        cx.effects().iter().any(|e| {
            matches!(
                e,
                Effect::Intent(Intent::Activate {
                    how: Activation::Click,
                    ..
                })
            )
        })
    };
    let (mut p, mut sel) = (ArchivePointer::default(), Selection::new());
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    assert!(
        !click(&mut p, &mut sel, 2, Mods::default(), 1, 0.0) && sel.cursor() == Some(l.id_at(2))
    );
    assert!(click(&mut p, &mut sel, 0, shift, 1, 0.0) && sel.selected_ids(&l) == [l.id_at(0)]);
    let (mut p2, mut sel2) = (ArchivePointer::default(), Selection::new());
    assert!(
        !click(&mut p2, &mut sel2, 0, Mods::default(), 2, 0.0)
            && !click(&mut p2, &mut sel2, 0, Mods::default(), 1, 20.0)
            && sel2.is_empty()
    );

    let map = super::controllers::key_map();
    assert!(
        map.chords_for(Command::Extend(Target::Step(Direction::Down)))
            .is_empty()
            && map.chords_for(Command::SelectAll).is_empty()
            && !map.chords_for(Command::Activate).is_empty()
            && !map
                .chords_for(Command::Select(Target::Step(Direction::Left)))
                .is_empty()
    );
}

#[test]
fn archive_prompt_errors_reveal_escape_and_submit() {
    struct App {
        prompt: PromptState,
        look: Look,
        escaped: bool,
        submitted: Vec<String>,
        reject: bool,
    }
    let mount = |focus: bool, reject: bool| {
        let mut prompt = PromptState::default();
        if focus {
            prompt.focus();
        }
        let mut rt = Runtime::new(
            App {
                prompt,
                look: Look::fallback(false),
                escaped: false,
                submitted: Vec::new(),
                reject,
            },
            |s: &App, _: &mut Cx<App>| {
                ArchivePrompt::new(&s.prompt, |s: &mut App| &mut s.prompt)
                    .on_field_key(|s: &mut App, ev, _| {
                        let esc = ev.key == Key::Escape;
                        s.escaped |= esc;
                        esc
                    })
                    .on_unlock(|s: &mut App, pw, _| {
                        s.submitted.push(pw);
                        if s.reject {
                            s.prompt
                                .set_error(Some("The password is incorrect.".into()));
                        }
                    })
                    .build(&s.look)
            },
            (420.0, 400.0),
            Env::new(false, 1.0),
        );
        frames(&mut rt, 3);
        rt
    };
    let a11y_click = |rt: &mut Runtime<App>, id: &str| {
        assert!(rt.accessibility_action(id, Action::Click, None));
        frames(rt, 3);
    };
    let live_ids = |rt: &Runtime<App>| -> Vec<u64> {
        rt.accessibility_tree()
            .nodes
            .iter()
            .filter(|(_, n)| {
                n.live() == Some(Live::Polite)
                    && (n.label().is_some_and(|s| !s.is_empty())
                        || n.value().is_some_and(|s| !s.is_empty()))
            })
            .map(|(id, _)| id.0)
            .collect()
    };

    // Wrong password clears input, rotates polite live-region id; Escape stays focused.
    let mut rt = mount(false, true);
    rt.state.prompt.edit.replace_text("hunter2");
    a11y_click(&mut rt, "archive-prompt-unlock");
    let first = live_ids(&rt);
    assert!(rt.state.prompt.edit.text.is_empty() && first.len() == 1);
    a11y_click(&mut rt, "archive-prompt-unlock");
    assert_ne!(live_ids(&rt), first);

    let mut rt = mount(true, true);
    press(&mut rt, Key::Escape);
    assert!(rt.state.escaped && rt.state.prompt.edit.focused);

    // Reveal toggle via Tab+Space/Enter/a11y, reset, and submit in masked & revealed states.
    let mut rt = mount(true, false);
    press(&mut rt, Key::Text("hunter2".into()));
    press(&mut rt, Key::Tab);
    press(&mut rt, Key::Text(" ".into()));
    assert!(
        rt.state.prompt.is_revealed()
            && rt.state.prompt.edit.is_secure()
            && !rt.state.prompt.edit.is_masked()
            && rt.state.submitted.is_empty()
    );
    press(&mut rt, Key::Enter);
    assert!(!rt.state.prompt.is_revealed() && rt.state.prompt.edit.is_masked());
    a11y_click(&mut rt, "archive-prompt-reveal");
    rt.update(|s, _| s.prompt.reset());
    frames(&mut rt, 3);
    assert!(!rt.state.prompt.is_revealed() && rt.state.prompt.edit.text.is_empty());

    rt.update(|s, tx| {
        s.prompt.focus();
        tx.focus("archive-prompt-field", true);
    });
    frames(&mut rt, 3);
    press(&mut rt, Key::Text("masked-pw".into()));
    press(&mut rt, Key::Enter);
    a11y_click(&mut rt, "archive-prompt-reveal");
    rt.update(|s, _| s.prompt.edit.replace_text("plain-pw"));
    rt.frame(DT);
    a11y_click(&mut rt, "archive-prompt-unlock");
    assert_eq!(rt.state.submitted, ["masked-pw", "plain-pw"]);
}

#[test]
fn archive_view_a11y_leave_crumbs_before_keys_and_select_edge() {
    thread_local! {
        static PASSED: Cell<u32> = const { Cell::new(0) };
        static LEFT: Cell<u32> = const { Cell::new(0) };
    }
    struct App {
        archive: ArchiveState,
        look: Look,
        leave: bool,
        claim_down: bool,
        intercepted: u32,
    }
    let mount = |leave: bool, enter: bool| {
        let mut archive = ArchiveState::new("archive", tree());
        if enter {
            archive.enter();
        }
        let mut rt = Runtime::new(
            App {
                archive,
                look: Look::fallback(false),
                leave,
                claim_down: false,
                intercepted: 0,
            },
            |s: &App, _: &mut Cx<App>| -> El {
                let mut v = ArchiveView::new(
                    |s: &App| &s.archive,
                    |s: &mut App| &mut s.archive,
                    |s: &App| &s.look,
                )
                .before_keys(|s: &mut App, ev, _| {
                    let hit = s.claim_down && ev.key == Key::Down;
                    s.intercepted += u32::from(hit);
                    hit
                });
                if s.leave {
                    v = v.on_leave(|_: &mut App, _: &mut Tx| LEFT.with(|l| l.set(l.get() + 1)));
                }
                v.build(s)
            },
            (420.0, 400.0),
            Env::new(false, 1.0),
        );
        rt.on_key = Some(|_, _, _| {
            PASSED.with(|p| p.set(p.get() + 1));
            true
        });
        frames(&mut rt, 5);
        rt
    };
    let click_label = |rt: &mut Runtime<App>, label: &str| {
        let r = rt
            .elements()
            .into_iter()
            .find(|e| e.label.as_deref() == Some(label))
            .unwrap()
            .rect;
        let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(DT);
        rt.pointer_up(x, y);
        rt.frame(DT);
    };

    // File row exposes size as a11y description; folder omits it.
    let rt = mount(false, false);
    let desc = |name: &str| {
        let mut stack = vec![rt.accessibility_json()];
        while let Some(v) = stack.pop() {
            if v["role"] == "list-box-option" && v["name"] == name {
                return v["description"].as_str().map(str::to_owned);
            }
            if let Some(c) = v["children"].as_array() {
                stack.extend(c.iter().cloned());
            }
        }
        panic!("no {name}");
    };
    assert_eq!(
        (desc("README.md").as_deref(), desc("docs/")),
        (Some("12.4 kB"), None)
    );

    // Left at root calls on_leave or bubbles; inside subfolder goes up.
    for (in_docs, leave, want_p, want_l) in [
        (false, true, 0, 1),
        (false, false, 1, 0),
        (true, true, 0, 0),
    ] {
        PASSED.with(|p| p.set(0));
        LEFT.with(|l| l.set(0));
        let mut rt = mount(leave, false);
        if in_docs {
            click_label(&mut rt, "docs/");
            rt.frame(DT);
            click_label(&mut rt, "guide.md");
        } else {
            click_label(&mut rt, "README.md");
        }
        press(&mut rt, Key::Left);
        assert_eq!(
            (
                PASSED.with(Cell::get),
                LEFT.with(Cell::get),
                rt.state.archive.at_root()
            ),
            (want_p, want_l, true)
        );
    }

    // Crumb/Up buttons restore list focus; before_keys & select_edge honor empty folder.
    let mut rt = mount(false, false);
    click_label(&mut rt, "docs/");
    rt.frame(0.6);
    click_label(&mut rt, "api/");
    let focused = |rt: &Runtime<App>| {
        rt.elements()
            .into_iter()
            .find(|e| e.focused && !e.exiting)
            .and_then(|e| e.key)
    };
    click_label(&mut rt, "docs");
    assert_eq!(
        (rt.state.archive.listing().depth(), focused(&rt).as_deref()),
        (1, Some("archive"))
    );
    click_label(&mut rt, "Go up one level");
    assert!(rt.state.archive.at_root() && focused(&rt).as_deref() == Some("archive"));

    let mut rt = mount(false, true);
    let cursor = |rt: &Runtime<App>| {
        let l = rt.state.archive.listing();
        Some(
            l.entry(rt.state.archive.coll.selection.cursor_index(l)?)
                .name
                .to_owned(),
        )
    };
    rt.update(|s, tx| {
        s.claim_down = true;
        tx.focus("archive", true);
    });
    rt.frame(DT);
    press(&mut rt, Key::Down);
    assert_eq!(
        (rt.state.intercepted, cursor(&rt).as_deref()),
        (1, Some("docs/"))
    );
    let mut ok = false;
    rt.update(|s, tx| ok = s.archive.select_edge(true, tx));
    rt.frame(DT);
    assert!(ok && cursor(&rt).as_deref() == Some("README.md"));
    rt.update(|s, tx| assert!(s.archive.open(1, tx)));
    rt.update(|s, tx| ok = s.archive.select_edge(true, tx));
    assert!(!ok);
}
