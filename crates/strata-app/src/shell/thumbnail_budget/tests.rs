// SPDX-License-Identifier: MIT

use strata_components::thumbnails::Settings;

use super::budget;
use crate::{
    host::offscreen::Offscreen,
    shell,
    startup::{self, UiThread},
    test_support::in_own_process,
};

fn settle(hosts: &mut [&mut Offscreen]) {
    for host in hosts {
        while host.turn() {}
    }
}

#[test]
fn windows_split_thumbnail_budget() {
    in_own_process(
        "shell::thumbnail_budget::tests::windows_split_thumbnail_budget",
        &[],
        || {
            let whole = Settings::default().budget_bytes;
            let ui = UiThread::claim().expect("UI thread");
            let mut a = Offscreen::new(ui, startup::load_settings());
            assert_eq!(budget(a.app()), whole);

            let mut b = Offscreen::new(ui, shell::share_settings(a.app()));
            let mut c = Offscreen::new(ui, shell::share_settings(a.app()));
            settle(&mut [&mut a, &mut b, &mut c]);
            assert_eq!([a.app(), b.app(), c.app()].map(budget), [whole / 3; 3]);

            drop(c);
            settle(&mut [&mut a, &mut b]);
            assert_eq!([a.app(), b.app()].map(budget), [whole / 2; 2]);

            drop(b);
            settle(&mut [&mut a]);
            assert_eq!(budget(a.app()), whole);
        },
    );
}
