// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
};

use rune::{Key, Mods, TextEdit};
use serde_json::Value;
use strata_desktop::services::package_manager::PackageManager;

use super::{format::FormatChoice, *};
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
        PATIENCE, hosted, in_own_process,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "drive_dialogs::tests";

fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|n| n["key"] == key).into_iter().next()
}

fn has_text(tree: &Value, expected: &str) -> bool {
    !all(tree, &|n| text(n, "name") == expected).is_empty()
}

fn wait_text(host: &mut Offscreen, expected: &str) {
    assert!(
        host.run_until(PATIENCE, |h| has_text(&h.tree(), expected)),
        "missing {expected}"
    );
}

fn is_disabled(tree: &Value, key: &str) -> bool {
    keyed(tree, key).expect(key)["states"]
        .as_array()
        .is_some_and(|s| s.iter().any(|v| v == "disabled"))
}

fn click_key_once(host: &mut Offscreen, key: &str) {
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .visible;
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

fn format_state(host: &Offscreen) -> &format::FormatState {
    match &host.app().drive_dialogs.dialog {
        Some(ActiveDialog::Format(s)) => s,
        _ => panic!("Format"),
    }
}

/// Waits for the filesystem dropdown to show `fs` as the drive's current one.
fn wait_current_fs(host: &mut Offscreen, fs: FilesystemType) {
    let face = format_state(host).fs_key();
    let shown = format!("{} (current)", fs.label());
    assert!(
        host.run_until(PATIENCE, |h| keyed(&h.tree(), &face).is_some_and(|n| text(
            n,
            "description"
        )
            == shown)),
        "{face} never showed {shown}"
    );
}

/// Opens the filesystem dropdown and picks `fs`.
fn choose_fs(host: &mut Offscreen, fs: FilesystemType) {
    let (face, option) = {
        let s = format_state(host);
        (s.fs_key(), s.fs_option_key(fs))
    };
    click_key(host, &face);
    click_key(host, &option);
}

fn format_label(host: &Offscreen) -> String {
    format_state(host).label.text.clone()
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
    let req = || DriveFactsRequest {
        device: Some(PathBuf::from("/dev/strata-nonexistent-test-block")),
        mount_root: None,
    };
    let exfat = facts::gather_drive_facts_with(req(), |_| Some("exfat".into()));
    assert_eq!(
        (exfat.filesystem.as_deref(), exfat.mounted),
        (Some("exFAT"), false)
    );
    assert_eq!(
        facts::gather_drive_facts_with(req(), |_| Some("auto".into())).filesystem,
        None
    );
}

#[test]
fn properties_label_and_format_workflows() {
    hosted(
        MODULE,
        "properties_label_and_format_workflows",
        run_drive_dialogs,
    );
}

fn run_drive_dialogs(mut host: Offscreen) {
    static RELEASE: Mutex<Option<std::sync::mpsc::Receiver<DriveFacts>>> = Mutex::new(None);
    fn blocked(_: DriveFactsRequest) -> DriveFacts {
        RELEASE
            .lock()
            .expect("lock")
            .take()
            .expect("rx")
            .recv()
            .expect("facts")
    }

    // 1. Properties async facts + Enter focus guard (opens Set label or closes, never Unmount/Eject).
    let (tx_facts, rx_facts) = std::sync::mpsc::channel();
    *RELEASE.lock().expect("lock") = Some(rx_facts);
    let released = Rc::new(Cell::new(false));
    let rf = Rc::clone(&released);
    host.runtime().update(|app, tx| {
        device_labels::set_device_label(app, "volume:kingston", "Research drive");
        let rel = PropertiesRelease {
            label: "Unmount",
            run: Rc::new(move |_, _| rf.set(true)),
        };
        open_properties_with(
            app,
            sample_target(true, Some("volume:kingston"), true),
            Some(rel),
            blocked,
            tx,
        );
    });
    idle(&mut host);
    assert!(has_text(&host.tree(), "Research drive") && has_text(&host.tree(), "—"));
    tx_facts
        .send(DriveFacts {
            filesystem: Some("exFAT".into()),
            mounted: true,
            mount_point: Some(PathBuf::from("/media/kingston")),
            total_bytes: Some(32_000_000_000),
            usage: Some((32_000_000_000, 12_000_000_000)),
        })
        .expect("send");
    wait_text(&mut host, "exFAT");
    press(&mut host, Key::Enter, Mods::default());
    idle(&mut host);
    assert!(
        !released.get()
            && matches!(
                host.app().drive_dialogs.dialog,
                Some(ActiveDialog::Label(_))
            )
    );

    // 2. Set label validates control chars / >255 chars, saves trimmed, and clears when blanked.
    let id = "volume:sandisk-42";
    let target = sample_target(false, Some(id), true);
    host.runtime()
        .update(|app, tx| open_set_label(app, target.clone(), tx));
    idle(&mut host);
    let set_edit = |h: &mut Offscreen, val: String| {
        h.runtime().update(move |app, _| {
            if let Some(ActiveDialog::Label(s)) = &mut app.drive_dialogs.dialog {
                s.edit = TextEdit::new(val);
            }
        });
        idle(h);
    };
    let (pri, inp) = match &host.app().drive_dialogs.dialog {
        Some(ActiveDialog::Label(s)) => (format!("{}-primary", s.dialog_key()), s.input_key()),
        _ => panic!("label"),
    };
    assert!(is_disabled(&host.tree(), &pri));
    for (bad, err) in [
        (
            "Bad\nLabel".to_owned(),
            "Labels cannot contain control characters.",
        ),
        (
            "a".repeat(256),
            "Strata labels hold at most 255 characters.",
        ),
    ] {
        set_edit(&mut host, bad);
        let t = host.tree();
        assert!(has_text(&t, err) && is_disabled(&t, &pri));
    }
    set_edit(&mut host, "  Backup USB  ".into());
    host.runtime().update(move |_, tx| tx.focus(inp, true));
    idle(&mut host);
    press(&mut host, Key::Enter, Mods::default());
    idle(&mut host);
    assert_eq!(
        device_labels::device_label(shell::preferences(host.app()), id).as_deref(),
        Some("Backup USB")
    );

    host.runtime()
        .update(|app, tx| open_set_label(app, target, tx));
    idle(&mut host);
    let pri = match &host.app().drive_dialogs.dialog {
        Some(ActiveDialog::Label(s)) => format!("{}-primary", s.dialog_key()),
        _ => panic!("label"),
    };
    set_edit(&mut host, String::new());
    click_key(&mut host, &pri);
    assert!(
        !is_open(host.app())
            && device_labels::device_label(shell::preferences(host.app()), id).is_none()
    );

    // 3. MissingTools with package manager & copy feedback.
    host.runtime().update(|app, tx| {
        let f = |_| FormatFacts::MissingTools {
            tools: vec![FilesystemType::Ntfs],
            manager: Some(PackageManager::Pacman),
        };
        open_format_with(
            app,
            sample_target(true, Some("volume:usb"), false),
            f,
            Box::new(|_, _| Box::pin(async { Ok(()) })),
            tx,
        );
    });
    wait_text(&mut host, "Missing tools");
    assert!(has_text(&host.tree(), "sudo pacman -S --needed ntfsprogs"));
    let (copy_k, close_k) = match &host.app().drive_dialogs.dialog {
        Some(ActiveDialog::MissingTools(d)) => {
            (d.copy_key(), format!("{}-primary", d.dialog_key()))
        }
        _ => panic!("MissingTools"),
    };
    click_key(&mut host, &copy_k);
    assert!(has_text(&host.tree(), "Install command copied"));
    click_key(&mut host, &close_k);
    assert!(!is_open(host.app()));

    // 4. Format per-fs validation, two-step confirmation, dock progress & close guard.
    let started = Arc::new(Mutex::new(None::<(FilesystemType, String, bool)>));
    let sc = Arc::clone(&started);
    let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<(), DriveOpError>>();
    let done_rx = Rc::new(std::cell::RefCell::new(Some(done_rx)));
    host.runtime().update(move |app, tx| {
        let facts = |_| {
            FormatFacts::Ready(DriveFacts {
                filesystem: Some("exFAT".into()),
                mounted: true,
                mount_point: Some(PathBuf::from("/media/kingston")),
                total_bytes: Some(16_000_000_000),
                usage: None,
            })
        };
        let run = Box::new(move |_: &mut App, c: FormatChoice| {
            *sc.lock().expect("lock") = Some((c.fs_type, c.label, c.quick));
            let rx = done_rx.borrow_mut().take().expect("rx");
            Box::pin(async move {
                gio::spawn_blocking(move || rx.recv().expect("res"))
                    .await
                    .expect("join")
            }) as _
        });
        open_format_with(
            app,
            sample_target(true, Some("volume:usb"), true),
            facts,
            run,
            tx,
        );
    });
    idle(&mut host);
    let (pri, quick) = {
        let s = format_state(&host);
        (format!("{}-primary", s.dialog_key()), s.quick_key())
    };
    wait_current_fs(&mut host, FilesystemType::Exfat);
    let set_lbl = |h: &mut Offscreen, val: &str| {
        let v = val.to_owned();
        h.runtime().update(move |app, _| {
            if let Some(ActiveDialog::Format(s)) = &mut app.drive_dialogs.dialog {
                s.label = TextEdit::new(v);
            }
        });
        idle(h);
    };
    choose_fs(&mut host, FilesystemType::Ntfs);
    set_lbl(&mut host, "SIXTEEN_CHAR_LBL");
    assert!(!is_disabled(&host.tree(), &pri));
    // Choosing FAT32 trims the label to its 11 characters, as GTK's limit did.
    choose_fs(&mut host, FilesystemType::Fat32);
    assert_eq!(format_label(&host), "SIXTEEN_CHA");
    assert!(!is_disabled(&host.tree(), &pri));
    set_lbl(&mut host, "BACKUP");
    click_key(&mut host, &quick);
    click_key(&mut host, &pri);
    assert!(started.lock().expect("lock").is_none());
    click_key_once(&mut host, &pri);
    assert!(!is_open(host.app()) && formatting_active(host.app()));
    assert_eq!(
        *started.lock().expect("lock"),
        Some((FilesystemType::Fat32, "BACKUP".into(), false))
    );
    assert_eq!(
        close_guard::refusal(host.app(), true),
        Some(Refusal::Formatting)
    );
    done_tx.send(Ok(())).expect("finish");
    assert!(host.run_until(PATIENCE, |h| !formatting_active(h.app())
        && has_text(&h.tree(), "Format complete")));
    assert_eq!(close_guard::refusal(host.app(), true), None);
}

#[test]
fn format_failure_cancellation_and_sibling_restart_guard() {
    in_own_process(
        &format!("{MODULE}::format_failure_cancellation_and_sibling_restart_guard"),
        &[],
        run_sibling_guard,
    );
}

fn run_sibling_guard() {
    let ui = UiThread::claim().expect("UI");
    let mut first = Offscreen::new(ui, startup::load_settings());
    let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
    idle(&mut first);
    idle(&mut second);

    let start_fmt = |host: &mut Offscreen| {
        let (tx_res, rx_res) = std::sync::mpsc::channel::<Result<(), DriveOpError>>();
        host.runtime().update(move |app, tx| {
            let fut = Box::pin(async move {
                gio::spawn_blocking(move || rx_res.recv().expect("res"))
                    .await
                    .expect("join")
            });
            format_progress::start(app, "USB (/dev/sdb1)".into(), fut, tx);
        });
        host.turn();
        tx_res
    };

    let tx1 = start_fmt(&mut second);
    assert_eq!(
        close_guard::application_refusal(first.app()),
        Some(Refusal::Formatting)
    );
    tx1.send(Err(DriveOpError::Cancelled)).expect("cancel");
    assert!(second.run_until(PATIENCE, |h| !formatting_active(h.app())));
    assert!(
        error_dialog::shown_details(second.app()).is_none()
            && close_guard::application_refusal(first.app()).is_none()
    );

    let tx2 = start_fmt(&mut second);
    tx2.send(Err(DriveOpError::CommandFailed(
        "Device /dev/sdb1 is busy".into(),
    )))
    .expect("fail");
    assert!(second.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()));
    let (_, _, title, _, msg) = error_dialog::shown_details(second.app()).expect("err");
    assert_eq!(
        (title, msg),
        (
            "Unable to update USB (/dev/sdb1)",
            "Device /dev/sdb1 is busy"
        )
    );
}
