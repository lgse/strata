// SPDX-License-Identifier: MIT

//! Distro-aware missing-tools dialog with a copyable package-manager install command.

use std::time::Duration;

use rune::{Color, El, TextStyle, Tx, row, text};
use rune_kit::{IconButton, IconButtonVariant};
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone, form};
use strata_core::i18n::{self, tr};
use strata_desktop::services::package_manager::PackageManager;
use strata_kit::{icons::IconName, look::Look};

use crate::{App, buttons};

const COPY_FEEDBACK_SECS: f64 = 2.0;
const MIN_WIDTH: f32 = 250.0;
const MARGIN_TOP: f32 = 8.0;
const RADIUS: f32 = 5.0;
/// `.preview-command-copy`: 28 px of content in 4 px padding, 4 px in from the entry's outer edge.
const COPY_SIZE: f32 = 36.0;
const COPY_RADIUS: f32 = 4.0;
const COPY_MARGIN: f32 = 4.0;
const BORDER: f32 = 1.0;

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
    copied: CopyFeedback,
}

/// How long a copy button says that it copied.
#[derive(Default)]
pub(crate) struct CopyFeedback {
    until: Option<f64>,
}

impl CopyFeedback {
    pub(crate) fn copy(
        &mut self,
        command: &str,
        clipboard: &mut crate::clipboard::Clipboard,
        tx: &mut Tx,
    ) {
        clipboard.write_text(command);
        self.until = Some(tx.clock() + COPY_FEEDBACK_SECS);
        tx.wake_after(Duration::from_secs_f64(COPY_FEEDBACK_SECS));
    }

    pub(crate) fn poll(&mut self, clock: f64, tx: &mut Tx) -> bool {
        let Some(until) = self.until else {
            return false;
        };
        if clock >= until {
            self.until = None;
            return true;
        }
        tx.wake_after(Duration::from_secs_f64(until - clock));
        false
    }

    pub(crate) fn shown(&self) -> bool {
        self.until.is_some()
    }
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
            copied: CopyFeedback::default(),
        }
    }

    pub(crate) fn copy_command(
        &mut self,
        app_clipboard: &mut crate::clipboard::Clipboard,
        tx: &mut Tx,
    ) {
        if let Some(command) = &self.command {
            self.copied.copy(command, app_clipboard, tx);
        }
    }

    pub(crate) fn poll(&mut self, clock: f64, tx: &mut Tx) -> bool {
        self.copied.poll(clock, tx)
    }

    pub(crate) fn copied(&self) -> bool {
        self.copied.shown()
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
            .selectable_message(format!("{key}-missing"), missing_line);

        if let Some(command) = &self.command {
            dialog = dialog
                .message(tr(
                    "Run this command in a terminal, then try the action again:",
                ))
                .child(
                    CopyableCommand {
                        key: format!("{key}-command"),
                        copy_key: self.copy_key(),
                        command,
                        copied: self.copied(),
                        on_copy,
                    }
                    .build(look)
                    .mt(MARGIN_TOP),
                );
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

/// GTK's `.preview-command`: a read-only monospace entry with a copy button at its end.
pub(crate) struct CopyableCommand<'a> {
    pub(crate) key: String,
    pub(crate) copy_key: String,
    pub(crate) command: &'a str,
    pub(crate) copied: bool,
    pub(crate) on_copy: fn(&mut App, &mut Tx),
}

impl CopyableCommand<'_> {
    pub(crate) fn build(self, look: &Look) -> El {
        let kit = &look.kit;
        let c = &kit.c;
        let font = TextStyle {
            family: kit.ty.mono.family,
            ..form::entry_font(look)
        };
        row()
            .key(self.key)
            .w_full()
            .min_w(MIN_WIDTH)
            .h(form::ENTRY_HEIGHT)
            .pl(form::ENTRY_PAD_X)
            .pr(COPY_MARGIN - BORDER)
            .items_center()
            .radius(look.round(RADIUS))
            .fill(kit.alpha(c.bg_base, c.bg_base.a * 0.72))
            .border(BORDER, kit.alpha(c.std_border, c.std_border.a * 0.54))
            .border_layout()
            .hover_border(kit.alpha(c.bg_accent, 0.68))
            .child(
                text(self.command.to_owned())
                    .label(self.command.to_owned())
                    .font(font)
                    .color(c.text_base)
                    .selectable(true)
                    .truncate()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(buttons::on_return(
                self.copy_key,
                copy_button(look, self.copied, self.on_copy),
            ))
    }
}

fn copy_button(look: &Look, copied: bool, on_copy: fn(&mut App, &mut Tx)) -> El {
    let kit = &look.kit;
    let (glyph, label) = if copied {
        (IconName::Check, tr("Command copied"))
    } else {
        (IconName::Copy, tr("Copy command"))
    };
    IconButton::new(look.icon(glyph))
        .variant(IconButtonVariant::Ghost)
        .label(label.clone())
        .on_press(on_copy)
        .build(&look.accent_icon_kit())
        .help(label)
        .w(COPY_SIZE)
        .h(COPY_SIZE)
        .radius(look.round(COPY_RADIUS))
        .hover(Color::TRANSPARENT)
        .press(Color::TRANSPARENT)
        .hover_fill(kit.alpha(kit.c.bg_accent, 0.15))
        .press_fill(kit.alpha(kit.c.bg_accent, 0.22))
        .press_scale(0.96)
        .focus_ring(2.0, -2.0, kit.c.bg_accent)
}

#[cfg(test)]
mod tests;
