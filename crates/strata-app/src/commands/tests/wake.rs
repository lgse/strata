// SPDX-License-Identifier: MIT

use std::{
    sync::mpsc::{self, RecvTimeoutError},
    time::Duration,
};

use strata_platform::glib_loop::GlibLoop;

use super::{MODULE, On, Outcome, listed, run};
use crate::test_support::hosted;

#[test]
fn a_command_wakes_the_glib_wait_without_a_pump() {
    hosted(
        MODULE,
        "wake::a_command_wakes_the_glib_wait_without_a_pump",
        |mut host| {
            let _folder = listed(&mut host);
            let (notify, notified) = mpsc::channel();
            let glib = GlibLoop::start(glib::MainContext::default(), move || {
                let _ = notify.send(());
            })
            .unwrap();
            let budget = Duration::from_millis(8);
            glib.pump(budget);
            while notified.recv_timeout(Duration::from_millis(300))
                != Err(RecvTimeoutError::Timeout)
            {
                glib.pump(budget);
            }

            let mut ran = None;
            host.runtime()
                .update(|app, tx| ran = Some(run(app, "select-all", On::Focus, tx)));
            assert_eq!(ran, Some(Outcome::Ran));
            assert_eq!(notified.recv_timeout(Duration::from_secs(2)), Ok(()));
        },
    );
}
