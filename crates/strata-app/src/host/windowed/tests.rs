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

#[test]
fn fresh_normal_launch_does_not_open_portal_offer_popup() {
    in_own_process(
        "host::windowed::tests::fresh_normal_launch_does_not_open_portal_offer_popup",
        &[],
        || {
            let dir = PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap()).join("strata");
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("settings.toml"), "check_for_updates = false\n").unwrap();
            let marker = dir.join("portal-opt-in-v1");
            assert!(!marker.exists());

            let ui = UiThread::claim().unwrap();
            let mut rt = window(WindowLaunch::browser(
                ui,
                startup::load_settings(),
                launch::Initial::Plain(None),
                None,
            ))
            .headless_runtime(SIZE, Env::new(true, 1.0));
            assert!(shell::window_active(&rt.state) && !rt.state.browser().is_chooser_mode());

            let _ = rt.frame(0.1);
            let _ = rt.frame(2.5);
            let (ctx, until) = (
                glib::MainContext::default(),
                Instant::now() + Duration::from_millis(200),
            );
            while Instant::now() < until {
                while ctx.iteration(false) {}
                let _ = rt.frame(0.05);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                !shell::modal_open(&rt.state)
                    && view::all(&rt.accessibility_json(), &|n| n["role"] == "dialog").is_empty()
                    && !marker.exists()
            );
        },
    );
}
