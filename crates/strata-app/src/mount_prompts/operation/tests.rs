// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    io::ErrorKind,
    process::{Child, Command},
    rc::Rc,
    time::{Duration, Instant},
};

use gio::prelude::*;
use rune::{Key, Mods};
use serde_json::Value;

use super::{
    BoundOperation, MountCredentials, OperationOptions,
    processes::{extract_pids, inspect_process_in},
};
use crate::{
    App,
    host::offscreen::Offscreen,
    mount_prompts::view::end_process,
    shell,
    slots::Inbox,
    test_support::{
        PATIENCE, hosted,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "mount_prompts::operation::tests";

fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|node| node["key"] == key).into_iter().next()
}

fn click_key(host: &mut Offscreen, key: &str) {
    let elements = host.runtime().elements();
    let target = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key} not mounted"));
    let [x, y, w, h] = target.visible;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

#[test]
fn in_operation_ask_password_retry_preserves_previously_attempted_credentials() {
    hosted(
        MODULE,
        "in_operation_ask_password_retry_preserves_previously_attempted_credentials",
        |mut host| {
            let bound = BoundOperation::new(
                shell::window_later(host.app()).downgrade(),
                OperationOptions {
                    supplied: Some(MountCredentials {
                        anonymous: false,
                        username: "alice".into(),
                        domain: "CORP".into(),
                        password: "wrong".into(),
                        save: gio::PasswordSave::Never,
                    }),
                    ..OperationOptions::default()
                },
            );
            let flags = gio::AskPasswordFlags::NEED_USERNAME
                | gio::AskPasswordFlags::NEED_DOMAIN
                | gio::AskPasswordFlags::NEED_PASSWORD;
            for _ in 0..2 {
                bound
                    .operation()
                    .emit_by_name::<()>("ask-password", &[&"Password required", &"", &"", &flags]);
            }
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-password-dialog").is_some()
            }));
            let form = host
                .app()
                .mount_prompts
                .prompt
                .password_form()
                .expect("retry form");
            assert_eq!(form.user.text, "alice");
            assert_eq!(form.domain.text, "CORP");
            idle(&mut host);
            assert!(
                host.tree()
                    .to_string()
                    .contains("Those credentials weren’t accepted")
            );
            drop(bound);
        },
    );
}

fn decline_localized_host_key(host: &mut Offscreen, accept: &str, cancel: &str) {
    let bound = BoundOperation::new(
        shell::window_later(host.app()).downgrade(),
        OperationOptions {
            host_key: true,
            ..OperationOptions::default()
        },
    );
    let replied: Rc<Cell<Option<(gio::MountOperationResult, i32)>>> = Rc::default();
    let sink = Rc::clone(&replied);
    bound.operation().connect_reply(move |op, result| {
        sink.set(Some((result, op.choice())));
    });
    let choices = glib::StrV::from([accept, cancel]);
    bound.operation().emit_by_name::<()>(
        "ask-question",
        &[&"Trust fingerprint SHA256:abc?", &choices],
    );
    assert!(host.run_until(PATIENCE, |h| {
        keyed(&h.tree(), "mount-question-dialog").is_some()
    }));
    idle(host);
    let tree = host.tree();
    let secondary = keyed(&tree, "mount-question-secondary").expect("secondary cancel");
    assert_eq!(text(secondary, "name"), cancel);
    let primary = keyed(&tree, "mount-question-primary").expect("primary accept");
    assert_eq!(text(primary, "name"), accept);

    click_key(host, "mount-question-secondary");
    assert!(host.run_until(PATIENCE, |_| replied.get().is_some()));
    assert_eq!(replied.get(), Some((gio::MountOperationResult::Handled, 1)));
    let outcome = bound.finish(Err(glib::Error::new(
        gio::IOErrorEnum::Failed,
        "Login cancelled",
    )));
    assert!(
        outcome
            .result
            .expect_err("declined")
            .matches(gio::IOErrorEnum::Cancelled)
    );
    assert!(host.run_until(PATIENCE, |h| {
        keyed(&h.tree(), "mount-question-dialog").is_none()
    }));
}

#[test]
fn non_english_host_key_question_places_cancel_secondary_and_converts_decline_to_cancelled() {
    hosted(
        MODULE,
        "non_english_host_key_question_places_cancel_secondary_and_converts_decline_to_cancelled",
        |mut host| {
            for (accept, cancel) in [
                ("Trotzdem anmelden", "Abbrechen"),
                ("Se connecter quand même", "Annuler"),
                ("そのままログイン", "キャンセル"),
            ] {
                decline_localized_host_key(&mut host, accept, cancel);
            }
        },
    );
}

#[expect(
    unsafe_code,
    reason = "constructing a G_TYPE_ARRAY GValue of GPid for emitting GIO's show-processes signal in tests"
)]
fn pid_array_value(pids: &[glib::ffi::GPid]) -> glib::Value {
    use glib::translate::{FromGlib, ToGlibPtrMut};

    // SAFETY: `g_array_new` allocates a refcounted `GArray` sized for `GPid`.
    let array = unsafe {
        glib::ffi::g_array_new(
            glib::ffi::GFALSE,
            glib::ffi::GFALSE,
            std::mem::size_of::<glib::ffi::GPid>() as libc::c_uint,
        )
    };
    if !pids.is_empty() {
        // SAFETY: `array` holds `GPid` elements and `pids` points to `pids.len()` `GPid`s.
        unsafe {
            glib::ffi::g_array_append_vals(array, pids.as_ptr().cast(), pids.len() as libc::c_uint);
        }
    }
    // SAFETY: `g_array_get_type` returns the static `GType` for `GArray`.
    let raw_type = unsafe { glib::ffi::g_array_get_type() };
    // SAFETY: `raw_type` is the valid `GType` returned by `g_array_get_type`.
    let gtype = unsafe { glib::Type::from_glib(raw_type) };
    let mut value = glib::Value::from_type(gtype);
    // SAFETY: `value` is initialized for `G_TYPE_ARRAY`; `g_value_take_boxed` takes ownership
    // of `array`'s sole reference.
    unsafe {
        glib::gobject_ffi::g_value_take_boxed(value.to_glib_none_mut().0, array.cast());
    }
    value
}

struct ChildGuard(Child);

impl ChildGuard {
    fn spawn_sleeper() -> Self {
        let child = Command::new("sleep")
            .arg("60")
            .spawn()
            .expect("spawn sleep 60");
        // `vfork` resumes the parent inside `begin_new_exec` before `load_elf_binary` populates
        // `mm->arg_start`, so wait briefly for `/proc/<pid>/cmdline` to become readable.
        let cmdline_path = format!("/proc/{}/cmdline", child.id());
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if fs::read(&cmdline_path).is_ok_and(|bytes| !bytes.is_empty()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Self(child)
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    fn wait_until_exited(&mut self, timeout: Duration) -> Option<std::process::ExitStatus> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(status) = self.0.try_wait().expect("try_wait child") {
                return Some(status);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.0.try_wait().expect("try_wait child")
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn inspect_process_handles_comm_cmdline_missing_vanished_and_non_utf8() {
    let proc_root = tempfile::tempdir().expect("temp proc root");

    let p1 = proc_root.path().join("1001");
    fs::create_dir(&p1).expect("dir 1001");
    fs::write(p1.join("comm"), b"vim\n").expect("comm");
    fs::write(p1.join("cmdline"), b"vim\0notes.md\0").expect("cmdline");
    let info1 = inspect_process_in(proc_root.path(), 1001, "Unknown process");
    assert_eq!(info1.name, "vim");
    assert_eq!(info1.command.as_deref(), Some("vim notes.md"));

    let p2 = proc_root.path().join("1002");
    fs::create_dir(&p2).expect("dir 1002");
    fs::write(p2.join("comm"), b"kworker\n").expect("comm");
    fs::write(p2.join("cmdline"), b"").expect("empty cmdline");
    let info2 = inspect_process_in(proc_root.path(), 1002, "Unknown process");
    assert_eq!(info2.name, "kworker");
    assert_eq!(info2.command, None);

    let p3 = proc_root.path().join("1003");
    fs::create_dir(&p3).expect("dir 1003");
    fs::write(p3.join("cmdline"), b"/usr/bin/sleep\x0060\0").expect("cmdline");
    let info3 = inspect_process_in(proc_root.path(), 1003, "Unknown process");
    assert_eq!(info3.name, "sleep");
    assert_eq!(info3.command.as_deref(), Some("/usr/bin/sleep 60"));

    let p4 = proc_root.path().join("1004");
    fs::create_dir(&p4).expect("dir 1004");
    fs::write(p4.join("comm"), b"app\xff\n").expect("non-utf8 comm");
    fs::write(p4.join("cmdline"), b"/bin/app\0file\xfe.txt\0").expect("non-utf8 cmdline");
    let info4 = inspect_process_in(proc_root.path(), 1004, "Unknown process");
    assert!(info4.name.starts_with("app"));
    assert!(
        info4
            .command
            .as_deref()
            .is_some_and(|c| c.contains("/bin/app"))
    );

    let vanished = inspect_process_in(proc_root.path(), 999_999, "Unknown process");
    assert_eq!(vanished.name, "Unknown process");
    assert_eq!(vanished.command, None);
}

#[test]
fn extract_pids_filters_non_positive_and_deduplicates() {
    let value = pid_array_value(&[-1, 0, 42, 42, 7, -100]);
    assert_eq!(extract_pids(&value), vec![42, 7]);
}

#[test]
fn end_process_rejects_unsafe_pids_ignores_esrch_and_terminates_child() {
    assert_eq!(
        end_process(0).expect_err("pid 0 rejected").kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        end_process(u32::MAX)
            .expect_err("overflow pid rejected")
            .kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(
        end_process(std::process::id())
            .expect_err("own pid rejected")
            .kind(),
        ErrorKind::InvalidInput
    );

    let mut child = ChildGuard::spawn_sleeper();
    let pid = child.pid();
    end_process(pid).expect("SIGTERM succeeds");
    let status = child
        .wait_until_exited(Duration::from_secs(2))
        .expect("child exits after SIGTERM");
    assert!(!status.success(), "child terminated by signal: {status}");
    // Reaped PID now yields ESRCH, which must be ignored cleanly.
    end_process(pid).expect("ESRCH is ignored");
}

#[test]
fn show_processes_opens_updates_in_place_terminates_child_and_replies_or_aborts() {
    hosted(
        MODULE,
        "show_processes_opens_updates_in_place_terminates_child_and_replies_or_aborts",
        |mut host| {
            let mut child = ChildGuard::spawn_sleeper();
            let child_pid = child.pid();
            let child_gpid = i32::try_from(child_pid).expect("child pid fits i32");

            let bound = BoundOperation::new(
                shell::window_later(host.app()).downgrade(),
                OperationOptions::default(),
            );
            let replied: Rc<Cell<Option<(gio::MountOperationResult, i32)>>> = Rc::default();
            let sink = Rc::clone(&replied);
            bound.operation().connect_reply(move |op, result| {
                sink.set(Some((result, op.choice())));
            });

            let choices = glib::StrV::from(["Unmount Anyway", "Cancel"]);
            let pids = pid_array_value(&[0, -5, child_gpid, child_gpid]);
            bound.operation().emit_by_name::<()>(
                "show-processes",
                &[
                    &"Volume Busy Stick is busy\nClose programs using it.",
                    &pids,
                    &choices,
                ],
            );

            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-processes-dialog").is_some()
            }));
            idle(&mut host);

            let tree = host.tree();
            let dialog = keyed(&tree, "mount-processes-dialog").expect("processes dialog");
            assert_eq!(text(dialog, "name"), "Volume Busy Stick is busy");
            let row_key = format!("mount-processes-process-{child_pid}");
            let row = keyed(&tree, &row_key).expect("child process row");
            assert_eq!(text(row, "name"), "sleep");
            let description = text(row, "description");
            assert!(
                description.contains(&child_pid.to_string()),
                "{description}"
            );
            assert!(description.contains("sleep 60"), "{description}");
            assert_eq!(
                text(
                    keyed(&tree, "mount-processes-primary").expect("primary"),
                    "name"
                ),
                "Unmount Anyway"
            );
            assert_eq!(
                text(
                    keyed(&tree, "mount-processes-secondary").expect("secondary"),
                    "name"
                ),
                "Cancel"
            );

            // Clicking End process sends SIGTERM to the real child without replying to GIO.
            click_key(&mut host, &format!("mount-processes-end-{child_pid}"));
            let status = child
                .wait_until_exited(Duration::from_secs(2))
                .expect("child should exit after clicking End process");
            assert!(!status.success());
            assert_eq!(replied.get(), None, "ending a process must not reply early");

            // Repeated show-processes updates the dialog in place without stacking or aborting.
            let vanished_pid = 999_999_999;
            let refreshed = pid_array_value(&[vanished_pid]);
            bound.operation().emit_by_name::<()>(
                "show-processes",
                &[
                    &"Volume Busy Stick is busy\nOne program remains.",
                    &refreshed,
                    &choices,
                ],
            );
            let vanished_key = format!("mount-processes-process-{vanished_pid}");
            assert!(host.run_until(PATIENCE, |h| {
                let tree = h.tree();
                keyed(&tree, &vanished_key).is_some() && keyed(&tree, &row_key).is_none()
            }));
            idle(&mut host);
            let tree = host.tree();
            assert_eq!(
                all(&tree, &|node| node["key"] == "mount-processes-dialog").len(),
                1,
                "must update in place without stacking duplicate dialogs"
            );
            assert_eq!(
                text(keyed(&tree, &vanished_key).expect("vanished row"), "name"),
                "Unknown process"
            );
            assert_eq!(replied.get(), None, "refresh must not reply early");

            // Clicking Unmount Anyway replies Handled with choice index 0.
            click_key(&mut host, "mount-processes-primary");
            assert!(host.run_until(PATIENCE, |_| replied.get().is_some()));
            assert_eq!(replied.get(), Some((gio::MountOperationResult::Handled, 0)));
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-processes-dialog").is_none()
            }));

            // Clicking Cancel replies Handled with choice index 1.
            replied.set(None);
            bound
                .operation()
                .emit_by_name::<()>("show-processes", &[&"Volume is busy", &refreshed, &choices]);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-processes-dialog").is_some()
            }));
            idle(&mut host);
            click_key(&mut host, "mount-processes-secondary");
            assert!(host.run_until(PATIENCE, |_| replied.get().is_some()));
            assert_eq!(replied.get(), Some((gio::MountOperationResult::Handled, 1)));
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-processes-dialog").is_none()
            }));

            // Pressing Escape replies Aborted.
            replied.set(None);
            bound
                .operation()
                .emit_by_name::<()>("show-processes", &[&"Volume is busy", &refreshed, &choices]);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-processes-dialog").is_some()
            }));
            idle(&mut host);
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |_| replied.get().is_some()));
            assert_eq!(replied.get(), Some((gio::MountOperationResult::Aborted, 1)));
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-processes-dialog").is_none()
            }));

            // Emitting aborted dismisses the dialog without sending a reply.
            replied.set(None);
            bound
                .operation()
                .emit_by_name::<()>("show-processes", &[&"Volume is busy", &refreshed, &choices]);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-processes-dialog").is_some()
            }));
            bound.operation().emit_by_name::<()>("aborted", &[]);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-processes-dialog").is_none()
            }));
            assert_eq!(
                replied.get(),
                None,
                "aborted must withdraw without replying"
            );

            // Emitting aborted immediately (before async /proc inspection completes) cancels
            // the in-flight read so the dialog never opens and no reply is sent.
            replied.set(None);
            bound
                .operation()
                .emit_by_name::<()>("show-processes", &[&"Volume is busy", &refreshed, &choices]);
            bound.operation().emit_by_name::<()>("aborted", &[]);
            idle(&mut host);
            assert!(
                keyed(&host.tree(), "mount-processes-dialog").is_none(),
                "stale /proc read after immediate abort must not open dialog"
            );
            assert_eq!(
                replied.get(),
                None,
                "immediate abort must withdraw without replying"
            );
            drop(bound);
        },
    );
}

#[test]
fn show_processes_aborts_cleanly_when_window_closes() {
    let choices = glib::StrV::from(["Unmount Anyway", "Cancel"]);
    let empty_pids = pid_array_value(&[]);

    // Case 1: Window closed before show-processes fires -> immediate Aborted reply.
    let inbox = Inbox::<App>::new();
    let weak = inbox.later().downgrade();
    drop(inbox);

    let bound = BoundOperation::new(weak, OperationOptions::default());
    let replied: Rc<Cell<Option<gio::MountOperationResult>>> = Rc::default();
    let sink = Rc::clone(&replied);
    bound.operation().connect_reply(move |_, result| {
        sink.set(Some(result));
    });
    bound.operation().emit_by_name::<()>(
        "show-processes",
        &[&"Volume is busy", &empty_pids, &choices],
    );
    assert_eq!(replied.get(), Some(gio::MountOperationResult::Aborted));
    drop(bound);

    // Case 2: Window closes while the prompt is queued in Inbox -> Aborted reply on drop.
    let inbox = Inbox::<App>::new();
    let weak = inbox.later().downgrade();

    let bound = BoundOperation::new(weak, OperationOptions::default());
    let replied2: Rc<Cell<Option<gio::MountOperationResult>>> = Rc::default();
    let sink2 = Rc::clone(&replied2);
    bound.operation().connect_reply(move |_, result| {
        sink2.set(Some(result));
    });
    bound.operation().emit_by_name::<()>(
        "show-processes",
        &[&"Volume is busy", &empty_pids, &choices],
    );
    assert_eq!(replied2.get(), None);
    drop(inbox);
    assert_eq!(replied2.get(), Some(gio::MountOperationResult::Aborted));
    drop(bound);
}
