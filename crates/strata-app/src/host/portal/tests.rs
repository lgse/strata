// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use rune::Tx;

use super::{chooser_poll, close_chooser};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    host::{offscreen::Offscreen, queues},
    portal::{ChooserKind, ChooserRequest},
    shell,
    slots::Inbox,
    startup::{self, UiThread},
    test_support::{fixture, in_own_process},
};

fn open_request(dir: std::path::PathBuf, token: &str) -> ChooserRequest {
    ChooserRequest {
        token: token.to_owned(),
        title: "Open".into(),
        accept_label: "Open".into(),
        modal: true,
        parent: None,
        parent_size_hint: None,
        initial_directory: dir,
        kind: ChooserKind::Open {
            directory: false,
            multiple: false,
        },
        filters: Vec::new(),
        current_filter: None,
        choices: Vec::new(),
    }
}

#[test]
fn chooser_poll_wakes_sibling_chooser_windows_when_glib_queues_updates_for_them() {
    in_own_process(
        "host::portal::tests::chooser_poll_wakes_sibling_chooser_windows_when_glib_queues_updates_for_them",
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            let app_a = App::new_chooser(
                &ui,
                startup::load_settings(),
                (
                    open_request(folder.path().to_path_buf(), "req-a"),
                    ChooserFileSource::new(None),
                    None,
                    Box::new(|_| {}),
                ),
            );
            let id_a = shell::window_id(&app_a);
            let later_a = shell::window_later(&app_a).downgrade();
            let mut host_a = Offscreen::from_app(ui, app_a, (1200.0, 800.0));

            let woke_a = Rc::new(Cell::new(0usize));
            let woke_b = Rc::new(Cell::new(0usize));
            let woke_c = Rc::new(Cell::new(0usize));

            let inbox_b = Inbox::<App>::new();
            let later_b = inbox_b.later();
            let inbox_c = Inbox::<App>::new();

            let id_b = id_a + 100;
            let id_c = id_a + 101;
            queues::follow_with(id_a, later_a, {
                let count = woke_a.clone();
                move || count.set(count.get() + 1)
            });
            queues::follow_with(id_b, later_b.downgrade(), {
                let count = woke_b.clone();
                move || count.set(count.get() + 1)
            });
            queues::follow_with(id_c, inbox_c.later().downgrade(), {
                let count = woke_c.clone();
                move || count.set(count.get() + 1)
            });

            // A GLib callback triggered during chooser A's poll queues work for sibling chooser B.
            let sibling_b_queue = later_b.clone();
            glib::idle_add_local_once(move || {
                sibling_b_queue.then(|_, _| true);
            });

            host_a.runtime().update(|app: &mut App, tx: &mut Tx| {
                chooser_poll(app, 0.0, tx);
            });

            assert!(
                !inbox_b.is_empty(),
                "GLib callback ran during chooser A's poll and queued onto sibling B"
            );
            assert_eq!(
                woke_b.get(),
                1,
                "portal chooser_poll must wake sibling chooser windows with pending updates"
            );
            assert_eq!(
                woke_c.get(),
                0,
                "idle sibling chooser windows must not be spuriously woken"
            );
            assert_eq!(
                woke_a.get(),
                0,
                "the polled chooser already settled its own queue"
            );

            // Forgetting a closed chooser prevents further wakes.
            queues::forget(id_b);
            later_b.then(|_, _| true);
            host_a.runtime().update(|app: &mut App, tx: &mut Tx| {
                chooser_poll(app, 0.1, tx);
            });
            assert_eq!(
                woke_b.get(),
                1,
                "closed sibling chooser must not be woken after forget"
            );

            // Closing chooser A also unregisters it from the wake queue.
            host_a.runtime().update(|app: &mut App, tx: &mut Tx| {
                close_chooser(app, tx);
            });
            shell::window_later(host_a.app()).then(|_, _| true);
            queues::wake_pending();
            assert_eq!(
                woke_a.get(),
                0,
                "close_chooser must unregister the closing chooser from wake_pending"
            );
        },
    );
}
