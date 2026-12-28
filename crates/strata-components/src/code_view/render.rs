// SPDX-License-Identifier: MIT

use std::ops::Range;
use std::rc::Rc;

use rune::{
    Align, Color, El, Icon, Span, TextHighlight, TextStyle, Tx, col, icon, rich, row, text,
};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_kit::slots::pane;

use super::state::CodeState;
use crate::thumbnails::src_over;

/// How the view draws, from the look's Kit and strata-kit tokens.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Paint {
    pub mono: TextStyle,
    pub small: TextStyle,
    pub text: Color,
    pub muted: Color,
    pub number: Color,
    pub surface: Color,
    /// Opaque in an opaque window, so the stuck line numbers hide code scrolled under them.
    pub gutter: Color,
    pub divider: Color,
    pub selection: Color,
    pub matched: Color,
    pub focus: Color,
    pub continuation: &'static Icon,
    pub continuation_size: f32,
    /// Padding left and right of the code, and the gutter's gap after its numbers.
    pub pad: f32,
}

impl Paint {
    pub fn from_look(look: &Look) -> Paint {
        let k = &look.kit;
        let c = &k.c;
        let mono = TextStyle {
            size: k.ty.body.size,
            ..k.ty.mono
        };
        Paint {
            mono,
            small: k.ty.small,
            text: c.text_base,
            muted: c.text_muted,
            number: c.text_weak,
            surface: if look.transparency.enabled {
                Color::TRANSPARENT
            } else {
                pane::view_fill(look)
            },
            gutter: if look.transparency.enabled {
                Color::TRANSPARENT
            } else {
                src_over(pane::card_fill(look), c.bg_base)
            },
            divider: c.border_base,
            selection: k.selection(),
            matched: look.fill.highlight,
            focus: c.border_focus,
            continuation: look.icon(IconName::CornerDownRight),
            continuation_size: look.icon_size.sm.min(mono.line_px()),
            pad: look.space.md,
        }
    }

    pub fn line(&self) -> f32 {
        self.mono.line_px()
    }
}

/// What every row of one build shares.
pub(crate) struct Ctx<S> {
    pub get: fn(&S) -> &CodeState,
    pub paint: Paint,
    /// The gutter's width, or none with line numbers off.
    pub gutter: Option<f32>,
    pub wrap: bool,
    /// An empty line's accessible name.
    pub blank: String,
}

/// The digits' width for `lines` lines in `style`, with the gutter's gap.
pub(crate) fn gutter_width(lines: usize, style: TextStyle, pad: f32) -> f32 {
    let digits = lines.max(1).to_string().len().max(2);
    let w = rune::text::advance(&"0".repeat(digits), style);
    (w + 2.0 * pad).ceil()
}

pub(crate) fn row_spans(spans: Vec<Span>, row: Range<usize>) -> Vec<Span> {
    let (a, b) = (row.start as u32, row.end as u32);
    spans
        .into_iter()
        .filter(|s| s.end > a && s.start < b)
        .map(|mut s| {
            s.start = s.start.max(a) - a;
            s.end = s.end.min(b) - a;
            s
        })
        .collect()
}

pub(crate) fn build_row<S: 'static>(ctx: &Rc<Ctx<S>>, s: &S, i: usize) -> El {
    let st = (ctx.get)(s);
    let rows = st.rows();
    let r = rows.row(i);
    let p = &ctx.paint;
    let src = rows.source(i);
    let line_start = rows.line_start(r.line);
    let spans = st
        .doc()
        .and_then(|d| d.line_spans(r.line))
        .map(|sp| row_spans(sp, r.start - line_start..r.end - line_start))
        .unwrap_or_default();
    let current = st.current_match();
    let highlights: Vec<TextHighlight> = st
        .found()
        .in_row(rows, i)
        .map(|(n, m)| {
            let h = TextHighlight::new(m, p.matched);
            if Some(n) == current {
                h.key("current")
            } else {
                h
            }
        })
        .collect();
    let t = rich(src.to_owned(), spans)
        .font(p.mono)
        .color(p.text)
        .key("t")
        .selectable(true)
        .selection_color(p.selection)
        .text_highlights(highlights);
    let t = if src.is_empty() {
        t.label(ctx.blank.clone())
    } else {
        t
    };
    let t = if ctx.wrap {
        // Code breaks inside a token too long for the pane, not past its edge.
        t.wrap_anywhere().w_full()
    } else {
        t.single_line()
    };
    let row_fill = st.highlights.live_for(i, r.line);
    let code = if ctx.gutter.is_some() {
        col()
            .grow(1.0)
            .min_w(0.0)
            .pr(p.pad)
            .live_fill(&row_fill)
            .child(t)
    } else {
        col()
            .grow(1.0)
            .min_w(0.0)
            .px(p.pad)
            .live_fill(&row_fill)
            .child(t)
    };
    let mut out = row().w_full().items_start();
    if let Some(w) = ctx.gutter {
        out = out.child(build_gutter_cell(ctx, (r.line, r.cont), w));
    }
    let out = out.child(code);
    let pos = (ctx.get)(s).position.clone();
    out.on_layout_tx(move |_: &mut S, rect, tx: &mut Tx| {
        tx.live_only();
        pos.row(i, rect, tx);
    })
}

fn build_gutter_cell<S: 'static>(ctx: &Rc<Ctx<S>>, (line, cont): (usize, bool), w: f32) -> El {
    let p = &ctx.paint;
    let mut n = if cont {
        row()
            .key("n")
            .h(p.line())
            .items_center()
            .justify_end()
            .child(
                icon(p.continuation, p.continuation_size)
                    .color(p.number)
                    .a11y_hidden(),
            )
    } else {
        text((line + 1).to_string())
            .font(p.mono)
            .color(p.number)
            .align(Align::End)
            .key("n")
    };
    n = n.w(w + p.pad).pr(2.0 * p.pad).a11y_hidden();
    if ctx.wrap {
        return n.fill(p.surface);
    }
    // The numbers stay while the code scrolls sideways under them.
    n.fill(p.gutter).sticky_left(0.0)
}
