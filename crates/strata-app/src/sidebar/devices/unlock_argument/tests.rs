// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use rune::{Key, Mods};
use serde_json::Value;
use strata_components::mount_prompts::{MountRequest, MountResponse, PasswordRequest, Secret};
use strata_core::{model::Location, storage::writer};
use strata_desktop::tabs_session::{self, RestoredSession};
use strata_fs::app::BrowserEvent;

use super::{
    CANCEL_KEY, DISMISS_KEY, DriveIdentity, Found, Resolution, STATUS_KEY, UnlockTarget,
    VolumeIdentity, WaitTimings, classify, install_test_monitor, override_lookup, override_timings,
};
use crate::{
    application::Opening,
    error_dialog,
    host::offscreen::Offscreen,
    launch,
    mount_prompts::{PromptTicket, next_id, open_prompt},
    shell::{
        self,
        tabs::{close, move_to, tabs},
    },
    startup::{self, UiThread},
    tab_strip,
    test_support::{
        PATIENCE, in_own_process,
        view::{all, idle, press},
    },
};

const MODULE: &str = "sidebar::devices::unlock_argument::tests";
const COMPACT: &str = "0123456789abcdef0123456789abcdef";
const HYPHENATED: &str = "01234567-89ab-cdef-0123-456789abcdef";

fn write_settings(extra: &str) {
    let dir = strata_core::storage::config_directory();
    std::fs::create_dir_all(&dir).expect("config folder");
    let body = format!("mode = \"theme\"\ntheme = \"tokyo-night\"\n{extra}");
    std::fs::write(dir.join("settings.toml"), body).expect("settings.toml");
}

fn make_folders(root: &Path, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|name| {
            let folder = root.join(name);
            std::fs::create_dir_all(folder.join("sub")).expect("subfolder");
            std::fs::write(folder.join("file.txt"), "file").expect("file");
            folder
        })
        .collect()
}

fn seed_session(locations: &[Location], active: usize) {
    tabs_session::save(locations, active);
    writer::flush_at_exit();
}

fn saved_session() -> Option<RestoredSession> {
    writer::flush_at_exit();
    tabs_session::load_restorable()
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut focused = None;
    host.runtime()
        .update(|_, tx| focused = tx.focused().map(str::to_owned));
    focused
}

fn assert_saved_session_unchanged(expected: &[Location], active: usize) {
    let saved = saved_session().expect("saved session preserved");
    assert_eq!((saved.tabs, saved.active), (expected.to_vec(), active));
}

fn exercise_non_persisted_tabs(host: &mut Offscreen, extra: Location) {
    let before = tabs(host.app()).to_vec();
    assert_eq!(before.len(), 1);
    host.runtime().update(|app, tx| {
        tab_strip::open_in_new_tab(app, extra.clone(), tx);
    });
    assert!(host.run_until(PATIENCE, |host| {
        tabs(host.app()).len() == 2
            && host.app().browser().active_location().as_ref() == Some(&extra)
    }));
    idle(host);
    let keys = tabs(host.app()).to_vec();
    host.runtime().update(|app, tx| {
        move_to(app, keys[0], 2);
        close(app, keys[1], tx);
    });
    idle(host);
    assert_eq!(tabs(host.app()).len(), 1);
}

fn volume(
    device: &str,
    uuid: Option<&str>,
    crypto: Option<&str>,
    encrypted: bool,
) -> VolumeIdentity {
    VolumeIdentity {
        unix_device: Some(device.to_owned()),
        uuid: uuid.map(str::to_owned),
        crypto_uuid: crypto.map(str::to_owned),
        encrypted,
    }
}

#[test]
fn an_operand_is_a_device_path_or_a_luks_uuid() {
    assert!(UnlockTarget::parse("/dev/sdb1").is_some());
    assert_eq!(
        UnlockTarget::parse(COMPACT),
        UnlockTarget::parse(HYPHENATED)
    );
    for operand in ["", "sdb1", "not-a-uuid", "0123"] {
        assert_eq!(UnlockTarget::parse(operand), None, "{operand:?}");
    }
}

#[test]
fn a_target_names_its_encrypted_volume_or_password_drive() {
    let drive = [DriveIdentity {
        unix_device: Some("/dev/sdb".to_owned()),
        uuid: Some(COMPACT.to_owned()),
    }];
    let cases: [(&str, Vec<VolumeIdentity>, &[DriveIdentity], Resolution); 7] = [
        (
            "/dev/sdb1",
            vec![
                volume("/dev/sda1", None, None, false),
                volume("/dev/sdb1", Some(HYPHENATED), None, true),
            ],
            &[],
            Resolution::EncryptedVolume(1),
        ),
        (
            COMPACT,
            vec![volume("/dev/sdb1", Some(HYPHENATED), None, true)],
            &[],
            Resolution::EncryptedVolume(0),
        ),
        (
            COMPACT,
            vec![volume("/dev/sdb1", None, Some(HYPHENATED), true)],
            &[],
            Resolution::EncryptedVolume(0),
        ),
        ("/dev/sdb", vec![], &drive, Resolution::PasswordDrive(0)),
        (HYPHENATED, vec![], &drive, Resolution::PasswordDrive(0)),
        (
            "/dev/sdb1",
            vec![volume("/dev/sdb1", Some(HYPHENATED), None, false)],
            &[],
            Resolution::NotEncrypted,
        ),
        (
            "/dev/sdz9",
            vec![volume("/dev/sdb1", None, None, true)],
            &drive,
            Resolution::Unmatched,
        ),
    ];
    for (operand, volumes, drives, expected) in cases {
        let target = UnlockTarget::parse(operand).expect("operand");
        assert_eq!(classify(&target, &volumes, drives), expected, "{operand}");
    }
}

fn count_resets(host: &Offscreen) -> Rc<Cell<usize>> {
    let resets = Rc::new(Cell::new(0usize));
    let observed = Rc::clone(&resets);
    host.app().browser().observe(move |event| {
        if matches!(event, BrowserEvent::Reset) {
            observed.set(observed.get() + 1);
        }
    });
    resets
}

fn prepare_unlock_host(operand: &str) -> (Offscreen, launch::Initial, Rc<Cell<usize>>) {
    let settings = startup::load_settings();
    let target = UnlockTarget::parse(operand).expect("unlock operand");
    let initial = launch::initial_for(Opening::Unlock(target), &settings);
    let ui = UiThread::claim().expect("the UI thread");
    let host = Offscreen::new(ui, settings);
    let resets = count_resets(&host);
    (host, initial, resets)
}

fn assert_usable_after_dismissal(
    host: &mut Offscreen,
    expected_dir: &Location,
    extra_dir: Location,
    saved_tabs: &[Location],
) {
    press(host, Key::Escape, Mods::default());
    assert!(host.run_until(PATIENCE, |host| !shell::modal_open(host.app())));
    idle(host);
    assert_eq!(
        host.app().browser().active_location().as_ref(),
        Some(expected_dir)
    );
    assert_eq!(focused_key(host).as_deref(), shell::view_focus(host.app()));
    exercise_non_persisted_tabs(host, extra_dir);
    assert_saved_session_unchanged(saved_tabs, 1);
}

#[test]
fn unlock_launch_opens_default_folder_defers_lookup_until_reset_and_preserves_tabs_toml() {
    in_own_process(
        &format!(
            "{MODULE}::unlock_launch_opens_default_folder_defers_lookup_until_reset_and_preserves_tabs_toml"
        ),
        &[],
        || {
            let root = strata_core::storage::config_directory().join("unlock-clean-root");
            let folders = make_folders(&root, &["kept-a", "kept-b", "default", "extra"]);
            let saved_tabs = vec![Location::local(&folders[0]), Location::local(&folders[1])];
            let default_dir = Location::local(&folders[2]);
            let extra_dir = Location::local(&folders[3]);
            write_settings(&format!(
                "restore_tabs = true\ndefault_directory = {:?}\n",
                folders[2].to_string_lossy()
            ));
            seed_session(&saved_tabs, 1);

            let (mut host, initial, resets) = prepare_unlock_host("/dev/sdx1");
            let lookup_calls = Rc::new(Cell::new(0usize));
            let resets_at_lookup = Rc::new(Cell::new(0usize));
            let lookup_calls_hook = Rc::clone(&lookup_calls);
            let resets_at_lookup_hook = Rc::clone(&resets_at_lookup);
            let _lookup = override_lookup(move |_| {
                lookup_calls_hook.set(lookup_calls_hook.get() + 1);
                resets_at_lookup_hook.set(resets.get());
                Some(Found::NotEncrypted)
            });

            host.start(initial);
            assert_eq!(
                lookup_calls.get(),
                0,
                "unlock lookup must not race before the first folder reset"
            );
            assert!(host.run_until(PATIENCE, |host| {
                error_dialog::shown_details(host.app()).is_some()
            }));
            idle(&mut host);

            assert_eq!(lookup_calls.get(), 1);
            assert!(resets_at_lookup.get() >= 1);
            assert_eq!(tabs(host.app()).len(), 1);
            assert_eq!(
                host.app().browser().active_location().as_ref(),
                Some(&default_dir)
            );
            assert!(host.app().sidebar.is_started());
            let (_, _, title, _, message) =
                error_dialog::shown_details(host.app()).expect("error dialog open");
            assert_eq!(
                (title, message),
                ("Unlock", "This is not an encrypted volume")
            );
            assert!(shell::modal_open(host.app()));

            assert_usable_after_dismissal(&mut host, &default_dir, extra_dir, &saved_tabs);
            drop(host);
            assert_saved_session_unchanged(&saved_tabs, 1);
        },
    );
}

#[test]
fn unlock_passphrase_cancel_leaves_usable_window_and_preserves_saved_tabs() {
    in_own_process(
        &format!(
            "{MODULE}::unlock_passphrase_cancel_leaves_usable_window_and_preserves_saved_tabs"
        ),
        &[],
        || {
            let root = strata_core::storage::config_directory().join("unlock-passphrase-root");
            let folders = make_folders(&root, &["kept-a", "kept-b", "extra"]);
            let saved_tabs = vec![Location::local(&folders[0]), Location::local(&folders[1])];
            let home = Location::local(launch::home_directory());
            let extra_dir = Location::local(&folders[2]);
            write_settings("restore_tabs = true\n");
            seed_session(&saved_tabs, 1);

            let (mut host, initial, resets) = prepare_unlock_host(HYPHENATED);
            let resets_at_lookup = Rc::new(Cell::new(0usize));
            let resets_at_lookup_hook = Rc::clone(&resets_at_lookup);
            let prompt_reply: Rc<RefCell<Option<MountResponse>>> = Rc::default();
            let reply_sink = Rc::clone(&prompt_reply);
            let _lookup = override_lookup(move |_| {
                resets_at_lookup_hook.set(resets.get());
                let reply_sink = Rc::clone(&reply_sink);
                Some(Found::TestAction(Box::new(move |app| {
                    let ticket =
                        PromptTicket::new(next_id(), Rc::new(Cell::new(false)), move |response| {
                            reply_sink.replace(Some(response));
                        });
                    let request = MountRequest::Password(PasswordRequest {
                        message: "Enter passphrase".into(),
                        needs_password: true,
                        secret: Secret::Passphrase,
                        ..PasswordRequest::default()
                    });
                    open_prompt(app, request, ticket);
                })))
            });

            host.start(initial);
            assert!(host.run_until(PATIENCE, |host| {
                !all(&host.tree(), &|node| node["key"] == "mount-password-dialog").is_empty()
            }));
            idle(&mut host);

            assert!(resets_at_lookup.get() >= 1);
            assert_eq!(tabs(host.app()).len(), 1);
            assert_eq!(host.app().browser().active_location().as_ref(), Some(&home));
            assert!(host.app().sidebar.is_started());
            assert!(shell::modal_open(host.app()));

            assert_usable_after_dismissal(&mut host, &home, extra_dir, &saved_tabs);
            assert_eq!(prompt_reply.borrow().as_ref(), Some(&MountResponse::Abort));
            drop(host);
            assert_saved_session_unchanged(&saved_tabs, 1);
        },
    );
}

fn find_by_key<'a>(node: &'a Value, key: &str) -> Option<&'a Value> {
    if node["key"].as_str() == Some(key) {
        return Some(node);
    }
    for child in node["children"].as_array().map_or(&[][..], Vec::as_slice) {
        if let Some(found) = find_by_key(child, key) {
            return Some(found);
        }
    }
    None
}

fn status_node(host: &Offscreen) -> Option<Value> {
    let tree = host.tree();
    find_by_key(&tree, STATUS_KEY).cloned()
}

fn click_key(host: &mut Offscreen, key: &str) {
    let elements = host.runtime().elements();
    let drawn = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key} is drawn"));
    let [x, y, w, h] = drawn.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.step_virtual(0.0);
    host.runtime().pointer_up(cx, cy);
    host.step_virtual(0.0);
}

#[test]
fn unlock_device_appearing_before_connecting_delay_skips_waiting_overlay() {
    in_own_process(
        &format!("{MODULE}::unlock_device_appearing_before_connecting_delay_skips_waiting_overlay"),
        &[],
        || {
            write_settings("");
            let _timings = override_timings(WaitTimings {
                connecting_delay: Duration::from_millis(120),
                appearance_wait: Duration::from_millis(300),
            });
            let monitor = install_test_monitor();
            let ready = Rc::new(Cell::new(false));
            let applied = Rc::new(Cell::new(0usize));
            let ready_hook = Rc::clone(&ready);
            let applied_hook = Rc::clone(&applied);
            let _lookup = override_lookup(move |_| {
                if !ready_hook.get() {
                    return None;
                }
                let applied = Rc::clone(&applied_hook);
                Some(Found::TestAction(Box::new(move |_| {
                    applied.set(applied.get() + 1);
                })))
            });

            let (mut host, initial, _) = prepare_unlock_host("/dev/sdx1");
            host.start(initial);
            assert!(
                host.run_until(PATIENCE, |_| monitor.subscriber_count() == 1),
                "volume monitor listener subscribed after first folder reset"
            );
            assert!(
                status_node(&host).is_none(),
                "waiting overlay stays hidden before CONNECTING_DELAY"
            );

            ready.set(true);
            monitor.emit();
            assert!(
                host.run_until(PATIENCE, |_| applied.get() == 1),
                "device appearance resolves immediately via monitor signal"
            );
            assert_eq!(monitor.subscriber_count(), 0);
            assert!(status_node(&host).is_none());

            assert!(
                !host.run_until(Duration::from_millis(350), |host| {
                    status_node(host).is_some()
                }),
                "neither waiting nor not-found overlay appears after fast resolution"
            );
            assert!(error_dialog::shown_details(host.app()).is_none());
        },
    );
}

#[test]
fn unlock_device_appearing_after_connecting_delay_shows_and_dismisses_waiting_overlay() {
    in_own_process(
        &format!(
            "{MODULE}::unlock_device_appearing_after_connecting_delay_shows_and_dismisses_waiting_overlay"
        ),
        &[],
        || {
            write_settings("");
            let _timings = override_timings(WaitTimings {
                connecting_delay: Duration::from_millis(20),
                appearance_wait: Duration::from_millis(400),
            });
            let monitor = install_test_monitor();
            let ready = Rc::new(Cell::new(false));
            let applied = Rc::new(Cell::new(0usize));
            let ready_hook = Rc::clone(&ready);
            let applied_hook = Rc::clone(&applied);
            let _lookup = override_lookup(move |_| {
                if !ready_hook.get() {
                    return None;
                }
                let applied = Rc::clone(&applied_hook);
                Some(Found::TestAction(Box::new(move |_| {
                    applied.set(applied.get() + 1);
                })))
            });

            let (mut host, initial, _) = prepare_unlock_host("/dev/sdx1");
            host.start(initial);
            assert!(
                host.run_until(PATIENCE, |host| status_node(host).is_some()),
                "waiting overlay appeared after CONNECTING_DELAY"
            );
            let status = status_node(&host).expect("waiting status");
            assert_eq!(status["role"].as_str(), Some("status"));
            assert_eq!(
                status["name"].as_str(),
                Some("Waiting for encrypted volume…")
            );
            let cancel = find_by_key(&status, CANCEL_KEY).expect("Cancel button");
            assert_eq!(cancel["role"].as_str(), Some("button"));
            assert_eq!(cancel["name"].as_str(), Some("Cancel"));
            assert_eq!(monitor.subscriber_count(), 1);

            ready.set(true);
            monitor.emit();
            assert!(
                host.run_until(PATIENCE, |host| {
                    applied.get() == 1 && status_node(host).is_none()
                }),
                "waiting overlay dismissed and unlock action ran on appearance"
            );
            assert_eq!(monitor.subscriber_count(), 0);

            assert!(
                !host.run_until(Duration::from_millis(450), |host| {
                    status_node(host).is_some()
                }),
                "not-found card must not fire after delayed appearance resolved"
            );
            assert!(error_dialog::shown_details(host.app()).is_none());
        },
    );
}

#[test]
fn unlock_cancel_while_waiting_dismisses_overlay_and_suppresses_not_found() {
    in_own_process(
        &format!(
            "{MODULE}::unlock_cancel_while_waiting_dismisses_overlay_and_suppresses_not_found"
        ),
        &[],
        || {
            write_settings("");
            let _timings = override_timings(WaitTimings {
                connecting_delay: Duration::from_millis(20),
                appearance_wait: Duration::from_millis(120),
            });
            let monitor = install_test_monitor();
            let ready = Rc::new(Cell::new(false));
            let applied = Rc::new(Cell::new(0usize));
            let ready_hook = Rc::clone(&ready);
            let applied_hook = Rc::clone(&applied);
            let _lookup = override_lookup(move |_| {
                if !ready_hook.get() {
                    return None;
                }
                let applied = Rc::clone(&applied_hook);
                Some(Found::TestAction(Box::new(move |_| {
                    applied.set(applied.get() + 1);
                })))
            });

            let home = Location::local(launch::home_directory());
            let (mut host, initial, _) = prepare_unlock_host("/dev/sdx1");
            host.start(initial);
            assert!(
                host.run_until(PATIENCE, |host| {
                    status_node(host)
                        .as_ref()
                        .and_then(|status| find_by_key(status, CANCEL_KEY))
                        .is_some()
                }),
                "waiting overlay with Cancel button appeared"
            );

            click_key(&mut host, CANCEL_KEY);
            assert!(
                host.run_until(PATIENCE, |host| status_node(host).is_none()),
                "clicking Cancel dismisses the waiting overlay immediately"
            );
            assert_eq!(monitor.subscriber_count(), 0);
            assert_eq!(host.app().browser().active_location().as_ref(), Some(&home));
            assert_eq!(
                focused_key(&mut host).as_deref(),
                shell::view_focus(host.app())
            );

            ready.set(true);
            monitor.emit();
            assert!(
                !host.run_until(Duration::from_millis(200), |host| {
                    status_node(host).is_some() || error_dialog::shown_details(host.app()).is_some()
                }),
                "no not-found error appears after Cancel even past APPEARANCE_WAIT"
            );
            assert_eq!(
                applied.get(),
                0,
                "late monitor signal after Cancel is ignored"
            );
        },
    );
}

#[test]
fn unlock_timeout_transitions_waiting_overlay_to_dismissible_not_found_card() {
    in_own_process(
        &format!(
            "{MODULE}::unlock_timeout_transitions_waiting_overlay_to_dismissible_not_found_card"
        ),
        &[],
        || {
            write_settings("");
            let _timings = override_timings(WaitTimings {
                connecting_delay: Duration::from_millis(20),
                appearance_wait: Duration::from_millis(90),
            });
            let monitor = install_test_monitor();
            let _lookup = override_lookup(|_| None);

            let (mut host, initial, _) = prepare_unlock_host("/dev/sdx1");
            host.start(initial);
            assert!(
                host.run_until(PATIENCE, |host| {
                    status_node(host)
                        .as_ref()
                        .and_then(|status| find_by_key(status, CANCEL_KEY))
                        .is_some()
                }),
                "waiting overlay appeared before timeout"
            );

            assert!(
                host.run_until(PATIENCE, |host| {
                    status_node(host)
                        .as_ref()
                        .and_then(|status| find_by_key(status, DISMISS_KEY))
                        .is_some()
                }),
                "waiting overlay transitioned to dismissible not-found card on timeout"
            );
            let status = status_node(&host).expect("not-found status");
            assert_eq!(status["role"].as_str(), Some("status"));
            assert_eq!(
                status["name"].as_str(),
                Some("The encrypted volume was not found")
            );
            assert!(find_by_key(&status, CANCEL_KEY).is_none());
            let dismiss = find_by_key(&status, DISMISS_KEY).expect("Dismiss button");
            assert_eq!(dismiss["role"].as_str(), Some("button"));
            assert_eq!(dismiss["name"].as_str(), Some("Dismiss"));
            assert_eq!(monitor.subscriber_count(), 0);
            assert!(
                error_dialog::shown_details(host.app()).is_none(),
                "timeout shows a dismissible status card rather than a modal error dialog"
            );

            click_key(&mut host, DISMISS_KEY);
            assert!(
                host.run_until(PATIENCE, |host| status_node(host).is_none()),
                "clicking Dismiss removes the not-found card"
            );
            assert_eq!(
                focused_key(&mut host).as_deref(),
                shell::view_focus(host.app())
            );
        },
    );
}

#[test]
fn unlock_escape_cancels_waiting_and_window_drop_disconnects_monitor() {
    in_own_process(
        &format!("{MODULE}::unlock_escape_cancels_waiting_and_window_drop_disconnects_monitor"),
        &[],
        || {
            write_settings("");
            let _timings = override_timings(WaitTimings {
                connecting_delay: Duration::from_millis(20),
                appearance_wait: Duration::from_millis(160),
            });
            let monitor = install_test_monitor();
            let _lookup = override_lookup(|_| None);

            let (mut host, initial, _) = prepare_unlock_host("/dev/sdx1");
            host.start(initial);
            assert!(
                host.run_until(PATIENCE, |host| {
                    status_node(host)
                        .as_ref()
                        .and_then(|status| find_by_key(status, CANCEL_KEY))
                        .is_some()
                }),
                "waiting overlay appeared"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(
                host.run_until(PATIENCE, |host| status_node(host).is_none()),
                "Escape cancels the waiting overlay"
            );
            assert_eq!(monitor.subscriber_count(), 0);
            assert!(
                !host.run_until(Duration::from_millis(200), |host| {
                    status_node(host).is_some()
                }),
                "no not-found card appears after Escape cancellation"
            );

            let target = UnlockTarget::parse("/dev/sdx1").expect("target");
            host.runtime()
                .update(|app, _| super::begin(app, target.clone()));
            assert!(
                host.run_until(PATIENCE, |_| monitor.subscriber_count() == 1),
                "second unlock wait subscribed to monitor"
            );
            drop(host);
            assert_eq!(
                monitor.subscriber_count(),
                0,
                "dropping the window disconnects active monitor listeners"
            );
        },
    );
}
