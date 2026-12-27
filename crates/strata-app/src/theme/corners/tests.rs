// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
    fs,
    io::{Read as _, Write as _},
    os::unix::net::{UnixListener, UnixStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    thread,
};

use rune::{Key, Mods};
use strata_desktop::settings::{CornerRoundness, Preferences, settings_path};

use crate::{
    App,
    host::offscreen::Offscreen,
    hyprland, launch,
    settings_dialog::{
        PageId, open_settings_tx,
        tests::{click, press},
    },
    shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, view},
    theme::{RoundnessSource, omarchy::omarchy_state_dir, tests::with_isolated_env},
};

const MODULE: &str = "theme::corners::tests";
const SIGNATURE: &str = "strata_corners_test";
const FIELD: &str = "settings-corner-roundness-input";
const RESET: &str = "settings-corner-roundness-reset";

struct FakeHyprland {
    radius: Arc<AtomicU32>,
    listeners: Arc<Mutex<Vec<UnixStream>>>,
}

impl FakeHyprland {
    fn start(radius: u32) -> Self {
        let requests = hyprland::request_socket().unwrap();
        fs::create_dir_all(requests.parent().unwrap()).unwrap();
        let requests = UnixListener::bind(requests).unwrap();
        let events = UnixListener::bind(hyprland::event_socket().unwrap()).unwrap();
        let radius = Arc::new(AtomicU32::new(radius));
        let listeners = Arc::new(Mutex::new(Vec::new()));

        let answered = Arc::clone(&radius);
        thread::spawn(move || {
            for stream in requests.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0; 256]);
                let int = answered.load(Ordering::SeqCst);
                let _ = write!(stream, r#"{{"option":"decoration:rounding","int":{int}}}"#);
            }
        });
        let joined = Arc::clone(&listeners);
        thread::spawn(move || {
            for stream in events.incoming() {
                joined.lock().unwrap().push(stream.unwrap());
            }
        });
        Self { radius, listeners }
    }

    fn reload(&self, radius: u32) {
        self.radius.store(radius, Ordering::SeqCst);
        for listener in self.listeners.lock().unwrap().iter_mut() {
            listener.write_all(b"configreloaded>>\n").unwrap();
        }
    }
}

fn set_omarchy_theme(slug: &str) {
    let state = omarchy_state_dir();
    fs::create_dir_all(state.join("theme")).unwrap();
    fs::write(
        state.join("theme/colors.toml"),
        "background = \"#112233\"\nforeground = \"#ddeeff\"\naccent = \"#44dd88\"\n",
    )
    .unwrap();
    fs::write(state.join("theme.name"), slug).unwrap();
}

fn corners(h: &Offscreen) -> (u32, RoundnessSource) {
    let (roundness, source) = shell::themes(h.app()).corner_roundness(shell::preferences(h.app()));
    (roundness.percent(), source)
}

#[track_caller]
fn wait_corners(h: &mut Offscreen, want: (u32, RoundnessSource)) {
    let reached = h.run_until(PATIENCE, |h| {
        let drawn = (h.app().look.roundness * 100.0).round();
        corners(h) == want && drawn == want.0 as f32
    });
    assert!(reached, "want {want:?}, have {:?}", corners(h));
}

fn shows(h: &Offscreen, key: &str) -> bool {
    h.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn field_shows(h: &Offscreen, want: &str) -> bool {
    let tree = h.tree();
    let field = view::all(&tree, &|n| n["key"] == "settings-corner-roundness");
    field.first().is_some_and(|field| field["value"] == want)
}

fn change(h: &mut Offscreen, change: impl FnOnce(&mut Preferences) + 'static) {
    h.runtime().update(move |app: &mut App, tx| {
        shell::saved(app).change(change);
        shell::follow_look_tx(app, tx);
    });
}

fn with_hyprland(name: &str, run: impl FnOnce()) {
    let runtime = tempfile::tempdir().unwrap();
    with_isolated_env(
        &format!("{MODULE}::{name}"),
        Some("mode = \"omarchy\"\ntheme = \"azure-glow\"\ncorner_roundness = 30\n"),
        &[
            ("XDG_RUNTIME_DIR", runtime.path().as_os_str()),
            ("HYPRLAND_INSTANCE_SIGNATURE", OsStr::new(SIGNATURE)),
        ],
        run,
    );
}

fn saved_file() -> Preferences {
    strata_core::storage::writer::flush_at_exit();
    toml::from_str(&fs::read_to_string(settings_path()).unwrap()).unwrap()
}

#[test]
fn corners_follow_hyprland_live_unless_the_current_theme_has_an_override() {
    with_hyprland(
        "corners_follow_hyprland_live_unless_the_current_theme_has_an_override",
        || {
            set_omarchy_theme("theme-a");
            let hyprland = FakeHyprland::start(9);
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            // The first frame already has them, without waiting for the follower.
            assert_eq!(corners(&first), (100, RoundnessSource::Omarchy));
            assert_eq!(first.app().look.kit.radius.lg, 9.0);
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            assert!(first.run_until(PATIENCE, |_| {
                !hyprland.listeners.lock().unwrap().is_empty()
            }));

            hyprland.reload(0);
            wait_corners(&mut first, (0, RoundnessSource::Omarchy));
            wait_corners(&mut second, (0, RoundnessSource::Omarchy));

            // Stepping the field keeps a value for this theme, in every window.
            first.runtime().update(|app: &mut App, tx| {
                app.settings_dialog.set_page(PageId::Appearance);
                open_settings_tx(app, tx);
            });
            first.turn();
            assert!(!shows(&first, RESET));
            click(&mut first, FIELD);
            press(&mut first, Key::Up, Mods::default());
            wait_corners(&mut first, (10, RoundnessSource::ThemeOverride));
            wait_corners(&mut second, (10, RoundnessSource::ThemeOverride));
            assert!(shows(&first, RESET));
            let saved = saved_file();
            assert_eq!(
                (
                    saved.corner_roundness.percent(),
                    saved.omarchy_corner_roundness.get("theme-a").copied(),
                ),
                (30, Some(CornerRoundness::new(10)))
            );

            // A reload doesn't move an overridden theme, and another theme still follows it.
            hyprland.reload(18);
            set_omarchy_theme("theme-b");
            wait_corners(&mut first, (200, RoundnessSource::Omarchy));
            assert!(!shows(&first, RESET));
            set_omarchy_theme("theme-a");
            wait_corners(&mut first, (10, RoundnessSource::ThemeOverride));

            // Reset matches the theme again, and leaves the keyboard on the field.
            click(&mut first, RESET);
            wait_corners(&mut first, (200, RoundnessSource::Omarchy));
            wait_corners(&mut second, (200, RoundnessSource::Omarchy));
            assert!(!shows(&first, RESET));
            assert!(field_shows(&first, "200"));
            let mut focused = None;
            first
                .runtime()
                .update(|_, tx| focused = tx.focused().map(str::to_owned));
            assert_eq!(focused.as_deref(), Some(FIELD));
            assert!(saved_file().omarchy_corner_roundness.is_empty());

            // Not following Omarchy, the user's own value applies, and the focused field edits it.
            change(&mut first, |s| s.mode = "theme".to_owned());
            wait_corners(&mut first, (30, RoundnessSource::Saved));
            assert!(first.run_until(PATIENCE, |h| field_shows(h, "30")));
            press(&mut first, Key::Up, Mods::default());
            wait_corners(&mut first, (40, RoundnessSource::Saved));
            assert!(saved_file().omarchy_corner_roundness.is_empty());
        },
    );
}

#[test]
fn saved_corners_apply_without_hyprland_and_an_override_still_wins() {
    with_hyprland(
        "saved_corners_apply_without_hyprland_and_an_override_still_wins",
        || {
            set_omarchy_theme("theme-a");
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            assert_eq!(corners(&host), (30, RoundnessSource::Saved));
            change(&mut host, |s| {
                s.set_omarchy_corner_roundness("theme-a", Some(CornerRoundness::new(70)));
            });
            wait_corners(&mut host, (70, RoundnessSource::ThemeOverride));
        },
    );
}

#[test]
fn an_omarchy_theme_that_appears_while_running_brings_its_corners() {
    with_hyprland(
        "an_omarchy_theme_that_appears_while_running_brings_its_corners",
        || {
            let _hyprland = FakeHyprland::start(9);
            fs::create_dir_all(launch::home_directory()).unwrap();
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            assert_eq!(corners(&host), (30, RoundnessSource::Saved));
            set_omarchy_theme("theme-a");
            assert!(host.run_until(PATIENCE, |h| shell::themes(h.app()).omarchy_available()));
            change(&mut host, |s| s.mode = "omarchy".to_owned());
            wait_corners(&mut host, (100, RoundnessSource::Omarchy));
        },
    );
}

#[test]
fn a_radius_read_by_a_later_window_reaches_one_that_opened_without_it() {
    with_hyprland(
        "a_radius_read_by_a_later_window_reaches_one_that_opened_without_it",
        || {
            set_omarchy_theme("theme-a");
            let ui = UiThread::claim().unwrap();
            let mut first = Offscreen::new(ui, startup::load_settings());
            assert_eq!(corners(&first), (30, RoundnessSource::Saved));
            let _hyprland = FakeHyprland::start(9);
            let second = Offscreen::new(ui, shell::share_settings(first.app()));
            assert_eq!(corners(&second), (100, RoundnessSource::Omarchy));
            wait_corners(&mut first, (100, RoundnessSource::Omarchy));
        },
    );
}
