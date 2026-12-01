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
use strata_desktop::tabs_session;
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
    sidebar::tests::{click_key, keyed},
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
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("settings.toml"),
        format!("mode = \"theme\"\ntheme = \"tokyo-night\"\n{extra}"),
    )
    .unwrap();
}
fn make_folders(root: &Path, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|n| {
            let f = root.join(n);
            std::fs::create_dir_all(f.join("sub")).unwrap();
            f
        })
        .collect()
}
fn focused_key(host: &mut Offscreen) -> Option<String> {
    let mut f = None;
    host.runtime()
        .update(|_, tx| f = tx.focused().map(str::to_owned));
    f
}
fn status_node(host: &Offscreen) -> Option<Value> {
    keyed(&host.tree(), STATUS_KEY).cloned()
}
fn wait_status_key(host: &mut Offscreen, key: &str) {
    assert!(host.run_until(PATIENCE, |h| {
        status_node(h)
            .as_ref()
            .and_then(|s| keyed(s, key))
            .is_some()
    }));
}
fn prepare_host(operand: &str) -> (Offscreen, launch::Initial, Rc<Cell<usize>>) {
    let settings = startup::load_settings();
    let initial = launch::initial_for(
        Opening::Unlock(UnlockTarget::parse(operand).unwrap()),
        &settings,
    );
    let host = Offscreen::new(UiThread::claim().unwrap(), settings);
    let resets = Rc::new(Cell::new(0usize));
    let obs = Rc::clone(&resets);
    host.app().browser().observe(move |e| {
        if matches!(e, BrowserEvent::Reset) {
            obs.set(obs.get() + 1);
        }
    });
    (host, initial, resets)
}
fn verify_usable_and_saved(
    host: &mut Offscreen,
    expected_dir: &Location,
    extra: Location,
    saved: &[Location],
) {
    press(host, Key::Escape, Mods::default());
    assert!(host.run_until(PATIENCE, |h| !shell::modal_open(h.app())));
    idle(host);
    assert_eq!(
        host.app().browser().active_location().as_ref(),
        Some(expected_dir)
    );
    assert_eq!(focused_key(host).as_deref(), shell::view_focus(host.app()));

    host.runtime()
        .update(|a, tx| tab_strip::open_in_new_tab(a, extra.clone(), tx));
    assert!(host.run_until(PATIENCE, |h| tabs(h.app()).len() == 2
        && h.app().browser().active_location().as_ref() == Some(&extra)));
    let keys = tabs(host.app()).to_vec();
    host.runtime().update(|a, tx| {
        move_to(a, keys[0], 2);
        close(a, keys[1], tx);
    });
    idle(host);
    writer::flush_at_exit();
    let rest = tabs_session::load_restorable().unwrap();
    assert_eq!((rest.tabs, rest.active), (saved.to_vec(), 1));
}

#[test]
fn operand_parsing_and_target_classification() {
    assert!(
        UnlockTarget::parse("/dev/sdb1").is_some()
            && UnlockTarget::parse(COMPACT) == UnlockTarget::parse(HYPHENATED)
    );
    for bad in ["", "sdb1", "not-a-uuid"] {
        assert_eq!(UnlockTarget::parse(bad), None);
    }
    let vol = |d: &str, u: Option<&str>, c: Option<&str>, e: bool| VolumeIdentity {
        unix_device: Some(d.into()),
        uuid: u.map(str::to_owned),
        crypto_uuid: c.map(str::to_owned),
        encrypted: e,
    };
    let drive = [DriveIdentity {
        unix_device: Some("/dev/sdb".into()),
        uuid: Some(COMPACT.into()),
    }];
    for (op, vols, drives, exp) in [
        (
            "/dev/sdb1",
            vec![
                vol("/dev/sda1", None, None, false),
                vol("/dev/sdb1", Some(HYPHENATED), None, true),
            ],
            &[][..],
            Resolution::EncryptedVolume(1),
        ),
        (
            COMPACT,
            vec![vol("/dev/sdb1", None, Some(HYPHENATED), true)],
            &[],
            Resolution::EncryptedVolume(0),
        ),
        (HYPHENATED, vec![], &drive[..], Resolution::PasswordDrive(0)),
        (
            "/dev/sdb1",
            vec![vol("/dev/sdb1", Some(HYPHENATED), None, false)],
            &[],
            Resolution::NotEncrypted,
        ),
        (
            "/dev/sdz9",
            vec![vol("/dev/sdb1", None, None, true)],
            &drive[..],
            Resolution::Unmatched,
        ),
    ] {
        assert_eq!(
            classify(&UnlockTarget::parse(op).unwrap(), &vols, drives),
            exp
        );
    }
}

#[test]
fn unlock_launch_defers_lookup_handles_not_encrypted_and_preserves_tabs_toml() {
    in_own_process(
        &format!(
            "{MODULE}::unlock_launch_defers_lookup_handles_not_encrypted_and_preserves_tabs_toml"
        ),
        &[],
        || {
            let root = strata_core::storage::config_directory().join("unlock-root");
            let fs = make_folders(&root, &["kept-a", "kept-b", "default", "extra"]);
            let saved = vec![Location::local(&fs[0]), Location::local(&fs[1])];
            write_settings(&format!(
                "restore_tabs = true\ndefault_directory = {:?}\n",
                fs[2].to_string_lossy()
            ));
            tabs_session::save(&saved, 1);
            writer::flush_at_exit();

            let (mut host, initial, resets) = prepare_host("/dev/sdx1");
            let (calls, resets_seen) = (Rc::new(Cell::new(0usize)), Rc::new(Cell::new(0usize)));
            let (c, r) = (Rc::clone(&calls), Rc::clone(&resets_seen));
            let _lookup = override_lookup(move |_| {
                c.set(c.get() + 1);
                r.set(resets.get());
                Some(Found::NotEncrypted)
            });
            host.start(initial);
            assert_eq!(calls.get(), 0);
            assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()));
            assert!(calls.get() == 1 && resets_seen.get() >= 1 && host.app().sidebar.is_started());
            let (_, _, title, _, msg) = error_dialog::shown_details(host.app()).unwrap();
            assert_eq!((title, msg), ("Unlock", "This is not an encrypted volume"));
            verify_usable_and_saved(
                &mut host,
                &Location::local(&fs[2]),
                Location::local(&fs[3]),
                &saved,
            );
            drop(host);
            writer::flush_at_exit();
            assert_eq!(tabs_session::load_restorable().unwrap().tabs, saved);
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
            let root = strata_core::storage::config_directory().join("unlock-pass-root");
            let fs = make_folders(&root, &["kept-a", "kept-b", "extra"]);
            let saved = vec![Location::local(&fs[0]), Location::local(&fs[1])];
            write_settings("restore_tabs = true\n");
            tabs_session::save(&saved, 1);
            writer::flush_at_exit();

            let (mut host, initial, _) = prepare_host(HYPHENATED);
            let reply: Rc<RefCell<Option<MountResponse>>> = Rc::default();
            let sink = Rc::clone(&reply);
            let _lookup = override_lookup(move |_| {
                let sink = Rc::clone(&sink);
                Some(Found::TestAction(Box::new(move |app| {
                    let ticket =
                        PromptTicket::new(next_id(), Rc::new(Cell::new(false)), move |r| {
                            sink.replace(Some(r));
                        });
                    open_prompt(
                        app,
                        MountRequest::Password(PasswordRequest {
                            message: "Pass".into(),
                            needs_password: true,
                            secret: Secret::Passphrase,
                            ..PasswordRequest::default()
                        }),
                        ticket,
                    );
                })))
            });
            host.start(initial);
            assert!(host.run_until(PATIENCE, |h| {
                !all(&h.tree(), &|n| n["key"] == "mount-password-dialog").is_empty()
            }));
            verify_usable_and_saved(
                &mut host,
                &Location::local(launch::home_directory()),
                Location::local(&fs[2]),
                &saved,
            );
            assert_eq!(reply.borrow().as_ref(), Some(&MountResponse::Abort));
        },
    );
}

#[test]
fn unlock_wait_overlay_fast_delayed_cancel_timeout_and_drop() {
    in_own_process(
        &format!("{MODULE}::unlock_wait_overlay_fast_delayed_cancel_timeout_and_drop"),
        &[],
        || {
            write_settings("");
            let monitor = install_test_monitor();
            let (ready, applied) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0usize)));
            let (rh, ah) = (Rc::clone(&ready), Rc::clone(&applied));
            let _lookup = override_lookup(move |_| {
                rh.get().then(|| {
                    let a = Rc::clone(&ah);
                    Found::TestAction(Box::new(move |_| a.set(a.get() + 1)))
                })
            });
            let target = UnlockTarget::parse("/dev/sdx1").unwrap();
            let timings = |d, w| {
                override_timings(WaitTimings {
                    connecting_delay: Duration::from_millis(d),
                    appearance_wait: Duration::from_millis(w),
                })
            };

            // Fast appearance skips overlay.
            let t1 = timings(120, 300);
            let (mut host, initial, _) = prepare_host("/dev/sdx1");
            host.start(initial);
            assert!(
                host.run_until(PATIENCE, |_| monitor.subscriber_count() == 1)
                    && status_node(&host).is_none()
            );
            ready.set(true);
            monitor.emit();
            assert!(host.run_until(PATIENCE, |_| applied.get() == 1
                && monitor.subscriber_count() == 0));
            assert!(!host.run_until(Duration::from_millis(180), |h| status_node(h).is_some()));
            drop(t1);

            // Delayed appearance shows & dismisses overlay; Cancel disconnects monitor & suppresses late signals; Escape cancels.
            let t2 = timings(20, 250);
            ready.set(false);
            applied.set(0);
            host.runtime()
                .update(|a, _| super::begin(a, target.clone()));
            assert!(host.run_until(PATIENCE, |h| {
                status_node(h)
                    .as_ref()
                    .is_some_and(|s| s["name"] == "Waiting for encrypted volume…")
            }));
            ready.set(true);
            monitor.emit();
            assert!(host.run_until(PATIENCE, |h| applied.get() == 1 && status_node(h).is_none()));

            for use_escape in [false, true] {
                ready.set(false);
                applied.set(0);
                host.runtime()
                    .update(|a, _| super::begin(a, target.clone()));
                wait_status_key(&mut host, CANCEL_KEY);
                if use_escape {
                    press(&mut host, Key::Escape, Mods::default());
                } else {
                    click_key(&mut host, CANCEL_KEY, false);
                }
                assert!(host.run_until(PATIENCE, |h| status_node(h).is_none()
                    && monitor.subscriber_count() == 0));
                assert_eq!(
                    focused_key(&mut host).as_deref(),
                    shell::view_focus(host.app())
                );
                ready.set(true);
                monitor.emit();
                assert!(
                    !host.run_until(Duration::from_millis(60), |h| status_node(h).is_some())
                        && applied.get() == 0
                );
            }
            drop(t2);

            // Timeout transitions to dismissible not-found card; window drop disconnects monitor.
            let _t3 = timings(20, 90);
            ready.set(false);
            host.runtime()
                .update(|a, _| super::begin(a, target.clone()));
            wait_status_key(&mut host, DISMISS_KEY);
            assert!(
                status_node(&host).unwrap()["name"] == "The encrypted volume was not found"
                    && monitor.subscriber_count() == 0
            );
            click_key(&mut host, DISMISS_KEY, false);
            assert!(host.run_until(PATIENCE, |h| status_node(h).is_none()));

            host.runtime()
                .update(|a, _| super::begin(a, target.clone()));
            assert!(host.run_until(PATIENCE, |_| monitor.subscriber_count() == 1));
            drop(host);
            assert_eq!(monitor.subscriber_count(), 0);
        },
    );
}
