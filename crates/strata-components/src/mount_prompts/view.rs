// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{El, KeyEvent, LiveRegion, TextEdit, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::labels::MountLabels;
use super::request::{
    Choice, MountResponse, ProcessesRequest, PromptField, QuestionKind, QuestionRequest, Remember,
    Secret,
};
use super::segmented::{self, SegmentedSpec};
use super::state::{MountPromptState, PasswordPrompt, Prompt};
use crate::contract::Point;
use crate::dialog::form::{self, EntryState};
use crate::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone};
use crate::filter_bar::field::{self, Handlers, Spec};

/// The password prompt's width: `.action-dialog.wide`'s 520 px inside its 1 px border.
pub const PASSWORD_WIDTH: f32 = 522.0;
/// GTK's `.authentication-fields` box and the label-over-control groups inside and around it.
const FIELDS_GAP: f32 = 10.0;
const FIELD_GROUP_GAP: f32 = 5.0;
const CONNECT_AS_GAP: f32 = 7.0;
const STORAGE_GAP: f32 = 5.0;
const FIELD_INNER_GAP: f32 = 4.0;
const ERROR_RADIUS: f32 = 5.0;

type Get<S, T> = Rc<dyn for<'a> Fn(&'a S) -> &'a MountPromptState<T>>;
type GetMut<S, T> = Rc<dyn for<'a> Fn(&'a mut S) -> &'a mut MountPromptState<T>>;
type Answer<S, T> = Rc<dyn Fn(&mut S, T, MountResponse)>;
type Respond<S> = Rc<dyn Fn(&mut S, MountResponse)>;
type EndProcess<S> = Rc<dyn Fn(&mut S, u32)>;
type FieldMenu<S> = Rc<dyn Fn(&mut S, PromptField, Point, &mut Tx)>;

pub struct MountPrompts<S, T> {
    key: String,
    get: Get<S, T>,
    get_mut: GetMut<S, T>,
    on_answer: Answer<S, T>,
    labels: Rc<MountLabels>,
    stacked: bool,
    reduced_motion: bool,
    on_end_process: Option<EndProcess<S>>,
    on_field_menu: Option<FieldMenu<S>>,
}

impl<S, T> Clone for MountPrompts<S, T> {
    fn clone(&self) -> Self {
        MountPrompts {
            key: self.key.clone(),
            get: self.get.clone(),
            get_mut: self.get_mut.clone(),
            on_answer: self.on_answer.clone(),
            labels: self.labels.clone(),
            stacked: self.stacked,
            reduced_motion: self.reduced_motion,
            on_end_process: self.on_end_process.clone(),
            on_field_menu: self.on_field_menu.clone(),
        }
    }
}

impl<S: 'static, T: 'static> MountPrompts<S, T> {
    pub fn new(
        key: impl Into<String>,
        get: impl for<'a> Fn(&'a S) -> &'a MountPromptState<T> + 'static,
        get_mut: impl for<'a> Fn(&'a mut S) -> &'a mut MountPromptState<T> + 'static,
        on_answer: impl Fn(&mut S, T, MountResponse) + 'static,
    ) -> Self {
        MountPrompts {
            key: key.into(),
            get: Rc::new(get),
            get_mut: Rc::new(get_mut),
            on_answer: Rc::new(on_answer),
            labels: Rc::new(MountLabels::default()),
            stacked: false,
            reduced_motion: false,
            on_end_process: None,
            on_field_menu: None,
        }
    }

    pub fn labels(mut self, labels: MountLabels) -> Self {
        self.labels = Rc::new(labels);
        self
    }

    pub fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn on_end_process(mut self, f: impl Fn(&mut S, u32) + 'static) -> Self {
        self.on_end_process = Some(Rc::new(f));
        self
    }

    pub fn on_field_menu(
        mut self,
        f: impl Fn(&mut S, PromptField, Point, &mut Tx) + 'static,
    ) -> Self {
        self.on_field_menu = Some(Rc::new(f));
        self
    }

    /// Pushes the prompt onto `layer`, the overlays `rune_kit::root` mounts, while one is open.
    pub fn build(&self, look: &Look, s: &S, layer: &mut Vec<El>) {
        let st = (self.get)(s);
        match st.prompt() {
            None => {}
            Some(Prompt::Password(p)) => self.password(look, p, st.attempt(), layer),
            Some(Prompt::Question(q)) => self.question(look, q, layer),
            Some(Prompt::Processes(p)) => self.processes(look, p, layer),
        }
    }

    /// Closes the prompt with an answer and hands it to the host.
    fn respond(&self) -> Respond<S> {
        let (get_mut, on_answer) = (self.get_mut.clone(), self.on_answer.clone());
        Rc::new(move |s: &mut S, r: MountResponse| {
            if let Some((ticket, r)) = get_mut(s).answer(r) {
                on_answer(s, ticket, r);
            }
        })
    }

    fn abort(&self) -> impl Fn(&mut S) + 'static {
        let respond = self.respond();
        move |s: &mut S| respond(s, MountResponse::Abort)
    }

    fn password(&self, look: &Look, p: &PasswordPrompt, attempt: u64, layer: &mut Vec<El>) {
        let (l, r, f) = (&*self.labels, &p.request, &p.form);
        let dk = format!("{}-password", self.key);
        let title = match r.secret {
            Secret::Password => &l.sign_in_title,
            Secret::Passphrase => &l.passphrase_title,
        };
        let mut d = StrataDialog::new(dk.clone(), title.clone(), self.abort())
            .open(true)
            .subtitle(l.sign_in_subtitle.clone())
            .icon(IconName::Key)
            .width(PASSWORD_WIDTH)
            .blocking(f.typed())
            .stacked(self.stacked)
            .reduced_motion(self.reduced_motion)
            .close_label(l.close.clone());
        if !r.message.trim().is_empty() {
            d = d.message(r.message.clone());
        }
        if let Some(error) = &r.error {
            d = d.child(error_banner(look, format!("{dk}-error-{attempt}"), error));
        }
        let off = f.anonymous && r.anonymous_allowed;
        if r.anonymous_allowed {
            let get_mut = self.get_mut.clone();
            let pick = segmented::build(
                look,
                SegmentedSpec {
                    key: format!("{dk}-connect-as"),
                    group_label: l.connect_as.clone(),
                    labels: &[l.registered.as_str(), l.anonymous.as_str()],
                    selected: usize::from(f.anonymous),
                    disabled: false,
                },
                move |s: &mut S, i: usize, _tx: &mut Tx| {
                    if let Some(form) = get_mut(s).password_form_mut() {
                        form.anonymous = i == 1;
                    }
                },
            );
            d = d.child(group(look, &l.connect_as, CONNECT_AS_GAP, pick));
        }
        let mut fields = col().w_full().gap(FIELDS_GAP);
        if r.needs_user {
            fields = fields.child(self.field(
                look,
                &dk,
                PromptField::User,
                &l.username,
                &f.user,
                off,
                None,
            ));
        }
        if r.needs_domain {
            fields = fields.child(self.field(
                look,
                &dk,
                PromptField::Domain,
                &l.domain,
                &f.domain,
                off,
                None,
            ));
        }
        if r.needs_password {
            let reveal = match (r.secret, f.revealed) {
                (Secret::Password, false) => &l.show_password,
                (Secret::Password, true) => &l.hide_password,
                (Secret::Passphrase, false) => &l.show_passphrase,
                (Secret::Passphrase, true) => &l.hide_passphrase,
            };
            let secret = l.secret(r.secret);
            fields = fields.child(self.field(
                look,
                &dk,
                PromptField::Secret,
                secret,
                &f.secret,
                off,
                Some((f.revealed, reveal.as_str())),
            ));
        }
        if r.needs_user || r.needs_domain || r.needs_password {
            d = d.child(fields);
        }
        if r.saving_allowed {
            let get_mut = self.get_mut.clone();
            let pick = segmented::build(
                look,
                SegmentedSpec {
                    key: format!("{dk}-remember"),
                    group_label: l.storage.clone(),
                    labels: &[l.never.as_str(), l.session.as_str(), l.forever.as_str()],
                    selected: f.remember.index(),
                    disabled: off,
                },
                move |s: &mut S, i: usize, _tx: &mut Tx| {
                    if let Some(form) = get_mut(s).password_form_mut() {
                        form.remember = Remember::ALL.get(i).copied().unwrap_or_default();
                    }
                },
            );
            d = d.child(group(look, &l.storage, STORAGE_GAP, pick));
        }
        // Strata's `focus_first`: a field the form focused, else Connect.
        let on_field = (r.needs_user && r.default_user.is_empty()) || r.needs_password;
        let submit = {
            let (get_mut, on_answer) = (self.get_mut.clone(), self.on_answer.clone());
            move |s: &mut S| {
                if let Some((ticket, r)) = get_mut(s).submit() {
                    on_answer(s, ticket, r);
                }
            }
        };
        d.secondary(l.cancel.clone(), self.abort())
            .primary(l.connect.clone(), submit)
            .initial_focus(if on_field {
                Focus::First
            } else {
                Focus::Primary
            })
            .build(look, layer);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one call per field, all of it the field's"
    )]
    fn field(
        &self,
        look: &Look,
        dk: &str,
        which: PromptField,
        label: &str,
        edit: &TextEdit,
        disabled: bool,
        reveal: Option<(bool, &str)>,
    ) -> El {
        let kit = &look.kit;
        let part = match which {
            PromptField::User => "user",
            PromptField::Domain => "domain",
            PromptField::Secret => "secret",
        };
        let key = format!("{dk}-{part}");
        let (get_mut, after) = (self.get_mut.clone(), self.get_mut.clone());
        let menu: Option<field::MenuFn<S>> = self.on_field_menu.as_ref().map(|f| {
            let f = f.clone();
            Rc::new(move |s: &mut S, p: Point, tx: &mut Tx| f(s, which, p, tx)) as field::MenuFn<S>
        });
        let handlers = Handlers {
            edit: Rc::new(move |s: &mut S| get_mut(s).edit_mut(which)),
            key: Rc::new(|_: &mut S, _: &KeyEvent, _: &mut Tx| false),
            change: Rc::new(move |s: &mut S, _: &mut Tx| after(s).edited()),
            menu,
        };
        let spec = Spec {
            key: &key,
            label,
            placeholder: None,
            description: None,
            invalid: false,
            font: form::entry_font(look),
        };
        let mut input = field::input(look, edit, &spec, &handlers)
            .caret(kit.c.bg_accent, kit.c.bg_accent)
            .selection_style(form::entry_selection(look));
        if disabled {
            input = input.color(kit.c.text_muted).disabled(true);
        }
        if let Some((revealed, _)) = reveal {
            input = input.revealed(revealed);
        }
        let mut inner = row()
            .key(format!("{key}-frame"))
            .gap(FIELD_INNER_GAP)
            .items_center()
            .min_w(0.0)
            .child(input);
        if let Some((revealed, name)) = reveal {
            inner = inner.child(self.reveal_button(look, dk, revealed, name, disabled));
        }
        let state = EntryState {
            focused: edit.focused && !disabled,
            invalid: false,
            disabled,
        };
        group(
            look,
            label,
            FIELD_GROUP_GAP,
            form::entry_frame(look, inner, state),
        )
    }

    fn reveal_button(
        &self,
        look: &Look,
        dk: &str,
        revealed: bool,
        name: &str,
        disabled: bool,
    ) -> El {
        let get_mut = self.get_mut.clone();
        IconButton::new(look.icon(if revealed {
            IconName::EyeOff
        } else {
            IconName::Eye
        }))
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(name.to_owned())
        .disabled(disabled)
        .on_press(move |s: &mut S| {
            if let Some(form) = get_mut(s).password_form_mut() {
                form.revealed = !form.revealed;
            }
        })
        .build(&look.kit)
        .focus_ring(2.0, 0.0, look.kit.c.border_focus)
        .press_on_return()
        .key(format!("{dk}-reveal"))
    }

    fn question(&self, look: &Look, q: &QuestionRequest, layer: &mut Vec<El>) {
        let l = &*self.labels;
        let dk = format!("{}-question", self.key);
        let warning = |[title, subtitle, warning]: [&String; 3], icon| {
            StrataDialog::new(dk.clone(), title.clone(), self.abort())
                .subtitle(subtitle.clone())
                .icon(icon)
                .icon_tone(Tone::Danger)
                .message(q.message.clone())
                .message(warning.clone())
        };
        let mut d = match q.kind {
            QuestionKind::HostKey => warning(
                [&l.host_key_title, &l.host_key_subtitle, &l.host_key_warning],
                IconName::Warning,
            ),
            QuestionKind::Certificate => warning(
                [
                    &l.certificate_title,
                    &l.certificate_subtitle,
                    &l.certificate_warning,
                ],
                IconName::Warning,
            ),
            QuestionKind::PlaintextTransport => warning(
                [
                    &l.plaintext_title,
                    &l.plaintext_subtitle,
                    &l.plaintext_warning,
                ],
                IconName::Unlock,
            ),
            QuestionKind::Plain => {
                let (title, rest) = split(&q.message);
                let d = StrataDialog::new(dk, title, self.abort()).icon(IconName::Help);
                match rest {
                    Some(rest) => d.message(rest),
                    None => d,
                }
            }
        };
        d = d.width(MESSAGE_WIDTH);
        let confirms = q.kind != QuestionKind::Plain;
        self.choices(d, &q.choices, confirms).build(look, layer);
    }

    fn processes(&self, look: &Look, p: &ProcessesRequest, layer: &mut Vec<El>) {
        let (l, kit, space) = (&*self.labels, &look.kit, look.space);
        let dk = format!("{}-processes", self.key);
        let (title, rest) = split(&p.message);
        let mut d = StrataDialog::new(dk.clone(), title, self.abort())
            .icon(IconName::Warning)
            .tone(Tone::Danger)
            .width(MESSAGE_WIDTH);
        if let Some(rest) = rest {
            d = d.message(rest);
        }
        let n = p.processes.len();
        let rows = p.processes.iter().enumerate().map(|(i, proc)| {
            let detail = match &proc.command {
                Some(cmd) => format!("{} {} · {cmd}", l.pid, proc.pid),
                None => format!("{} {}", l.pid, proc.pid),
            };
            let mut item = row()
                // Keyed by pid, so a shorter list from the backend keeps each row's focus.
                .key(format!("{dk}-process-{}", proc.pid))
                .role("listitem")
                .label(proc.name.clone())
                .description(detail.clone())
                .position_in_set(i + 1, n)
                .w_full()
                .items_center()
                .gap(space.md)
                .px(space.md)
                .py(space.sm)
                .radius(kit.radius.md)
                .fill(kit.c.layer_02)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(
                            text(proc.name.clone())
                                .font(kit.ty.ui)
                                .color(kit.c.text_base)
                                .truncate()
                                .a11y_hidden(),
                        )
                        .child(
                            text(detail)
                                .font(kit.ty.small)
                                .color(kit.c.text_muted)
                                .truncate()
                                .a11y_hidden(),
                        ),
                );
            if let Some(end) = &self.on_end_process {
                let (end, pid) = (end.clone(), proc.pid);
                item = item.child(
                    Button::new(l.end_process.clone())
                        .variant(ButtonVariant::Neutral)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut S| end(s, pid))
                        .build(kit)
                        .key(format!("{dk}-end-{}", proc.pid)),
                );
            }
            item
        });
        if !p.processes.is_empty() {
            d = d.child(
                col()
                    .key(format!("{dk}-list"))
                    .role("list")
                    .label(l.processes.clone())
                    .w_full()
                    .gap(space.xs)
                    .children(rows),
            );
        }
        self.choices(d, &p.choices, false).build(look, layer);
    }

    /// `confirms` starts focus on the accepting choice, once a rejecting one is known.
    fn choices(&self, d: StrataDialog<S>, choices: &[Choice], confirms: bool) -> StrataDialog<S> {
        let l = &*self.labels;
        let plan = footer(choices);
        let choose = |i: usize| {
            let respond = self.respond();
            move |s: &mut S| respond(s, MountResponse::Choice(i))
        };
        let mut d = d
            .open(true)
            .blocking(true)
            .stacked(self.stacked)
            .reduced_motion(self.reduced_motion)
            .close_label(l.close.clone())
            .default_button(false);
        for &i in &plan.actions {
            d = d.action(&format!("choice-{i}"), choices[i].label.clone(), choose(i));
        }
        if let Some(i) = plan.secondary {
            d = d.secondary(choices[i].label.clone(), choose(i));
        }
        if let Some(i) = plan.primary {
            d = d.primary(choices[i].label.clone(), choose(i));
        }
        d.initial_focus(match (plan.primary, plan.secondary) {
            (Some(_), Some(_)) if confirms => Focus::Primary,
            (_, Some(_)) => Focus::Secondary,
            _ => Focus::Close,
        })
    }
}

/// Where each choice sits in the footer, by its index in the request.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Footer {
    pub primary: Option<usize>,
    pub secondary: Option<usize>,
    pub actions: Vec<usize>,
}

pub(crate) fn footer(choices: &[Choice]) -> Footer {
    let primary = choices.iter().position(|c| !c.rejects);
    let secondary = choices.iter().position(|c| c.rejects);
    let mut actions: Vec<usize> = (0..choices.len())
        .filter(|&i| Some(i) != primary && Some(i) != secondary)
        .collect();
    actions.sort_by_key(|&i| !choices[i].rejects);
    Footer {
        primary,
        secondary,
        actions,
    }
}

pub(crate) fn split(message: &str) -> (String, Option<String>) {
    let message = message.trim();
    match message.split_once('\n') {
        Some((title, rest)) if !rest.trim().is_empty() => {
            (title.trim().to_owned(), Some(rest.trim().to_owned()))
        }
        Some((title, _)) => (title.trim().to_owned(), None),
        None => (message.to_owned(), None),
    }
}

/// A control under its visible label, `gap` apart. The control carries the name, so the
/// label is hidden.
fn group(look: &Look, label: &str, gap: f32, control: El) -> El {
    col()
        .w_full()
        .gap(gap)
        .child(form::field_label(look, label.to_owned()).a11y_hidden())
        .child(control)
}

fn error_banner(look: &Look, key: String, error: &str) -> El {
    let kit = &look.kit;
    let danger = kit.c.danger.fg;
    text(error.to_owned())
        // A new node per refusal, so a second one is heard as well.
        .key(key)
        .w_full()
        .px(9.0)
        .py(7.0)
        .radius(look.round(ERROR_RADIUS))
        .fill(kit.alpha(danger, danger.a * 0.10))
        .border(1.0, kit.alpha(danger, danger.a * 0.50))
        .border_layout()
        .font(form::font(look, 0.82))
        .color(danger)
        .wrap()
        .live_region(LiveRegion::Polite)
}
