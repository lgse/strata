// SPDX-License-Identifier: MIT

use rune::accesskit::{Role, Toggled};
use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::{Look, LookParams};

use super::segmented;
use super::state::submission;
use super::view::{Footer, footer, split};
use super::*;

#[derive(Default)]
struct Host {
    prompt: MountPromptState<u32>,
    answers: Vec<(u32, MountResponse)>,
    ended: Vec<u32>,
    text_size: u16,
}

fn view(s: &Host, _: &mut Cx<Host>) -> El {
    let look = Look::fallback(false).with_params(&LookParams {
        text_size: if s.text_size == 0 { 13 } else { s.text_size },
        ..LookParams::default()
    });
    let mut layer = Vec::new();
    MountPrompts::new(
        "m",
        |s: &Host| &s.prompt,
        |s: &mut Host| &mut s.prompt,
        |s: &mut Host, ticket, answer| s.answers.push((ticket, answer)),
    )
    .on_end_process(|s: &mut Host, pid| s.ended.push(pid))
    .build(&look, s, &mut layer);
    rune_kit::root(col(), layer)
}

fn mount_opts(req: MountRequest, vp: (f32, f32), text_size: u16, settle: bool) -> Runtime<Host> {
    let mut host = Host {
        text_size,
        ..Host::default()
    };
    assert!(host.prompt.open(req, 7).is_none());
    let mut rt = Runtime::new(host, view, vp, Env::new(false, 1.0));
    rt.frame(0.0);
    if settle {
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
    } else {
        rt.frame(0.3);
    }
    rt
}

fn mount(req: MountRequest) -> Runtime<Host> {
    mount_opts(req, (800.0, 700.0), 13, false)
}

fn press_mods(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
}

fn press(rt: &mut Runtime<Host>, key: Key) {
    press_mods(rt, key, Mods::default());
}

fn tap(rt: &mut Runtime<Host>, path: &str) {
    let (x, y) = rt.find(path).expect(path);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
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

fn find(rt: &Runtime<Host>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .expect(key)
}

fn focused(rt: &Runtime<Host>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key)
}

fn has_a11y_btn(rt: &Runtime<Host>, label: &str) -> bool {
    rt.accessibility_tree()
        .nodes
        .iter()
        .any(|(_, n)| n.role() == Role::Button && n.label() == Some(label))
}

fn radios(rt: &Runtime<Host>, group_label: &str) -> Vec<(String, Option<Toggled>, bool)> {
    let tree = rt.accessibility_tree();
    let (_, group) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::RadioGroup && n.label() == Some(group_label))
        .expect(group_label);
    group
        .children()
        .iter()
        .map(|id| {
            let (_, ch) = tree.nodes.iter().find(|(nid, _)| nid == id).unwrap();
            assert_eq!(ch.role(), Role::RadioButton);
            (
                ch.label().unwrap_or_default().to_owned(),
                ch.toggled(),
                ch.is_disabled(),
            )
        })
        .collect()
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
fn submission_redaction_tickets_spare_wipe_labels_and_segmented_radii() {
    let req = PasswordRequest {
        needs_domain: false,
        saving_allowed: false,
        ..smb()
    };
    let mut state = MountPromptState::default();
    let _ = state.open(MountRequest::Password(req.clone()), 1);
    let form = state.password_form_mut().unwrap();
    form.domain.replace_text("TYPED");
    form.secret.replace_text("pw");
    form.remember = Remember::Permanently;
    assert_eq!(
        submission(&req, state.password_form().unwrap()),
        MountResponse::Password(Credentials {
            user: Some("ann".into()),
            domain: None,
            password: Some("pw".into()),
            remember: Remember::Never,
        })
    );
    let _ = state.open(MountRequest::Password(smb()), 1);
    state.password_form_mut().unwrap().anonymous = true;
    assert_eq!(state.submit(), Some((1, MountResponse::Anonymous)));

    let mut s = MountPromptState::default();
    assert_eq!(s.open(MountRequest::Password(smb()), 1), None);
    assert_eq!(s.open(MountRequest::Question(host_key()), 2), Some(1));
    assert_eq!(s.ticket(), Some(&2));
    assert_eq!((s.withdraw(), s.withdraw()), (Some(2), None));

    let printed = format!(
        "{:?}",
        MountResponse::Password(Credentials {
            user: Some("ann".into()),
            domain: None,
            password: Some("hunter2".into()),
            remember: Remember::ForSession,
        })
    );
    assert!(!printed.contains("hunter2") && printed.contains("<redacted>"));

    // Closed spare buffer wipes secrets; open form keeps them.
    let mut sp = MountPromptState::<u32>::default();
    sp.edit_mut(PromptField::Secret).replace_text("hunter2");
    sp.edited();
    assert_eq!(sp.spare().text, "");
    let _ = sp.open(MountRequest::Password(smb()), 1);
    sp.edit_mut(PromptField::Secret).replace_text("hunter2");
    sp.edited();
    assert_eq!(sp.password_form().unwrap().secret.text, "hunter2");

    assert!(MountLabels::retry_message(&smb()).contains("username, domain and password"));
    let luks = PasswordRequest {
        needs_password: true,
        secret: Secret::guess("Enter a passphrase to unlock the volume"),
        ..PasswordRequest::default()
    };
    assert!(MountLabels::retry_message(&luks).contains("passphrase"));
    assert_eq!(
        split("Busy\nLine 1\nLine 2\n"),
        ("Busy".into(), Some("Line 1\nLine 2".into()))
    );
    assert_eq!(split("Continue?"), ("Continue?".into(), None));
    assert!(
        ["Cancel Login", "cancel", "Don't trust", "No", "Disconnect"]
            .into_iter()
            .all(looks_like_rejection)
    );
    assert!(
        ["Log In Anyway", "Nothing", "Unmount Anyway", "Notify"]
            .into_iter()
            .all(|l| !looks_like_rejection(l))
    );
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
            actions: vec![3, 1]
        }
    );
    let sharp = Look::fallback(true).with_params(&LookParams {
        roundness: 0,
        ..LookParams::default()
    });
    let def = Look::fallback(true);
    let full = Look::fallback(true).with_params(&LookParams {
        roundness: 100,
        ..LookParams::default()
    });
    assert_eq!(
        (segmented::radii(&sharp), segmented::radii(&full)),
        ((0.0, 0.0), (6.0, 4.0))
    );
    assert!(segmented::radii(&def).0 > segmented::radii(&def).1 && segmented::radii(&def).1 > 0.0);
}

#[test]
fn password_prompt_fields_focus_reveal_segmented_anonymous_and_refusals() {
    let parts = [
        "user",
        "domain",
        "secret",
        "reveal",
        "connect-as",
        "remember",
    ];
    let shown = |rt: &Runtime<Host>| -> Vec<&str> {
        let k = keys(rt);
        parts
            .into_iter()
            .filter(|p| k.contains(&format!("m-password-{p}")))
            .collect()
    };
    assert_eq!(shown(&mount(MountRequest::Password(smb()))), parts);
    let key_only = PasswordRequest {
        needs_password: true,
        secret: Secret::Passphrase,
        ..PasswordRequest::default()
    };
    assert_eq!(
        shown(&mount(MountRequest::Password(key_only.clone()))),
        ["secret", "reveal"]
    );
    assert_eq!(
        focused(&mount(MountRequest::Password(PasswordRequest {
            default_user: String::new(),
            ..smb()
        })))
        .as_deref(),
        Some("m-password-user")
    );
    assert_eq!(
        focused(&mount(MountRequest::Password(PasswordRequest {
            needs_user: true,
            default_user: "ann".into(),
            ..PasswordRequest::default()
        })))
        .as_deref(),
        Some("m-password-primary")
    );

    let mut esc = mount(MountRequest::Password(smb()));
    press(&mut esc, Key::Escape);
    assert_eq!(esc.state.answers, [(7, MountResponse::Abort)]);

    let mut rt = mount(MountRequest::Password(smb()));
    assert_eq!(focused(&rt).as_deref(), Some("m-password-secret"));
    press(&mut rt, Key::Text("hunter2".into()));
    press(&mut rt, Key::Tab);
    let rev = find(&rt, "m-password-reveal");
    assert!(rev.focused && rev.focus_visible && has_a11y_btn(&rt, "Show password"));
    press(&mut rt, Key::Text(" ".into()));
    assert!(
        rt.state.prompt.password_form().unwrap().revealed && has_a11y_btn(&rt, "Hide password")
    );
    press(&mut rt, Key::Enter);
    assert!(!rt.state.prompt.password_form().unwrap().revealed && rt.state.answers.is_empty());
    press_mods(
        &mut rt,
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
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

    let mut pp = mount(MountRequest::Password(key_only));
    press(&mut pp, Key::Tab);
    assert!(
        focused(&pp).as_deref() == Some("m-password-reveal")
            && has_a11y_btn(&pp, "Show passphrase")
    );
    press(&mut pp, Key::Enter);
    assert!(
        pp.state.prompt.password_form().unwrap().revealed && has_a11y_btn(&pp, "Hide passphrase")
    );

    // Segmented roving, Anonymous disabling/re-enabling, and repeated refusal error node key.
    let mut seg = mount(MountRequest::Password(smb()));
    tap(&mut seg, "m-password-remember/segment2");
    assert_eq!(
        radios(&seg, "Password storage")[2],
        ("Forever".into(), Some(Toggled::True), false)
    );
    seg.update(|_, tx| tx.focus("m-password-remember/segment2", true));
    seg.frame(1.0 / 60.0);
    for (k, want) in [
        (Key::Home, Remember::Never),
        (Key::Right, Remember::ForSession),
        (Key::End, Remember::Permanently),
        (Key::Left, Remember::ForSession),
    ] {
        press(&mut seg, k);
        assert_eq!(seg.state.prompt.password_form().unwrap().remember, want);
    }
    press(&mut seg, Key::Text(" ".into()));
    press(&mut seg, Key::Enter);
    assert!(seg.state.answers.is_empty());

    tap(&mut seg, "m-password-connect-as/segment1");
    assert!(seg.state.prompt.password_form().unwrap().anonymous);
    for k in [
        "m-password-user",
        "m-password-domain",
        "m-password-secret",
        "m-password-reveal",
    ] {
        assert!(!find(&seg, k).focusable);
    }
    assert!(
        find(&seg, "m-password-primary").focusable
            && radios(&seg, "Password storage")
                .iter()
                .all(|(_, _, dis)| *dis)
    );
    tap(&mut seg, "m-password-remember/segment2");
    assert_eq!(
        seg.state.prompt.password_form().unwrap().remember,
        Remember::ForSession
    );

    tap(&mut seg, "m-password-connect-as/segment0");
    assert!(
        radios(&seg, "Password storage")
            .iter()
            .all(|(_, _, dis)| !*dis)
    );
    tap(&mut seg, "m-password-primary");
    assert!(
        matches!(seg.state.answers.last(), Some((7, MountResponse::Password(c))) if c.remember == Remember::ForSession)
    );

    let refused = || {
        let r = smb();
        MountRequest::Password(PasswordRequest {
            error: Some(MountLabels::retry_message(&r)),
            ..r
        })
    };
    let mut er = mount(refused());
    let errs = |rt: &Runtime<Host>| {
        keys(rt)
            .into_iter()
            .filter(|k| k.starts_with("m-password-error-"))
            .collect::<Vec<_>>()
    };
    let first = errs(&er);
    er.update(|s, _| {
        let _ = s.prompt.open(refused(), 8);
    });
    er.frame(1.0 / 60.0);
    assert!(first.len() == 1 && errs(&er).len() == 1 && first != errs(&er));
}

#[test]
fn question_processes_and_body_scroll_margin_lifecycle() {
    // Question focuses declining choice; non-declining focuses Close and aborts.
    let mut q = mount(MountRequest::Question(host_key()));
    assert_eq!(focused(&q).as_deref(), Some("m-question-secondary"));
    press(&mut q, Key::Enter);
    assert_eq!(q.state.answers, [(7, MountResponse::Choice(1))]);

    let de = QuestionRequest {
        choices: vec![
            Choice::new("Trotzdem anmelden"),
            Choice::new("Anmeldung abbrechen"),
        ],
        ..host_key()
    };
    let mut qde = mount(MountRequest::Question(de));
    assert_eq!(focused(&qde).as_deref(), Some("m-question-close"));
    press(&mut qde, Key::Enter);
    assert_eq!(qde.state.answers, [(7, MountResponse::Abort)]);

    // Processes: update_processes in-place, empty list omits container, End process & Escape/primary.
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
    let mut st = MountPromptState::<u32>::default();
    assert!(!st.update_processes(busy(&[10])));
    let _ = st.open(MountRequest::Question(host_key()), 1);
    assert!(!st.update_processes(busy(&[10])));

    let mut pr = mount(MountRequest::Processes(busy(&[10, 11])));
    assert_eq!(focused(&pr).as_deref(), Some("m-processes-secondary"));
    pr.update(|s, _| assert!(s.prompt.update_processes(busy(&[11]))));
    pr.frame(1.0 / 60.0);
    pr.frame(1.0 / 60.0);
    let ks = keys(&pr);
    assert!(
        !ks.contains(&"m-processes-process-10".into())
            && ks.contains(&"m-processes-process-11".into())
    );
    assert_eq!(
        (pr.state.prompt.ticket(), focused(&pr).as_deref()),
        (Some(&7), Some("m-processes-secondary"))
    );
    pr.update(|s, _| assert!(s.prompt.update_processes(busy(&[]))));
    pr.frame(1.0 / 60.0);
    assert!(
        !keys(&pr).contains(&"m-processes-list".into())
            && keys(&pr).contains(&"m-processes-dialog".into())
    );

    let mut rt = mount_opts(
        MountRequest::Processes(busy(&[101, 202])),
        (800.0, 700.0),
        48,
        false,
    );
    tap(&mut rt, "m-processes-end-101");
    assert!(rt.state.ended == [101] && rt.state.prompt.is_open());
    rt.update(|_, tx| tx.focus("m-processes-end-202", true));
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Text(" ".into()));
    assert!(rt.state.ended == [101, 202, 202] && rt.state.answers.is_empty());
    press(&mut rt, Key::Escape);
    assert_eq!(rt.state.answers, [(7, MountResponse::Abort)]);
    rt.update(|s, _| {
        let _ = s.prompt.open(MountRequest::Processes(busy(&[101])), 9);
    });
    rt.frame(0.0);
    rt.frame(0.3);
    tap(&mut rt, "m-processes-primary");
    assert_eq!(
        rt.state.answers,
        [(7, MountResponse::Abort), (9, MountResponse::Choice(0))]
    );

    // Body scrollbar hidden when fitting; overflows at 420x300 with thumb drag + Tab/Shift+Tab scroll-margin.
    let mut tall = smb();
    tall.error = Some(MountLabels::retry_message(&tall));
    let fit = mount_opts(
        MountRequest::Password(tall.clone()),
        (800.0, 700.0),
        13,
        true,
    );
    assert_eq!(find(&fit, "m-password-body-scrollbar").opacity, 0.0);

    let mut dr = mount_opts(
        MountRequest::Password(tall.clone()),
        (420.0, 300.0),
        13,
        true,
    );
    let (rem0, bar) = (
        find(&dr, "m-password-remember"),
        find(&dr, "m-password-body-scrollbar"),
    );
    let thumb = dr
        .elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && e.key.as_deref() == Some("thumb")
                && e.path.contains("m-password-body-scrollbar")
        })
        .unwrap();
    assert!(rem0.visible[3] < 0.5 && bar.opacity > 0.99 && thumb.rect[3] < bar.rect[3]);
    let dx = bar.rect[0] + bar.rect[2] * 0.5;
    dr.pointer_move(dx, thumb.rect[1] + thumb.rect[3] * 0.5);
    dr.pointer_down(dx, thumb.rect[1] + thumb.rect[3] * 0.5);
    dr.frame(1.0 / 60.0);
    dr.pointer_move(dx, bar.rect[1] + bar.rect[3]);
    dr.frame(1.0 / 60.0);
    dr.pointer_up(dx, bar.rect[1] + bar.rect[3]);
    for _ in 0..5 {
        dr.frame(1.0 / 60.0);
    }
    let (body, rem) = (
        find(&dr, "m-password-body"),
        find(&dr, "m-password-remember"),
    );
    assert!(
        rem.visible[3] >= rem.rect[3] - 0.5
            && rem.rect[1] + rem.rect[3] < body.rect[1] + body.rect[3] - 0.5
    );
    tap(&mut dr, "m-password-remember/segment2");
    assert_eq!(
        dr.state.prompt.password_form().unwrap().remember,
        Remember::Permanently
    );

    let mut tr = mount_opts(MountRequest::Password(tall), (420.0, 300.0), 13, true);
    press(&mut tr, Key::Tab);
    press(&mut tr, Key::Tab);
    for _ in 0..10 {
        tr.frame(1.0 / 60.0);
    }
    let (body, rem) = (
        find(&tr, "m-password-body"),
        find(&tr, "m-password-remember"),
    );
    assert!(
        rem.visible[3] >= rem.rect[3] - 0.5
            && rem.rect[1] + rem.rect[3] < body.rect[1] + body.rect[3] - 0.5
    );
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    for _ in 0..5 {
        press_mods(&mut tr, Key::Tab, shift);
    }
    for _ in 0..10 {
        tr.frame(1.0 / 60.0);
    }
    let (ca, body) = (
        find(&tr, "m-password-connect-as"),
        find(&tr, "m-password-body"),
    );
    assert!(ca.visible[3] >= ca.rect[3] - 0.5 && ca.rect[1] > body.rect[1] + 0.5);
}
