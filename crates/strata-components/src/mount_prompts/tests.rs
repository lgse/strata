// SPDX-License-Identifier: MIT

use rune::rune_a11y::{Role, Toggled};
use rune::{Cx, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::{Look, LookParams};

use super::state::submission;
use super::view::{Footer, footer};
use super::*;

#[derive(Default)]
struct Host {
    prompt: MountPromptState<u32>,
    answers: Vec<(u32, MountResponse)>,
    ended: Vec<u32>,
}

fn mount_opts(req: MountRequest, vp: (f32, f32), settle: bool) -> Runtime<Host> {
    let mut host = Host::default();
    assert!(host.prompt.open(req, 7).is_none());
    let mut rt = Runtime::new(
        host,
        |s: &Host, _: &mut Cx<Host>| {
            let look = Look::fallback(false).with_params(&LookParams {
                text_size: 13,
                ..Default::default()
            });
            let mut layer = Vec::new();
            MountPrompts::new(
                "m",
                |s: &Host| &s.prompt,
                |s: &mut Host| &mut s.prompt,
                |s: &mut Host, t, a| s.answers.push((t, a)),
            )
            .on_end_process(|s: &mut Host, pid| s.ended.push(pid))
            .build(&look, s, &mut layer);
            rune_kit::root(col(), layer)
        },
        vp,
        Env::new(false, 1.0),
    );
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
    mount_opts(req, (800.0, 700.0), false)
}
fn press_m(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
}
fn press(rt: &mut Runtime<Host>, key: Key) {
    press_m(rt, key, Mods::default());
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
fn find(rt: &Runtime<Host>, k: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .expect(k)
}
fn focused(rt: &Runtime<Host>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key)
}
fn has_btn(rt: &Runtime<Host>, label: &str) -> bool {
    rt.accessibility_tree()
        .nodes
        .iter()
        .any(|(_, n)| n.role() == Role::Button && n.label() == Some(label))
}
fn radios(rt: &Runtime<Host>, group: &str) -> Vec<(String, Option<Toggled>, bool)> {
    let t = rt.accessibility_tree();
    let (_, g) = t
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::RadioGroup && n.label() == Some(group))
        .expect(group);
    g.children()
        .iter()
        .map(|id| {
            let (_, ch) = t.nodes.iter().find(|(nid, _)| nid == id).unwrap();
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
        kind: QuestionKind::HostKey,
    }
}

#[test]
fn submission_redaction_tickets_spare_wipe_and_footer() {
    let req = PasswordRequest {
        needs_domain: false,
        saving_allowed: false,
        ..smb()
    };
    let mut s = MountPromptState::default();
    let _ = s.open(MountRequest::Password(req.clone()), 1);
    let f = s.password_form_mut().unwrap();
    f.domain.replace_text("TYPED");
    f.secret.replace_text("pw");
    f.remember = Remember::Permanently;
    assert_eq!(
        submission(&req, s.password_form().unwrap()),
        MountResponse::Password(Credentials {
            user: Some("ann".into()),
            domain: None,
            password: Some("pw".into()),
            remember: Remember::Never
        })
    );
    let _ = s.open(MountRequest::Password(smb()), 1);
    s.password_form_mut().unwrap().anonymous = true;
    assert_eq!(s.submit(), Some((1, MountResponse::Anonymous)));
    assert_eq!(s.open(MountRequest::Question(host_key()), 2), None);
    assert_eq!(s.ticket(), Some(&2));
    assert_eq!((s.withdraw(), s.withdraw()), (Some(2), None));

    let printed = format!(
        "{:?}",
        MountResponse::Password(Credentials {
            user: Some("ann".into()),
            domain: None,
            password: Some("hunter2".into()),
            remember: Remember::ForSession
        })
    );
    assert!(!printed.contains("hunter2") && printed.contains("<redacted>"));

    let mut sp = MountPromptState::<u32>::default();
    sp.edit_mut(PromptField::Secret).replace_text("hunter2");
    sp.edited();
    assert_eq!(sp.spare().text, "");
    let _ = sp.open(MountRequest::Password(smb()), 1);
    sp.edit_mut(PromptField::Secret).replace_text("hunter2");
    sp.edited();
    assert_eq!(sp.password_form().unwrap().secret.text, "hunter2");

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
}

#[test]
fn password_prompt_focus_reveal_segmented_anonymous_and_refusals() {
    assert_eq!(
        focused(&mount(MountRequest::Password(PasswordRequest {
            default_user: String::new(),
            ..smb()
        })))
        .as_deref(),
        Some("m-password-user")
    );
    let mut esc = mount(MountRequest::Password(smb()));
    press(&mut esc, Key::Escape);
    assert_eq!(esc.state.answers, [(7, MountResponse::Abort)]);

    let mut rt = mount(MountRequest::Password(smb()));
    assert_eq!(focused(&rt).as_deref(), Some("m-password-secret"));
    press(&mut rt, Key::Text("hunter2".into()));
    press(&mut rt, Key::Tab);
    let rev = find(&rt, "m-password-reveal");
    assert!(rev.focused && rev.focus_visible && has_btn(&rt, "Show password"));
    press(&mut rt, Key::Text(" ".into()));
    assert!(rt.state.prompt.password_form().unwrap().revealed && has_btn(&rt, "Hide password"));
    press(&mut rt, Key::Enter);
    assert!(!rt.state.prompt.password_form().unwrap().revealed && rt.state.answers.is_empty());
    press_m(
        &mut rt,
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    press(&mut rt, Key::Enter);
    assert!(
        matches!(rt.state.answers.last(), Some((7, MountResponse::Password(c))) if c.password.as_deref() == Some("hunter2"))
    );

    // Segmented roving, Anonymous disable/re-enable, repeated refusal error key.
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
    tap(&mut seg, "m-password-connect-as/segment1");
    assert!(
        seg.state.prompt.password_form().unwrap().anonymous
            && !find(&seg, "m-password-secret").focusable
            && radios(&seg, "Password storage").iter().all(|(_, _, d)| *d)
    );
    tap(&mut seg, "m-password-remember/segment2");
    assert_eq!(
        seg.state.prompt.password_form().unwrap().remember,
        Remember::ForSession
    );
    tap(&mut seg, "m-password-connect-as/segment0");
    assert!(radios(&seg, "Password storage").iter().all(|(_, _, d)| !*d));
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
fn question_processes_and_body_scroll_margin() {
    for (kind, focus, enter) in [
        (QuestionKind::HostKey, "m-question-primary", 0),
        (QuestionKind::Certificate, "m-question-primary", 0),
        (QuestionKind::PlaintextTransport, "m-question-primary", 0),
        (QuestionKind::Plain, "m-question-secondary", 1),
    ] {
        let mut q = mount(MountRequest::Question(QuestionRequest {
            kind,
            ..host_key()
        }));
        assert_eq!(focused(&q).as_deref(), Some(focus), "{kind:?}");
        press(&mut q, Key::Enter);
        assert_eq!(
            q.state.answers,
            [(7, MountResponse::Choice(enter))],
            "{kind:?}"
        );
    }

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

    // Processes: update_processes in-place, empty list omits container, End process & Escape.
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
    let mut pr = mount(MountRequest::Processes(busy(&[10, 11])));
    assert_eq!(focused(&pr).as_deref(), Some("m-processes-secondary"));
    pr.update(|s, _| assert!(s.prompt.update_processes(busy(&[11]))));
    pr.frame(1.0 / 60.0);
    pr.frame(1.0 / 60.0);
    assert!(
        !keys(&pr).contains(&"m-processes-process-10".into())
            && focused(&pr).as_deref() == Some("m-processes-secondary")
    );
    tap(&mut pr, "m-processes-end-11");
    assert!(pr.state.ended == [11] && pr.state.prompt.is_open());
    pr.update(|s, _| assert!(s.prompt.update_processes(busy(&[]))));
    pr.frame(1.0 / 60.0);
    assert!(!keys(&pr).contains(&"m-processes-list".into()));
    press(&mut pr, Key::Escape);
    assert_eq!(pr.state.answers, [(7, MountResponse::Abort)]);

    // Body scrollbar hides when fitting; overflows at 420x300 with Tab/Shift+Tab scroll-margin & thumb drag.
    let mut tall = smb();
    tall.error = Some(MountLabels::retry_message(&tall));
    assert_eq!(
        find(
            &mount_opts(MountRequest::Password(tall.clone()), (800.0, 700.0), true),
            "m-password-body-scrollbar"
        )
        .opacity,
        0.0
    );

    let mut tr = mount_opts(MountRequest::Password(tall), (420.0, 300.0), true);
    let bar = find(&tr, "m-password-body-scrollbar");
    assert!(find(&tr, "m-password-remember").visible[3] < 0.5 && bar.opacity > 0.99);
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
        press_m(&mut tr, Key::Tab, shift);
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
