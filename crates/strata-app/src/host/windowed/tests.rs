// SPDX-License-Identifier: MIT

use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use rune::Env;

use super::{SIZE, WindowLaunch, window};
use crate::{
    launch, shell,
    startup::{self, UiThread},
    test_support::{in_own_process, view},
};

const MODULE: &str = "host::windowed::tests";

fn disable_update_checks() {
    let config_home =
        PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").expect("isolated XDG_CONFIG_HOME"));
    let strata_dir = config_home.join("strata");
    fs::create_dir_all(&strata_dir).expect("strata config dir");
    fs::write(
        strata_dir.join("settings.toml"),
        "check_for_updates = false\n",
    )
    .expect("settings.toml");
}

#[test]
fn fresh_normal_launch_does_not_open_portal_offer_popup() {
    in_own_process(
        &format!("{MODULE}::fresh_normal_launch_does_not_open_portal_offer_popup"),
        &[],
        || {
            disable_update_checks();
            let config_home = PathBuf::from(
                std::env::var_os("XDG_CONFIG_HOME").expect("isolated XDG_CONFIG_HOME"),
            );
            let marker = config_home.join("strata/portal-opt-in-v1");
            assert!(!marker.exists(), "fresh config must not have opt-in marker");

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("the UI thread");
            let mut runtime = window(WindowLaunch::browser(
                ui,
                settings,
                launch::Initial::Plain(None),
                None,
            ))
            .headless_runtime(SIZE, Env::new(true, 1.0));

            assert!(shell::window_active(&runtime.state));
            assert!(!runtime.state.browser().is_chooser_mode());

            // Advance virtual time well past the removed 2-second first-run popup delay and
            // pump GLib so any background offer check would complete and show its dialog.
            let _ = runtime.frame(0.1);
            let _ = runtime.frame(2.5);
            let context = glib::MainContext::default();
            let settle_until = Instant::now() + Duration::from_millis(200);
            while Instant::now() < settle_until {
                while context.iteration(false) {}
                let _ = runtime.frame(0.05);
                std::thread::sleep(Duration::from_millis(10));
            }

            assert!(
                !shell::modal_open(&runtime.state),
                "fresh normal launch must not open a modal dialog"
            );
            let tree = runtime.accessibility_json();
            let dialogs = view::all(&tree, &|node| node["role"] == "dialog");
            assert!(
                dialogs.is_empty(),
                "expected no startup dialog in accessibility tree, found {dialogs:?}"
            );
            assert!(
                !marker.exists(),
                "normal startup must not claim or write portal-opt-in-v1"
            );
        },
    );
}
