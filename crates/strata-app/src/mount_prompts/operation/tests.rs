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
use strata_core::model::Location;

use super::{
    BoundOperation, MountCredentials, OperationOptions,
    processes::{extract_pids, inspect_process_in},
    question_kind_for,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    mount_prompts::{
        tests::{click_key, keyed, wait_key},
        view::end_process,
    },
    shell,
    slots::Inbox,
    test_support::{
        PATIENCE, hosted,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "mount_prompts::operation::tests";

#[expect(
    unsafe_code,
    reason = "constructing a G_TYPE_ARRAY GValue of GPid for GIO show-processes tests"
)]
fn pid_array_value(pids: &[glib::ffi::GPid]) -> glib::Value {
    use glib::translate::{FromGlib, ToGlibPtrMut};
    let sz = std::mem::size_of::<glib::ffi::GPid>() as libc::c_uint;
    // SAFETY: allocates a new refcounted GArray of GPid elements.
    let array = unsafe { glib::ffi::g_array_new(glib::ffi::GFALSE, glib::ffi::GFALSE, sz) };
    if !pids.is_empty() {
        // SAFETY: `array` is valid and `pids` points to `pids.len()` GPid values.
        unsafe {
            glib::ffi::g_array_append_vals(array, pids.as_ptr().cast(), pids.len() as libc::c_uint);
        }
    }
    // SAFETY: queries the static GType for GArray.
    let raw_ty = unsafe { glib::ffi::g_array_get_type() };
    // SAFETY: `raw_ty` is the valid GType returned by `g_array_get_type`.
    let mut value = glib::Value::from_type(unsafe { glib::Type::from_glib(raw_ty) });
    // SAFETY: `value` holds G_TYPE_ARRAY and takes ownership of `array`.
    unsafe {
        glib::gobject_ffi::g_value_take_boxed(value.to_glib_none_mut().0, array.cast());
    }
    value
}

struct ChildGuard(Child);
impl ChildGuard {
    fn spawn_sleeper() -> Self {
        let child = Command::new("sleep").arg("60").spawn().expect("sleep");
        let cmdline = format!("/proc/{}/cmdline", child.id());
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end && !fs::read(&cmdline).is_ok_and(|b| !b.is_empty()) {
            std::thread::sleep(Duration::from_millis(2));
        }
        Self(child)
    }
    fn wait_exit(&mut self) -> std::process::ExitStatus {
        let end = Instant::now() + Duration::from_secs(2);
        while Instant::now() < end {
            if let Some(s) = self.0.try_wait().expect("try_wait") {
                return s;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.0.try_wait().expect("try_wait").expect("exited")
    }
}
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn process_inspection_pid_filtering_termination_and_window_close_abort() {
    let root = tempfile::tempdir().expect("proc");
    for (pid, comm, cmd, want_name, want_cmd) in [
        (
            1001u32,
            Some(&b"vim\n"[..]),
            Some(&b"vim\0notes.md\0"[..]),
            "vim",
            Some("vim notes.md"),
        ),
        (
            1003,
            None,
            Some(&b"/usr/bin/sleep\x0060\0"[..]),
            "sleep",
            Some("/usr/bin/sleep 60"),
        ),
    ] {
        let d = root.path().join(pid.to_string());
        fs::create_dir(&d).expect("dir");
        if let Some(c) = comm {
            fs::write(d.join("comm"), c).expect("comm");
        }
        if let Some(c) = cmd {
            fs::write(d.join("cmdline"), c).expect("cmd");
        }
        let info = inspect_process_in(root.path(), pid, "Unknown process");
        assert_eq!(
            (info.name.as_str(), info.command.as_deref()),
            (want_name, want_cmd)
        );
    }
    let v = inspect_process_in(root.path(), 999_999, "Unknown process");
    assert_eq!((v.name.as_str(), v.command), ("Unknown process", None));
    assert_eq!(
        extract_pids(&pid_array_value(&[-1, 0, 42, 42, 7, -100])),
        vec![42, 7]
    );
    for bad in [0, u32::MAX, std::process::id()] {
        assert_eq!(
            end_process(bad).expect_err("rejected").kind(),
            ErrorKind::InvalidInput
        );
    }
    let mut child = ChildGuard::spawn_sleeper();
    let pid = child.0.id();
    end_process(pid).expect("SIGTERM");
    assert!(!child.wait_exit().success());
    end_process(pid).expect("ESRCH ignored");

    let choices = glib::StrV::from(["Unmount Anyway", "Cancel"]);
    let empty_pids = pid_array_value(&[]);
    let inbox = Inbox::<App>::new();
    let weak = inbox.later().downgrade();
    let bound = BoundOperation::new(weak, OperationOptions::default());
    let rep: Rc<Cell<Option<gio::MountOperationResult>>> = Rc::default();
    let s = Rc::clone(&rep);
    bound.operation().connect_reply(move |_, r| s.set(Some(r)));
    bound
        .operation()
        .emit_by_name::<()>("show-processes", &[&"Busy", &empty_pids, &choices]);
    assert_eq!(rep.get(), None);
    drop(inbox);
    assert_eq!(rep.get(), Some(gio::MountOperationResult::Aborted));
}

#[test]
fn retry_credentials_host_key_and_show_processes_lifecycle() {
    hosted(
        MODULE,
        "retry_credentials_host_key_and_show_processes_lifecycle",
        run_op_lifecycle,
    );
}

fn run_op_lifecycle(mut host: Offscreen) {
    use gio::AskPasswordFlags as F;
    // 1. In-operation ask-password retry preserves previously attempted credentials.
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
    let flags = F::NEED_USERNAME | F::NEED_DOMAIN | F::NEED_PASSWORD;
    for _ in 0..2 {
        bound
            .operation()
            .emit_by_name::<()>("ask-password", &[&"Password required", &"", &"", &flags]);
    }
    wait_key(&mut host, "mount-password-dialog", true);
    let form = host
        .app()
        .mount_prompts
        .prompt
        .password_form()
        .expect("retry");
    assert_eq!(
        (form.user.text.as_str(), form.domain.text.as_str()),
        ("alice", "CORP")
    );
    idle(&mut host);
    assert!(
        host.tree()
            .to_string()
            .contains("Those credentials weren’t accepted")
    );
    drop(bound);
    wait_key(&mut host, "mount-password-dialog", false);

    // 2. Host-key and certificate questions scrub URI secrets, handle localized cancel, treat an
    // unmarked second choice as rejecting, and convert decline to Cancelled. Escape (no button)
    // aborts with the rejecting choice, because GVfs's certificate check reads only the choice.
    for (uri, msg, accept, cancel, btn, want_choice, ok) in [
        (
            "sftp://host/home",
            "Identity of sftp://alice:secret@host unknown.",
            "Trotzdem anmelden",
            "Abbrechen",
            Some("mount-question-secondary"),
            1,
            false,
        ),
        (
            "sftp://host/home",
            "Trust fingerprint SHA256:abc?",
            "Log In Anyway",
            "Cancel",
            Some("mount-question-primary"),
            0,
            true,
        ),
        (
            "davs://host/share",
            "The site’s identity can’t be verified:\n  davs://alice:secret@host",
            "Ja",
            "Nein",
            Some("mount-question-secondary"),
            1,
            false,
        ),
        (
            "ftps://host/pub",
            "The site’s identity can’t be verified:\n  Identity: host",
            "Yes",
            "No",
            Some("mount-question-primary"),
            0,
            true,
        ),
        (
            "davs://host/share",
            "Identity Verification Failed",
            "Yes",
            "No",
            None,
            1,
            false,
        ),
    ] {
        let bound = BoundOperation::new(
            shell::window_later(host.app()).downgrade(),
            OperationOptions {
                questions: question_kind_for(&Location::uri(uri)),
                ..OperationOptions::default()
            },
        );
        let rep: Rc<Cell<Option<(gio::MountOperationResult, i32)>>> = Rc::default();
        let s = Rc::clone(&rep);
        bound
            .operation()
            .connect_reply(move |op, r| s.set(Some((r, op.choice()))));
        let choices = glib::StrV::from([accept, cancel]);
        bound
            .operation()
            .emit_by_name::<()>("ask-question", &[&msg, &choices]);
        wait_key(&mut host, "mount-question-dialog", true);
        idle(&mut host);
        let tree = host.tree();
        assert_eq!(
            text(
                keyed(&tree, "mount-question-secondary").expect("sec"),
                "name"
            ),
            cancel
        );
        assert!(!tree.to_string().contains("secret"));
        assert_eq!(bound.operation().choice(), 1, "unanswered must reject");
        let reply = if let Some(btn) = btn {
            click_key(&mut host, btn);
            gio::MountOperationResult::Handled
        } else {
            press(&mut host, Key::Escape, Mods::default());
            gio::MountOperationResult::Aborted
        };
        assert!(
            host.run_until(PATIENCE, |_| rep.get().is_some())
                && rep.get() == Some((reply, want_choice))
        );
        let backend = if ok {
            Ok(())
        } else {
            Err(glib::Error::new(
                gio::IOErrorEnum::Failed,
                "Login cancelled",
            ))
        };
        let res = bound.finish(backend).result;
        assert!(if ok {
            res.is_ok()
        } else {
            res.expect_err("declined")
                .matches(gio::IOErrorEnum::Cancelled)
        });
        wait_key(&mut host, "mount-question-dialog", false);
    }

    // 3. show-processes opens, terminates real child, updates in-place, replies/aborts.
    let mut child = ChildGuard::spawn_sleeper();
    let pid = child.0.id();
    let bound = BoundOperation::new(
        shell::window_later(host.app()).downgrade(),
        OperationOptions::default(),
    );
    let rep: Rc<Cell<Option<(gio::MountOperationResult, i32)>>> = Rc::default();
    let s = Rc::clone(&rep);
    bound
        .operation()
        .connect_reply(move |op, r| s.set(Some((r, op.choice()))));

    let choices = glib::StrV::from(["Unmount Anyway", "Cancel"]);
    let pids = pid_array_value(&[0, -5, pid as i32, pid as i32]);
    bound
        .operation()
        .emit_by_name::<()>("show-processes", &[&"Busy", &pids, &choices]);
    wait_key(&mut host, "mount-processes-dialog", true);
    idle(&mut host);
    let row_key = format!("mount-processes-process-{pid}");
    assert_eq!(
        text(keyed(&host.tree(), &row_key).expect("row"), "name"),
        "sleep"
    );

    click_key(&mut host, &format!("mount-processes-end-{pid}"));
    assert!(!child.wait_exit().success() && rep.get().is_none());

    let vanished = pid_array_value(&[999_999_999]);
    let vkey = "mount-processes-process-999999999";
    bound
        .operation()
        .emit_by_name::<()>("show-processes", &[&"Busy", &vanished, &choices]);
    assert!(host.run_until(PATIENCE, |h| {
        let t = h.tree();
        keyed(&t, vkey).is_some() && keyed(&t, &row_key).is_none()
    }));
    idle(&mut host);
    assert_eq!(
        all(&host.tree(), &|n| n["key"] == "mount-processes-dialog").len(),
        1
    );

    click_key(&mut host, "mount-processes-primary");
    assert!(
        host.run_until(PATIENCE, |_| rep.get().is_some())
            && rep.get() == Some((gio::MountOperationResult::Handled, 0))
    );
    wait_key(&mut host, "mount-processes-dialog", false);

    rep.set(None);
    bound
        .operation()
        .emit_by_name::<()>("show-processes", &[&"Busy", &vanished, &choices]);
    wait_key(&mut host, "mount-processes-dialog", true);
    idle(&mut host);
    press(&mut host, Key::Escape, Mods::default());
    assert!(
        host.run_until(PATIENCE, |_| rep.get().is_some())
            && rep.get().map(|(r, _)| r) == Some(gio::MountOperationResult::Aborted)
    );
    wait_key(&mut host, "mount-processes-dialog", false);
}
