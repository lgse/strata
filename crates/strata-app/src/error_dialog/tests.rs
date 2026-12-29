// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{Key, Mods};
use strata_kit::icons::IconName;

use super::{Error, ErrorAction, Offer, show, shown_details};
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, hosted,
        view::{all, idle, press},
    },
};

fn is_open(host: &Offscreen) -> bool {
    !all(&host.tree(), &|n| n["role"] == "dialog").is_empty()
}

fn closed(host: &mut Offscreen) {
    assert!(host.run_until(PATIENCE, |h| !is_open(h)));
    idle(host);
}

fn el(host: &Offscreen, key: &str) -> rune::ElementInfo {
    host.runtime_ref()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
}

fn click(host: &mut Offscreen, key: &str) {
    while host.turn() {
        host.runtime().settle_all();
    }
    let [x, y, w, h] = el(host, key).visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
}

/// Whether the icon box and the main button are drawn in the danger colours.
fn in_danger(host: &mut Offscreen) -> [bool; 2] {
    while host.turn() {
        host.runtime().settle_all();
    }
    let danger = host.app().look.kit.c.danger;
    let shown = host.runtime_ref().elements();
    [
        shown.iter().any(|e| !e.exiting && e.fill == danger.bg),
        el(host, "error-primary").border_color == Some(danger.fg),
    ]
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut out = None;
    host.runtime()
        .update(|_: &mut App, tx| out = tx.focused().map(str::to_owned));
    out
}

#[test]
fn offered_actions_fifo_queue_and_delete_failure_buttons() {
    hosted(
        "error_dialog::tests",
        "offered_actions_fifo_queue_and_delete_failure_buttons",
        test_dialogs,
    );
}

fn test_dialogs(mut host: Offscreen) {
    thread_local! { static COUNTS: Cell<[u32; 4]> = const { Cell::new([0; 4]) }; }
    let bump = |i: usize| {
        let mut c = COUNTS.get();
        c[i] += 1;
        COUNTS.set(c);
    };
    let plain = Mods::default();
    idle(&mut host);

    // FIFO queue: primary focus ring; secondary skips First & resets focus; Enter runs Second; Escape skips Third.
    host.runtime().update(move |app, _| {
        show(
            app,
            Error::new("First", "D1")
                .offering(Offer::new("Act 1", IconName::Lock, move |_| bump(0))),
        );
        show(
            app,
            Error::new("Second", "D2")
                .offering(Offer::new("Act 2", IconName::Lock, move |_| bump(1))),
        );
        show(app, Error::new("Third", "D3"));
    });
    assert!(
        host.run_until(PATIENCE, |h| shown_details(h.app()).map(|d| d.2)
            == Some("First"))
    );
    idle(&mut host);
    let primary = el(&host, "error-primary");
    assert!(primary.focused && !primary.focus_visible);

    click(&mut host, "error-secondary");
    assert!(
        host.run_until(PATIENCE, |h| shown_details(h.app()).map(|d| d.2)
            == Some("Second"))
    );
    idle(&mut host);
    assert!(COUNTS.get()[0] == 0 && focused_key(&mut host).as_deref() == Some("error-primary"));

    press(&mut host, Key::Enter, plain);
    assert!(
        host.run_until(PATIENCE, |h| shown_details(h.app()).map(|d| d.2)
            == Some("Third"))
    );
    assert_eq!(COUNTS.get()[1], 1);
    assert_eq!(in_danger(&mut host), [true, false]);
    press(&mut host, Key::Escape, plain);
    closed(&mut host);
    assert_eq!(shown_details(host.app()), None);

    // Delete failure actions: [Reveal, Done, Retry] order, accessible label, Left focus cycle, Reveal & Retry actions.
    let full = "Show “short_full_untruncated_accessible_name.txt” in Folder";
    let open_del = |h: &mut Offscreen| {
        h.runtime().update(move |app, _| {
            let r1 = Some(ErrorAction::new("Delete Permanently", move |_, _| bump(2)).dangerous());
            let r2 = Some(
                ErrorAction::new("Show “short…name.txt” in Folder", move |_, _| bump(3))
                    .accessible_label(full),
            );
            show(
                app,
                Error::delete_failure("nested: Permission denied", r1, r2),
            );
        });
        assert!(h.run_until(PATIENCE, is_open));
        while h.turn() {
            h.runtime().settle_all();
        }
    };

    open_del(&mut host);
    assert_eq!(in_danger(&mut host), [true, true]);
    let rev = el(&host, "error-reveal");
    let xs = [
        rev.rect[0],
        el(&host, "error-secondary").rect[0],
        el(&host, "error-primary").rect[0],
    ];
    assert!(
        rev.label.as_deref() == Some(full)
            && xs[0] < xs[1]
            && xs[1] < xs[2]
            && focused_key(&mut host).as_deref() == Some("error-primary")
    );
    press(&mut host, Key::Left, plain);
    assert_eq!(focused_key(&mut host).as_deref(), Some("error-secondary"));
    press(&mut host, Key::Left, plain);
    assert_eq!(focused_key(&mut host).as_deref(), Some("error-reveal"));
    click(&mut host, "error-reveal");
    closed(&mut host);

    open_del(&mut host);
    press(&mut host, Key::Enter, plain);
    closed(&mut host);
    assert_eq!((COUNTS.get()[2], COUNTS.get()[3]), (1, 1));
}
