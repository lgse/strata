// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use gio::prelude::*;
use serde_json::Value;

use super::{BoundOperation, MountCredentials, OperationOptions};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, hosted,
        view::{all, idle, text},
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
