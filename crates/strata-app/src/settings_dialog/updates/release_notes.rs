// SPDX-License-Identifier: MIT

//! Structured release-notes rendering and the installed-release expander.

use crate::settings_dialog::fonts;
use std::ops::Range;

use rune::{
    Color, Cursor, El, Link, LinkPaint, Span as RSpan, TextStyle, Tx, col, el, icon, row, text,
};
use rune_kit::Kit;
use strata_core::{
    i18n::{count, tr},
    util::localized_date,
};
use strata_desktop::{build_info::installed_version, services::ReleaseMetadata};
use strata_kit::{
    icons::IconName,
    look::Look,
    typography::{gtk_line, hinted},
};
use strata_preview::services::{
    DocumentBlock, DocumentListChildKind, has_web_scheme, parse_markdown,
};

use super::{
    CurrentNotesFailure, CurrentNotesState, UpdatesState, on_toggle_current_notes, open_uri,
};
use crate::{
    App, buttons,
    settings_dialog::controls::{PRESS_SCALE, PageCtx, control_border, panel_border, row_pad},
};

#[cfg(test)]
mod tests;

pub(super) const NOTES_CARD_KEY: &str = "settings-update-release-notes";
pub(super) const AVAILABLE_NOTES_GITHUB_KEY: &str = "settings-update-notes-github";
pub(super) const CURRENT_NOTES_EXPANDER_KEY: &str = "settings-update-current-notes";
pub(super) const CURRENT_NOTES_TOGGLE_KEY: &str = "settings-update-current-notes-toggle";
pub(super) const CURRENT_NOTES_BODY_KEY: &str = "settings-update-current-notes-body";
pub(super) const CURRENT_NOTES_GITHUB_KEY: &str = "settings-update-current-notes-github";

/// GTK's `.release-notes-content` `line-height: 1.3`, over Pango's own line.
const NOTES_LINE_HEIGHT: f32 = 1.3;
const HEADING_EM: f32 = 1.08;
const TOP_HEADING_EM: f32 = 1.18;
const HEADING_TOP: f32 = 2.0;
const BULLET_TOP: f32 = 3.0;
const MAX_INDENT_DEPTH: usize = 8;
const INDENT_STEP: f32 = 18.0;

#[derive(Clone, Debug, Eq, PartialEq)]
enum InlineStyle {
    Bold,
    Italic,
    Strike,
    Mono,
    Underline,
    Link(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct InlineSpan {
    range: Range<usize>,
    style: InlineStyle,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DecodedMarkup {
    plain: String,
    spans: Vec<InlineSpan>,
}

struct StyledRun {
    spans: Vec<RSpan>,
    strikes: Vec<(usize, usize, Option<Color>)>,
    links: Vec<(Range<usize>, String)>,
}

#[derive(Clone, Copy)]
struct TextSpec {
    font: TextStyle,
    color: Color,
}

/// Ensures `release.note_blocks` reflects parsed Markdown when constructed from raw `notes`.
pub(super) fn resolve_note_blocks(release: &mut ReleaseMetadata) {
    if release.note_blocks.is_empty() && !release.notes.trim().is_empty() {
        release.note_blocks = parse_markdown(&release.notes).blocks;
    }
}

/// Formats a GitHub `published_at` timestamp in the app language, keeping the date part on fallback.
pub(super) fn release_date(published_at: &str) -> String {
    let Ok(date) = glib::DateTime::from_iso8601(published_at, None) else {
        return published_at
            .split('T')
            .next()
            .unwrap_or(published_at)
            .to_owned();
    };
    let date = date.to_local().unwrap_or(date);
    localized_date(&date, &tr("dates.older"))
}

/// Summarizes a release's list-item change count and publication date.
pub(super) fn release_summary(release: &ReleaseMetadata) -> String {
    let changes = release
        .note_blocks
        .iter()
        .filter(|block| matches!(block, DocumentBlock::ListItem { .. }))
        .count();
    let published = release.published_at.as_deref().map(release_date);
    match (changes, published) {
        (0, None) => tr("Release notes"),
        (0, Some(date)) => rust_i18n::t!("Published %{date}", date = date).into_owned(),
        (n, None) => count("changes", n),
        (n, Some(date)) => rust_i18n::t!(
            "%{changes} · published %{date}",
            changes = count("changes", n),
            date = date
        )
        .into_owned(),
    }
}

pub(super) fn link_button(look: &Look, key: &'static str, label: String, url: String) -> El {
    let kit = &look.kit;
    let btn = el()
        .role("link")
        .label(label.clone())
        .href(url.clone())
        // GTK's link button keeps its 24 px content box inside a 2 px pad.
        .pt(6.0)
        .pb(5.0)
        .radius(look.round(4.0))
        .press_scale(PRESS_SCALE)
        .focusable(true)
        .focus_ring(2.0, 0.0, kit.c.border_focus)
        .cursor(Cursor::Pointer)
        .child(
            text(label.clone())
                .font(fonts::text(look))
                .color(kit.c.text_accent)
                .spans(vec![
                    RSpan::new(0, label.len()).underline(kit.c.text_accent),
                ])
                .a11y_hidden(),
        )
        .on_press_tx(move |app: &mut App, _: &mut Tx| {
            let _ = open_uri(app, &url);
        });
    buttons::on_return(key, btn)
}

pub(super) fn available_card(look: &Look, release: &ReleaseMetadata) -> El {
    let kit = &look.kit;
    let title =
        rust_i18n::t!("Available release · v%{version}", version = release.version).into_owned();
    let summary = release_summary(release);

    let mut header = row()
        .w_full()
        .min_w(0.0)
        .gap(look.space.sm)
        .items_center()
        .child(
            text(title)
                .font(kit.ty.small_medium)
                .color(kit.c.text_base)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        );
    if let Some(badge) = prerelease_badge(look, release.kind) {
        header = header.child(badge);
    }

    col()
        .key(NOTES_CARD_KEY)
        .w_full()
        .min_w(0.0)
        .px(14.0)
        .py(12.0)
        .gap(look.space.sm)
        .radius(look.round(8.0))
        .fill(look.fill.muted)
        .border(1.0, control_border(look))
        .child(header)
        .child(
            text(summary)
                .font(kit.ty.small)
                .color(kit.c.text_muted)
                .wrap(),
        )
        .child(release_body(
            look,
            "settings-update-available-note",
            release,
        ))
        .child(link_button(
            look,
            AVAILABLE_NOTES_GITHUB_KEY,
            tr("View on GitHub"),
            release.url.clone(),
        ))
}

pub(super) fn current_notes_expander(ctx: PageCtx<'_>, updates: &UpdatesState) -> Option<El> {
    let app = ctx.app;
    if !ctx.search.shows_row(app, "notes") {
        return None;
    }
    let look = &app.look;
    let expanded = updates.current_notes_expanded;
    let (title, summary) = current_notes_header_copy(updates);
    let toggle = current_notes_toggle(ctx, (&title, &summary), expanded);

    let mut container = col()
        .key(CURRENT_NOTES_EXPANDER_KEY)
        .w_full()
        .min_w(0.0)
        .child(toggle);
    if expanded {
        container = container.child(current_notes_details(look, updates, row_pad(ctx.app)));
    }
    ctx.search.row(app, look, "notes", container)
}

fn current_notes_toggle(ctx: PageCtx<'_>, (title, summary): (&str, &str), expanded: bool) -> El {
    let app = ctx.app;
    let look = &app.look;
    let kit = &look.kit;
    let chevron = if expanded {
        IconName::ChevronUp
    } else {
        IconName::ChevronDown
    };
    let copy = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(6.0)
        .a11y_hidden()
        .child(
            ctx.search
                .title(app, look, title, fonts::title(look))
                .wrap(),
        )
        .child(
            text(summary.to_owned())
                .font(fonts::description(look))
                .color(kit.c.text_muted)
                .wrap(),
        );
    let btn = row()
        .role("button")
        .label(title.to_owned())
        .description(summary.to_owned())
        .expanded(expanded)
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(16.0)
        .items_center()
        .hover_fill(kit.alpha(kit.c.bg_accent, 0.08))
        .press_fill(ctx.app.look.fill.highlight)
        .focusable(true)
        .focus_ring(2.0, -2.0, kit.c.border_focus)
        .cursor(Cursor::Pointer)
        .child(copy)
        .child(
            icon(look.icon(chevron), fonts::icon_size(look, 16.0))
                .color(kit.alpha(kit.c.icon_accent, 0.65))
                .a11y_hidden(),
        )
        .on_press_tx(on_toggle_current_notes);
    buttons::on_return(CURRENT_NOTES_TOGGLE_KEY, btn)
}

fn current_notes_header_copy(updates: &UpdatesState) -> (String, String) {
    let version = match &updates.current_notes {
        CurrentNotesState::Loaded(release) => release.version.clone(),
        _ => installed_version().to_string(),
    };
    let title = rust_i18n::t!("What's new in v%{value1}", value1 = version).into_owned();
    let summary = match &updates.current_notes {
        CurrentNotesState::Idle => tr("Release notes"),
        CurrentNotesState::Loading { .. } => tr("Loading release notes…"),
        CurrentNotesState::Loaded(release) => release_summary(release),
        CurrentNotesState::Unavailable { .. } => tr("Release notes unavailable for this build"),
        CurrentNotesState::Failed { .. } => tr("Couldn't load release notes"),
    };
    (title, summary)
}

fn current_notes_details(look: &Look, updates: &UpdatesState, pad: f32) -> El {
    let mut details = col()
        .key(CURRENT_NOTES_BODY_KEY)
        .w_full()
        .min_w(0.0)
        .padding(pad)
        .gap(look.space.sm)
        .border_sides([1.0, 0.0, 0.0, 0.0], panel_border(look));

    match &updates.current_notes {
        CurrentNotesState::Idle | CurrentNotesState::Loading { .. } => {
            details = details.child(muted_notice(look, tr("Loading release notes…")));
        }
        CurrentNotesState::Loaded(release) => {
            if let Some(badge) = prerelease_badge(look, release.kind) {
                details = details.child(row().child(badge));
            }
            details = details
                .child(release_body(look, "settings-update-current-note", release))
                .child(link_button(
                    look,
                    CURRENT_NOTES_GITHUB_KEY,
                    tr("View on GitHub"),
                    release.url.clone(),
                ));
        }
        CurrentNotesState::Unavailable { url } => {
            details = details
                .child(muted_notice(
                    look,
                    tr("Release notes are unavailable because this version's tag was not found."),
                ))
                .child(link_button(
                    look,
                    CURRENT_NOTES_GITHUB_KEY,
                    tr("View on GitHub"),
                    url.clone(),
                ));
        }
        CurrentNotesState::Failed { failure, url } => {
            let message = match failure {
                CurrentNotesFailure::WithDetail(message) => {
                    rust_i18n::t!("Couldn't load release notes: %{message}", message = message)
                        .into_owned()
                }
                CurrentNotesFailure::Disconnected => {
                    tr("Couldn't load release notes because the request ended unexpectedly.")
                }
            };
            details = details.child(muted_notice(look, message));
            if let Some(url) = url {
                details = details.child(link_button(
                    look,
                    CURRENT_NOTES_GITHUB_KEY,
                    tr("View on GitHub"),
                    url.clone(),
                ));
            }
        }
    }
    details
}

fn muted_notice(look: &Look, message: String) -> El {
    text(message)
        .font(content_font(look))
        .color(look.kit.c.text_muted)
        .selectable(true)
        .selection_color(look.kit.selection())
        .wrap()
        .w_full()
        .min_w(0.0)
}

pub(super) use crate::settings_dialog::controls::prerelease_badge;

pub(super) fn release_body(look: &Look, key_prefix: &str, release: &ReleaseMetadata) -> El {
    let mut rendered = Vec::new();
    for (idx, block) in release.note_blocks.iter().enumerate() {
        let block_key = format!("{key_prefix}-{idx}");
        if let Some(el) = render_block(look, &block_key, block) {
            rendered.push(el);
        }
    }
    if rendered.is_empty() {
        return muted_notice(look, tr("No release notes were provided for this release."));
    }
    col().w_full().min_w(0.0).gap(6.0).children(rendered)
}

fn render_block(look: &Look, block_key: &str, block: &DocumentBlock) -> Option<El> {
    let body = TextSpec {
        font: content_font(look),
        color: look.kit.c.text_muted,
    };
    match block {
        DocumentBlock::Heading { level, markup } => {
            Some(heading_block(look, block_key, *level, markup))
        }
        DocumentBlock::Paragraph(markup) => Some(rich_text_el(look, block_key, markup, body)),
        DocumentBlock::ListItem {
            marker,
            depth,
            markup,
        } => Some(list_item_block(look, block_key, (marker, *depth), markup)),
        DocumentBlock::ListChild {
            depth,
            kind,
            markup,
        } => Some(list_child_block(look, block_key, *depth, *kind, markup)),
        DocumentBlock::Code { markup, .. } => Some(code_block(look, markup)),
        DocumentBlock::Rule => Some(rule_separator(look, 0.0)),
        DocumentBlock::ListRule { depth } => Some(rule_separator(look, nested_indent(*depth))),
        DocumentBlock::Quote(_)
        | DocumentBlock::TableRow { .. }
        | DocumentBlock::ListTableRow { .. }
        | DocumentBlock::ContainerBoundary
        | DocumentBlock::Image { .. } => None,
    }
}

fn heading_block(look: &Look, block_key: &str, level: u8, markup: &str) -> El {
    let spec = TextSpec {
        font: heading_style(look, level),
        color: look.kit.c.text_muted,
    };
    col()
        .role("heading")
        .level(u32::from(level))
        .w_full()
        .min_w(0.0)
        .pt(HEADING_TOP)
        .child(rich_text_el(look, block_key, markup, spec))
}

fn list_item_block(
    look: &Look,
    block_key: &str,
    (marker, depth): (&str, usize),
    markup: &str,
) -> El {
    let spec = TextSpec {
        font: content_font(look),
        color: look.kit.c.text_muted,
    };
    row()
        .role("listitem")
        .w_full()
        .min_w(0.0)
        .pl(list_indent(depth))
        .gap(8.0)
        .items_start()
        .child(
            text(marker.to_owned())
                .font(TextStyle {
                    weight: 700.0,
                    ..fonts::text(look)
                })
                .color(look.kit.c.text_accent)
                .mt(BULLET_TOP),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(rich_text_el(look, block_key, markup, spec)),
        )
}

fn list_child_block(
    look: &Look,
    block_key: &str,
    depth: usize,
    kind: DocumentListChildKind,
    markup: &str,
) -> El {
    let child = match kind {
        DocumentListChildKind::Heading(level) => heading_block(look, block_key, level, markup),
        DocumentListChildKind::Code(_) => code_block(look, markup),
        DocumentListChildKind::Paragraph | DocumentListChildKind::Quote => rich_text_el(
            look,
            block_key,
            markup,
            TextSpec {
                font: content_font(look),
                color: look.kit.c.text_muted,
            },
        ),
    };
    col()
        .w_full()
        .min_w(0.0)
        .pl(nested_indent(depth))
        .child(child)
}

fn code_block(look: &Look, markup: &str) -> El {
    let kit = &look.kit;
    let decoded = decode_markup(markup);
    col()
        .role("code")
        .w_full()
        .min_w(0.0)
        .padding(8.0)
        .radius(look.round(4.0))
        .fill(kit.alpha(kit.c.bg_base, kit.c.bg_base.a * 0.58))
        .border(1.0, kit.alpha(kit.c.std_border, kit.c.std_border.a * 0.24))
        .child(
            text(decoded.plain)
                .font(notes_line(TextStyle {
                    family: kit.ty.mono.family,
                    ..fonts::text(look)
                }))
                .color(kit.c.text_muted)
                .selectable(true)
                .selection_color(kit.selection())
                .wrap()
                .w_full()
                .min_w(0.0),
        )
}

fn rule_separator(look: &Look, indent: f32) -> El {
    col().w_full().min_w(0.0).pl(indent).my(4.0).child(
        el().role("separator").w_full().h(1.0).fill(
            look.kit
                .alpha(look.kit.c.std_border, look.kit.c.std_border.a * 0.4),
        ),
    )
}

/// GTK's `.release-notes-content` text: the interface font, its lines spaced out by 1.3.
fn content_font(look: &Look) -> TextStyle {
    notes_line(fonts::text(look))
}

fn notes_line(style: TextStyle) -> TextStyle {
    style.lh((gtk_line(style.size) * NOTES_LINE_HEIGHT).round())
}

fn heading_style(look: &Look, level: u8) -> TextStyle {
    let ui = look.kit.ty.ui;
    let em = if level <= 1 {
        TOP_HEADING_EM
    } else {
        HEADING_EM
    };
    notes_line(hinted(TextStyle {
        size: ui.size * em,
        weight: 700.0,
        ..ui
    }))
}

fn list_indent(depth: usize) -> f32 {
    depth.min(MAX_INDENT_DEPTH) as f32 * INDENT_STEP
}

fn nested_indent(depth: usize) -> f32 {
    (depth.min(MAX_INDENT_DEPTH) + 1) as f32 * INDENT_STEP
}

fn rich_text_el(look: &Look, block_key: &str, markup: &str, spec: TextSpec) -> El {
    let kit = &look.kit;
    let decoded = decode_markup(markup);
    let styled = build_styled_spans(&decoded, kit, spec.color);
    let mut node = text(decoded.plain)
        .key(block_key.to_owned())
        .spans(styled.spans)
        .strikes(styled.strikes)
        .font(spec.font)
        .color(spec.color)
        .selectable(true)
        .selection_color(kit.selection())
        .wrap()
        .w_full()
        .min_w(0.0);

    if styled.links.is_empty() {
        return node;
    }

    let hover = LinkPaint::new().underline(kit.c.text_accent);
    let focused = LinkPaint::new()
        .bg(kit.c.hover)
        .ring(kit.c.border_focus, 1.5)
        .underline(kit.c.text_accent);
    let mut targets = Vec::with_capacity(styled.links.len());
    for (idx, (range, uri)) in styled.links.into_iter().enumerate() {
        let link_id = format!("{block_key}-link-{idx}");
        node = node.link(
            Link::new(range, link_id.clone())
                .href(uri.clone())
                .hover(hover)
                .focused(focused)
                .help(uri.clone()),
        );
        targets.push((link_id, uri));
    }
    node.on_link(move |app: &mut App, id: &str, _: &mut Tx| {
        if let Some((_, uri)) = targets.iter().find(|(link_id, _)| link_id == id) {
            let _ = open_uri(app, uri);
        }
    })
}

fn build_styled_spans(decoded: &DecodedMarkup, kit: &Kit, base_color: Color) -> StyledRun {
    let mut cuts: Vec<usize> = decoded
        .spans
        .iter()
        .flat_map(|s| [s.range.start, s.range.end])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();

    let link_line = kit.alpha(kit.c.text_accent, 0.45);
    let mut spans = Vec::new();
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a == b {
            continue;
        }
        let mut rspan = RSpan::new(a, b);
        let mut has_style = false;
        for span in &decoded.spans {
            if span.range.start > a || b > span.range.end {
                continue;
            }
            match &span.style {
                InlineStyle::Bold => rspan = rspan.weight(700.0),
                InlineStyle::Italic => rspan = rspan.italic(),
                InlineStyle::Mono => rspan = rspan.mono(),
                InlineStyle::Underline => rspan = rspan.underline(base_color),
                InlineStyle::Link(_) => rspan = rspan.color(kit.c.text_accent).underline(link_line),
                InlineStyle::Strike => continue,
            }
            has_style = true;
        }
        if has_style {
            spans.push(rspan);
        }
    }

    let strikes = decoded
        .spans
        .iter()
        .filter(|s| matches!(s.style, InlineStyle::Strike))
        .map(|s| (s.range.start, s.range.end, None))
        .collect();
    let links = decoded
        .spans
        .iter()
        .filter_map(|s| match &s.style {
            InlineStyle::Link(uri) if !s.range.is_empty() => Some((s.range.clone(), uri.clone())),
            _ => None,
        })
        .collect();

    StyledRun {
        spans,
        strikes,
        links,
    }
}

fn decode_markup(markup: &str) -> DecodedMarkup {
    let mut plain = String::with_capacity(markup.len());
    let mut spans = Vec::new();
    let mut active: Vec<(&'static str, InlineStyle, usize)> = Vec::new();
    let mut remaining = markup;

    while let Some(lt) = remaining.find('<') {
        push_decoded_entities(&mut plain, &remaining[..lt]);
        let after_lt = &remaining[lt + 1..];
        let Some(gt) = after_lt.find('>') else {
            push_decoded_entities(&mut plain, &remaining[lt..]);
            remaining = "";
            break;
        };
        let tag = &after_lt[..gt];
        apply_markup_tag(tag, plain.len(), &mut active, &mut spans);
        remaining = &after_lt[gt + 1..];
    }
    push_decoded_entities(&mut plain, remaining);

    let end = plain.len();
    while let Some((_, style, start)) = active.pop() {
        if start < end {
            spans.push(InlineSpan {
                range: start..end,
                style,
            });
        }
    }
    spans.sort_by_key(|span| (span.range.start, span.range.end));
    DecodedMarkup { plain, spans }
}

fn apply_markup_tag(
    tag: &str,
    pos: usize,
    active: &mut Vec<(&'static str, InlineStyle, usize)>,
    spans: &mut Vec<InlineSpan>,
) {
    if let Some(closing) = tag.strip_prefix('/') {
        if let Some(idx) = active.iter().rposition(|(name, _, _)| *name == closing) {
            let (_, style, start) = active.remove(idx);
            if start < pos {
                spans.push(InlineSpan {
                    range: start..pos,
                    style,
                });
            }
        }
        return;
    }
    if let Some((name, style)) = parse_opening_tag(tag) {
        active.push((name, style, pos));
    }
}

fn parse_opening_tag(tag: &str) -> Option<(&'static str, InlineStyle)> {
    match tag {
        "b" => Some(("b", InlineStyle::Bold)),
        "i" => Some(("i", InlineStyle::Italic)),
        "s" => Some(("s", InlineStyle::Strike)),
        "tt" => Some(("tt", InlineStyle::Mono)),
        "u" => Some(("u", InlineStyle::Underline)),
        _ => {
            let raw_href = tag.strip_prefix("a href=\"")?.strip_suffix('"')?;
            let mut uri = String::with_capacity(raw_href.len());
            push_decoded_entities(&mut uri, raw_href);
            if has_web_scheme(&uri) {
                Some(("a", InlineStyle::Link(uri)))
            } else {
                Some(("a", InlineStyle::Underline))
            }
        }
    }
}

fn push_decoded_entities(out: &mut String, input: &str) {
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';')
            && let Some(decoded) = decode_entity(&after[..semi])
        {
            out.push(decoded);
            rest = &after[semi + 1..];
            continue;
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let numeric = entity.strip_prefix('#')?;
            let code = if let Some(hex) = numeric
                .strip_prefix('x')
                .or_else(|| numeric.strip_prefix('X'))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                numeric.parse::<u32>().ok()?
            };
            char::from_u32(code)
        }
    }
}
