// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};

use rune::{Key, Mods};
use strata_components::mount_prompts::{MountRequest, MountResponse, PasswordRequest, Secret};
use strata_core::{model::Location, storage::writer};
use strata_desktop::tabs_session::{self, RestoredSession};
use strata_fs::app::BrowserEvent;

use super::{
    DriveIdentity, Found, Resolution, UnlockTarget, VolumeIdentity, classify, override_lookup,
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

            let settings = startup::load_settings();
            let target = UnlockTarget::parse("/dev/sdx1").expect("device operand");
            let initial = launch::initial_for(Opening::Unlock(target), &settings);
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);

            let resets = Rc::new(Cell::new(0usize));
            let resets_for_observer = Rc::clone(&resets);
            host.app().browser().observe(move |event| {
                if matches!(event, BrowserEvent::Reset) {
                    resets_for_observer.set(resets_for_observer.get() + 1);
                }
            });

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

            let dialog_opened = host.run_until(PATIENCE, |host| {
                error_dialog::shown_details(host.app()).is_some()
            });
            assert!(dialog_opened, "non-encrypted error dialog should open");
            idle(&mut host);

            assert_eq!(lookup_calls.get(), 1);
            assert!(
                resets_at_lookup.get() >= 1,
                "unlock lookup must run after the first BrowserEvent::Reset"
            );
            assert_eq!(tabs(host.app()).len(), 1, "saved tabs must not be restored");
            assert_eq!(
                host.app().browser().active_location().as_ref(),
                Some(&default_dir),
                "unlock window must open the default folder instead of staying blank"
            );
            assert!(
                host.app().sidebar.is_started(),
                "sidebar must start on unlock launch"
            );
            let (_, _, title, _, message) =
                error_dialog::shown_details(host.app()).expect("error dialog open");
            assert_eq!(title, "Unlock");
            assert_eq!(message, "This is not an encrypted volume");
            assert!(shell::modal_open(host.app()));

            // Dismissing the error dialog leaves a focused, usable browser window.
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |host| !shell::modal_open(host.app())));
            idle(&mut host);
            assert_eq!(
                host.app().browser().active_location().as_ref(),
                Some(&default_dir)
            );
            assert_eq!(
                focused_key(&mut host).as_deref(),
                shell::view_focus(host.app())
            );

            exercise_non_persisted_tabs(&mut host, extra_dir);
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

            let settings = startup::load_settings();
            let target = UnlockTarget::parse(HYPHENATED).expect("UUID operand");
            let initial = launch::initial_for(Opening::Unlock(target), &settings);
            let ui = UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, settings);

            let resets = Rc::new(Cell::new(0usize));
            let resets_for_observer = Rc::clone(&resets);
            host.app().browser().observe(move |event| {
                if matches!(event, BrowserEvent::Reset) {
                    resets_for_observer.set(resets_for_observer.get() + 1);
                }
            });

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
            let prompt_opened = host.run_until(PATIENCE, |host| {
                !all(&host.tree(), &|node| node["key"] == "mount-password-dialog").is_empty()
            });
            assert!(prompt_opened, "passphrase prompt should open");
            idle(&mut host);

            assert!(
                resets_at_lookup.get() >= 1,
                "unlock lookup must run after the first BrowserEvent::Reset"
            );
            assert_eq!(tabs(host.app()).len(), 1, "saved tabs must not be restored");
            assert_eq!(
                host.app().browser().active_location().as_ref(),
                Some(&home),
                "unlock window must open the default home folder"
            );
            assert!(host.app().sidebar.is_started());
            assert!(shell::modal_open(host.app()));

            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |host| !shell::modal_open(host.app())));
            idle(&mut host);
            assert_eq!(prompt_reply.borrow().as_ref(), Some(&MountResponse::Abort));
            assert_eq!(host.app().browser().active_location().as_ref(), Some(&home));
            assert_eq!(
                focused_key(&mut host).as_deref(),
                shell::view_focus(host.app())
            );

            exercise_non_persisted_tabs(&mut host, extra_dir);
            drop(host);
            assert_saved_session_unchanged(&saved_tabs, 1);
        },
    );
}
