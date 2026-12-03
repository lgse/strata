// SPDX-License-Identifier: MIT

use rune::{El, KeyEvent, TextStyle, Tx, text};
use rune_kit::{Button, ButtonVariant};
use strata_core::i18n::tr;
use strata_desktop::keys::{
    Active, Binding, Command, Key, KeyPress, Map,
    bindings::BACKSPACE,
    conflicts::{self, Severity},
};

use super::{
    messages::{key_label, message},
    policy,
    rows::RowKeys,
};
use crate::{
    App, buttons, commands,
    settings_dialog::controls::{action_surface, form_button},
    shell,
};

pub(super) struct Capturing {
    map: Map,
    command: Command,
    /// What the checker said of the last key it refused, and that key.
    refused: Vec<String>,
    pressed: Option<Binding>,
    held: bool,
}

impl Capturing {
    fn is(&self, map: Map, command: Command) -> bool {
        self.map == map && self.command == command
    }
}

/// What the capture says of the last key it refused on this row.
pub(super) fn refusals(app: &App, map: Map, command: Command) -> &[String] {
    match &app.settings_dialog.keyboard.capture {
        Some(capturing) if capturing.is(map, command) => &capturing.refused,
        _ => &[],
    }
}

/// The row's Add button, or while it captures, the capture's button and Cancel.
pub(super) fn controls(
    app: &App,
    (map, command): (Map, Command),
    keys: &RowKeys,
    action: &str,
) -> Vec<El> {
    let look = &app.look;
    let kit = &look.kit;
    let capturing = app.settings_dialog.keyboard.capture.as_ref();
    let Some(capturing) = capturing.filter(|capturing| capturing.is(map, command)) else {
        let add = form_button(tr("Add"))
            .on_press_tx(move |app: &mut App, tx: &mut Tx| start(app, (map, command), tx))
            .build(kit)
            .label(rust_i18n::t!("Add a key for “%{action}”", action = action));
        return vec![buttons::on_return(
            keys.add.clone(),
            action_surface(look, add),
        )];
    };
    let shown = capturing
        .pressed
        .map_or_else(|| tr("Press a key…"), key_label);
    let mut description = capturing.refused.join(" ");
    if !description.is_empty() {
        description.push(' ');
    }
    description.push_str(&help());
    let accent = kit.c.text_accent;
    let capture = Button::new(shown.clone())
        .variant(ButtonVariant::Ghost)
        .label_with(move |font, _| {
            text(shown)
                .font(TextStyle {
                    weight: 400.0,
                    ..font
                })
                .color(accent)
        })
        .on_press(|_: &mut App| {})
        .build(kit)
        .label(rust_i18n::t!(
            "Press the new key for “%{action}”",
            action = action
        ))
        .description(description)
        .on_key(on_key);
    let capture = action_surface(look, capture)
        .fill(kit.alpha(kit.c.bg_accent, 0.10))
        .border(1.0, kit.c.bg_accent);
    let add = keys.add.clone();
    let cancel = form_button(tr("Cancel"))
        .on_press_tx(move |app: &mut App, tx: &mut Tx| {
            app.settings_dialog.keyboard.end_capture();
            tx.focus(add.clone(), true);
        })
        .build(kit);
    vec![
        buttons::taking_return(keys.capture.clone(), capture),
        buttons::on_return(keys.cancel.clone(), action_surface(look, cancel)),
    ]
}

fn help() -> String {
    rust_i18n::t!(
        "%{escape} cancels, and %{backspace} removes every key of this action.",
        escape = key_label(Binding::plain(Key::Escape)),
        backspace = key_label(BACKSPACE)
    )
    .into_owned()
}

fn start(app: &mut App, (map, command): (Map, Command), tx: &mut Tx) {
    app.settings_dialog.keyboard.capture = Some(Capturing {
        map,
        command,
        refused: Vec::new(),
        pressed: None,
        held: false,
    });
    let visible = tx.focus_visible() || tx.by_keys();
    tx.focus_when_shown(RowKeys::of(map, command).capture, visible);
}

/// Ends the capture and gives the row's Add button the keyboard.
fn end_to_add(app: &mut App, tx: &mut Tx) {
    if let Some(capturing) = app.settings_dialog.keyboard.capture.take() {
        tx.focus(RowKeys::of(capturing.map, capturing.command).add, true);
    }
}

fn on_key(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    let press = commands::read_pressed(event, tx);
    if press.is_modifier() {
        return false;
    }
    captured(app, &press, tx);
    true
}

fn captured(app: &mut App, press: &KeyPress, tx: &mut Tx) {
    let Some(binding) = press.binding() else {
        return;
    };
    let Some((map, command)) = app
        .settings_dialog
        .keyboard
        .capture
        .as_ref()
        .map(|capturing| (capturing.map, capturing.command))
    else {
        return;
    };
    if binding.key() == Key::Escape {
        end_to_add(app, tx);
        return;
    }
    if binding == BACKSPACE {
        end_to_add(app, tx);
        shell::saved(app).change(|s| s.keymap.set_bindings(map, command, Vec::new()));
        shell::live_keys(app);
        crate::preview::sync_media_keys(app);
        return;
    }
    let keymap = shell::live_keys(app).keymap();
    let mut entry = keymap.bindings(map, command).to_vec();
    let mut matched = vec![binding];
    matched.extend(
        press
            .digit_position()
            .filter(|position| *position != binding),
    );
    if matched.iter().any(|binding| entry.contains(binding)) {
        end_to_add(app, tx);
        return;
    }
    let policy = policy(app);
    let refused: Vec<String> = matched
        .iter()
        .flat_map(|binding| conflicts::check(&keymap, map, command, *binding, policy))
        .filter(|finding| finding.severity == Severity::Error)
        .map(|finding| message(map, command, finding))
        .collect();
    if refused.is_empty() {
        end_to_add(app, tx);
        entry.push(binding);
        shell::saved(app).change(|s| s.keymap.set_bindings(map, command, entry));
        shell::live_keys(app);
        crate::preview::sync_media_keys(app);
        return;
    }
    if let Some(capturing) = app.settings_dialog.keyboard.capture.as_mut() {
        capturing.refused = refused;
        capturing.pressed = Some(binding);
    }
}

/// Whether a Settings → Keyboard shortcut capture button currently holds keyboard focus.
pub(in crate::settings_dialog) fn is_capturing(app: &App, tx: &Tx) -> bool {
    let Some(capturing) = app.settings_dialog.keyboard.capture.as_ref() else {
        return false;
    };
    let capture_key = RowKeys::of(capturing.map, capturing.command).capture;
    tx.focused() == Some(capture_key.as_str())
}

pub(super) fn follow_focus(app: &mut App, tx: &Tx) -> bool {
    let state = &mut app.settings_dialog.keyboard;
    let Some(capturing) = state.capture.as_mut() else {
        return false;
    };
    let keys = RowKeys::of(capturing.map, capturing.command);
    let focused = tx.focused();
    if focused == Some(keys.capture.as_str()) {
        capturing.held = true;
        return false;
    }
    if capturing.held && focused != Some(keys.cancel.as_str()) {
        state.capture = None;
        return true;
    }
    false
}
