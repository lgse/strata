// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gio::prelude::*;
use rune::{Key, Mods};
use serde_json::Value;
use strata_components::mount_prompts::{
    BlockingProcess, Choice, MountRequest, MountResponse, PasswordRequest, ProcessesRequest,
    QuestionKind, QuestionRequest, Remember, Secret,
};
use strata_kit::icons::IconName;

use super::{
    PromptTicket, ReleaseOverlaySpec, next_id, open_prompt,
    operation::{
        BoundOperation, MountCredentials, OperationOptions, RetryDefaults,
        authentication_retry_message, credentials_from_location_input,
    },
    show_forget_password, show_release_overlay, show_release_safe_to_remove,
    update_processes_prompt, withdraw_prompt,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    slots::Inbox,
    test_support::{
        PATIENCE, hosted,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "mount_prompts::tests";

pub(crate) fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|node| node["key"] == key).into_iter().next()
}

pub(crate) fn wait_key(host: &mut Offscreen, key: &str, open: bool) {
    assert!(
        host.run_until(PATIENCE, |h| keyed(&h.tree(), key).is_some() == open),
        "expected {key} open={open}"
    );
}

pub(crate) fn click_key(host: &mut Offscreen, key: &str) {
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
    idle(host);
}

#[test]
fn retry_messages_credential_parsing_and_redaction() {
    use gio::AskPasswordFlags as F;
    let luks = authentication_retry_message(
        F::NEED_PASSWORD | F::SAVING_SUPPORTED,
        "unlock",
        Secret::Passphrase,
    );
    assert!(luks.contains("passphrase") && !luks.contains("username"));
    let smb = authentication_retry_message(
        F::NEED_USERNAME | F::NEED_DOMAIN | F::NEED_PASSWORD,
        "share",
        Secret::Password,
    );
    assert!(smb.contains("username") && smb.contains("domain") && smb.contains("password"));

    let creds = MountCredentials {
        anonymous: false,
        username: "alice".into(),
        domain: "CORP".into(),
        password: "super-secret".into(),
        save: gio::PasswordSave::Never,
    };
    let dbg = format!("{creds:?}");
    assert!(!dbg.contains("super-secret") && dbg.contains("<redacted>"));

    for (input, uri, want) in [
        (
            "smb://alice:secret@host/share",
            "smb://alice@host/share",
            Some(("", "alice", "secret")),
        ),
        ("sftp://alice@host/home", "sftp://alice@host/home", None),
        (
            "smb://DOMAIN;alice:secret@corp.local/share",
            "smb://DOMAIN;alice@corp.local/share",
            Some(("DOMAIN", "alice", "secret")),
        ),
    ] {
        let (sanitized, c) = credentials_from_location_input(input).expect("valid");
        assert_eq!(sanitized, uri);
        assert_eq!(
            c.as_ref()
                .map(|c| (c.domain.as_str(), c.username.as_str(), c.password.as_str())),
            want
        );
    }
}

#[test]
fn password_question_reveal_retry_and_lifecycle() {
    hosted(
        MODULE,
        "password_question_reveal_retry_and_lifecycle",
        run_prompts_lifecycle,
    );
}

fn run_prompts_lifecycle(mut host: Offscreen) {
    use gio::AskPasswordFlags as F;
    // 1. LUKS passphrase submission, hooks, storage choice, and finish outcome.
    let (opened, submitted) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let (o_cb, s_cb) = (Rc::clone(&opened), Rc::clone(&submitted));
    let bound = BoundOperation::new(
        shell::window_later(host.app()).downgrade(),
        OperationOptions {
            encrypted: true,
            on_prompt_open: Some(Rc::new(move || o_cb.set(true))),
            on_submitted: Some(Rc::new(move || s_cb.set(true))),
            ..OperationOptions::default()
        },
    );
    type Reply = (gio::MountOperationResult, Option<String>, gio::PasswordSave);
    let rep: Rc<RefCell<Option<Reply>>> = Rc::default();
    let sink = Rc::clone(&rep);
    bound.operation().connect_reply(move |op, res| {
        sink.replace(Some((
            res,
            op.password().map(String::from),
            op.password_save(),
        )));
    });
    let flags = F::NEED_PASSWORD | F::SAVING_SUPPORTED;
    bound
        .operation()
        .emit_by_name::<()>("ask-password", &[&"Enter passphrase", &"", &"", &flags]);
    wait_key(&mut host, "mount-password-dialog", true);
    assert!(
        opened.get()
            && text(
                keyed(&host.tree(), "mount-password-dialog").expect("dlg"),
                "name"
            ) == "Passphrase required"
    );
    host.runtime().update(|app, _| {
        app.mount_prompts
            .prompt
            .password_form_mut()
            .expect("form")
            .remember = Remember::ForSession;
    });
    host.turn();
    press(&mut host, Key::Text("top-secret".into()), Mods::default());
    press(&mut host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |_| rep.borrow().is_some()) && submitted.get());
    assert_eq!(
        rep.borrow().as_ref(),
        Some(&(
            gio::MountOperationResult::Handled,
            Some("top-secret".into()),
            gio::PasswordSave::ForSession
        ))
    );
    let out = bound.finish(Ok(()));
    assert_eq!(
        out.attempted,
        Some(RetryDefaults {
            username: String::new(),
            domain: String::new()
        })
    );

    // 2. Reveal toggle, Escape abort, and dropping BoundOperation withdraws silently.
    let ans = Rc::new(RefCell::new(None));
    let s = Rc::clone(&ans);
    let ticket = PromptTicket::new(next_id(), Rc::new(Cell::new(false)), move |r| {
        s.replace(Some(r));
    });
    let req = MountRequest::Password(PasswordRequest {
        message: "Enter".into(),
        needs_password: true,
        secret: Secret::Passphrase,
        ..PasswordRequest::default()
    });
    host.runtime()
        .update(|app, _| open_prompt(app, req, ticket));
    wait_key(&mut host, "mount-password-reveal", true);
    idle(&mut host);
    assert_eq!(
        text(
            keyed(&host.tree(), "mount-password-reveal").expect("r"),
            "name"
        ),
        "Show passphrase"
    );
    click_key(&mut host, "mount-password-reveal");
    assert_eq!(
        text(
            keyed(&host.tree(), "mount-password-reveal").expect("r"),
            "name"
        ),
        "Hide passphrase"
    );
    press(&mut host, Key::Escape, Mods::default());
    wait_key(&mut host, "mount-password-dialog", false);
    assert_eq!(ans.borrow().as_ref(), Some(&MountResponse::Abort));

    let bound = BoundOperation::new(
        shell::window_later(host.app()).downgrade(),
        OperationOptions::default(),
    );
    let rep: Rc<Cell<Option<gio::MountOperationResult>>> = Rc::default();
    let s = Rc::clone(&rep);
    bound.operation().connect_reply(move |_, r| s.set(Some(r)));
    bound
        .operation()
        .emit_by_name::<()>("ask-password", &[&"Enter", &"", &"", &F::NEED_PASSWORD]);
    wait_key(&mut host, "mount-password-dialog", true);
    drop(bound);
    wait_key(&mut host, "mount-password-dialog", false);
    assert_eq!(rep.get(), None);

    // 4. Forget saved password confirm & release overlay -> Safe to remove.
    let ok = Rc::new(Cell::new(false));
    let c1 = Rc::clone(&ok);
    host.runtime()
        .update(|app, _| show_forget_password(app, "Vault".into(), move || c1.set(true), || {}));
    wait_key(&mut host, "forget-saved-password-dialog", true);
    click_key(&mut host, "forget-saved-password-primary");
    wait_key(&mut host, "forget-saved-password-dialog", false);
    assert!(ok.get());

    let rid = next_id();
    host.runtime().update(move |app, _| {
        let spec = ReleaseOverlaySpec {
            id: rid,
            title: "Ejecting".into(),
            subtitle: "Backup".into(),
            body: "Writing.".into(),
            icon: IconName::Eject,
        };
        show_release_overlay(app, spec, || {});
    });
    wait_key(&mut host, "device-release-dialog", true);
    host.runtime()
        .update(move |app, _| assert!(show_release_safe_to_remove(app, rid, "Backup")));
    idle(&mut host);
    assert_eq!(
        text(
            keyed(&host.tree(), "device-release-dialog").expect("rel"),
            "name"
        ),
        "Safe to remove"
    );
    click_key(&mut host, "device-release-primary");
    wait_key(&mut host, "device-release-dialog", false);
}

#[test]
fn window_close_aborts_pending_ask_password() {
    let inbox = Inbox::<App>::new();
    let bound = BoundOperation::new(inbox.later().downgrade(), OperationOptions::default());
    let rep: Rc<Cell<Option<gio::MountOperationResult>>> = Rc::default();
    let s = Rc::clone(&rep);
    bound.operation().connect_reply(move |_, r| s.set(Some(r)));
    bound.operation().emit_by_name::<()>(
        "ask-password",
        &[&"Enter", &"", &"", &gio::AskPasswordFlags::NEED_PASSWORD],
    );
    assert_eq!(rep.get(), None);
    drop(inbox);
    assert_eq!(rep.get(), Some(gio::MountOperationResult::Aborted));
}

#[test]
fn concurrent_prompts_queue_without_aborting_and_advance_on_answer_or_withdraw() {
    hosted(
        MODULE,
        "concurrent_prompts_queue_without_aborting_and_advance_on_answer_or_withdraw",
        |mut host| {
            let reply_a = Rc::new(RefCell::new(None));
            let reply_b = Rc::new(RefCell::new(None));
            let reply_c = Rc::new(RefCell::new(None));
            let reply_d = Rc::new(RefCell::new(None));
            let make_ticket = |sink: &Rc<RefCell<Option<MountResponse>>>| {
                let id = next_id();
                let s = Rc::clone(sink);
                (
                    id,
                    PromptTicket::new(id, Rc::new(Cell::new(false)), move |r| {
                        s.replace(Some(r));
                    }),
                )
            };
            let pw = |msg: &str| {
                MountRequest::Password(PasswordRequest {
                    message: msg.into(),
                    needs_password: true,
                    secret: Secret::Passphrase,
                    ..PasswordRequest::default()
                })
            };

            let (id_a, ticket_a) = make_ticket(&reply_a);
            let (id_b, ticket_b) = make_ticket(&reply_b);
            let (id_c, ticket_c) = make_ticket(&reply_c);
            let (id_d, ticket_d) = make_ticket(&reply_d);

            host.runtime().update(move |app, _| {
                open_prompt(app, pw("First volume"), ticket_a);
            });
            wait_key(&mut host, "mount-password-dialog", true);
            press(&mut host, Key::Text("typed-pass".into()), Mods::default());

            // Second, third, and fourth prompts queue without aborting or clearing the active form.
            host.runtime().update(move |app, _| {
                open_prompt(app, pw("Second volume"), ticket_b);
                open_prompt(
                    app,
                    MountRequest::Question(QuestionRequest {
                        message: "Trust host?".into(),
                        choices: vec![
                            Choice {
                                label: "Continue".into(),
                                rejects: false,
                            },
                            Choice {
                                label: "Cancel".into(),
                                rejects: true,
                            },
                        ],
                        kind: QuestionKind::Plain,
                    }),
                    ticket_c,
                );
                open_prompt(
                    app,
                    MountRequest::Processes(ProcessesRequest {
                        message: "Busy".into(),
                        processes: vec![BlockingProcess {
                            pid: 100,
                            name: "old-proc".into(),
                            command: None,
                        }],
                        choices: vec![Choice {
                            label: "Cancel".into(),
                            rejects: true,
                        }],
                    }),
                    ticket_d,
                );
            });
            idle(&mut host);
            assert_eq!(
                host.app().mount_prompts.prompt.ticket().map(|t| t.id),
                Some(id_a)
            );
            assert_eq!(
                host.app()
                    .mount_prompts
                    .prompt
                    .password_form()
                    .expect("form")
                    .secret
                    .text,
                "typed-pass"
            );
            assert!(
                reply_a.borrow().is_none()
                    && reply_b.borrow().is_none()
                    && reply_c.borrow().is_none()
                    && reply_d.borrow().is_none()
            );

            // Withdrawing a queued prompt removes it silently; updating a queued processes prompt works in place.
            host.runtime().update(move |app, _| {
                withdraw_prompt(app, id_b);
                assert!(update_processes_prompt(
                    app,
                    id_d,
                    ProcessesRequest {
                        message: "Busy".into(),
                        processes: vec![BlockingProcess {
                            pid: 200,
                            name: "fresh-proc".into(),
                            command: None,
                        }],
                        choices: vec![Choice {
                            label: "Cancel".into(),
                            rejects: true,
                        }],
                    },
                ));
            });
            idle(&mut host);
            assert!(reply_b.borrow().is_none());

            // Answering A delivers its typed passphrase and advances to C (skipping withdrawn B).
            press(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().mount_prompts.prompt.ticket().map(|t| t.id) == Some(id_c)
            }));
            assert!(matches!(
                reply_a.borrow().as_ref(),
                Some(MountResponse::Password(creds)) if creds.password.as_deref() == Some("typed-pass")
            ));

            // Withdrawing active C silently advances to D with the updated process list.
            host.runtime().update(move |app, _| {
                withdraw_prompt(app, id_c);
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().mount_prompts.prompt.ticket().map(|t| t.id) == Some(id_d)
            }));
            assert!(reply_c.borrow().is_none());
            assert!(
                !all(&host.tree(), &|n| {
                    n["name"].as_str().is_some_and(|s| s.contains("fresh-proc"))
                })
                .is_empty()
            );

            host.runtime().update(move |app, _| {
                withdraw_prompt(app, id_d);
            });
            assert!(host.run_until(PATIENCE, |h| !h.app().mount_prompts.prompt.is_open()));
            assert!(reply_d.borrow().is_none());

            // Dropping the window/App aborts both active and queued mount prompts.
            let drop_active = Rc::new(RefCell::new(None));
            let drop_queued = Rc::new(RefCell::new(None));
            let (_, t_active) = make_ticket(&drop_active);
            let (_, t_queued) = make_ticket(&drop_queued);
            host.runtime().update(move |app, _| {
                open_prompt(app, pw("Active on close"), t_active);
                open_prompt(app, pw("Queued on close"), t_queued);
            });
            idle(&mut host);
            assert!(drop_active.borrow().is_none() && drop_queued.borrow().is_none());
            drop(host);
            assert_eq!(drop_active.borrow().as_ref(), Some(&MountResponse::Abort));
            assert_eq!(drop_queued.borrow().as_ref(), Some(&MountResponse::Abort));
        },
    );
}
