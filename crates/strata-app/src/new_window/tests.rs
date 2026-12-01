// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_core::model::Location;

use crate::{
    App,
    application::{self, Opening},
    chooser::floating,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    portal::Completion,
    shell,
    test_support::{
        PATIENCE, fixture, hosted,
        view::{idle, press, shift},
    },
};

fn test_new_window(mut host: Offscreen) {
    let folder = fixture();
    let here = Location::local(folder.path());
    host.app().open(here.clone());
    let listed = |h: &Offscreen| h.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, listed));
    idle(&mut host);

    let view = shell::view_focus(host.app()).unwrap();
    host.runtime().update(move |_, tx| tx.focus(view, true));
    idle(&mut host);
    let _ = application::take();

    press(&mut host, Key::Down, Mods::default());
    let cursor = host.app().browser().focused_entry().unwrap();
    assert!(cursor.is_directory());
    press(&mut host, Key::Enter, shift());
    assert_eq!(application::take(), [Opening::Argument(cursor.location)]);
    assert_eq!(host.app().location(), Some(&here));

    let archive = Location::local(folder.path().join("archive"));
    let on = archive.clone();
    host.runtime()
        .update(|app, tx| assert_eq!(run(app, "open-in-window", On::Place(on), tx), Outcome::Ran));
    assert_eq!(application::take(), [Opening::Argument(archive.clone())]);

    // Chooser declines both open-in-window and open-in-tab.
    let id = shell::id_of(host.app(), &Location::local(folder.path().join("todo.txt")));
    host.runtime()
        .update(move |app, tx| assert_eq!(run(app, "copy-to", On::Row((0, id)), tx), Outcome::Ran));
    idle(&mut host);
    let req = floating::take(host.app_mut()).unwrap();
    let completion: Completion = Box::new(|_| {});
    let chooser_app = App::new_chooser(
        &host.ui(),
        shell::share_settings(host.app()),
        (req.request, req.source, Some(req.destination), completion),
    );
    let mut chooser = Offscreen::from_app(host.ui(), chooser_app, (900.0, 600.0));
    chooser.app().open(here);
    assert!(chooser.run_until(PATIENCE, listed));
    let _ = application::take();

    for cmd in ["open-in-window", "open-in-tab"] {
        let on = archive.clone();
        chooser.runtime().update(|app, tx| {
            assert_eq!(run(app, cmd, On::Place(on), tx), Outcome::Declined, "{cmd}")
        });
    }
    idle(&mut chooser);
    assert!(application::take().is_empty() && shell::tabs::tabs(chooser.app()).len() == 1);
}

#[test]
fn shift_enter_and_open_in_window_work_in_browser_and_are_declined_in_chooser() {
    hosted(
        "new_window::tests",
        "shift_enter_and_open_in_window_work_in_browser_and_are_declined_in_chooser",
        test_new_window,
    );
}
