// SPDX-License-Identifier: MIT

use rune::{El, LiveRegion, TextEdit, el, text_input};
use strata_qa::Backend as _;

use super::super::{backend::Rune, input_log::InputLog};
use crate::{
    App,
    host::offscreen::Offscreen,
    slots::{Entry, Frame, Place},
    test_support::{hosted_over, idle_view, view::idle},
};

fn parts() -> Vec<Entry<App>> {
    struct View;
    fn scene(app: &App, _: &mut Frame<'_, App>) -> Option<El> {
        let mut edit = TextEdit::new("one\ntwo");
        (edit.focused, edit.anchor, edit.focus) = (true, 4, 7);
        Some(
            el().key("made-view")
                .child(
                    el().key("made-preview")
                        .role("region")
                        .label("Model preview")
                        .busy(true)
                        .size(200.0, 120.0),
                )
                .child(
                    el().key("made-status")
                        .role("status")
                        .label("Files on clipboard")
                        .size(180.0, 24.0),
                )
                .child(
                    text_input(&edit, app.look.kit.ty.ui)
                        .key("made-notes")
                        .focusable(true)
                        .label("Notes")
                        .size(200.0, 80.0),
                ),
        )
    }
    vec![Entry {
        name: "made-view",
        kind: std::any::TypeId::of::<View>,
        place: Place::View(idle_view("made-view", scene, |_| true)),
        listen: |_| None,
        publish: |_| {},
        caught_up: |_| {},
        customized: |_| {},
        poll: |_, _, _| false,
        switched: |_, _| {},
        tab_hidden: |_, _| {},
        tab_shown: |_, _| {},
        commands: &[],
        keyboard: |_| None,
    }]
}

fn check(mut host: Offscreen) {
    idle(&mut host);
    host.runtime().update(|_, tx| {
        tx.focus("made-notes", false);
        tx.announce("Copied", LiveRegion::Polite);
    });
    idle(&mut host);

    let backend = Rune::new(host, InputLog::from_environment().unwrap());
    let mut stack = vec![backend.window().unwrap()];
    let mut nodes = Vec::new();
    while let Some(node) = stack.pop() {
        stack.extend(backend.children(&node));
        nodes.push(node);
    }

    assert_eq!(
        nodes
            .iter()
            .filter(|n| backend.role(n) == "status bar")
            .map(|n| backend.name(n))
            .collect::<Vec<_>>(),
        ["Files on clipboard"]
    );
    let preview = nodes
        .iter()
        .find(|n| backend.name(n) == "Model preview")
        .unwrap();
    assert!(backend.states(preview).busy && !backend.states(&nodes[0]).busy);
    let f = backend
        .field(nodes.iter().find(|n| backend.name(n) == "Notes").unwrap())
        .unwrap();
    assert_eq!(
        (f.text.as_str(), f.selection, f.caret),
        ("one\ntwo", Some([4, 7]), 7)
    );
}

#[test]
fn runtime_busy_multiline_selection_and_announcer_filtering_hold_in_stage() {
    hosted_over(
        "qa::stage::tests",
        "runtime_busy_multiline_selection_and_announcer_filtering_hold_in_stage",
        parts,
        check,
    );
}
