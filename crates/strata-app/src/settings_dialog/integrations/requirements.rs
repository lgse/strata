// SPDX-License-Identifier: MIT

//! What an integration needs to work and whether this computer has it, in its opened row.

use std::rc::Rc;

use rune::{El, col, icon, row, text};
use strata_core::i18n::tr;
use strata_desktop::services::integration_catalog::RequirementResult;
use strata_kit::{icons::IconName, look::Look};

use super::{IntegrationsState, copy_command, run_command, view::note_text};
use crate::settings_dialog::{
    fonts,
    install_command::{CommandBoxSpec, command_box},
};

/// Whether something the integration needs is missing. None until it was looked for.
pub(super) fn missing(state: &IntegrationsState, id: &str) -> Option<bool> {
    let results = state.requirements.get(id)?;
    Some(results.iter().any(|result| !result.satisfied))
}

/// Each requirement with whether it is met, and for those that are not, the command that
/// installs them.
pub(super) fn details(look: &Look, state: &IntegrationsState, id: &str) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let results = state.requirements.get(id).map(Vec::as_slice);
    let mut chips = row()
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .child(
            text(tr("Requires:"))
                .font(fonts::description(look))
                .color(c.text_muted),
        );
    let Some(results) = results else {
        chips = chips.child(
            text(tr("Checking…"))
                .font(fonts::description(look))
                .color(c.text_muted),
        );
        return col()
            .key(format!("integration-{id}-requirements-details"))
            .w_full()
            .min_w(0.0)
            .gap(10.0)
            .child(chips);
    };
    let mut hints = Vec::new();
    for (idx, result) in results.iter().enumerate() {
        chips = chips.child(requirement_chip(look, id, idx, result));
        if !result.satisfied
            && let Some(command) = result.requirement.install_command(state.manager)
            && !hints.contains(&command)
        {
            hints.push(command);
        }
    }
    let hints = hints
        .into_iter()
        .enumerate()
        .map(|(idx, command)| install_hint_block(look, state, (id, idx), command));
    col()
        .key(format!("integration-{id}-requirements-details"))
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(chips)
        .children(hints)
}

fn requirement_chip(look: &Look, id: &str, idx: usize, result: &RequirementResult) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (glyph, icon_color, text_color, status) = if result.satisfied {
        (IconName::Success, c.icon_accent, c.text_muted, "Available")
    } else {
        (IconName::CircleX, c.danger.icon, c.danger.fg, "Missing")
    };
    let name = result.requirement.label();
    let accessible =
        rust_i18n::t!("%{label}: %{value}", label = name, value = tr(status)).into_owned();
    row()
        .key(format!("integration-{id}-req-{idx}"))
        .gap(4.0)
        .items_center()
        .child(
            icon(look.icon(glyph), fonts::icon_size(look, 14.0))
                .color(icon_color)
                .a11y_hidden(),
        )
        .child(
            text(name.to_owned())
                .label(accessible)
                .font(fonts::description(look))
                .color(text_color),
        )
}

fn install_hint_block(
    look: &Look,
    state: &IntegrationsState,
    (id, idx): (&str, usize),
    command: String,
) -> El {
    let cmd_key = (id.to_owned(), idx);
    let copied = state
        .copied_command
        .as_ref()
        .is_some_and(|(who, _)| who == &cmd_key);
    let run_key = cmd_key.clone();
    let run_cmd = command.clone();
    let copy_key = cmd_key.clone();
    let copy_cmd = command.clone();
    let box_el = command_box(
        look,
        CommandBoxSpec {
            key: format!("integration-{id}-fix-{idx}"),
            run_key: format!("integration-{id}-run-cmd-{idx}"),
            copy_key: format!("integration-{id}-copy-cmd-{idx}"),
            command,
            copied,
            on_run: Rc::new(move |app, _| run_command(app, run_key.clone(), &run_cmd)),
            on_copy: Rc::new(move |app, tx| copy_command(app, copy_key.clone(), &copy_cmd, tx)),
        },
    );
    let mut block = col()
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(note_text(
            look,
            tr("Install missing dependencies with:"),
            false,
        ))
        .child(box_el);
    if let Some(status) = state.terminal_status.get(&cmd_key) {
        let (message, is_error) = match status {
            Ok(msg) => (msg.clone(), false),
            Err(err) => (err.clone(), true),
        };
        block = block.child(
            note_text(look, message, is_error).key(format!("integration-{id}-cmd-status-{idx}")),
        );
    }
    block
}
