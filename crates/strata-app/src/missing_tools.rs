// SPDX-License-Identifier: MIT

//! Distro-aware missing-tools dialog with a copyable package-manager install command.

use std::time::Duration;

use rune::{El, Tx, row, text};
use rune_kit::{IconButton, IconButtonVariant};
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone, keep_words_whole};
use strata_core::i18n::{self, tr};
use strata_desktop::services::package_manager::PackageManager;
use strata_kit::{icons::IconName, look::Look};

use crate::{App, buttons};

const COPY_FEEDBACK_SECS: f64 = 2.0;

pub(crate) struct MissingTool<'a> {
    pub(crate) name: &'a str,
    pub(crate) packages: &'a [(PackageManager, &'a str)],
}

pub(crate) fn install_command(
    manager: Option<PackageManager>,
    tools: &[MissingTool<'_>],
) -> Option<String> {
    let manager = manager?;
    let packages: Option<Vec<_>> = tools
        .iter()
        .map(|tool| {
            tool.packages
                .iter()
                .find_map(|(candidate, package)| (*candidate == manager).then_some(*package))
        })
        .collect();
    manager.install_command(&packages?)
}

pub(crate) struct MissingToolsDialog {
    pub(crate) generation: u64,
    pub(crate) explanation: String,
    pub(crate) missing_names: String,
    pub(crate) command: Option<String>,
    copied_until: Option<f64>,
}

impl MissingToolsDialog {
    pub(crate) fn new(
        generation: u64,
        explanation: impl Into<String>,
        tools: &[MissingTool<'_>],
        manager: Option<PackageManager>,
    ) -> Self {
        let missing_names = i18n::list(tools.iter().map(|tool| tool.name.to_owned()));
        Self {
            generation,
            explanation: explanation.into(),
            missing_names,
            command: install_command(manager, tools),
            copied_until: None,
        }
    }

    pub(crate) fn copy_command(
        &mut self,
        app_clipboard: &mut crate::clipboard::Clipboard,
        tx: &mut Tx,
    ) {
        let Some(command) = &self.command else {
            return;
        };
        app_clipboard.write_text(command);
        self.copied_until = Some(tx.clock() + COPY_FEEDBACK_SECS);
        tx.wake_after(Duration::from_secs_f64(COPY_FEEDBACK_SECS));
    }

    pub(crate) fn poll(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let Some(until) = self.copied_until else {
            return false;
        };
        if clock >= until {
            self.copied_until = None;
            return true;
        }
        tx.wake_after(Duration::from_secs_f64(until - clock));
        false
    }

    pub(crate) fn copied(&self) -> bool {
        self.copied_until.is_some()
    }

    pub(crate) fn dialog_key(&self) -> String {
        format!("missing-tools-{}", self.generation)
    }

    pub(crate) fn copy_key(&self) -> String {
        format!("{}-copy", self.dialog_key())
    }

    pub(crate) fn build(
        &self,
        open: bool,
        look: &Look,
        on_dismiss: fn(&mut App),
        on_copy: fn(&mut App, &mut Tx),
        return_focus: Option<String>,
        layer: &mut Vec<El>,
    ) {
        let key = self.dialog_key();
        let missing_line =
            rust_i18n::t!("Missing: %{names}", names = self.missing_names).into_owned();
        let mut dialog = StrataDialog::new(&key, tr("Missing tools"), on_dismiss)
            .open(open)
            .icon(IconName::Warning)
            .tone(Tone::Accent)
            .subtitle(tr("Install the required tools to continue"))
            .expose_subtitle(true)
            .width(MESSAGE_WIDTH)
            .close_label(tr("Close dialog"))
            .initial_focus(Focus::Primary)
            .primary(tr("Close"), on_dismiss)
            .message(self.explanation.clone())
            .child(selectable_paragraph(
                look,
                format!("{key}-missing"),
                &missing_line,
            ));

        if let Some(command) = &self.command {
            dialog = dialog
                .message(tr(
                    "Run this command in a terminal, then try the action again:",
                ))
                .child(copyable_command(
                    look,
                    format!("{key}-command"),
                    self.copy_key(),
                    command,
                    self.copied(),
                    on_copy,
                ));
        } else {
            dialog = dialog.message(tr(
                "Install the packages providing these tools using your system's package manager, then try the action again.",
            ));
        }

        if let Some(focus) = return_focus {
            dialog = dialog.return_focus(focus);
        }
        dialog.build(look, layer);
    }
}

fn selectable_paragraph(look: &Look, key: String, message: &str) -> El {
    text(keep_words_whole(message))
        .key(key)
        .label(message.to_owned())
        .font(look.kit.ty.ui)
        .color(look.kit.c.text_base)
        .selectable(true)
        .wrap()
        .w_full()
}

fn copyable_command(
    look: &Look,
    key: String,
    copy_key: String,
    command: &str,
    copied: bool,
    on_copy: fn(&mut App, &mut Tx),
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let accent_kit = look.accent_icon_kit();
    let copy_icon = if copied {
        IconName::Check
    } else {
        IconName::Copy
    };
    let copy_label = tr(if copied {
        "Install command copied"
    } else {
        "Copy install command"
    });
    let copy_btn = IconButton::new(look.icon(copy_icon))
        .variant(IconButtonVariant::Ghost)
        .label(copy_label.clone())
        .on_press_tx(on_copy)
        .build(&accent_kit)
        .help(copy_label);
    row()
        .key(key)
        .w_full()
        .min_w(0.0)
        .px(look.space.md)
        .py(look.space.xs)
        .gap(look.space.xs)
        .items_center()
        .radius(look.round(6.0))
        .fill(look.fill.muted)
        .border(1.0, c.border_base)
        .child(
            text(command.to_owned())
                .label(command.to_owned())
                .font(kit.ty.mono)
                .color(c.text_base)
                .selectable(true)
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        )
        .child(buttons::on_return(copy_key, copy_btn))
}

#[cfg(test)]
mod tests;
