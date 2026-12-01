// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::{Look, LookParams};

use super::segmented;
use super::state::submission;
use super::view::{Footer, footer, split};
use super::*;

/// A host holding one prompt, with `u32` tickets, and the answers it got.
#[derive(Default)]
struct Host {
    prompt: MountPromptState<u32>,
    answers: Vec<(u32, MountResponse)>,
}

fn view(s: &Host, _cx: &mut Cx<Host>) -> El {
    let look = Look::fallback(false);
    let mut layer = Vec::new();
    MountPrompts::new(
        "m",
        |s: &Host| &s.prompt,
        |s: &mut Host| &mut s.prompt,
        |s: &mut Host, ticket, answer| s.answers.push((ticket, answer)),
    )
    .build(&look, s, &mut layer);
    rune_kit::root(col(), layer)
}

fn mount(request: MountRequest) -> Runtime<Host> {
    let mut host = Host::default();
    assert!(host.prompt.open(request, 7).is_none());
    let mut rt = Runtime::new(host, view, (800.0, 700.0), Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(0.3);
    rt
}

fn press(rt: &mut Runtime<Host>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    // A key the dialog sends on lands on the next frame.
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
}

fn keys(rt: &Runtime<Host>) -> Vec<String> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| e.key)
        .collect()
}

fn focused(rt: &Runtime<Host>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key)
}

fn smb() -> PasswordRequest {
    PasswordRequest {
        message: "Password required for share public on nas".into(),
        default_user: "ann".into(),
        default_domain: "WORKGROUP".into(),
        needs_user: true,
        needs_domain: true,
        needs_password: true,
        anonymous_allowed: true,
        saving_allowed: true,
        ..PasswordRequest::default()
    }
}

fn host_key() -> QuestionRequest {
    QuestionRequest {
        message: "Identity Verification Failed\nThe identity sent is “SHA256:abc”.".into(),
        choices: vec![Choice::new("Log In Anyway"), Choice::new("Cancel Login")],
        host_key: true,
    }
}

#[test]
fn a_password_prompt_shows_only_the_fields_and_choices_its_request_allows() {
    let parts = [
        "user",
        "domain",
        "secret",
        "reveal",
        "connect-as",
        "remember",
    ];
    let shown = |rt: &Runtime<Host>| -> Vec<&str> {
        let keys = keys(rt);
        parts
            .into_iter()
            .filter(|p| keys.contains(&format!("m-password-{p}")))
            .collect()
    };
    assert_eq!(shown(&mount(MountRequest::Password(smb()))), parts);
    let key_only = PasswordRequest {
        needs_password: true,
        secret: Secret::Passphrase,
        ..PasswordRequest::default()
    };
    assert_eq!(
        shown(&mount(MountRequest::Password(key_only))),
        ["secret", "reveal"]
    );
}

#[test]
fn typing_the_secret_and_enter_answer_with_the_credentials_asked_for() {
    let mut rt = mount(MountRequest::Password(smb()));
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-password-secret"),
        "a default username sends focus to the password"
    );
    press(&mut rt, Key::Text("hunter2".into()));
    press(&mut rt, Key::Enter);
    let credentials = Credentials {
        user: Some("ann".into()),
        domain: Some("WORKGROUP".into()),
        password: Some("hunter2".into()),
        remember: Remember::Never,
    };
    assert_eq!(
        rt.state.answers,
        [(7, MountResponse::Password(credentials))]
    );
    assert!(!rt.state.prompt.is_open());
}

#[test]
fn the_prompt_opens_on_an_empty_username_else_the_secret_else_connect() {
    let empty_user = PasswordRequest {
        default_user: String::new(),
        ..smb()
    };
    let rt = mount(MountRequest::Password(empty_user));
    assert_eq!(focused(&rt).as_deref(), Some("m-password-user"));
    let user_only = PasswordRequest {
        needs_user: true,
        default_user: "ann".into(),
        ..PasswordRequest::default()
    };
    let rt = mount(MountRequest::Password(user_only));
    assert_eq!(focused(&rt).as_deref(), Some("m-password-primary"));
}

#[test]
fn a_submission_carries_only_what_was_asked_and_saving_only_when_allowed() {
    let request = PasswordRequest {
        needs_domain: false,
        saving_allowed: false,
        ..smb()
    };
    let mut state = MountPromptState::default();
    let _ = state.open(MountRequest::Password(request.clone()), 1);
    let form = state.password_form_mut().expect("a password prompt");
    form.domain.replace_text("TYPED");
    form.secret.replace_text("pw");
    form.remember = Remember::Permanently;
    let form = state.password_form().expect("a password prompt");
    assert_eq!(
        submission(&request, form),
        MountResponse::Password(Credentials {
            user: Some("ann".into()),
            domain: None,
            password: Some("pw".into()),
            remember: Remember::Never,
        })
    );

    let mut state = MountPromptState::default();
    let _ = state.open(MountRequest::Password(smb()), 1);
    let form = state.password_form_mut().expect("a password prompt");
    form.secret.replace_text("pw");
    form.anonymous = true;
    assert_eq!(state.submit(), Some((1, MountResponse::Anonymous)));
}

#[test]
fn choosing_anonymous_disables_the_fields_and_the_storage_choice() {
    let mut host = Host::default();
    let _ = host.prompt.open(MountRequest::Password(smb()), 7);
    let form = host.prompt.password_form_mut().expect("a password prompt");
    form.anonymous = true;
    let mut rt = Runtime::new(host, view, (800.0, 700.0), Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(0.3);
    let focusable = |key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .is_some_and(|e| e.focusable)
    };
    for key in [
        "m-password-user",
        "m-password-domain",
        "m-password-secret",
        "m-password-reveal",
    ] {
        assert!(!focusable(key), "{key} is disabled");
    }
    assert!(focusable("m-password-primary"), "Connect still connects");
    let segments: Vec<bool> = rt
        .elements()
        .into_iter()
        .filter(|e| e.role == "radio" && e.path.contains("m-password-remember"))
        .map(|e| e.focusable)
        .collect();
    assert_eq!(segments, [false; 3], "the storage choice is disabled");
}

#[test]
fn escape_answers_abort_and_a_choice_answers_with_its_index_in_the_request() {
    let mut rt = mount(MountRequest::Password(smb()));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.answers, [(7, MountResponse::Abort)]);

    let mut rt = mount(MountRequest::Question(host_key()));
    assert_eq!(
        focused(&rt).as_deref(),
        Some("m-question-secondary"),
        "the declining choice has focus"
    );
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.answers, [(7, MountResponse::Choice(1))]);
}

#[test]
fn the_footer_keeps_each_choice_s_index_and_puts_declining_ones_first() {
    let choices = [
        Choice::new("Unmount Anyway"),
        Choice::new("Eject Anyway"),
        Choice::new("Cancel"),
        Choice::new("Do not eject"),
    ];
    assert_eq!(
        footer(&choices),
        Footer {
            primary: Some(0),
            secondary: Some(2),
            actions: vec![3, 1],
        }
    );
}

#[test]
fn a_process_list_over_a_process_list_updates_in_place() {
    let busy = |pids: &[u32]| {
        MountRequest::Processes(ProcessesRequest {
            message: "Volume is busy\nOne or more applications are keeping the volume busy.".into(),
            processes: pids
                .iter()
                .map(|&pid| BlockingProcess {
                    pid,
                    name: format!("app{pid}"),
                    command: None,
                })
                .collect(),
            choices: vec![Choice::new("Unmount Anyway"), Choice::new("Cancel")],
        })
    };
    let mut rt = mount(busy(&[10, 11]));
    let focus = focused(&rt);
    assert_eq!(focus.as_deref(), Some("m-processes-secondary"));
    let mut replaced = None;
    rt.update(|s, _| replaced = s.prompt.open(busy(&[11]), 8));
    assert_eq!(replaced, Some(7));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let keys = keys(&rt);
    assert!(!keys.contains(&"m-processes-process-10".to_owned()));
    assert!(keys.contains(&"m-processes-process-11".to_owned()));
    assert_eq!(focused(&rt), focus, "focus stays on Cancel");
    assert!(rt.state.answers.is_empty());
}

#[test]
fn opening_over_a_prompt_hands_back_its_ticket_and_withdrawing_answers_nothing() {
    let mut state = MountPromptState::default();
    assert_eq!(state.open(MountRequest::Password(smb()), 1), None);
    assert_eq!(state.open(MountRequest::Question(host_key()), 2), Some(1));
    assert_eq!(state.ticket(), Some(&2));
    assert_eq!(state.withdraw(), Some(2));
    assert!(!state.is_open());
    assert_eq!(state.withdraw(), None);
}

#[test]
fn credentials_never_print_their_password() {
    let answer = MountResponse::Password(Credentials {
        user: Some("ann".into()),
        domain: None,
        password: Some("hunter2".into()),
        remember: Remember::ForSession,
    });
    let printed = format!("{answer:?}");
    assert!(!printed.contains("hunter2"), "{printed}");
    assert!(printed.contains("<redacted>"));
}

#[test]
fn the_retry_message_names_only_the_fields_shown() {
    assert_eq!(
        MountLabels::retry_message(&smb()),
        "Those credentials weren’t accepted. Check username, domain and password and try again."
    );
    let luks = PasswordRequest {
        needs_password: true,
        secret: Secret::guess("Enter a passphrase to unlock the volume"),
        ..PasswordRequest::default()
    };
    assert_eq!(
        MountLabels::retry_message(&luks),
        "Those credentials weren’t accepted. Check passphrase and try again."
    );
}

#[test]
fn a_backend_message_splits_into_a_title_and_a_body_at_its_first_line() {
    assert_eq!(
        split("Volume is busy\nOne or more applications\nkeep it busy.\n"),
        (
            "Volume is busy".into(),
            Some("One or more applications\nkeep it busy.".into())
        )
    );
    assert_eq!(split("Continue?"), ("Continue?".into(), None));
}

#[test]
fn declining_choices_are_told_by_their_leading_word() {
    for label in ["Cancel Login", "cancel", "Don't trust", "No", "Disconnect"] {
        assert!(looks_like_rejection(label), "{label}");
    }
    for label in ["Log In Anyway", "Nothing", "Unmount Anyway", "Notify"] {
        assert!(!looks_like_rejection(label), "{label}");
    }
}

#[test]
fn each_refusal_is_a_new_node_so_a_second_one_is_heard_too() {
    let refused = || {
        let request = smb();
        MountRequest::Password(PasswordRequest {
            error: Some(MountLabels::retry_message(&request)),
            ..request
        })
    };
    let mut rt = mount(refused());
    let errors = |rt: &Runtime<Host>| -> Vec<String> {
        keys(rt)
            .into_iter()
            .filter(|k| k.starts_with("m-password-error-"))
            .collect()
    };
    let first = errors(&rt);
    assert_eq!(first.len(), 1);
    rt.update(|s, _| {
        let _ = s.prompt.open(refused(), 8);
    });
    rt.frame(1.0 / 60.0);
    let second = errors(&rt);
    assert_eq!(second.len(), 1);
    assert_ne!(first, second);
}

#[test]
fn with_no_choice_marked_declining_a_question_opens_on_close_and_enter_aborts() {
    let german = [
        Choice::new("Trotzdem anmelden"),
        Choice::new("Anmeldung abbrechen"),
    ];
    for choices in [german.to_vec(), german.iter().rev().cloned().collect()] {
        let question = QuestionRequest {
            choices,
            ..host_key()
        };
        assert!(question.choices.iter().all(|c| !c.rejects));
        let mut rt = mount(MountRequest::Question(question));
        assert_eq!(focused(&rt).as_deref(), Some("m-question-close"));
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.answers, [(7, MountResponse::Abort)]);
    }
}

#[test]
fn an_edit_that_reaches_the_spare_is_wiped_once_it_lands() {
    let mut state = MountPromptState::<u32>::default();
    // A field's edit handler, run after its prompt has gone, then its change handler.
    state.edit_mut(PromptField::Secret).replace_text("hunter2");
    state.edited();
    assert_eq!(state.spare().text, "");

    let _ = state.open(MountRequest::Password(smb()), 1);
    state.edit_mut(PromptField::Secret).replace_text("hunter2");
    state.edited();
    let form = state.password_form().expect("a password prompt");
    assert_eq!(
        form.secret.text, "hunter2",
        "the form's own field keeps its text"
    );
}

fn tap_path(rt: &mut Runtime<Host>, path: &str) {
    let (x, y) = rt
        .find(path)
        .unwrap_or_else(|| panic!("no element at {path}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
}

fn radio_states(
    rt: &Runtime<Host>,
    group_label: &str,
) -> Vec<(String, Option<rune::accesskit::Toggled>, bool)> {
    use rune::accesskit::Role;

    let tree = rt.accessibility_tree();
    let (_, group) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::RadioGroup && n.label() == Some(group_label))
        .unwrap_or_else(|| panic!("no radio-group labelled {group_label:?}"));
    group
        .children()
        .iter()
        .map(|id| {
            let (_, child) = tree
                .nodes
                .iter()
                .find(|(nid, _)| nid == id)
                .expect("radio-group child node");
            assert_eq!(child.role(), Role::RadioButton);
            (
                child.label().unwrap_or_default().to_owned(),
                child.toggled(),
                child.is_disabled(),
            )
        })
        .collect()
}

#[test]
fn segmented_radii_square_off_at_zero_and_stay_concentric_when_rounded() {
    let sharp = Look::fallback(true).with_params(&LookParams {
        roundness: 0,
        ..LookParams::default()
    });
    assert_eq!(segmented::radii(&sharp), (0.0, 0.0));

    let default = Look::fallback(true).with_params(&LookParams::default());
    let (track, option) = segmented::radii(&default);
    assert!(track > option && option > 0.0);

    let full = Look::fallback(true).with_params(&LookParams {
        roundness: 100,
        ..LookParams::default()
    });
    assert_eq!(segmented::radii(&full), (6.0, 4.0));
}

#[test]
fn picking_connect_as_and_storage_by_click_and_keyboard_tracks_checked_and_disabled_state() {
    use rune::accesskit::Toggled;

    let mut rt = mount(MountRequest::Password(smb()));

    // Click Forever in Password storage and verify the radio checked state in a11y.
    tap_path(&mut rt, "m-password-remember/segment2");
    assert_eq!(
        rt.state.prompt.password_form().expect("form").remember,
        Remember::Permanently
    );
    assert_eq!(
        radio_states(&rt, "Password storage"),
        vec![
            ("Don't remember".into(), Some(Toggled::False), false),
            ("Until logout".into(), Some(Toggled::False), false),
            ("Forever".into(), Some(Toggled::True), false),
        ]
    );

    // Keyboard roving inside the storage radio group (Home, Right, End, Left, Space, Enter).
    rt.update(|_, tx| tx.focus("m-password-remember/segment2", true));
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::Home);
    assert_eq!(
        rt.state.prompt.password_form().expect("form").remember,
        Remember::Never
    );
    press(&mut rt, Key::Right);
    assert_eq!(
        rt.state.prompt.password_form().expect("form").remember,
        Remember::ForSession
    );
    press(&mut rt, Key::End);
    assert_eq!(
        rt.state.prompt.password_form().expect("form").remember,
        Remember::Permanently
    );
    press(&mut rt, Key::Left);
    assert_eq!(
        rt.state.prompt.password_form().expect("form").remember,
        Remember::ForSession
    );
    press(&mut rt, Key::Text(" ".into()));
    press(&mut rt, Key::Enter);
    assert!(
        rt.state.answers.is_empty() && rt.state.prompt.is_open(),
        "Space and Enter on a focused segment do not submit the dialog"
    );

    // Choosing Anonymous disables Password storage so clicks on it are ignored.
    tap_path(&mut rt, "m-password-connect-as/segment1");
    assert!(rt.state.prompt.password_form().expect("form").anonymous);
    assert_eq!(
        radio_states(&rt, "Connect as"),
        vec![
            ("Registered user".into(), Some(Toggled::False), false),
            ("Anonymous".into(), Some(Toggled::True), false),
        ]
    );
    assert_eq!(
        radio_states(&rt, "Password storage"),
        vec![
            ("Don't remember".into(), Some(Toggled::False), true),
            ("Until logout".into(), Some(Toggled::True), true),
            ("Forever".into(), Some(Toggled::False), true),
        ]
    );
    tap_path(&mut rt, "m-password-remember/segment2");
    assert_eq!(
        rt.state.prompt.password_form().expect("form").remember,
        Remember::ForSession,
        "clicking a disabled storage segment leaves its selection alone"
    );

    // Switching back to Registered user re-enables Password storage and submits the chosen option.
    tap_path(&mut rt, "m-password-connect-as/segment0");
    assert!(!rt.state.prompt.password_form().expect("form").anonymous);
    assert_eq!(
        radio_states(&rt, "Password storage"),
        vec![
            ("Don't remember".into(), Some(Toggled::False), false),
            ("Until logout".into(), Some(Toggled::True), false),
            ("Forever".into(), Some(Toggled::False), false),
        ]
    );
    tap_path(&mut rt, "m-password-primary");
    assert_eq!(
        rt.state.answers,
        [(
            7,
            MountResponse::Password(Credentials {
                user: Some("ann".into()),
                domain: Some("WORKGROUP".into()),
                password: Some(String::new()),
                remember: Remember::ForSession,
            })
        )]
    );
}

#[test]
fn update_processes_refreshes_in_place_without_replacing_ticket_and_preserves_focus() {
    let busy = |pids: &[u32]| ProcessesRequest {
        message: "Volume is busy\nClose programs using it.".into(),
        processes: pids
            .iter()
            .map(|&pid| BlockingProcess {
                pid,
                name: format!("app{pid}"),
                command: Some(format!("app{pid} --open")),
            })
            .collect(),
        choices: vec![Choice::new("Unmount Anyway"), Choice::new("Cancel")],
    };

    let mut state = MountPromptState::<u32>::default();
    assert!(!state.update_processes(busy(&[10])));
    let _ = state.open(MountRequest::Question(host_key()), 1);
    assert!(!state.update_processes(busy(&[10])));

    let mut rt = mount(MountRequest::Processes(busy(&[10, 11])));
    let focus = focused(&rt);
    assert_eq!(focus.as_deref(), Some("m-processes-secondary"));
    let mut updated = false;
    rt.update(|s, _| updated = s.prompt.update_processes(busy(&[11])));
    assert!(updated);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);

    let visible_keys = keys(&rt);
    assert!(!visible_keys.contains(&"m-processes-process-10".to_owned()));
    assert!(visible_keys.contains(&"m-processes-process-11".to_owned()));
    assert_eq!(rt.state.prompt.ticket(), Some(&7));
    assert_eq!(focused(&rt), focus, "focus stays on Cancel");
    assert!(rt.state.answers.is_empty());

    // Updating to an empty process list omits the list container while keeping the prompt open.
    rt.update(|s, _| assert!(s.prompt.update_processes(busy(&[]))));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let empty_keys = keys(&rt);
    assert!(!empty_keys.contains(&"m-processes-list".to_owned()));
    assert!(empty_keys.contains(&"m-processes-dialog".to_owned()));
    assert_eq!(rt.state.prompt.ticket(), Some(&7));
    assert!(rt.state.answers.is_empty());
}

#[derive(Default)]
struct ProcessHost {
    prompt: MountPromptState<u32>,
    answers: Vec<(u32, MountResponse)>,
    ended: Vec<u32>,
    text_size: u16,
}

fn process_view(s: &ProcessHost, _cx: &mut Cx<ProcessHost>) -> El {
    let look = Look::fallback(false).with_params(&LookParams {
        text_size: s.text_size,
        ..LookParams::default()
    });
    let mut layer = Vec::new();
    MountPrompts::new(
        "m",
        |s: &ProcessHost| &s.prompt,
        |s: &mut ProcessHost| &mut s.prompt,
        |s: &mut ProcessHost, ticket, answer| s.answers.push((ticket, answer)),
    )
    .on_end_process(|s: &mut ProcessHost, pid| s.ended.push(pid))
    .build(&look, s, &mut layer);
    rune_kit::root(col(), layer)
}

#[test]
fn processes_dialog_end_process_keyboard_and_choices_work_across_text_sizes() {
    let request = || {
        MountRequest::Processes(ProcessesRequest {
            message: "Volume is busy\nClose programs using it.".into(),
            processes: vec![
                BlockingProcess {
                    pid: 101,
                    name: "sleep".into(),
                    command: Some("sleep 60".into()),
                },
                BlockingProcess {
                    pid: 202,
                    name: "vim".into(),
                    command: Some("vim notes.md".into()),
                },
            ],
            choices: vec![Choice::new("Unmount Anyway"), Choice::new("Cancel")],
        })
    };

    for text_size in [13u16, 24, 48] {
        let mut host = ProcessHost {
            text_size,
            ..ProcessHost::default()
        };
        assert!(host.prompt.open(request(), 7).is_none());
        let mut rt = Runtime::new(host, process_view, (800.0, 700.0), Env::new(false, 1.0));
        rt.frame(0.0);
        rt.frame(0.3);

        // Pointer click on End process fires callback without closing the dialog.
        let (x, y) = rt
            .find("m-processes-end-101")
            .unwrap_or_else(|| panic!("text_size={text_size}: missing end-101 button"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.ended, [101], "text_size={text_size}");
        assert!(rt.state.prompt.is_open(), "text_size={text_size}");

        // Return and Space on a focused End process button fire callback without answering.
        rt.update(|_, tx| tx.focus("m-processes-end-202", true));
        rt.frame(1.0 / 60.0);
        for key in [Key::Enter, Key::Text(" ".into())] {
            rt.key(KeyEvent {
                key,
                mods: Mods::default(),
            });
            rt.frame(1.0 / 60.0);
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.ended, [101, 202, 202], "text_size={text_size}");
        assert!(rt.state.answers.is_empty(), "text_size={text_size}");

        // Escape aborts cleanly.
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.answers,
            [(7, MountResponse::Abort)],
            "text_size={text_size}"
        );

        // Reopen and click primary choice button.
        rt.update(|s, _| {
            let _ = s.prompt.open(request(), 9);
        });
        rt.frame(0.0);
        rt.frame(0.3);
        let (x, y) = rt
            .find("m-processes-primary")
            .unwrap_or_else(|| panic!("text_size={text_size}: missing primary button"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.answers,
            [(7, MountResponse::Abort), (9, MountResponse::Choice(0))],
            "text_size={text_size}"
        );
    }
}

fn press_mods(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
}

fn reveal_info(rt: &Runtime<Host>) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("m-password-reveal"))
        .expect("m-password-reveal element")
}

fn has_a11y_button(rt: &Runtime<Host>, label: &str) -> bool {
    use rune::accesskit::Role;

    rt.accessibility_tree()
        .nodes
        .iter()
        .any(|(_, node)| node.role() == Role::Button && node.label() == Some(label))
}

#[test]
fn password_reveal_is_keyboard_focusable_and_toggles_on_space_and_return() {
    let mut rt = mount(MountRequest::Password(smb()));
    assert_eq!(focused(&rt).as_deref(), Some("m-password-secret"));
    press(&mut rt, Key::Text("hunter2".into()));

    // Tab moves focus from the secret input to its reveal button with a keyboard focus ring.
    press(&mut rt, Key::Tab);
    let info = reveal_info(&rt);
    assert!(info.focusable, "reveal button is keyboard-focusable");
    assert!(info.focused, "Tab from secret moves focus to reveal button");
    assert!(
        info.focus_visible,
        "keyboard Tab shows a visible focus ring on reveal"
    );
    assert_eq!(info.label.as_deref(), Some("Show password"));
    assert!(has_a11y_button(&rt, "Show password"));
    assert!(!rt.state.prompt.password_form().expect("form").revealed);

    // Space reveals the password without submitting the dialog.
    press(&mut rt, Key::Text(" ".into()));
    assert!(rt.state.prompt.password_form().expect("form").revealed);
    assert_eq!(reveal_info(&rt).label.as_deref(), Some("Hide password"));
    assert!(has_a11y_button(&rt, "Hide password"));
    assert_eq!(focused(&rt).as_deref(), Some("m-password-reveal"));
    assert!(rt.state.answers.is_empty() && rt.state.prompt.is_open());

    // Return hides the password again without submitting the dialog.
    press(&mut rt, Key::Enter);
    assert!(!rt.state.prompt.password_form().expect("form").revealed);
    assert_eq!(reveal_info(&rt).label.as_deref(), Some("Show password"));
    assert!(has_a11y_button(&rt, "Show password"));
    assert_eq!(focused(&rt).as_deref(), Some("m-password-reveal"));
    assert!(rt.state.answers.is_empty() && rt.state.prompt.is_open());

    // Shift+Tab returns to the secret input, where Return still submits the dialog.
    press_mods(
        &mut rt,
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert_eq!(focused(&rt).as_deref(), Some("m-password-secret"));
    press(&mut rt, Key::Enter);
    assert_eq!(
        rt.state.answers,
        [(
            7,
            MountResponse::Password(Credentials {
                user: Some("ann".into()),
                domain: Some("WORKGROUP".into()),
                password: Some("hunter2".into()),
                remember: Remember::Never,
            })
        )]
    );
    assert!(!rt.state.prompt.is_open());

    // Passphrase dialogs also include the reveal toggle in the Tab order.
    let passphrase = PasswordRequest {
        needs_password: true,
        secret: Secret::Passphrase,
        ..PasswordRequest::default()
    };
    let mut rt = mount(MountRequest::Password(passphrase));
    assert_eq!(focused(&rt).as_deref(), Some("m-password-secret"));
    press(&mut rt, Key::Tab);
    assert_eq!(focused(&rt).as_deref(), Some("m-password-reveal"));
    assert!(has_a11y_button(&rt, "Show passphrase"));
    press(&mut rt, Key::Enter);
    assert!(rt.state.prompt.password_form().expect("form").revealed);
    assert!(has_a11y_button(&rt, "Hide passphrase"));
    assert!(rt.state.answers.is_empty() && rt.state.prompt.is_open());
}

fn mount_at(request: MountRequest, viewport: (f32, f32)) -> Runtime<Host> {
    let mut host = Host::default();
    assert!(host.prompt.open(request, 7).is_none());
    let mut rt = Runtime::new(host, view, viewport, Env::new(false, 1.0));
    rt.frame(0.0);
    for _ in 0..20 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

fn element_by_key(rt: &Runtime<Host>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected element {key}"))
}

fn body_scrollbar_thumb(rt: &Runtime<Host>) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && e.key.as_deref() == Some("thumb")
                && e.path.contains("m-password-body-scrollbar")
        })
        .expect("expected m-password-body-scrollbar thumb")
}

fn passphrase_with_storage() -> PasswordRequest {
    PasswordRequest {
        message: "Enter a passphrase to unlock the volume\nThe passphrase is needed to access encrypted data on Vault One.".into(),
        needs_password: true,
        saving_allowed: true,
        secret: Secret::Passphrase,
        ..PasswordRequest::default()
    }
}

#[test]
fn passphrase_dialog_hides_scrollbar_when_fitting_and_scrolls_to_storage_at_short_height() {
    // At normal window height the body fits, so no scrollbar track or thumb renders.
    let fitting = mount_at(
        MountRequest::Password(passphrase_with_storage()),
        (800.0, 700.0),
    );
    let fit_remember = element_by_key(&fitting, "m-password-remember");
    let fit_bar = element_by_key(&fitting, "m-password-body-scrollbar");
    assert!(
        fit_remember.visible[3] >= fit_remember.rect[3] - 0.5,
        "at normal height, Password storage must be completely visible: visible={:?} rect={:?}",
        fit_remember.visible,
        fit_remember.rect
    );
    assert!(
        fit_bar.opacity == 0.0 && fit_bar.rect[3] == 0.0,
        "at normal height, fitting dialog must hide scrollbar: opacity={} rect={:?}",
        fit_bar.opacity,
        fit_bar.rect
    );

    // At 420x300, the passphrase body overflows vertically and clips Password storage.
    let mut rt = mount_at(
        MountRequest::Password(passphrase_with_storage()),
        (420.0, 300.0),
    );
    let remember_before = element_by_key(&rt, "m-password-remember");
    let bar = element_by_key(&rt, "m-password-body-scrollbar");
    let thumb = body_scrollbar_thumb(&rt);
    assert!(
        remember_before.visible[3] < remember_before.rect[3] - 0.5,
        "at 420x300, Password storage should start clipped below the fold: visible={:?} rect={:?}",
        remember_before.visible,
        remember_before.rect
    );
    assert!(
        bar.opacity > 0.99 && bar.rect[3] > 0.0,
        "overflowing passphrase body must show a visible scrollbar cue: opacity={} rect={:?}",
        bar.opacity,
        bar.rect
    );
    assert!(
        thumb.rect[2] > 0.0 && thumb.rect[3] > 0.0 && thumb.rect[3] < bar.rect[3],
        "scrollbar thumb {:?} must render proportionally inside track {:?}",
        thumb.rect,
        bar.rect
    );

    // Dragging the scrollbar thumb to the bottom reveals Password storage with breathing room below.
    let drag_x = bar.rect[0] + bar.rect[2] * 0.5;
    let drag_start_y = thumb.rect[1] + thumb.rect[3] * 0.5;
    let drag_end_y = bar.rect[1] + bar.rect[3];
    rt.pointer_move(drag_x, drag_start_y);
    rt.pointer_down(drag_x, drag_start_y);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(drag_x, drag_end_y);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(drag_x, drag_end_y);
    for _ in 0..5 {
        rt.frame(1.0 / 60.0);
    }
    let body_after_drag = element_by_key(&rt, "m-password-body");
    let remember_after_drag = element_by_key(&rt, "m-password-remember");
    assert!(
        remember_after_drag.visible[3] >= remember_after_drag.rect[3] - 0.5,
        "scrolling to the bottom must reveal Password storage completely: visible={:?} rect={:?}",
        remember_after_drag.visible,
        remember_after_drag.rect
    );
    assert!(
        remember_after_drag.rect[1] + remember_after_drag.rect[3]
            < body_after_drag.rect[1] + body_after_drag.rect[3] - 0.5,
        "bottom padding must leave breathing room below Password storage: remember={:?} body={:?}",
        remember_after_drag.rect,
        body_after_drag.rect
    );
    tap_path(&mut rt, "m-password-remember/segment2");
    assert_eq!(
        rt.state.prompt.password_form().expect("form").remember,
        Remember::Permanently
    );
}

#[test]
fn passphrase_dialog_tab_and_shift_tab_scroll_clipped_controls_into_view_with_margin() {
    // At 420x300, Tabbing from secret -> reveal -> Password storage scrolls the full radio group
    // (including its outer border and bottom breathing room) cleanly into view.
    let mut rt = mount_at(
        MountRequest::Password(passphrase_with_storage()),
        (420.0, 300.0),
    );
    assert_eq!(focused(&rt).as_deref(), Some("m-password-secret"));
    press(&mut rt, Key::Tab);
    assert_eq!(focused(&rt).as_deref(), Some("m-password-reveal"));
    press(&mut rt, Key::Tab);
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(focused(&rt).as_deref(), Some("segment0"));
    let body_after_tab = element_by_key(&rt, "m-password-body");
    let remember_after_tab = element_by_key(&rt, "m-password-remember");
    assert!(
        remember_after_tab.visible[3] >= remember_after_tab.rect[3] - 0.5,
        "Tabbing to Password storage must reveal the entire radio group unclipped: visible={:?} rect={:?} body={:?}",
        remember_after_tab.visible,
        remember_after_tab.rect,
        body_after_tab.rect
    );
    assert!(
        remember_after_tab.rect[1] + remember_after_tab.rect[3]
            < body_after_tab.rect[1] + body_after_tab.rect[3] - 0.5,
        "Tabbing to the bottom control must also reveal bottom breathing room: remember={:?} body={:?}",
        remember_after_tab.rect,
        body_after_tab.rect
    );
    press(&mut rt, Key::Right);
    assert_eq!(
        rt.state.prompt.password_form().expect("form").remember,
        Remember::ForSession
    );

    // Taller auth form (error banner + Connect as + fields + storage) at 420x300: Tabbing down
    // reveals off-screen Password storage, and Shift+Tabbing back up reveals Connect as cleanly.
    let mut tall = smb();
    tall.error = Some(MountLabels::retry_message(&tall));
    let mut rt = mount_at(MountRequest::Password(tall), (420.0, 300.0));
    let tall_bar = element_by_key(&rt, "m-password-body-scrollbar");
    assert!(
        tall_bar.opacity > 0.99 && tall_bar.rect[3] > 0.0,
        "tall overflowing auth dialog must show visible scrollbar: opacity={} rect={:?}",
        tall_bar.opacity,
        tall_bar.rect
    );
    assert!(
        element_by_key(&rt, "m-password-remember").visible[3] < 0.5,
        "tall auth dialog should start with Password storage pushed below the fold"
    );
    press(&mut rt, Key::Tab);
    press(&mut rt, Key::Tab);
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    let body_tall = element_by_key(&rt, "m-password-body");
    let remember_tall = element_by_key(&rt, "m-password-remember");
    assert!(
        remember_tall.visible[3] >= remember_tall.rect[3] - 0.5
            && remember_tall.rect[1] + remember_tall.rect[3]
                < body_tall.rect[1] + body_tall.rect[3] - 0.5,
        "Tabbing to off-screen Password storage must reveal it with breathing room: visible={:?} rect={:?} body={:?}",
        remember_tall.visible,
        remember_tall.rect,
        body_tall.rect
    );
    let shift_tab = Mods {
        shift: true,
        ..Mods::default()
    };
    for _ in 0..5 {
        press_mods(&mut rt, Key::Tab, shift_tab);
    }
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    let connect_as = element_by_key(&rt, "m-password-connect-as");
    let body_up = element_by_key(&rt, "m-password-body");
    assert!(
        connect_as.visible[3] >= connect_as.rect[3] - 0.5
            && connect_as.rect[1] > body_up.rect[1] + 0.5,
        "Shift+Tabbing back up must reveal Connect as unclipped with top margin: visible={:?} rect={:?} body={:?}",
        connect_as.visible,
        connect_as.rect,
        body_up.rect
    );
}
