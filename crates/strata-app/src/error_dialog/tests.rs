// SPDX-License-Identifier: MIT

use std::cell::Cell;

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_components::dialog::Tone;
use strata_kit::icons::IconName;

use super::{Error, ErrorAction, Offer, show, shown_details};
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, hosted, send_key},
};

const MODULE: &str = "error_dialog::tests";

thread_local! {
    /// How often the offered action ran.
    static RAN: Cell<u32> = const { Cell::new(0) };
}

fn is_open(node: &Value) -> bool {
    node["role"] == "dialog"
        || node["children"]
            .as_array()
            .is_some_and(|children| children.iter().any(is_open))
}

fn open(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, _| {
        let offer = Offer::new("Act", IconName::Lock, |_: &mut App| {
            RAN.set(RAN.get() + 1);
        });
        show(app, Error::new("Failed", "Why it failed").offering(offer));
    });
    let shown = host.run_until(PATIENCE, |host| is_open(&host.tree()));
    assert!(shown, "no dialog");
}

fn closed(host: &mut Offscreen, after: &str) {
    let gone = host.run_until(PATIENCE, |host| !is_open(&host.tree()));
    assert!(gone, "the dialog stayed after {after}");
    while host.turn() {}
}

fn press(host: &mut Offscreen, key: Key) {
    send_key(
        host,
        KeyEvent {
            key,
            mods: Mods::default(),
        },
    );
}

/// Clicks the dialog's element keyed `key`, as a pointer does.
fn click(host: &mut Offscreen, key: &str) {
    while host.turn() {
        host.runtime().settle_all();
    }
    let elements = host.runtime().elements();
    let button = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key));
    let [x, y, w, h] = button.expect("the button is drawn").visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
}

#[test]
fn the_offered_action_runs_once_on_return_and_never_on_escape_or_close() {
    hosted(
        MODULE,
        "the_offered_action_runs_once_on_return_and_never_on_escape_or_close",
        |mut host| {
            while host.turn() {}

            open(&mut host);
            let primary = host
                .runtime()
                .elements()
                .into_iter()
                .find(|el| !el.exiting && el.key.as_deref() == Some("error-primary"))
                .expect("error primary button");
            assert!(
                primary.focused && primary.focus_visible,
                "error dialog primary button must show focus ring on initial open"
            );
            press(&mut host, Key::Enter);
            closed(&mut host, "Return");
            assert_eq!(RAN.get(), 1, "Return runs the action once");

            open(&mut host);
            press(&mut host, Key::Escape);
            closed(&mut host, "Escape");
            assert_eq!(RAN.get(), 1, "Escape runs nothing");

            open(&mut host);
            click(&mut host, "error-secondary");
            closed(&mut host, "Close");
            assert_eq!(RAN.get(), 1, "Close runs nothing");
        },
    );
}

fn dialog_description(node: &Value) -> Option<String> {
    if node["role"] == "dialog" {
        return node["description"].as_str().map(str::to_owned);
    }
    node["children"]
        .as_array()
        .and_then(|children| children.iter().find_map(dialog_description))
}

#[test]
fn information_and_partial_failure_variants_expose_expected_subtitles_and_tones() {
    hosted(
        MODULE,
        "information_and_partial_failure_variants_expose_expected_subtitles_and_tones",
        |mut host| {
            while host.turn() {}

            host.runtime().update(|app, _| {
                show(
                    app,
                    Error::information("2 items renamed", "These names were already taken", "• a"),
                );
            });
            assert!(host.run_until(PATIENCE, |h| is_open(&h.tree())));
            assert_eq!(
                shown_details(host.app()),
                Some((
                    IconName::Info,
                    Tone::Accent,
                    "2 items renamed",
                    Some("These names were already taken"),
                    "• a",
                ))
            );
            assert_eq!(
                dialog_description(&host.tree()).as_deref(),
                Some("These names were already taken")
            );
            press(&mut host, Key::Escape);
            closed(&mut host, "info Escape");

            host.runtime().update(|app, _| {
                show(app, Error::partial_failure("1 item kept"));
            });
            assert!(host.run_until(PATIENCE, |h| is_open(&h.tree())));
            assert_eq!(
                shown_details(host.app()),
                Some((
                    IconName::Close,
                    Tone::Danger,
                    "Completed with errors",
                    Some("Some items could not be processed"),
                    "1 item kept",
                ))
            );
            assert_eq!(
                dialog_description(&host.tree()).as_deref(),
                Some("Some items could not be processed")
            );
        },
    );
}

#[test]
fn delete_failure_actions_run_once_and_escape_or_done_runs_nothing() {
    hosted(
        MODULE,
        "delete_failure_actions_run_once_and_escape_or_done_runs_nothing",
        |mut host| {
            thread_local! {
                static RETRY_RAN: Cell<u32> = const { Cell::new(0) };
                static REVEAL_RAN: Cell<u32> = const { Cell::new(0) };
            }
            let open_delete = |host: &mut Offscreen, with_retry: bool, with_reveal: bool| {
                host.runtime().update(move |app: &mut App, _| {
                    let retry = with_retry.then(|| {
                        ErrorAction::new("Delete Permanently", |_, _| {
                            RETRY_RAN.set(RETRY_RAN.get() + 1);
                        })
                    });
                    let reveal = with_reveal.then(|| {
                        ErrorAction::new("Show “short…name.txt” in Folder", |_, _| {
                            REVEAL_RAN.set(REVEAL_RAN.get() + 1);
                        })
                        .accessible_label(
                            "Show “short_full_untruncated_accessible_name.txt” in Folder",
                        )
                    });
                    show(
                        app,
                        Error::delete_failure("nested: Permission denied", retry, reveal),
                    );
                });
                assert!(host.run_until(PATIENCE, |h| is_open(&h.tree())));
                while host.turn() {
                    host.runtime().settle_all();
                }
            };
            let focused_key = |host: &mut Offscreen| {
                let mut focused = None;
                host.runtime()
                    .update(|_: &mut App, tx| focused = tx.focused().map(str::to_owned));
                focused
            };

            while host.turn() {}

            // Reveal-only: [Reveal, Close] with Close primary/focused and full accessible name.
            open_delete(&mut host, false, true);
            {
                let elements = host.runtime().elements();
                let reveal = elements
                    .iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some("error-secondary"))
                    .expect("reveal button");
                let close = elements
                    .iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some("error-primary"))
                    .expect("close button");
                assert_eq!(
                    reveal.label.as_deref(),
                    Some("Show “short_full_untruncated_accessible_name.txt” in Folder")
                );
                assert_eq!(close.label.as_deref(), Some("Close"));
                assert!(reveal.rect[0] < close.rect[0], "Reveal precedes Close");
            }
            assert_eq!(focused_key(&mut host).as_deref(), Some("error-primary"));
            press(&mut host, Key::Escape);
            closed(&mut host, "Escape without retry");
            assert_eq!((RETRY_RAN.get(), REVEAL_RAN.get()), (0, 0));

            open_delete(&mut host, false, true);
            click(&mut host, "error-secondary");
            closed(&mut host, "Show in Folder");
            assert_eq!((RETRY_RAN.get(), REVEAL_RAN.get()), (0, 1));

            // Retry-only: [Done, Retry] with Retry primary/focused.
            open_delete(&mut host, true, false);
            {
                let elements = host.runtime().elements();
                let done = elements
                    .iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some("error-secondary"))
                    .expect("done button");
                let retry = elements
                    .iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some("error-primary"))
                    .expect("retry button");
                assert_eq!(done.label.as_deref(), Some("Done"));
                assert_eq!(retry.label.as_deref(), Some("Delete Permanently"));
                assert!(done.rect[0] < retry.rect[0], "Done precedes Retry");
            }
            assert_eq!(focused_key(&mut host).as_deref(), Some("error-primary"));
            press(&mut host, Key::Escape);
            closed(&mut host, "Escape retry-only");
            assert_eq!((RETRY_RAN.get(), REVEAL_RAN.get()), (0, 1));

            // Both reveal & retry: [Reveal, Done, Retry] with Retry primary/focused.
            open_delete(&mut host, true, true);
            {
                let elements = host.runtime().elements();
                let reveal = elements
                    .iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some("error-reveal"))
                    .expect("reveal action button");
                let done = elements
                    .iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some("error-secondary"))
                    .expect("done secondary button");
                let retry = elements
                    .iter()
                    .find(|el| !el.exiting && el.key.as_deref() == Some("error-primary"))
                    .expect("retry primary button");
                assert_eq!(
                    reveal.label.as_deref(),
                    Some("Show “short_full_untruncated_accessible_name.txt” in Folder")
                );
                assert_eq!(done.label.as_deref(), Some("Done"));
                assert_eq!(retry.label.as_deref(), Some("Delete Permanently"));
                assert!(
                    reveal.rect[0] < done.rect[0] && done.rect[0] < retry.rect[0],
                    "expected [Reveal, Done, Retry] order: {:?} {:?} {:?}",
                    reveal.rect,
                    done.rect,
                    retry.rect
                );
            }
            assert_eq!(focused_key(&mut host).as_deref(), Some("error-primary"));
            press(&mut host, Key::Left);
            while host.turn() {}
            assert_eq!(focused_key(&mut host).as_deref(), Some("error-secondary"));
            press(&mut host, Key::Left);
            while host.turn() {}
            assert_eq!(focused_key(&mut host).as_deref(), Some("error-reveal"));

            click(&mut host, "error-secondary");
            closed(&mut host, "Done");
            assert_eq!((RETRY_RAN.get(), REVEAL_RAN.get()), (0, 1));

            open_delete(&mut host, true, true);
            click(&mut host, "error-reveal");
            closed(&mut host, "Reveal with retry");
            assert_eq!((RETRY_RAN.get(), REVEAL_RAN.get()), (0, 2));

            open_delete(&mut host, true, true);
            press(&mut host, Key::Enter);
            closed(&mut host, "Return on retry");
            assert_eq!((RETRY_RAN.get(), REVEAL_RAN.get()), (1, 2));
        },
    );
}

#[test]
fn queued_errors_do_not_overwrite_and_advance_in_fifo_order() {
    hosted(
        MODULE,
        "queued_errors_do_not_overwrite_and_advance_in_fifo_order",
        |mut host| {
            thread_local! {
                static FIRST_RAN: Cell<u32> = const { Cell::new(0) };
                static SECOND_RAN: Cell<u32> = const { Cell::new(0) };
            }
            while host.turn() {}

            host.runtime().update(|app: &mut App, _| {
                let first_offer = Offer::new("Act 1", IconName::Lock, |_: &mut App| {
                    FIRST_RAN.set(FIRST_RAN.get() + 1);
                });
                let second_offer = Offer::new("Act 2", IconName::Lock, |_: &mut App| {
                    SECOND_RAN.set(SECOND_RAN.get() + 1);
                });
                show(app, Error::new("First", "Detail 1").offering(first_offer));
                show(app, Error::new("Second", "Detail 2").offering(second_offer));
                show(app, Error::new("Third", "Detail 3"));
            });
            assert!(host.run_until(PATIENCE, |h| is_open(&h.tree())));
            while host.turn() {}
            assert_eq!(shown_details(host.app()).map(|d| d.2), Some("First"));

            // Return activates the first dialog's offer and advances to the second queued dialog.
            press(&mut host, Key::Enter);
            assert!(host.run_until(PATIENCE, |h| {
                shown_details(h.app()).map(|d| d.2) == Some("Second")
            }));
            while host.turn() {}
            assert_eq!(FIRST_RAN.get(), 1);
            assert_eq!(SECOND_RAN.get(), 0);

            // Escape dismisses the second dialog without running its offer and advances to third.
            press(&mut host, Key::Escape);
            assert!(host.run_until(PATIENCE, |h| {
                shown_details(h.app()).map(|d| d.2) == Some("Third")
            }));
            while host.turn() {}
            assert_eq!(SECOND_RAN.get(), 0);

            press(&mut host, Key::Escape);
            closed(&mut host, "third Escape");
            assert_eq!(shown_details(host.app()), None);
        },
    );
}

#[test]
fn advancing_queued_error_resets_focus_to_primary_button() {
    hosted(
        MODULE,
        "advancing_queued_error_resets_focus_to_primary_button",
        |mut host| {
            thread_local! {
                static FIRST_RAN: Cell<u32> = const { Cell::new(0) };
                static SECOND_RAN: Cell<u32> = const { Cell::new(0) };
            }
            while host.turn() {}

            host.runtime().update(|app: &mut App, _| {
                let first_offer = Offer::new("Act 1", IconName::Lock, |_: &mut App| {
                    FIRST_RAN.set(FIRST_RAN.get() + 1);
                });
                let second_offer = Offer::new("Act 2", IconName::Lock, |_: &mut App| {
                    SECOND_RAN.set(SECOND_RAN.get() + 1);
                });
                show(app, Error::new("First", "Detail 1").offering(first_offer));
                show(app, Error::new("Second", "Detail 2").offering(second_offer));
            });
            assert!(host.run_until(PATIENCE, |h| is_open(&h.tree())));
            while host.turn() {}

            // Dismiss First via its secondary Close button so focus leaves error-primary.
            click(&mut host, "error-secondary");
            assert!(host.run_until(PATIENCE, |h| {
                shown_details(h.app()).map(|d| d.2) == Some("Second")
            }));
            while host.turn() {}
            assert_eq!(FIRST_RAN.get(), 0);
            let mut focused = None;
            host.runtime()
                .update(|_: &mut App, tx| focused = tx.focused().map(str::to_owned));
            assert_eq!(
                focused.as_deref(),
                Some("error-primary"),
                "advancing to the next queued error must reset focus to its primary button"
            );

            // Pressing Return must activate Second's primary offer, not Close.
            press(&mut host, Key::Enter);
            closed(&mut host, "Return on Second");
            assert_eq!(SECOND_RAN.get(), 1);
        },
    );
}
