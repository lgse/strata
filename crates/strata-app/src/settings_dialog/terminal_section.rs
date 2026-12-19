// SPDX-License-Identifier: MIT

//! The Terminal section of General settings: which emulator launches folders,
//! shell scripts and install commands, or a custom command line.

use std::rc::Rc;

use rune::{El, TextEdit};
use rune_kit::TextInput;
use strata_components::controls::text_field::without_text_drag;
use strata_core::i18n::tr;
use strata_desktop::settings::Preferences;

use super::controls::{
    ChoiceOption, ChoiceSpec, PageCtx, RowSpec, choice_menu, entry_kit, entry_surface, group_card,
    option_row,
};
use crate::{App, shell, terminal::installed_known};

pub(super) const INPUT_KEY: &str = "settings-terminal-command-input";

pub(super) struct TerminalState {
    pub(super) input: TextEdit,
    detected: Option<Rc<Vec<&'static str>>>,
    scanning: bool,
}

impl TerminalState {
    pub(super) fn new() -> Self {
        Self {
            input: TextEdit::default(),
            detected: None,
            scanning: false,
        }
    }
}

/// Keeps the draft following the shared value while the field is not edited.
pub(super) fn sync_field(state: &mut TerminalState, prefs: &Preferences) {
    if !state.input.focused && state.input.text != prefs.terminal_custom_command {
        state
            .input
            .replace_text(prefs.terminal_custom_command.clone());
    }
}

pub(in crate::settings_dialog) fn on_open(app: &mut App) {
    if app.settings_dialog.terminal.scanning {
        return;
    }
    app.settings_dialog.terminal.scanning = true;
    let later = app.settings_dialog.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let detected = gio::spawn_blocking(|| installed_known(std::env::var_os("PATH").as_deref()))
            .await
            .unwrap_or_default();
        later.then(move |app: &mut App, _| {
            let state = &mut app.settings_dialog.terminal;
            state.detected = Some(Rc::new(detected));
            state.scanning = false;
            true
        });
    });
}

pub(super) fn build_section(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> Option<El> {
    let app = ctx.app;
    if !ctx.search.shows_row(app, "terminal") {
        return None;
    }
    let menu = terminal_menu(ctx, menu_layer);
    let mut rows = vec![option_row(
        ctx,
        RowSpec::new(
            "terminal",
            "Terminal",
            "The terminal emulator for opening folders and running commands.",
        ),
        menu,
    )];
    rows.push(command_row(ctx));
    group_card(&app.look, rows)
}

fn terminal_menu(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> El {
    let app = ctx.app;
    let prefs = shell::preferences(app);
    let current = prefs.terminal.as_str();
    let detected = app.settings_dialog.terminal.detected.clone();
    let programs: &[&'static str] = detected.as_deref().map(Vec::as_slice).unwrap_or(&[]);
    let mut options = vec![
        ChoiceOption::new(tr("Auto"), current == "auto", |app, _| {
            shell::saved(app).change(|prefs| prefs.terminal = "auto".to_owned());
        })
        .subtitle(tr("Uses $TERMINAL, or finds an installed terminal")),
    ];
    for program in programs {
        let name = (*program).to_owned();
        let writing = name.clone();
        options.push(ChoiceOption::new(
            name,
            current == *program,
            move |app, _| {
                shell::saved(app).change(|prefs| prefs.terminal = writing.clone());
            },
        ));
    }
    let listed = matches!(current, "auto" | "custom") || programs.contains(&current);
    if !listed {
        let name = current.to_owned();
        options.push(ChoiceOption::new(name.clone(), true, move |app, _| {
            shell::saved(app).change(|prefs| prefs.terminal = name.clone());
        }));
    }
    options.push(ChoiceOption::new(
        tr("Custom command"),
        current == "custom",
        |app, _| {
            shell::saved(app).change(|prefs| prefs.terminal = "custom".to_owned());
        },
    ));
    let face = match current {
        "auto" => tr("Auto"),
        "custom" => tr("Custom command"),
        program => program.to_owned(),
    };
    choice_menu(
        ctx,
        ChoiceSpec {
            id: "terminal",
            title: "Terminal",
            current: face,
            disabled: false,
            options,
        },
        menu_layer,
    )
}

fn command_row(ctx: PageCtx<'_>) -> Option<El> {
    let app = ctx.app;
    if shell::preferences(app).terminal != "custom" {
        return None;
    }
    let look = &app.look;
    let fill = ctx.layout.compact_content;
    let mut field = TextInput::new(&app.settings_dialog.terminal.input)
        .label(tr("Custom command"))
        .placeholder(tr("e.g. st -f mono"))
        .on_edit(|app: &mut App| &mut app.settings_dialog.terminal.input)
        .on_change(|app: &mut App, _| {
            let command = app.settings_dialog.terminal.input.text.clone();
            shell::saved(app).change(|prefs| prefs.terminal_custom_command = command);
        });
    if fill {
        field = field.width(None);
    }
    let field = without_text_drag(field.build(&entry_kit(&look.kit)));
    let input = entry_surface(look, field.key(INPUT_KEY));
    let control = if fill {
        input.w_full().min_w(0.0)
    } else {
        input
    };
    option_row(
        ctx,
        RowSpec::new(
            "terminal-command-row",
            "Custom command",
            "The command line to start the terminal, including any arguments.",
        )
        .indented(),
        control,
    )
}
