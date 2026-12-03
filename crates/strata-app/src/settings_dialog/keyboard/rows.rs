// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use std::collections::HashMap;

use rune::{Cursor, El, TextStyle, Tx, col, icon, row, text};
use strata_core::i18n::tr;
use strata_desktop::keys::{
    Active, Binding, Command, CommandKind, Key, Map,
    bindings::{ENTER, ESCAPE, FOCUS_NEXT, FOCUS_PREVIOUS},
    conflicts::{self, Finding, Kind, Severity},
};
use strata_kit::{icons::IconName, look::Look};

use super::{
    Page, capture,
    messages::{key_label, message},
    names::{slot_action, title},
    sections::trigger,
};
use crate::{
    App, buttons,
    settings_dialog::controls::{action_surface, form_button, row_pad},
    shell,
};

/// Every finding of `map`'s table, by command.
pub(super) fn audit(page: &Page<'_>, map: Map) -> HashMap<Command, Vec<Finding>> {
    let mut found: HashMap<Command, Vec<Finding>> = HashMap::new();
    for (command, finding) in conflicts::audit(&page.keymap, map, page.policy) {
        found.entry(command).or_default().push(finding);
    }
    found
}

/// The element keys of one row's controls.
pub(super) struct RowKeys {
    pub(super) add: String,
    pub(super) capture: String,
    pub(super) cancel: String,
    pub(super) base: String,
}

impl RowKeys {
    pub(super) fn of(map: Map, command: Command) -> Self {
        let tag = match map {
            Map::Default => "default",
            Map::Tenxer => "tenxer",
        };
        let base = format!("settings-keymap-{tag}-{}", command.id());
        Self {
            add: format!("{base}-add"),
            capture: format!("{base}-capture"),
            cancel: format!("{base}-cancel"),
            base,
        }
    }
}

/// A key on the row, and what the checker says of it there.
struct Chip {
    binding: Binding,
    inactive: bool,
    notes: Vec<String>,
}

/// What `Row::render` works out before it draws.
struct Rendered {
    prefix: Option<Binding>,
    chips: Vec<Chip>,
    notes: Vec<(String, Severity)>,
    turn_off_typing: bool,
}

/// The copy keeps this many ems before the keys drop to their own line.
const COPY_MIN_EM: f32 = 12.0;

pub(super) fn command_row(page: &Page<'_>, map: Map, command: Command, found: &[Finding]) -> El {
    let look = &page.app.look;
    let keys = RowKeys::of(map, command);
    let rendered = render(page, map, command, found);
    let copy = copy_column(page, (map, command), &rendered);
    let controls = controls_row(page, (map, command), &keys, &rendered);
    row()
        .key(keys.base.clone())
        .w_full()
        .min_w(0.0)
        .padding(row_pad(page.app))
        .gap(16.0)
        .flex_wrap()
        .justify_end()
        .items_center()
        .child(copy.grow(1.0).min_w(fonts::text(look).size * COPY_MIN_EM))
        .child(controls)
}

fn render(page: &Page<'_>, map: Map, command: Command, found: &[Finding]) -> Rendered {
    let entry = page.keymap.bindings(map, command);
    let trigger = match (map, command.kind()) {
        (Map::Tenxer, CommandKind::Step(group)) => trigger(group),
        _ => None,
    };
    let prefix = trigger.and_then(|t| page.keymap.bindings(Map::Tenxer, t).first().copied());
    let unreachable = trigger.filter(|_| prefix.is_none());
    let mut rendered = Rendered {
        prefix,
        chips: Vec::new(),
        notes: Vec::new(),
        turn_off_typing: false,
    };
    if let Some(trigger) = unreachable.filter(|_| !entry.is_empty()) {
        let note = rust_i18n::t!(
            "“%{group}” has no key, so this action cannot run.",
            group = title(trigger)
        );
        rendered.notes.push((note.into_owned(), Severity::Warning));
    }
    for binding in entry {
        let chip = chip_of((map, command), *binding, found, &mut rendered);
        let inactive = chip.inactive || unreachable.is_some();
        rendered.chips.push(Chip { inactive, ..chip });
    }
    if command == ESCAPE && !entry.contains(&Binding::plain(Key::Escape)) {
        let note = rust_i18n::t!(
            "%{keys} always works here as well.",
            keys = key_label(Binding::plain(Key::Escape))
        );
        push_note(&mut rendered.notes, note.into_owned(), Severity::Warning);
    }
    rendered
}

/// A key's chip, its findings added to the row's notes.
fn chip_of(
    (map, command): (Map, Command),
    binding: Binding,
    found: &[Finding],
    rendered: &mut Rendered,
) -> Chip {
    let mut own: Vec<Finding> = found
        .iter()
        .filter(|finding| finding.binding == binding.normalized())
        .copied()
        .collect();
    // A key that never fires has nothing else worth saying.
    if own.iter().any(|finding| finding.kind == Kind::NeverMatches) {
        own.retain(|finding| finding.kind == Kind::NeverMatches);
    }
    let notes: Vec<String> = own.iter().map(|f| message(map, command, *f)).collect();
    for (finding, text) in own.iter().zip(&notes) {
        rendered.turn_off_typing |= finding.kind == Kind::TypeToSearchShadowed;
        push_note(&mut rendered.notes, text.clone(), finding.severity);
    }
    if multiline_limit(command, binding) {
        let note = rust_i18n::t!(
            "In text boxes with several lines, %{keys} does not start a new line or insert a tab.",
            keys = key_label(binding)
        );
        push_note(&mut rendered.notes, note.into_owned(), Severity::Warning);
    }
    Chip {
        binding,
        inactive: own.iter().any(|finding| finding.inactive()),
        notes,
    }
}

/// A key other than Enter or Tab that a multi-line text box reads as them.
fn multiline_limit(command: Command, binding: Binding) -> bool {
    [ENTER, FOCUS_NEXT, FOCUS_PREVIOUS].contains(&command) && command.canonical() != Some(binding)
}

fn push_note(notes: &mut Vec<(String, Severity)>, text: String, severity: Severity) {
    if !notes.iter().any(|(listed, _)| *listed == text) {
        notes.push((text, severity));
    }
}

/// The row's name, a slot's action, the notes on its keys and a capture's refusals.
fn copy_column(page: &Page<'_>, (map, command): (Map, Command), rendered: &Rendered) -> El {
    let look = &page.app.look;
    let c = &look.kit.c;
    // GTK's title line is a pixel shorter, which decides the height of a one-line row.
    let mut copy = col().gap(4.0).mb(-1.0).child(
        page.ctx
            .search
            .title(page.app, look, &title(command), fonts::title(look))
            .wrap(),
    );
    if let Some(action) = slot_action(command, page.catalog.as_deref()) {
        copy = copy.child(
            text(action)
                .font(fonts::description(look))
                .color(c.text_muted)
                .wrap(),
        );
    }
    let mut findings = col().w_full().min_w(0.0).gap(2.0);
    for (note, severity) in &rendered.notes {
        findings = findings.child(finding_label(look, note, *severity));
    }
    if rendered.turn_off_typing && shell::preferences(page.app).type_to_search {
        findings = findings.child(turn_off_typing(look, &RowKeys::of(map, command).base));
    }
    let pending = col().w_full().min_w(0.0).gap(2.0).children(
        capture::refusals(page.app, map, command)
            .iter()
            .map(|refusal| finding_label(look, refusal, Severity::Error)),
    );
    copy.child(findings).child(pending)
}

pub(super) fn finding_label(look: &Look, note: &str, severity: Severity) -> El {
    let c = &look.kit.c;
    let color = match severity {
        Severity::Error => c.danger.fg,
        Severity::Warning => c.text_accent,
    };
    let font = fonts::description(look);
    text(note.to_owned())
        .font(font.lh(font.line_height + 1.0))
        .color(color)
        .wrap()
}

fn turn_off_typing(look: &Look, base: &str) -> El {
    let button = form_button(tr("Turn off type-to-search"))
        .on_press_tx(|app: &mut App, _: &mut Tx| {
            shell::saved(app).change(|s| s.type_to_search = false);
            shell::live_keys(app);
        })
        .build(&look.kit);
    row().pt(4.0).child(buttons::on_return(
        format!("{base}-typing"),
        action_surface(look, button),
    ))
}

/// A chip's or a chord prefix's key: 0.875em at weight 600.
fn key_font(look: &Look) -> TextStyle {
    TextStyle {
        weight: 600.0,
        ..fonts::caption(look)
    }
}

fn controls_row(
    page: &Page<'_>,
    (map, command): (Map, Command),
    keys: &RowKeys,
    rendered: &Rendered,
) -> El {
    let look = &page.app.look;
    let c = &look.kit.c;
    let action = title(command);
    let mut controls = row().gap(6.0).items_center().flex_wrap().justify_end();
    if let Some(prefix) = rendered.prefix {
        controls = controls.child(
            text(key_label(prefix))
                .font(key_font(look))
                .color(c.text_muted),
        );
    }
    for (index, chip) in rendered.chips.iter().enumerate() {
        controls = controls.child(chip_el(look, (map, command), &action, (index, chip)));
    }
    if rendered.chips.is_empty() {
        controls = controls.child(
            text(tr("Not bound"))
                .font(fonts::description(look))
                .color(c.text_muted),
        );
    }
    controls = controls.children(capture::controls(page.app, (map, command), keys, &action));
    if page.keymap.overrides(map, command) {
        controls = controls.child(reset_button(look, (map, command), keys, &action));
    }
    controls
}

fn chip_el(
    look: &Look,
    (map, command): (Map, Command),
    action: &str,
    (index, chip): (usize, &Chip),
) -> El {
    let kit = &look.kit;
    let label = key_label(chip.binding);
    let key = format!("{}-chip-{index}", RowKeys::of(map, command).base);
    let ink = if chip.inactive {
        kit.c.text_muted
    } else {
        kit.c.text_base
    };
    let mut key_text = text(label.clone())
        .key(format!("{key}-label"))
        .font(key_font(look))
        .color(ink);
    if chip.inactive {
        key_text = key_text.strike(0, label.len(), None);
    }
    let remove = chip_remove(look, (map, command), action, (&key, chip));
    let chip_row = row()
        .key(format!("{key}-box"))
        .gap(2.0)
        .items_center()
        .pl(8.0)
        .pr(3.0)
        .py(2.0)
        .radius(look.round(5.0))
        .border(1.0, kit.alpha(kit.c.std_border, kit.c.std_border.a * 0.8))
        .child(key_text)
        .child(remove);
    if chip.inactive {
        chip_row.border_dash(3.0, 2.0)
    } else {
        chip_row.fill(look.fill.muted)
    }
}

fn chip_remove(
    look: &Look,
    (map, command): (Map, Command),
    action: &str,
    (key, chip): (&str, &Chip),
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let binding = chip.binding;
    let add = RowKeys::of(map, command).add;
    let mut remove = row()
        .role("button")
        .label(rust_i18n::t!(
            "Remove %{keys} from “%{action}”",
            keys = key_label(binding),
            action = action
        ))
        .help(tr("Remove"))
        .size(18.0, 18.0)
        .center()
        .radius(look.round(4.0))
        .focusable(true)
        .focus_ring(2.0, 0.0, kit.alpha(c.border_focus, 0.5))
        .cursor(Cursor::Pointer)
        .hover(kit.alpha(c.bg_accent, 0.15))
        .press(kit.alpha(c.bg_accent, 0.22))
        .child(
            icon(look.icon(IconName::Close), fonts::icon_size(look, 12.0))
                .color(c.icon_accent)
                .a11y_hidden(),
        )
        .on_press_tx(move |app: &mut App, tx: &mut Tx| {
            remove_key(app, (map, command), binding);
            tx.focus(add.clone(), true);
        });
    if !chip.notes.is_empty() {
        remove = remove.description(chip.notes.join(" "));
    }
    buttons::on_return(key.to_owned(), remove)
}

fn remove_key(app: &mut App, (map, command): (Map, Command), binding: Binding) {
    app.settings_dialog.keyboard.end_capture();
    let keymap = shell::live_keys(app).keymap();
    let kept: Vec<Binding> = keymap
        .bindings(map, command)
        .iter()
        .copied()
        .filter(|kept| *kept != binding)
        .collect();
    shell::saved(app).change(|s| s.keymap.set_bindings(map, command, kept));
    shell::live_keys(app);
    crate::preview::sync_media_keys(app);
}

fn reset_button(look: &Look, (map, command): (Map, Command), keys: &RowKeys, action: &str) -> El {
    let add = keys.add.clone();
    let button = form_button(tr("Reset"))
        .on_press_tx(move |app: &mut App, tx: &mut Tx| {
            app.settings_dialog.keyboard.end_capture();
            shell::saved(app).change(|s| s.keymap.reset_binding(map, command));
            shell::live_keys(app);
            crate::preview::sync_media_keys(app);
            tx.focus(add.clone(), true);
        })
        .build(&look.kit)
        .label(rust_i18n::t!(
            "Restore the default keys of “%{action}”",
            action = action
        ));
    buttons::on_return(format!("{}-reset", keys.base), action_surface(look, button))
}
