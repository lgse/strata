// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
};

use rune::{Key, KeyEvent, Mods, TextEdit};
use serde_json::Value;
use strata_desktop::services::package_manager::PackageManager;

use super::*;
use crate::{
    device_labels,
    drive_ops::{DriveOpError, FilesystemType},
    error_dialog,
    host::offscreen::Offscreen,
    shell::{
        self,
        close_guard::{self, Refusal},
    },
    startup::{self, UiThread},
    test_support::{
        PATIENCE, hosted, in_own_process, send_key,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "drive_dialogs::tests";

fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|node| node["key"] == key).into_iter().next()
}

fn has_text(tree: &Value, expected: &str) -> bool {
    !all(tree, &|node| text(node, "name") == expected).is_empty()
}

fn is_disabled(node: &Value) -> bool {
    node["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(|state| state == "disabled"))
}

fn click_key_once(host: &mut Offscreen, key: &str) {
    let el = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"));
    let [x, y, w, h] = el.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    host.turn();
}

fn click_key(host: &mut Offscreen, key: &str) {
    click_key_once(host, key);
    idle(host);
}

fn sample_target(eligible_format: bool, label_id: Option<&str>, mounted: bool) -> DriveTarget {
    DriveTarget {
        name: "Kingston DataTraveler".into(),
        label_id: label_id.map(str::to_owned),
        block_device: Some(PathBuf::from("/dev/sdb1")),
        mount_root: mounted.then(|| gio::File::for_path("/media/kingston")),
        eligible_format,
        volume: None,
    }
}

#[test]
fn fstab_fallback_supplies_filesystem_type_for_unmounted_volumes() {
    let facts = facts::gather_drive_facts_with(
        DriveFactsRequest {
            device: Some(PathBuf::from("/dev/strata-nonexistent-test-block")),
            mount_root: None,
        },
        |_| Some("exfat".into()),
    );
    assert_eq!(facts.filesystem.as_deref(), Some("exFAT"));
    assert!(!facts.mounted);

    let ignored = facts::gather_drive_facts_with(
        DriveFactsRequest {
            device: Some(PathBuf::from("/dev/strata-nonexistent-test-block")),
            mount_root: None,
        },
        |_| Some("auto".into()),
    );
    assert_eq!(ignored.filesystem, None);
}

#[test]
fn drive_properties_shows_immediately_fills_async_facts_and_protects_initial_focus() {
    static RELEASE_FACTS: Mutex<Option<std::sync::mpsc::Receiver<DriveFacts>>> = Mutex::new(None);

    fn blocked_gather(_: DriveFactsRequest) -> DriveFacts {
        let rx = RELEASE_FACTS
            .lock()
            .expect("lock")
            .take()
            .expect("receiver");
        rx.recv().expect("facts")
    }

    hosted(
        MODULE,
        "drive_properties_shows_immediately_fills_async_facts_and_protects_initial_focus",
        |mut host| {
            let (tx_facts, rx_facts) = std::sync::mpsc::channel();
            *RELEASE_FACTS.lock().expect("lock") = Some(rx_facts);

            let released = Rc::new(Cell::new(false));
            let released_flag = Rc::clone(&released);
            let target = sample_target(true, Some("volume:kingston"), true);
            let release = PropertiesRelease {
                label: "Unmount",
                run: Rc::new(move |_, _| released_flag.set(true)),
            };

            host.runtime().update(|app, tx| {
                device_labels::set_device_label(app, "volume:kingston", "Research drive");
                open_properties_with(app, target, Some(release), blocked_gather, tx);
            });
            idle(&mut host);

            // Dialog opens immediately with live Strata label subtitle and pending "—" placeholders.
            assert!(is_open(host.app()));
            let tree = host.tree();
            assert!(has_text(&tree, "Properties"));
            assert!(has_text(&tree, "Research drive"));
            assert!(has_text(&tree, "Kingston DataTraveler"));
            assert!(has_text(&tree, "/dev/sdb1"));
            assert!(has_text(&tree, "—"));
            assert!(has_text(&tree, "Set label"));
            assert!(has_text(&tree, "Unmount"));
            assert!(has_text(&tree, "Format"));

            // Unblock the background probe with mounted usage facts.
            tx_facts
                .send(DriveFacts {
                    filesystem: Some("exFAT".into()),
                    mounted: true,
                    mount_point: Some(PathBuf::from("/media/kingston")),
                    total_bytes: Some(32_000_000_000),
                    usage: Some((32_000_000_000, 12_000_000_000)),
                })
                .expect("send facts");

            assert!(
                host.run_until(PATIENCE, |h| has_text(&h.tree(), "exFAT")),
                "probed facts fill in off the UI thread"
            );
            let tree = host.tree();
            assert!(has_text(&tree, "Mounted"));
            assert!(has_text(&tree, "/media/kingston"));
            assert!(has_text(&tree, "32 GB"));
            assert!(has_text(&tree, "20 GB"));
            assert!(has_text(&tree, "12 GB"));
            assert!(
                !all(&tree, &|n| n["role"] == "progress-indicator").is_empty(),
                "capacity summary progressbar is shown"
            );

            // Initial focus sits on Set label (never Unmount or Format): pressing Enter opens Set label.
            press(&mut host, Key::Enter, Mods::default());
            idle(&mut host);
            assert!(!released.get(), "Enter never triggers release");
            assert!(
                matches!(
                    host.app().drive_dialogs.dialog,
                    Some(ActiveDialog::Label(_))
                ),
                "Enter activated harmless Set label"
            );

            // When no Set label action exists, initial focus sits on Close so Enter closes cleanly.
            let released_no_label = Rc::new(Cell::new(false));
            let flag = Rc::clone(&released_no_label);
            host.runtime().update(|app, tx| {
                open_properties_with(
                    app,
                    sample_target(true, None, false),
                    Some(PropertiesRelease {
                        label: "Eject",
                        run: Rc::new(move |_, _| flag.set(true)),
                    }),
                    |_| DriveFacts {
                        filesystem: Some("FAT32".into()),
                        mounted: false,
                        mount_point: None,
                        total_bytes: Some(8_000_000_000),
                        usage: None,
                    },
                    tx,
                );
            });
            assert!(host.run_until(PATIENCE, |h| has_text(&h.tree(), "Not mounted")));
            let tree = host.tree();
            assert!(has_text(&tree, "Unavailable (not mounted)"));
            assert!(has_text(&tree, "8 GB"));
            assert!(!has_text(&tree, "Set label"));

            press(&mut host, Key::Enter, Mods::default());
            idle(&mut host);
            assert!(!released_no_label.get(), "Enter never ejects");
            assert!(!is_open(host.app()), "Enter on Close dismisses Properties");
        },
    );
}

#[test]
fn set_label_dialog_validates_saves_and_clears_strata_label() {
    hosted(
        MODULE,
        "set_label_dialog_validates_saves_and_clears_strata_label",
        |mut host| {
            let id = "volume:sandisk-42";
            let target = sample_target(false, Some(id), true);

            host.runtime().update(|app, tx| {
                open_set_label(app, target.clone(), tx);
            });
            idle(&mut host);
            assert!(is_open(host.app()));
            assert!(has_text(&host.tree(), "Set label"));
            assert!(has_text(&host.tree(), "Label shown in Strata"));

            let (primary_key, input_key) = match &host.app().drive_dialogs.dialog {
                Some(ActiveDialog::Label(state)) => {
                    (format!("{}-primary", state.dialog_key()), state.input_key())
                }
                _ => panic!("expected label dialog"),
            };

            // Unchanged empty label keeps Save label disabled.
            let tree = host.tree();
            let primary = keyed(&tree, &primary_key).expect("Save label button");
            assert!(is_disabled(primary));

            // Control characters disable saving and show an inline error.
            host.runtime().update(|app, _| {
                if let Some(ActiveDialog::Label(state)) = &mut app.drive_dialogs.dialog {
                    state.edit = TextEdit::new("Bad\nLabel");
                }
            });
            idle(&mut host);
            let tree = host.tree();
            assert!(has_text(&tree, "Labels cannot contain control characters."));
            assert!(is_disabled(keyed(&tree, &primary_key).expect("primary")));

            // Over 255 characters disables saving with inline error.
            host.runtime().update(|app, _| {
                if let Some(ActiveDialog::Label(state)) = &mut app.drive_dialogs.dialog {
                    state.edit = TextEdit::new("a".repeat(256));
                }
            });
            idle(&mut host);
            let tree = host.tree();
            assert!(has_text(
                &tree,
                "Strata labels hold at most 255 characters."
            ));
            assert!(is_disabled(keyed(&tree, &primary_key).expect("primary")));

            // Valid label enables Save label and Enter submits it.
            host.runtime().update(move |app, tx| {
                if let Some(ActiveDialog::Label(state)) = &mut app.drive_dialogs.dialog {
                    state.edit = TextEdit::new("  Backup USB  ");
                }
                tx.focus(input_key, true);
            });
            idle(&mut host);
            assert!(!is_disabled(
                keyed(&host.tree(), &primary_key).expect("primary")
            ));
            press(&mut host, Key::Enter, Mods::default());
            idle(&mut host);
            assert!(!is_open(host.app()));
            assert_eq!(
                device_labels::device_label(shell::preferences(host.app()), id).as_deref(),
                Some("Backup USB")
            );

            // Reopen and clear to blank to reset back to system name.
            host.runtime().update(|app, tx| {
                open_set_label(app, target, tx);
            });
            idle(&mut host);
            let primary_key = match &host.app().drive_dialogs.dialog {
                Some(ActiveDialog::Label(state)) => format!("{}-primary", state.dialog_key()),
                _ => panic!("expected label dialog"),
            };
            host.runtime().update(|app, _| {
                if let Some(ActiveDialog::Label(state)) = &mut app.drive_dialogs.dialog {
                    state.edit = TextEdit::new("");
                }
            });
            idle(&mut host);
            click_key(&mut host, &primary_key);
            assert!(!is_open(host.app()));
            assert_eq!(
                device_labels::device_label(shell::preferences(host.app()), id),
                None
            );
        },
    );
}

#[test]
fn format_preflight_shows_missing_tools_dialog_with_distro_install_command_and_copy() {
    fn missing_ntfs(_: DriveFactsRequest) -> FormatFacts {
        FormatFacts::MissingTools {
            tools: vec![FilesystemType::Ntfs],
            manager: Some(PackageManager::Pacman),
        }
    }

    hosted(
        MODULE,
        "format_preflight_shows_missing_tools_dialog_with_distro_install_command_and_copy",
        |mut host| {
            host.runtime().update(|app, tx| {
                open_format_with(
                    app,
                    sample_target(true, Some("volume:usb"), false),
                    missing_ntfs,
                    Box::new(|_, _| Box::pin(async { Ok(()) })),
                    tx,
                );
            });

            assert!(
                host.run_until(PATIENCE, |h| has_text(&h.tree(), "Missing tools")),
                "preflight switches to Missing tools dialog"
            );
            let tree = host.tree();
            assert!(has_text(&tree, "Install the required tools to continue"));
            assert!(has_text(
                &tree,
                "Formatting drives requires additional filesystem tools."
            ));
            assert!(has_text(&tree, "Missing: mkfs.ntfs or mkntfs"));
            assert!(has_text(&tree, "sudo pacman -S --needed ntfsprogs"));

            // Copy button updates button feedback to "Install command copied".
            let copy_key = match &host.app().drive_dialogs.dialog {
                Some(ActiveDialog::MissingTools(dialog)) => dialog.copy_key(),
                _ => panic!("expected MissingTools dialog"),
            };
            click_key(&mut host, &copy_key);
            assert!(has_text(&host.tree(), "Install command copied"));

            // Primary Close button dismisses the dialog.
            let close_key = match &host.app().drive_dialogs.dialog {
                Some(ActiveDialog::MissingTools(dialog)) => {
                    format!("{}-primary", dialog.dialog_key())
                }
                _ => panic!("expected MissingTools dialog"),
            };
            click_key(&mut host, &close_key);
            assert!(!is_open(host.app()));

            // When no package manager is detected, show the generic fallback guidance without a command box.
            host.runtime().update(|app, tx| {
                open_format_with(
                    app,
                    sample_target(true, None, false),
                    |_| FormatFacts::MissingTools {
                        tools: vec![FilesystemType::Fat32],
                        manager: None,
                    },
                    Box::new(|_, _| Box::pin(async { Ok(()) })),
                    tx,
                );
            });
            assert!(host.run_until(PATIENCE, |h| has_text(&h.tree(), "Missing: mkfs.fat")));
            let tree = host.tree();
            assert!(has_text(
                &tree,
                "Install the packages providing these tools using your system's package manager, then try the action again."
            ));
            assert!(!has_text(&tree, "Copy install command"));
        },
    );
}

#[test]
fn format_dialog_validates_per_filesystem_limits_and_requires_two_step_confirmation() {
    fn ready_exfat(_: DriveFactsRequest) -> FormatFacts {
        FormatFacts::Ready(DriveFacts {
            filesystem: Some("exFAT".into()),
            mounted: true,
            mount_point: Some(PathBuf::from("/media/kingston")),
            total_bytes: Some(16_000_000_000),
            usage: None,
        })
    }

    hosted(
        MODULE,
        "format_dialog_validates_per_filesystem_limits_and_requires_two_step_confirmation",
        |mut host| {
            let started = Arc::new(Mutex::new(None::<(FilesystemType, String, bool)>));
            let started_clone = Arc::clone(&started);
            let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<(), DriveOpError>>();
            let done_rx = Rc::new(std::cell::RefCell::new(Some(done_rx)));

            host.runtime().update(move |app, tx| {
                open_format_with(
                    app,
                    sample_target(true, Some("volume:usb"), true),
                    ready_exfat,
                    Box::new(move |_, choice| {
                        *started_clone.lock().expect("lock") =
                            Some((choice.fs_type, choice.label, choice.quick));
                        let rx = done_rx.borrow_mut().take().expect("rx");
                        Box::pin(async move {
                            gio::spawn_blocking(move || rx.recv().expect("result"))
                                .await
                                .expect("join")
                        })
                    }),
                    tx,
                );
            });

            // Wait for preflight to transition into Step 1 with exFAT (current) preselected.
            assert!(
                host.run_until(PATIENCE, |h| has_text(&h.tree(), "exFAT (current)")),
                "Step 1 opens with current filesystem preselected"
            );
            let (primary_key, fat32_key, ntfs_key, quick_key) =
                match &host.app().drive_dialogs.dialog {
                    Some(ActiveDialog::Format(state)) => (
                        format!("{}-primary", state.dialog_key()),
                        state.fs_button_key(FilesystemType::Fat32),
                        state.fs_button_key(FilesystemType::Ntfs),
                        state.quick_key(),
                    ),
                    _ => panic!("expected format dialog"),
                };
            assert!(has_text(
                &host.tree(),
                "This volume is currently mounted. It will be unmounted to format it; click it in the sidebar afterwards to mount it again."
            ));

            // Switch to NTFS and enter a 16-char label (valid on NTFS, too long on FAT32).
            click_key(&mut host, &ntfs_key);
            host.runtime().update(|app, _| {
                if let Some(ActiveDialog::Format(state)) = &mut app.drive_dialogs.dialog {
                    state.label = TextEdit::new("SIXTEEN_CHAR_LBL");
                }
            });
            idle(&mut host);
            assert!(!is_disabled(
                keyed(&host.tree(), &primary_key).expect("Continue")
            ));

            // Switch to FAT32: 16 bytes exceeds 11-byte limit -> Continue disables with inline error.
            click_key(&mut host, &fat32_key);
            let tree = host.tree();
            assert!(has_text(&tree, "Filesystem label is too long."));
            assert!(is_disabled(keyed(&tree, &primary_key).expect("Continue")));

            // Forbidden FAT32 character '.' also disables Continue with specific message.
            host.runtime().update(|app, _| {
                if let Some(ActiveDialog::Format(state)) = &mut app.drive_dialogs.dialog {
                    state.label = TextEdit::new("BACK.UP");
                }
            });
            idle(&mut host);
            let tree = host.tree();
            assert!(has_text(&tree, "FAT32 labels cannot contain “.”."));
            assert!(is_disabled(keyed(&tree, &primary_key).expect("Continue")));

            // Valid FAT32 label + uncheck Quick format -> Step 1 Continue moves to Step 2 WITHOUT starting!
            host.runtime().update(|app, _| {
                if let Some(ActiveDialog::Format(state)) = &mut app.drive_dialogs.dialog {
                    state.label = TextEdit::new("BACKUP");
                }
            });
            idle(&mut host);
            click_key(&mut host, &quick_key);
            click_key(&mut host, &primary_key);

            assert!(
                started.lock().expect("lock").is_none(),
                "Step 1 Continue must never start formatting"
            );
            let tree = host.tree();
            assert!(has_text(&tree, "Format"));
            assert!(has_text(
                &tree,
                "This permanently erases ALL DATA on this volume. This cannot be undone."
            ));
            assert!(has_text(
                &tree,
                "Drive: Kingston DataTraveler (/dev/sdb1, 16 GB)\nFilesystem: FAT32\nLabel: BACKUP\nMode: Full format"
            ));

            // Step 2 Format starts the task, closes the dialog, shows docked progress card, and guards close!
            click_key_once(&mut host, &primary_key);
            assert!(!is_open(host.app()));
            assert_eq!(
                *started.lock().expect("lock"),
                Some((FilesystemType::Fat32, "BACKUP".into(), false))
            );
            assert!(formatting_active(host.app()));
            assert_eq!(
                close_guard::refusal(host.app(), false),
                Some(Refusal::Formatting)
            );
            assert_eq!(
                close_guard::refusal(host.app(), true),
                Some(Refusal::Formatting)
            );
            let tree = host.tree();
            assert!(has_text(&tree, "Formatting drive"));
            assert!(has_text(&tree, "Do not unplug until formatting finishes."));
            assert!(
                all(&tree, &|n| text(n, "key").ends_with("-cancel")).is_empty(),
                "formatting dock card has no cancel button while running"
            );

            // Trigger close guard dialog to confirm exact title & detail.
            host.runtime().update(|app, _| {
                close_guard::tell(app, Refusal::Formatting);
            });
            host.turn();
            assert_eq!(
                error_dialog::shown_details(host.app()).map(|(_, _, title, _, _)| title),
                Some("Drive formatting is still active")
            );
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            host.turn();

            // Complete formatting cleanly: close guard clears and dock card shows "Format complete".
            done_tx.send(Ok(())).expect("finish format");
            assert!(
                host.run_until(PATIENCE, |h| !formatting_active(h.app())
                    && has_text(&h.tree(), "Format complete")),
                "dock card transitions to Format complete"
            );
            assert!(has_text(
                &host.tree(),
                "The drive was formatted successfully."
            ));
            assert_eq!(close_guard::refusal(host.app(), true), None);
        },
    );
}

#[test]
fn format_failure_reports_error_while_cancellation_stays_quiet_and_sibling_guards_restart() {
    in_own_process(
        &format!(
            "{MODULE}::format_failure_reports_error_while_cancellation_stays_quiet_and_sibling_guards_restart"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            idle(&mut first);
            idle(&mut second);

            // 1. Active formatting on sibling window blocks application restart on first window.
            let (tx1, rx1) = std::sync::mpsc::channel::<Result<(), DriveOpError>>();
            second.runtime().update(move |app, tx| {
                format_progress::start(
                    app,
                    "USB (/dev/sdb1)".into(),
                    Box::pin(async move {
                        gio::spawn_blocking(move || rx1.recv().expect("res"))
                            .await
                            .expect("join")
                    }),
                    tx,
                );
            });
            second.turn();
            assert_eq!(
                close_guard::application_refusal(first.app()),
                Some(Refusal::Formatting)
            );

            // Cancellation removes card quietly without showing an error dialog.
            tx1.send(Err(DriveOpError::Cancelled)).expect("cancel");
            assert!(
                second.run_until(PATIENCE, |h| !formatting_active(h.app())),
                "formatting clears on cancel"
            );
            assert_eq!(error_dialog::shown_details(second.app()), None);
            assert_eq!(close_guard::application_refusal(first.app()), None);

            // 2. Command failure removes card and reports error dialog.
            let (tx2, rx2) = std::sync::mpsc::channel::<Result<(), DriveOpError>>();
            second.runtime().update(move |app, tx| {
                format_progress::start(
                    app,
                    "USB (/dev/sdb1)".into(),
                    Box::pin(async move {
                        gio::spawn_blocking(move || rx2.recv().expect("res"))
                            .await
                            .expect("join")
                    }),
                    tx,
                );
            });
            second.turn();
            tx2.send(Err(DriveOpError::CommandFailed(
                "Device /dev/sdb1 is busy".into(),
            )))
            .expect("fail");
            assert!(
                second.run_until(PATIENCE, |h| {
                    error_dialog::shown_details(h.app()).is_some()
                }),
                "failure shows error dialog"
            );
            let (_, _, title, _, message) =
                error_dialog::shown_details(second.app()).expect("error details");
            assert_eq!(title, "Unable to update USB (/dev/sdb1)");
            assert_eq!(message, "Device /dev/sdb1 is busy");
            assert!(!formatting_active(second.app()));
            assert!(!has_text(&second.tree(), "Formatting drive"));
        },
    );
}
