// SPDX-License-Identifier: MIT

mod caret;
mod copy;
mod find;
mod lang;
mod model;
mod render;
mod shown;
mod state;
mod table;

#[cfg(test)]
mod tests;

use std::rc::Rc;
use std::sync::Arc;

use rune::{Cx, El, GrowthSpec, Key, KeyEvent, PointerPress, ScrollSpec, Tx, col, row, text};
use strata_kit::look::Look;

use crate::code_view::highlight::CodeBlocks;
use crate::contract::Point as ScreenPoint;
use crate::scroll::position::{
    PositionBarSpec, PositionConfig, PositionKeys, configure_position_bar, position_bar,
    position_slot,
};
use crate::scroll::{BarLook, anchor, overlay};

pub use caret::DocPos;
pub(crate) use find::Folded;
pub use find::{Match, Point};
pub use lang::grammar_token;
pub use model::{
    Cell, Document, ListChildKind, Media, Span, SpanStyle, Unit, UnitKind, char_spans,
};
pub use render::{DocumentLabels, HEADING_SCALE};
pub use rune_kit::SortDir;
pub use state::{COPIED_FOR, DOUBLE_CLICK, DocumentState, MediaState};
pub use table::{MAX_WIDTH as TABLE_MAX_WIDTH, MIN_WIDTH as TABLE_MIN_WIDTH};

use render::{Ctx, IntentFn, Paint, build_row, unwrapped_width};

/// A row's height before Rune measures it.
const ESTIMATED_ROW: f32 = 28.0;

/// What the view tells the host.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DocumentIntent {
    /// A link was clicked: Strata opens `http` and `https` links externally.
    OpenLink(Arc<str>),
    Leave,
    /// Secondary press (or Menu key) inside the document view, in window points.
    ContextMenu(ScreenPoint),
}

/// The document view: `DocumentView::new(get, get_mut) … .build(s, look, cx)`.
pub struct DocumentView<S> {
    get: fn(&S) -> &DocumentState,
    get_mut: fn(&mut S) -> &mut DocumentState,
    blocks: Option<CodeBlocks>,
    labels: Rc<DocumentLabels>,
    intent: Option<IntentFn<S>>,
    document_home_end: bool,
}

impl<S: 'static> DocumentView<S> {
    /// The view of the [`DocumentState`] that `get` and `get_mut` find in the app's state.
    pub fn new(get: fn(&S) -> &DocumentState, get_mut: fn(&mut S) -> &mut DocumentState) -> Self {
        DocumentView {
            get,
            get_mut,
            blocks: None,
            labels: Rc::new(DocumentLabels::default()),
            intent: None,
            document_home_end: false,
        }
    }

    pub fn blocks(mut self, blocks: &CodeBlocks) -> Self {
        self.blocks = Some(blocks.clone());
        self
    }

    pub fn labels(mut self, labels: DocumentLabels) -> Self {
        self.labels = Rc::new(labels);
        self
    }

    pub fn on_intent(mut self, f: impl Fn(&mut S, DocumentIntent, &mut Tx) + 'static) -> Self {
        self.intent = Some(Rc::new(f));
        self
    }

    /// Whether plain `Home` / `End` scroll to document edges instead of moving to line edges.
    pub fn document_home_end(mut self, on: bool) -> Self {
        self.document_home_end = on;
        self
    }

    pub fn build(self, s: &S, look: &Look, cx: &mut Cx<S>) -> El {
        let DocumentView {
            get,
            get_mut,
            blocks,
            labels,
            intent,
            document_home_end,
        } = self;
        let st = get(s);
        let paint = Paint::from_look(look);
        let key = st.view_key().to_owned();
        let list_key = st.list_key();
        let scroll_key = st.scroll_key();
        let bar_look = BarLook::app(look);
        let units_len = st.document().units.len();
        configure_position_bar(
            &st.position,
            cx,
            PositionConfig {
                key: &key,
                keys: PositionKeys {
                    scroll: scroll_key.clone(),
                    list: list_key.clone(),
                    row_prefix: format!("{key}-u"),
                    fixed: None,
                },
                rows: units_len,
                look: bar_look,
            },
        );
        let width = cx.layout_with(&scroll_key, |r| r[2].round());
        let ctx = Rc::new(Ctx {
            get,
            get_mut,
            paint,
            labels: labels.clone(),
            blocks,
            intent: intent.clone(),
            width,
        });
        let wrap = st.wraps();
        let content = st.content();
        let rows_ctx = ctx.clone();
        let mut list = col()
            .key(list_key.clone())
            .w_full()
            .growth(GrowthSpec::default())
            .selection_group(true);
        if !wrap {
            let content_w = unwrapped_width(st, &paint);
            if let Some(vp_w) = width
                && content_w > vp_w
            {
                list = list.min_w(content_w);
            }
        }
        let list = list
            .virtual_rows(
                units_len,
                ESTIMATED_ROW,
                move |s: &S, i| get(s).row_key(i).into(),
                move |s: &S, i| build_row(&rows_ctx, s, i),
            )
            .virtual_rows_version((key.as_str(), st.revision()))
            .on_visible_rows(move |s: &mut S, r| get_mut(s).set_visible(r))
            .on_selection_change(move |s: &mut S, change, tx: &mut Tx| {
                if !get_mut(s).on_selection_change(change.selection()) {
                    tx.live_only();
                }
            })
            .selection_copy(move |sel| Some(content.copy(sel)));
        let (pos, sideways) = (st.position.clone(), st.sideways.clone());
        let pos_vp = st.position.clone();
        let viewport = col()
            .key(scroll_key.clone())
            .w_full()
            .h_full()
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(move |p| {
                pos.follow(p);
                sideways.follow(p);
            })
            .on_layout_tx(move |_: &mut S, rect, tx: &mut Tx| {
                tx.live_only();
                pos_vp.viewport(rect);
            })
            .on_background_press_tx(move |s: &mut S, tx: &mut Tx| {
                if !get_mut(s).on_pointer_press() {
                    tx.live_only();
                }
            })
            .press_on_down();
        let viewport = if wrap { viewport } else { viewport.scroll_xy() };
        let viewport = viewport.child(list);
        let viewport_body = build_viewport_body::<S>(st, viewport, &key, &scroll_key, look);
        let mut body = row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(col().grow(1.0).min_w(0.0).h_full().child(viewport_body));
        if st.position_sync.overflow() {
            let percent = (st.position.progress() * 100.0).round() as u32;
            body = body.child(position_slot(bar_look)).child(position_bar(
                s,
                PositionBarSpec {
                    key: &key,
                    scroll_key: &scroll_key,
                    label: labels.position.clone(),
                    value: format!("{percent}%"),
                    rows: units_len,
                    look: bar_look,
                    focus: paint.focus,
                },
                move |s: &S| get(s).position.clone(),
            ));
        }
        let menu_intent = intent.clone();
        let key_ctx = KeyCtx {
            get_mut,
            intent,
            document_home_end,
        };
        let mut root = col()
            .key(key)
            .role("document")
            .label(labels.document.clone())
            .w_full()
            .h_full()
            .min_h(0.0)
            .focusable(true)
            .no_focus_ring()
            .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| key_in(s, ev, tx, &key_ctx));
        if let Some(emit) = menu_intent {
            root = root.on_secondary_press(move |s: &mut S, p: PointerPress, tx: &mut Tx| {
                emit(
                    s,
                    DocumentIntent::ContextMenu(ScreenPoint::new(p.x, p.y)),
                    tx,
                );
            });
        }
        for notice in &st.document().notices {
            root = root.child(
                col()
                    .w_full()
                    .px(look.space.lg)
                    .pt(look.space.md)
                    .on_background_press_tx(move |s: &mut S, tx: &mut Tx| {
                        if !get_mut(s).on_pointer_press() {
                            tx.live_only();
                        }
                    })
                    .press_on_down()
                    .child(
                        col()
                            .w_full()
                            .fill(look.kit.c.info.bg)
                            .border(1.0, look.kit.c.info.border)
                            .radius(look.round(5.0))
                            .px(9.0)
                            .py(7.0)
                            .child(
                                text(notice.clone())
                                    .wrap()
                                    .w_full()
                                    .font(paint.small)
                                    .color(paint.text)
                                    .selectable(true)
                                    .selection_color(paint.selection),
                            ),
                    ),
            );
        }
        root.child(body)
    }
}

fn build_viewport_body<S: 'static>(
    st: &DocumentState,
    viewport: El,
    key: &str,
    scroll_key: &str,
    look: &Look,
) -> El {
    let area = overlay(viewport, []);
    if st.wraps() {
        return area;
    }
    let bar = st.sideways.build::<S>(
        &format!("{key}-sideways"),
        scroll_key,
        BarLook::app(look).horizontal(),
    );
    st.sideways.area(area.child(anchor(0.0, 0.0, bar)))
}

/// Vertical line-scroll step in points for arrow-key scrolling.
const SCROLL_STEP: f32 = 40.0;

struct KeyCtx<S> {
    get_mut: fn(&mut S) -> &mut DocumentState,
    intent: Option<IntentFn<S>>,
    document_home_end: bool,
}

fn key_in<S: 'static>(s: &mut S, ev: &KeyEvent, tx: &mut Tx, ctx: &KeyCtx<S>) -> bool {
    let m = ev.mods;
    // Rune's plain chord: with Shift or Alt added, Ctrl+A and Ctrl+C are the app's.
    let plain = !m.shift && !m.alt;
    let st = (ctx.get_mut)(s);
    if ev.is_command('a') && plain {
        st.select_all_text(tx);
        return true;
    }
    if ev.key == Key::Escape && st.clear_table_selection() {
        return true;
    }
    if copy_shortcut(st, ev, plain, tx) {
        return true;
    }
    if is_plain_left(ev)
        && let Some(f) = ctx.intent.clone()
    {
        f(s, DocumentIntent::Leave, tx);
        return true;
    }
    if scroll_key_in(st, ev, ctx.document_home_end, tx) {
        return true;
    }
    if caret::handles_key(ev) {
        st.sync_caret_from_selection(tx.text_selection());
        if let Some(handled) = caret::on_key(st, ev, tx) {
            return handled;
        }
    }
    false
}

fn scroll_key_in(st: &DocumentState, ev: &KeyEvent, document_home_end: bool, tx: &mut Tx) -> bool {
    let m = ev.mods;
    if m.ctrl || m.cmd || m.shift || m.alt {
        return false;
    }
    match ev.key {
        Key::Up | Key::Down => {
            let delta = if ev.key == Key::Up {
                -SCROLL_STEP
            } else {
                SCROLL_STEP
            };
            tx.scroll_to_y(st.scroll_key(), (st.scroll_offset() + delta).max(0.0));
            true
        }
        Key::PageUp | Key::PageDown => {
            tx.scroll_page(st.scroll_key(), if ev.key == Key::PageUp { -1 } else { 1 });
            true
        }
        Key::Home | Key::End if document_home_end => {
            st.scroll_to_edge(ev.key == Key::End, tx);
            true
        }
        _ => false,
    }
}

fn copy_shortcut(st: &mut DocumentState, ev: &KeyEvent, plain: bool, tx: &mut Tx) -> bool {
    if !(ev.is_command('c') && plain) {
        return false;
    }
    if let Some(text) = st.copy_table_selection() {
        tx.copy(text);
        return true;
    }
    if st.all_selected() {
        if tx.text_selection().is_some_and(|sel| st.reads_whole(sel)) {
            tx.copy(st.copy_all());
            return true;
        }
        st.sync_caret_from_selection(tx.text_selection());
    }
    if let Some(text) = st.copy_keyboard_if_valid(tx.text_selection()) {
        tx.copy(text);
        return true;
    }
    false
}

fn is_plain_left(ev: &KeyEvent) -> bool {
    let m = ev.mods;
    ev.key == Key::Left && !(m.ctrl || m.cmd || m.shift || m.alt)
}
