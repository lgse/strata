// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods};

use crate::filter_bar::prompt::{
    By, Candidate, Candidates, FooterPrompt, Polled, PromptIntent, PromptSpec, PromptState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum P {
    Find,
    Filter,
    Go,
    Rename,
}

fn press(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent {
        key: Key::Command(c),
        mods: Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    }
}

fn query(p: &Polled<P>) -> u64 {
    p.intents
        .iter()
        .find_map(|i| match i {
            PromptIntent::Complete { query, .. } => Some(query.generation),
            _ => None,
        })
        .expect("query")
}

fn deliver(st: &mut PromptState<P>, g: u64, names: &[&str], done: bool) -> Polled<P> {
    st.deliver(Candidates {
        generation: g,
        items: names
            .iter()
            .map(|n| Candidate::folder(*n, *n, "~", format!("~/{n}/")))
            .collect(),
        done,
    })
}

fn submit(p: &Polled<P>) -> Option<(String, Option<String>, bool, bool)> {
    p.intents.iter().find_map(|i| match i {
        PromptIntent::Submit {
            text,
            chosen,
            stepped,
            settled,
            ..
        } => Some((text.clone(), chosen.clone(), *stepped, *settled)),
        _ => None,
    })
}

#[test]
fn prompt_lifecycle_candidates_waiting_submit_guards_and_position_hint() {
    // 1. Replacing cancels completion & dismisses prior text; selection ranges; undo/repeat/blur/hold rules.
    let mut st = PromptState::new();
    let _ = st.open(P::Go, PromptSpec::go(), "", None);
    st.edit.text = "smb://user:secret@host".into();
    let out = st.open(P::Filter, PromptSpec::filter(), "", None);
    assert!(out.intents.contains(&PromptIntent::CancelCompletion));
    assert!(out.intents.contains(&PromptIntent::Dismissed {
        kind: P::Go,
        text: "smb://user:secret@host".into(),
        by: By::Replaced
    }));
    assert_eq!((st.kind(), st.text()), (Some(P::Filter), ""));

    let _ = st.open(P::Filter, PromptSpec::filter(), "rep md", None);
    assert!(st.focused() && st.edit.range() == (6, 6));
    let _ = st.open(
        P::Rename,
        PromptSpec::rename(),
        "report.final.pdf",
        Some(0..12),
    );
    assert_eq!(st.edit.range(), (0, 12));

    let _ = st.open(P::Go, PromptSpec::go(), "", None);
    assert_eq!(
        (st.key(&ctrl('z'), false), st.key(&ctrl('y'), false)),
        (Some(Polled::default()), Some(Polled::default()))
    );
    let _ = st.open(P::Find, PromptSpec::find(), "x", None);
    assert!(
        st.key(&ctrl('z'), false).is_none()
            && st.key(&press(Key::Enter), true) == Some(Polled::default())
            && st.key(&press(Key::Escape), true) == Some(Polled::default())
            && st.is_open()
    );

    let _ = st.open(P::Filter, PromptSpec::filter(), "rep", None);
    let _ = st.tick();
    st.hold_open(true);
    st.edit.focused = false;
    assert!(st.tick() == Polled::default() && st.is_open());
    st.hold_open(false);
    assert!(
        st.tick().intents.contains(&PromptIntent::Dismissed {
            kind: P::Filter,
            text: "rep".into(),
            by: By::Blur
        }) && !st.is_open()
    );

    // Closing drops any active hold.
    let _ = st.open(P::Find, PromptSpec::find(), "rep", None);
    st.hold_open(true);
    let _ = st.close();
    let _ = st.open(P::Find, PromptSpec::find(), "", None);
    let _ = st.tick();
    st.edit.focused = false;
    assert!(
        st.tick()
            .intents
            .iter()
            .any(|i| matches!(i, PromptIntent::Dismissed { by: By::Blur, .. }))
            && !st.is_open()
    );

    // 2. Candidate stepping, batch preservation, stale generation guards, Tab completion, and waiting submit.
    let _ = st.open(P::Find, PromptSpec::find(), "", None);
    assert_eq!(
        st.key(&press(Key::Down), false).unwrap().intents,
        [PromptIntent::Step {
            kind: P::Find,
            delta: 1
        }]
    );
    let _ = st.open(P::Rename, PromptSpec::rename(), "a", None);
    assert_eq!(st.key(&press(Key::Down), false), Some(Polled::default()));

    let g = query(&st.open(P::Go, PromptSpec::go(), "", None));
    let _ = deliver(&mut st, g, &["a", "b"], false);
    let _ = st.key(&press(Key::Up), false);
    assert!(st.chosen_index() == Some(1) && st.stepped());
    let _ = deliver(&mut st, g, &["c", "a", "b"], false);
    assert!(st.chosen().map(|c| c.id.as_str()) == Some("b") && st.stepped());
    let _ = deliver(&mut st, g, &["b", "c", "a"], true);
    assert!(st.chosen_index() == Some(0) && st.stepped());

    st.edit.text = "x".into();
    let next = query(&st.edited());
    assert!(
        next > g
            && deliver(&mut st, g, &["stale"], true) == Polled::default()
            && st.candidates().len() == 3
    );

    let g = query(&st.open(P::Go, PromptSpec::go(), "", None));
    let _ = st.close();
    let g2 = query(&st.open(P::Go, PromptSpec::go(), "", None));
    assert!(g2 != g && deliver(&mut st, g, &["stale"], true) == Polled::default());

    let g = query(&st.open(P::Go, PromptSpec::go(), "~/d", None));
    let _ = deliver(&mut st, g, &["dev", "docs"], true);
    assert!(
        st.key(
            &KeyEvent {
                key: Key::Tab,
                mods: Mods {
                    shift: true,
                    ..Mods::default()
                }
            },
            false
        )
        .is_none()
    );
    let _ = st.key(&press(Key::Down), false);
    let out = st.key(&press(Key::Tab), false).unwrap();
    assert!(st.text() == "~/docs/" && !st.stepped() && submit(&out).is_none() && query(&out) > g);

    let g = query(&st.open(P::Go, PromptSpec::go(), "~/d", None));
    assert!(
        !submit(&st.key(&press(Key::Enter), false).unwrap())
            .unwrap()
            .3
            && st.wait_until_settled(st.serial())
    );
    let _ = deliver(&mut st, g, &["dev"], false);
    assert_eq!(
        submit(&deliver(&mut st, g, &["dev", "docs"], true)),
        Some(("~/d".into(), Some("dev".into()), false, true))
    );

    let _ = st.open(P::Go, PromptSpec::go(), "~/d", None);
    assert!(st.wait_until_settled(st.serial()));
    st.edit.text = "~/do".into();
    let g2 = query(&st.edited());
    assert!(submit(&deliver(&mut st, g2, &["docs"], true)).is_none());

    // 3. Stale refuse/hint answers dropped; position hint tracks multiple candidates & hides for <=1.
    let _ = st.open(P::Rename, PromptSpec::rename(), "notes.txt", None);
    let asked = st.serial();
    st.edit.text = "notes2.txt".into();
    let _ = st.edited();
    assert!(!st.refuse(asked, "old") && !st.show_hint(asked, Some("old".into())));
    let cur = st.serial();
    assert!(st.show_hint(cur, Some("Checking".into())) && st.refuse(cur, "exists") && st.invalid());
    let _ = st.key(&press(Key::Escape), false);
    assert!(!st.is_open() && !st.show_hint(cur, Some("late".into())));

    let view = FooterPrompt::new(
        "prompt",
        |st: &PromptState<P>| st,
        |st: &mut PromptState<P>| st,
    );
    for spec in [
        PromptSpec::go(),
        PromptSpec::move_to(),
        PromptSpec::copy_to(),
        PromptSpec::extract_to(),
        PromptSpec::jump(),
        PromptSpec::recent(),
    ] {
        let mut st = PromptState::new();
        let g = query(&st.open(P::Go, spec, "", None));
        let _ = deliver(&mut st, g, &["only"], true);
        assert_eq!(view.hint(&st), None);
        let _ = deliver(&mut st, g, &["alpha", "beta", "gamma"], true);
        assert_eq!(view.hint(&st).as_deref(), Some("1 of 3"));
        let _ = st.key(&press(Key::Up), false);
        assert_eq!(view.hint(&st).as_deref(), Some("3 of 3"));
        assert!(
            st.show_hint(st.serial(), Some("Already here".into()))
                && view.hint(&st).as_deref() == Some("Already here")
        );
    }
}

#[test]
fn field_menu_toggle_routes_between_intent_and_runes_native_menu() {
    struct Host {
        look: strata_kit::look::Look,
        prompt: PromptState<P>,
        field_menu: bool,
        heard: Vec<PromptIntent<P>>,
    }
    fn view(h: &Host, cx: &mut rune::Cx<Host>) -> rune::El {
        let mut layer = Vec::new();
        let prompt =
            FooterPrompt::new("prompt", |h: &Host| &h.prompt, |h: &mut Host| &mut h.prompt)
                .field_menu(h.field_menu)
                .on_intent(|h: &mut Host, intent, _| h.heard.push(intent));
        let bar = rune::col()
            .w_full()
            .h_full()
            .children(prompt.build(h, &h.look, cx, &mut layer));
        rune_kit::root(bar, layer)
    }
    let shift_f10 = KeyEvent {
        key: Key::Function(10),
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    };
    let check = |rt: &rune::Runtime<Host>, emit: bool| {
        let emitted = rt
            .state
            .heard
            .iter()
            .any(|i| matches!(i, PromptIntent::FieldMenu { .. }));
        assert_eq!((emitted, rt.popup_menu().is_some()), (emit, !emit));
    };
    for field_menu in [true, false] {
        let mut prompt = PromptState::new();
        let g = query(&prompt.open(P::Go, PromptSpec::go(), "~/d", None));
        let _ = deliver(&mut prompt, g, &["dev", "docs"], true);
        let host = Host {
            look: strata_kit::look::Look::fallback(false),
            prompt,
            field_menu,
            heard: Vec::new(),
        };
        let mut rt = rune::Runtime::new(host, view, (600.0, 300.0), rune::Env::new(false, 1.0));
        rt.frame(1.0 / 60.0);
        let [x, y, w, h] = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("prompt-field"))
            .expect("prompt-field")
            .visible;
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        rt.secondary_down(x + w / 2.0, y + h / 2.0);
        rt.secondary_up(x + w / 2.0, y + h / 2.0);
        rt.frame(1.0 / 60.0);
        check(&rt, field_menu);

        for ev in [KeyEvent::from(Key::ContextMenu), shift_f10.clone()] {
            rt.state.heard.clear();
            let _ = rt.resolve_popup(None);
            rt.frame(1.0 / 60.0);
            rt.key(ev);
            rt.frame(1.0 / 60.0);
            check(&rt, field_menu);
        }
    }
}
