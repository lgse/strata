// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_components::progress_dock::Notice;
use strata_desktop::{
    keys::{
        Modifiers,
        bindings::{TEXT_LARGER, TEXT_RESET, TEXT_SMALLER},
    },
    settings::TextSize,
};

use crate::{
    App,
    commands::{Action, Keys, Outcome, Stage},
    shell,
};

const SIZE_NOTICE_DURATION: f64 = 1.2;

pub(crate) const LARGER: Action<App> = Action::new("text-larger", |app, _, tx| {
    set_with_notice(app, |size| size.stepped(1), tx)
})
.command(TEXT_LARGER)
.keys(&[Keys::at(
    Stage::ZoomShortcut,
    &[TEXT_LARGER.ignoring(Modifiers::empty())],
)]);

pub(crate) const SMALLER: Action<App> = Action::new("text-smaller", |app, _, tx| {
    set_with_notice(app, |size| size.stepped(-1), tx)
})
.command(TEXT_SMALLER)
.keys(&[Keys::at(
    Stage::ZoomShortcut,
    &[TEXT_SMALLER.ignoring(Modifiers::empty())],
)]);

pub(crate) const RESET: Action<App> = Action::new("text-reset", |app, _, tx| {
    set_with_notice(app, |_| TextSize::default(), tx)
})
.command(TEXT_RESET)
.keys(&[Keys::at(
    Stage::ZoomShortcut,
    &[TEXT_RESET.ignoring(Modifiers::empty())],
)]);

pub(crate) fn step(app: &mut App, steps: i32, tx: &mut Tx) {
    set_with_notice(app, |size| size.stepped(steps), tx);
}

pub(super) fn step_silent(app: &mut App, steps: i32) {
    apply(app, |size| size.stepped(steps));
}

pub(super) fn reset_silent(app: &mut App) {
    apply(app, |_| TextSize::default());
}

fn apply(app: &mut App, to: impl FnOnce(TextSize) -> TextSize) -> TextSize {
    crate::tenxer::cancel_chord(app);
    let size = to(shell::preferences(app).text_size);
    shell::saved(app).change(|settings| settings.text_size = size);
    shell::follow_look(app);
    size
}

fn set_with_notice(app: &mut App, to: impl FnOnce(TextSize) -> TextSize, tx: &mut Tx) -> Outcome {
    let size = apply(app, to);
    let notice =
        Notice::new(rust_i18n::t!("Text size: %{size}px", size = size.root_font_px()).into_owned())
            .status()
            .shown_for(SIZE_NOTICE_DURATION);
    crate::transfer::show_notice(app, notice, tx);
    Outcome::Ran
}
