// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gio::prelude::*;
use rune::{Key, Mods};
use serde_json::Value;
use strata_components::mount_prompts::{
    Choice, MountRequest, MountResponse, PasswordRequest, QuestionRequest, Remember, Secret,
};
use strata_kit::icons::IconName;

use super::{
    PromptTicket, ReleaseOverlaySpec, next_id, open_prompt,
    operation::{
        BoundOperation, MountCredentials, MountPromptDetails, OperationOptions, RetryDefaults,
        authentication_retry_message, credentials_from_location_input, show_retry_prompt,
    },
    show_forget_password, show_release_overlay, show_release_safe_to_remove, show_unlock_progress,
    withdraw_prompt,
};
use crate::{
    App, shell,
    slots::Inbox,
    test_support::{
        PATIENCE, hosted,
        view::{all, idle, press, text},
    },
};

const MODULE: &str = "mount_prompts::tests";

fn keyed<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    all(tree, &|node| node["key"] == key).into_iter().next()
}

fn click_key(host: &mut crate::host::offscreen::Offscreen, key: &str) {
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
fn retry_message_names_only_the_requested_fields_and_distinguishes_passphrase() {
    let luks = authentication_retry_message(
        gio::AskPasswordFlags::NEED_PASSWORD | gio::AskPasswordFlags::SAVING_SUPPORTED,
        "Enter a passphrase to unlock the volume",
        Secret::Passphrase,
    );
    assert!(luks.contains("passphrase"), "LUKS retry: {luks}");
    assert!(!luks.contains("username"), "LUKS retry: {luks}");

    let smb = authentication_retry_message(
        gio::AskPasswordFlags::NEED_USERNAME
            | gio::AskPasswordFlags::NEED_DOMAIN
            | gio::AskPasswordFlags::NEED_PASSWORD,
        "Enter password for share",
        Secret::Password,
    );
    assert!(smb.contains("username"), "SMB retry: {smb}");
    assert!(smb.contains("domain"), "SMB retry: {smb}");
    assert!(smb.contains("password"), "SMB retry: {smb}");

    let empty = authentication_retry_message(gio::AskPasswordFlags::empty(), "", Secret::Password);
    assert_eq!(empty, "That attempt wasn’t accepted. Try again.");
}

#[test]
fn luks_passphrase_prompt_submits_secret_and_storage_choice_to_gio_operation() {
    hosted(
        MODULE,
        "luks_passphrase_prompt_submits_secret_and_storage_choice_to_gio_operation",
        |mut host| {
            let later = shell::window_later(host.app()).downgrade();
            let submitted_hook = Rc::new(Cell::new(false));
            let prompt_opened = Rc::new(Cell::new(false));
            let bound = BoundOperation::new(
                later,
                OperationOptions {
                    encrypted: true,
                    host_key: false,
                    supplied: None,
                    on_prompt_open: Some({
                        let flag = Rc::clone(&prompt_opened);
                        Rc::new(move || flag.set(true))
                    }),
                    on_submitted: Some({
                        let flag = Rc::clone(&submitted_hook);
                        Rc::new(move || flag.set(true))
                    }),
                    on_unmount_progress: None,
                },
            );
            type ReplyRecord = (gio::MountOperationResult, Option<String>, gio::PasswordSave);
            let replied: Rc<RefCell<Option<ReplyRecord>>> = Rc::default();
            let reply_sink = Rc::clone(&replied);
            bound.operation().connect_reply(move |op, result| {
                reply_sink.replace(Some((
                    result,
                    op.password().map(String::from),
                    op.password_save(),
                )));
            });

            let flags =
                gio::AskPasswordFlags::NEED_PASSWORD | gio::AskPasswordFlags::SAVING_SUPPORTED;
            bound.operation().emit_by_name::<()>(
                "ask-password",
                &[
                    &"Enter a passphrase to unlock 31 GB Encrypted",
                    &"",
                    &"",
                    &flags,
                ],
            );

            let opened = host.run_until(PATIENCE, |host| {
                keyed(&host.tree(), "mount-password-dialog").is_some()
            });
            assert!(opened, "passphrase prompt should open");
            assert!(prompt_opened.get());

            let tree = host.tree();
            let dialog = keyed(&tree, "mount-password-dialog").expect("dialog");
            assert_eq!(text(dialog, "name"), "Passphrase required");

            host.runtime().update(|app, _| {
                let form = app
                    .mount_prompts
                    .prompt
                    .password_form_mut()
                    .expect("password form");
                form.remember = Remember::ForSession;
            });
            host.turn();
            press(&mut host, Key::Text("top-secret".into()), Mods::default());
            press(&mut host, Key::Enter, Mods::default());

            let answered = host.run_until(PATIENCE, |_| replied.borrow().is_some());
            assert!(answered, "GIO operation should receive reply");
            assert!(submitted_hook.get());
            assert_eq!(
                replied.borrow().as_ref(),
                Some(&(
                    gio::MountOperationResult::Handled,
                    Some("top-secret".to_owned()),
                    gio::PasswordSave::ForSession,
                ))
            );
            let outcome = bound.finish(Ok(()));
            assert_eq!(
                outcome.attempted,
                Some(RetryDefaults {
                    username: String::new(),
                    domain: String::new(),
                })
            );
            assert!(outcome.details.is_some());
        },
    );
}

#[test]
fn escape_aborts_passphrase_prompt_and_aborted_signal_withdraws_without_reply() {
    hosted(
        MODULE,
        "escape_aborts_passphrase_prompt_and_aborted_signal_withdraws_without_reply",
        |mut host| {
            // Part 1: Escape replies Aborted.
            let answer = Rc::new(RefCell::new(None));
            let sink = Rc::clone(&answer);
            let id = next_id();
            let ticket = PromptTicket::new(id, Rc::new(Cell::new(false)), move |r| {
                sink.replace(Some(r));
            });
            let request = MountRequest::Password(PasswordRequest {
                message: "Enter passphrase".into(),
                needs_password: true,
                secret: Secret::Passphrase,
                ..PasswordRequest::default()
            });
            host.runtime().update(|app, _| {
                open_prompt(app, request, ticket);
            });
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-password-dialog").is_some()
            }));
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-password-dialog").is_none()
            }));
            assert_eq!(answer.borrow().as_ref(), Some(&MountResponse::Abort));

            // Part 2: Withdrawal closes without calling reply.
            let called = Rc::new(Cell::new(false));
            let called_flag = Rc::clone(&called);
            let id2 = next_id();
            let ticket2 = PromptTicket::new(id2, Rc::new(Cell::new(false)), move |_| {
                called_flag.set(true);
            });
            let q = MountRequest::Question(QuestionRequest {
                message: "Continue?".into(),
                choices: vec![Choice::new("Continue"), Choice::new("Cancel")],
                host_key: false,
            });
            host.runtime().update(|app, _| open_prompt(app, q, ticket2));
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-question-dialog").is_some()
            }));
            host.runtime().update(|app, _| withdraw_prompt(app, id2));
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-question-dialog").is_none()
            }));
            assert!(!called.get(), "withdrawn prompt must not reply");
        },
    );
}

#[test]
fn forget_saved_password_dialog_confirms_and_cancels_cleanly() {
    hosted(
        MODULE,
        "forget_saved_password_dialog_confirms_and_cancels_cleanly",
        |mut host| {
            let confirmed = Rc::new(Cell::new(false));
            let cancelled = Rc::new(Cell::new(false));
            let (c1, k1) = (Rc::clone(&confirmed), Rc::clone(&cancelled));
            host.runtime().update(|app, _| {
                show_forget_password(
                    app,
                    "Vault".into(),
                    move || c1.set(true),
                    move || k1.set(true),
                );
            });
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "forget-saved-password-dialog").is_some()
            }));
            click_key(&mut host, "forget-saved-password-primary");
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "forget-saved-password-dialog").is_none()
            }));
            assert!(confirmed.get());
            assert!(!cancelled.get());

            let cancelled2 = Rc::new(Cell::new(false));
            let k2 = Rc::clone(&cancelled2);
            host.runtime().update(|app, _| {
                show_forget_password(app, "Vault".into(), || {}, move || k2.set(true));
            });
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "forget-saved-password-dialog").is_some()
            }));
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "forget-saved-password-dialog").is_none()
            }));
            assert!(cancelled2.get());
        },
    );
}

#[test]
fn release_overlay_transitions_to_safe_to_remove_and_unlock_progress_hides() {
    hosted(
        MODULE,
        "release_overlay_transitions_to_safe_to_remove_and_unlock_progress_hides",
        |mut host| {
            let release_id = next_id();
            host.runtime().update(|app, _| {
                show_release_overlay(
                    app,
                    ReleaseOverlaySpec {
                        id: release_id,
                        title: "Ejecting".into(),
                        subtitle: "Backup".into(),
                        body: "Writing data to the drive.".into(),
                        icon: IconName::Eject,
                    },
                    || {},
                );
            });
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "device-release-dialog").is_some()
            }));
            host.runtime().update(|app, _| {
                assert!(show_release_safe_to_remove(app, release_id, "Backup"));
            });
            idle(&mut host);
            let tree = host.tree();
            let dialog = keyed(&tree, "device-release-dialog").expect("dialog");
            assert_eq!(text(dialog, "name"), "Safe to remove");
            click_key(&mut host, "device-release-primary");
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "device-release-dialog").is_none()
            }));

            let hidden = Rc::new(Cell::new(false));
            let flag = Rc::clone(&hidden);
            let unlock_id = next_id();
            host.runtime().update(|app, _| {
                show_unlock_progress(app, unlock_id, "Vault".into(), move || flag.set(true));
            });
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "unlock-progress-dialog").is_some()
            }));
            idle(&mut host);
            click_key(&mut host, "unlock-progress-primary");
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "unlock-progress-dialog").is_none()
            }));
            assert!(hidden.get());
        },
    );
}

#[test]
fn mount_prompt_details_preserves_previous_user_and_domain_on_retry() {
    let details = MountPromptDetails {
        message: "Password required".into(),
        default_user: "guest".into(),
        default_domain: "OLD".into(),
        flags: gio::AskPasswordFlags::NEED_USERNAME
            | gio::AskPasswordFlags::NEED_DOMAIN
            | gio::AskPasswordFlags::NEED_PASSWORD,
        encrypted: false,
    };
    let prev = RetryDefaults {
        username: "alice".into(),
        domain: "CORP".into(),
    };
    let request = details.password_request(true, Some(&prev));
    assert_eq!(request.default_user, "alice");
    assert_eq!(request.default_domain, "CORP");
    assert!(request.error.is_some());

    // When `previous` is `None`, retry preserves non-empty server defaults instead of clearing them.
    hosted(
        MODULE,
        "mount_prompt_details_preserves_previous_user_and_domain_on_retry",
        |mut host| {
            host.runtime().update(|app, _| {
                show_retry_prompt(app, &details, None, |_| {}, || {});
            });
            idle(&mut host);
            let form = host
                .app()
                .mount_prompts
                .prompt
                .password_form()
                .expect("retry password form");
            assert_eq!(form.user.text, "guest");
            assert_eq!(form.domain.text, "OLD");
        },
    );
}

#[test]
fn mount_credentials_debug_redacts_password() {
    let creds = MountCredentials {
        anonymous: false,
        username: "alice".into(),
        domain: "CORP".into(),
        password: "super-secret-passphrase".into(),
        save: gio::PasswordSave::Never,
    };
    let rendered = format!("{creds:?}");
    assert!(
        !rendered.contains("super-secret-passphrase"),
        "Debug output leaked password: {rendered}"
    );
    assert!(rendered.contains("<redacted>"), "Debug output: {rendered}");
    assert!(rendered.contains("alice"), "Debug output: {rendered}");
}

#[test]
fn window_close_aborts_bound_operation_before_and_after_prompt_queued() {
    let flags = gio::AskPasswordFlags::NEED_PASSWORD;

    // Case 1: Window closed before `ask-password` fires -> immediate Abort reply.
    let inbox = Inbox::<App>::new();
    let weak = inbox.later().downgrade();
    drop(inbox);

    let bound = BoundOperation::new(weak, OperationOptions::default());
    let replied: Rc<Cell<Option<gio::MountOperationResult>>> = Rc::default();
    let sink = Rc::clone(&replied);
    bound.operation().connect_reply(move |_, result| {
        sink.set(Some(result));
    });
    bound
        .operation()
        .emit_by_name::<()>("ask-password", &[&"Enter passphrase", &"", &"", &flags]);
    assert_eq!(replied.get(), Some(gio::MountOperationResult::Aborted));
    drop(bound);

    // Case 2: Window closes while the prompt closure is still queued in `Inbox` -> Abort reply.
    let inbox = Inbox::<App>::new();
    let weak = inbox.later().downgrade();

    let bound = BoundOperation::new(weak, OperationOptions::default());
    let replied2: Rc<Cell<Option<gio::MountOperationResult>>> = Rc::default();
    let sink2 = Rc::clone(&replied2);
    bound.operation().connect_reply(move |_, result| {
        sink2.set(Some(result));
    });
    bound
        .operation()
        .emit_by_name::<()>("ask-password", &[&"Enter passphrase", &"", &"", &flags]);
    assert_eq!(
        replied2.get(),
        None,
        "prompt is waiting in inbox while window is alive"
    );
    drop(inbox);
    assert_eq!(
        replied2.get(),
        Some(gio::MountOperationResult::Aborted),
        "dropping the window inbox must abort the queued prompt immediately"
    );
    drop(bound);

    // Case 3: Dropping `BoundOperation` withdraws an already-open prompt without replying.
    hosted(
        MODULE,
        "window_close_aborts_bound_operation_before_and_after_prompt_queued",
        |mut host| {
            let weak = shell::window_later(host.app()).downgrade();
            let bound = BoundOperation::new(weak, OperationOptions::default());
            let replied3: Rc<Cell<Option<gio::MountOperationResult>>> = Rc::default();
            let sink3 = Rc::clone(&replied3);
            bound.operation().connect_reply(move |_, result| {
                sink3.set(Some(result));
            });
            bound
                .operation()
                .emit_by_name::<()>("ask-password", &[&"Enter passphrase", &"", &"", &flags]);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-password-dialog").is_some()
            }));
            drop(bound);
            assert!(host.run_until(PATIENCE, |h| {
                keyed(&h.tree(), "mount-password-dialog").is_none()
            }));
            assert_eq!(replied3.get(), None);
        },
    );
}

#[test]
fn location_input_credentials_are_one_shot_and_fallback_prompt_matches_scheme() {
    let (sanitized, creds) =
        credentials_from_location_input("smb://alice:secret@host/share").expect("valid URI");
    assert_eq!(sanitized, "smb://alice@host/share");
    let creds = creds.expect("embedded password extracted");
    assert!(!creds.anonymous);
    assert_eq!(creds.username, "alice");
    assert_eq!(creds.password, "secret");
    assert_eq!(creds.save, gio::PasswordSave::Never);

    let (user_only, none) =
        credentials_from_location_input("sftp://alice@host/home").expect("valid URI");
    assert_eq!(user_only, "sftp://alice@host/home");
    assert!(none.is_none());

    let (domain_user, domain_none) =
        credentials_from_location_input("smb://DOMAIN;alice@corp.local/share").expect("valid URI");
    assert_eq!(domain_user, "smb://DOMAIN;alice@corp.local/share");
    assert!(domain_none.is_none());

    let (domain_sanitized, domain_creds) =
        credentials_from_location_input("smb://DOMAIN;alice:secret@corp.local/share")
            .expect("valid URI");
    assert_eq!(domain_sanitized, "smb://DOMAIN;alice@corp.local/share");
    let domain_creds = domain_creds.expect("embedded SMB domain password extracted");
    assert_eq!(domain_creds.domain, "DOMAIN");
    assert_eq!(domain_creds.username, "alice");
    assert_eq!(domain_creds.password, "secret");
    assert_eq!(domain_creds.save, gio::PasswordSave::Never);

    let smb_details =
        MountPromptDetails::fallback(&strata_core::model::Location::uri("smb://host/share"));
    assert!(
        smb_details
            .flags
            .contains(gio::AskPasswordFlags::NEED_DOMAIN)
    );
    assert!(
        smb_details
            .flags
            .contains(gio::AskPasswordFlags::ANONYMOUS_SUPPORTED)
    );
    let sftp_details =
        MountPromptDetails::fallback(&strata_core::model::Location::uri("sftp://host/home"));
    assert!(
        !sftp_details
            .flags
            .contains(gio::AskPasswordFlags::NEED_DOMAIN)
    );
    assert!(
        sftp_details
            .flags
            .contains(gio::AskPasswordFlags::NEED_PASSWORD)
    );
}

fn answer_host_key_question(
    host: &mut crate::host::offscreen::Offscreen,
    message: &str,
    button_key: &str,
    backend_result: Result<(), glib::Error>,
) -> (
    (gio::MountOperationResult, i32),
    Result<(), glib::Error>,
    Value,
) {
    let later = shell::window_later(host.app()).downgrade();
    let choices = glib::StrV::from(["Log In Anyway", "Cancel"]);
    let bound = BoundOperation::new(
        later,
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
    bound
        .operation()
        .emit_by_name::<()>("ask-question", &[&message, &choices]);
    assert!(host.run_until(PATIENCE, |h| {
        keyed(&h.tree(), "mount-question-dialog").is_some()
    }));
    idle(host);
    let tree = host.tree();
    click_key(host, button_key);
    assert!(host.run_until(PATIENCE, |_| replied.get().is_some()));
    let outcome = bound.finish(backend_result);
    assert!(host.run_until(PATIENCE, |h| {
        keyed(&h.tree(), "mount-question-dialog").is_none()
    }));
    (replied.get().expect("reply"), outcome.result, tree)
}

#[test]
fn host_key_question_renders_identity_dialog_and_converts_decline_to_cancelled() {
    hosted(
        MODULE,
        "host_key_question_renders_identity_dialog_and_converts_decline_to_cancelled",
        |mut host| {
            let (reply, result, tree) = answer_host_key_question(
                &mut host,
                "The identity of the remote computer (sftp://alice:secret@host) is unknown.",
                "mount-question-secondary",
                Err(glib::Error::new(
                    gio::IOErrorEnum::Failed,
                    "Login cancelled",
                )),
            );
            let dialog = keyed(&tree, "mount-question-dialog").expect("host-key dialog");
            assert_eq!(text(dialog, "name"), "Verify server identity");
            assert!(!tree.to_string().contains("secret"));
            assert_eq!(reply, (gio::MountOperationResult::Handled, 1));
            assert!(
                result
                    .expect_err("declined")
                    .matches(gio::IOErrorEnum::Cancelled)
            );

            let (reply2, result2, _) = answer_host_key_question(
                &mut host,
                "Trust fingerprint SHA256:abc?",
                "mount-question-primary",
                Ok(()),
            );
            assert_eq!(reply2, (gio::MountOperationResult::Handled, 0));
            assert!(result2.is_ok());
        },
    );
}

#[test]
fn reveal_toggle_accessible_name_matches_passphrase_and_password_prompts() {
    hosted(
        MODULE,
        "reveal_toggle_accessible_name_matches_passphrase_and_password_prompts",
        |mut host| {
            let cases = [
                (
                    Secret::Passphrase,
                    "Enter passphrase",
                    "Show passphrase",
                    "Hide passphrase",
                ),
                (
                    Secret::Password,
                    "Enter password",
                    "Show password",
                    "Hide password",
                ),
            ];
            for (secret, message, show_label, hide_label) in cases {
                let id = next_id();
                let ticket = PromptTicket::new(id, Rc::new(Cell::new(false)), |_| {});
                let request = MountRequest::Password(PasswordRequest {
                    message: message.into(),
                    needs_password: true,
                    secret,
                    ..PasswordRequest::default()
                });
                host.runtime().update(|app, _| {
                    open_prompt(app, request, ticket);
                });
                assert!(host.run_until(PATIENCE, |h| {
                    keyed(&h.tree(), "mount-password-reveal").is_some()
                }));
                idle(&mut host);

                let tree = host.tree();
                let reveal = keyed(&tree, "mount-password-reveal").expect("reveal toggle");
                assert_eq!(text(reveal, "name"), show_label);

                click_key(&mut host, "mount-password-reveal");
                let tree = host.tree();
                let reveal = keyed(&tree, "mount-password-reveal").expect("reveal toggle");
                assert_eq!(text(reveal, "name"), hide_label);

                click_key(&mut host, "mount-password-reveal");
                let tree = host.tree();
                let reveal = keyed(&tree, "mount-password-reveal").expect("reveal toggle");
                assert_eq!(text(reveal, "name"), show_label);

                host.runtime().update(|app, _| withdraw_prompt(app, id));
                assert!(host.run_until(PATIENCE, |h| {
                    keyed(&h.tree(), "mount-password-dialog").is_none()
                }));
            }
        },
    );
}
