// SPDX-License-Identifier: MIT

use std::rc::Rc;
use std::time::Duration;

use rune::{Align, Anim, Curve, Cx, Easing, El, LiveRegion, Transition, col, el, icon, row, text};
use rune_kit::{HoverCard, Placement, Spinner};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_kit::slots::{collection as rows_tokens, columns as tokens};

use super::place::{Side, WIDTH};
use super::{More, Origin, PeekStatus, Shared};
use crate::contract::Entry;
use crate::thumbnails::picture;

const BODY_MIN_ROWS: f32 = 4.0;

const HEADER_LINE_OPACITY: f32 = 0.24;

/// How far the card slides away from its anchor edge as it opens (in points).
const SLIDE_OFFSET: f32 = 16.0;

/// The open peek's card, anchored to its folder's row.
pub(super) fn card<S: 'static>(sh: &Rc<Shared<S>>, s: &S, cx: &Cx<S>) -> Option<El> {
    let state = (sh.get)(s);
    let target = state.target()?.clone();
    let side = state.placement().map_or(Side::Right, |p| p.side);
    let look = (sh.look)(s);
    let animate = look.animations && !cx.is_reduced_motion();
    let content = body(sh, s, look);
    let hover = sh.clone();
    let mut layer = Vec::new();
    let _ = HoverCard::new(format!("{}-peek", target.collection))
        .placement(Placement::RightStart)
        .gutter(0.0)
        .width(WIDTH)
        .role("group")
        .label(sh.labels.peek.clone())
        .on_hover_tx(move |s: &mut S, inside, tx| {
            let change = (hover.get_mut)(s).card_rest(inside);
            hover.changed(s, change, tx);
        })
        .child(content)
        .open(true)
        .build(&look.kit, &mut layer);
    let surface = layer.pop()?;
    let shown = state.lives.shown.clone();
    let mut surface = apply_transition(surface, side, sh.behavior.slide, animate)
        .live_opacity(&shown)
        .hover_delays(Duration::ZERO, sh.behavior.close);
    if target.origin == Origin::Keyboard {
        surface = surface.live_region(LiveRegion::Polite);
    }
    Some(surface)
}

fn slide_offset(side: Side) -> f32 {
    match side {
        Side::Left => SLIDE_OFFSET,
        Side::Right | Side::Over => -SLIDE_OFFSET,
    }
}

fn apply_transition(surface: El, side: Side, duration: Duration, animate: bool) -> El {
    let secs = duration.as_secs_f32();
    if !animate || !secs.is_finite() || secs <= 0.0 {
        return surface
            .transition(Transition::none())
            .frame_motion(Anim::INSTANT)
            .instant_changes();
    }
    surface
        .transition(Transition::offset(slide_offset(side), 0.0).combined(Transition::opacity()))
        .transition_motion(
            Curve::tween(secs, Easing::EASE_OUT),
            Curve::tween(secs, Easing::EASE_IN),
        )
}

fn body<S: 'static>(sh: &Rc<Shared<S>>, s: &S, look: &Look) -> El {
    let k = &look.kit;
    let c = (sh.contents)(s);
    let labels = &sh.labels;
    let loading = *c.status == PeekStatus::Loading;

    let mut header = row()
        .w_full()
        .h(look.row.columns)
        .px(tokens::header_inset(look))
        .gap(look.space.xs)
        .items_center()
        .border_sides(
            [0.0, 0.0, tokens::edge_width(look), 0.0],
            tokens::fade(look, k.c.std_border, HEADER_LINE_OPACITY),
        )
        .child(
            text(c.title.to_owned())
                .key("peek-heading")
                .role("heading")
                .font(k.ty.ui_compact)
                .color(k.c.text_muted)
                .truncate_middle()
                .shrink()
                .grow(1.0)
                .min_w(0.0),
        );
    if loading {
        header = header.child(
            el().key("peek-loading")
                .role("progressbar")
                .label(labels.loading.clone())
                .child(
                    Spinner::new()
                        .size(look.icon_size.sm)
                        .build(k)
                        .a11y_hidden(),
                ),
        );
    }

    let n = c.entries.len();
    let shown = n.min(sh.behavior.rows);
    let body_min = BODY_MIN_ROWS * look.row.columns + 2.0 * look.space.xs;
    let mut list = col().w_full().min_h(body_min).py(look.space.xs);
    if shown > 0 {
        let rows = (0..shown).map(|i| entry_row(sh, s, look, c.entries.entry(i), i, shown));
        list = list.child(col().key("peek-rows").role("list").w_full().children(rows));
        let more = c
            .more
            .or_else(|| (n > shown).then(|| More::Exactly(n - shown)))
            .filter(|m| matches!(m, More::Exactly(n) | More::AtLeast(n) if *n > 0));
        if let Some(more) = more {
            list = list.child(
                text((labels.more)(more))
                    .key("peek-more")
                    .font(k.ty.ui_compact)
                    .color(k.c.text_muted)
                    .truncate()
                    .px(rows_tokens::row_inset(look) + look.space.sm)
                    .py(look.space.xxs),
            );
        }
    } else {
        match c.status {
            PeekStatus::Loading => {}
            PeekStatus::Ready => {
                list = list.child(
                    message(look, body_min).child(
                        text(labels.empty.clone())
                            .key("peek-empty")
                            .font(k.ty.ui_compact)
                            .color(k.c.text_muted),
                    ),
                );
            }
            PeekStatus::Error(why) => {
                let line = |key: &str, t: String| {
                    text(t)
                        .key(key)
                        .font(k.ty.ui_compact)
                        .color(k.c.danger.fg)
                        .align(Align::Center)
                        .wrap()
                        .shrink()
                };
                list = list.child(
                    message(look, body_min)
                        .child(line("peek-error", labels.unreadable.clone()))
                        .child(line("peek-error-message", why.clone())),
                );
            }
        }
    }

    let open = sh.clone();
    col().w_full().child(header).child(list).child(
        el().key("peek-open")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .a11y_hidden()
            .on_background_press(move |s: &mut S, tx: &mut rune::Tx| {
                let target = (open.get)(s).target().cloned();
                (open.get_mut)(s).close();
                open.changed(s, super::Change::Closed, tx);
                if let (Some(target), Some(f)) = (target, &open.on_open) {
                    f(s, target, tx);
                }
            }),
    )
}

fn message(look: &Look, body_min: f32) -> El {
    col()
        .w_full()
        .min_h(body_min - 2.0 * look.space.xs)
        .px(look.space.md)
        .gap(look.space.xxs)
        .center()
}

fn entry_row<S>(
    sh: &Shared<S>,
    s: &S,
    look: &Look,
    entry: Entry<'_>,
    i: usize,
    shown: usize,
) -> El {
    let k = &look.kit;
    let folder = entry.kind.is_folder_like();
    let size = look.icon_size.md;
    let mark = crate::thumbnails::entry_glyph(look, entry, size, k.c.icon_accent);
    // Files a little fainter than folders, while hidden rows target `min(file_op, hidden_op)` on the glyph.
    let hidden_op = rows_tokens::hidden_opacity(look);
    let file_op = rows_tokens::file_icon_opacity(look);
    let mark_op = if folder {
        1.0
    } else if entry.hidden {
        if hidden_op > file_op && hidden_op > 0.0 {
            file_op / hidden_op
        } else {
            1.0
        }
    } else {
        file_op
    };
    let mark = if mark_op < 1.0 {
        mark.opacity(mark_op)
    } else {
        mark
    };
    let mark = match (&sh.thumbs, entry.thumbnail) {
        (Some(store), Some(key)) if store(s).enabled() => {
            picture(&store(s).thumb(key), mark, size, size)
        }
        _ => row().w(size).h(size).center().a11y_hidden().child(mark),
    };
    let mut r = row()
        .key(format!("peek-row-{}", entry.id.get()))
        .role("listitem")
        .label(entry.name.to_owned())
        .position_in_set(i + 1, shown)
        .w_full()
        .h(look.row.columns)
        .px(rows_tokens::row_inset(look) + look.space.sm)
        .gap(look.space.sm)
        .items_center()
        .child(mark)
        .child(
            text(entry.name.to_owned())
                .a11y_hidden()
                .font(k.ty.ui_compact)
                .color(k.c.text_base)
                .truncate_middle()
                .shrink()
                .grow(1.0)
                .min_w(0.0),
        );
    if folder {
        r = r.child(
            icon(look.icon(IconName::ChevronRight), look.icon_size.sm)
                .color(k.c.icon_accent)
                .opacity(0.55)
                .a11y_hidden(),
        );
    }
    if entry.hidden {
        let opacity = rows_tokens::hidden_opacity(look);
        if opacity < 1.0 {
            r = r.opacity(opacity);
        }
    }
    r
}
