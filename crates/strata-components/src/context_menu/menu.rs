// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{El, KeyEvent, Tx, el};
use strata_kit::look::Look;

use super::state::{ContextMenuState, MenuIntent, MenuTarget};
use super::view::{HoverHooks, KeyHook, MIN_WIDTH, Render, width_with_min};
use crate::scroll::WheelHandoff;

type Emit<S> = Rc<dyn Fn(&mut S, MenuIntent, &mut Tx)>;
type Dismissed<S> = Rc<dyn Fn(&mut S, MenuTarget, &mut Tx)>;

pub struct ContextMenu<S> {
    key: String,
    get: fn(&S) -> &ContextMenuState,
    get_mut: fn(&mut S) -> &mut ContextMenuState,
    name: String,
    min_width: f32,
    max_height: Option<f32>,
    keeps_text_selection: bool,
    full_width_separators: bool,
    start_aligned: bool,
    wheel_handoff: Option<WheelHandoff>,
    before_keys: Option<KeyHook<S>>,
    emit: Option<Emit<S>>,
    dismissed: Option<Dismissed<S>>,
}

impl<S: 'static> ContextMenu<S> {
    pub fn new(
        key: impl Into<String>,
        get: fn(&S) -> &ContextMenuState,
        get_mut: fn(&mut S) -> &mut ContextMenuState,
    ) -> Self {
        Self {
            key: key.into(),
            get,
            get_mut,
            name: String::new(),
            min_width: MIN_WIDTH,
            max_height: None,
            keeps_text_selection: false,
            full_width_separators: false,
            start_aligned: false,
            wheel_handoff: None,
            before_keys: None,
            emit: None,
            dismissed: None,
        }
    }

    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// The least width of the top-level menu's rows, inside its padding and border, in window
    /// points (floored at 160 pt).
    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    /// The greatest height the top-level menu grows to before scrolling, in window points.
    pub fn max_height(mut self, height: f32) -> Self {
        self.max_height = (height.is_finite() && height > 0.0).then_some(height);
        self
    }

    pub fn keeps_text_selection(mut self, on: bool) -> Self {
        self.keeps_text_selection = on;
        self
    }

    /// Runs the top-level menu's separators across its whole width instead of inside the
    /// rows' padding, as GTK's native popover menus drew them.
    pub fn full_width_separators(mut self, on: bool) -> Self {
        self.full_width_separators = on;
        self
    }

    /// Opens the menu with its left edge at the point, as a menu dropped from a button does,
    /// instead of centred under it.
    pub fn start_aligned(mut self, on: bool) -> Self {
        self.start_aligned = on;
        self
    }

    /// Dismisses the menu on an outside wheel tick and hands wheels inside `handoff`
    /// to their viewports (consuming wheels elsewhere, such as over the sidebar).
    pub fn wheel_handoff(mut self, handoff: WheelHandoff) -> Self {
        self.wheel_handoff = Some(handoff);
        self
    }

    /// Runs before the menu's own key handler; returning `true` consumes the key.
    pub fn before_keys(mut self, f: impl Fn(&mut S, &KeyEvent, &mut Tx) -> bool + 'static) -> Self {
        self.before_keys = Some(Rc::new(f));
        self
    }

    /// Hears the menu's intents: an item chosen. The menu has closed by then.
    pub fn on_intent(mut self, f: impl Fn(&mut S, MenuIntent, &mut Tx) + 'static) -> Self {
        self.emit = Some(Rc::new(f));
        self
    }

    pub fn on_dismiss(mut self, f: impl Fn(&mut S, MenuTarget) + 'static) -> Self {
        self.dismissed = Some(Rc::new(move |s, target, _| f(s, target)));
        self
    }

    /// Like [`Self::on_dismiss`], with the closing transaction's [`Tx`].
    pub fn on_dismiss_tx(mut self, f: impl Fn(&mut S, MenuTarget, &mut Tx) + 'static) -> Self {
        self.dismissed = Some(Rc::new(f));
        self
    }

    /// The menu's anchor element, with its surfaces pushed into `layer` while it is open.
    pub fn build(self, s: &S, look: &Look, layer: &mut Vec<El>) -> El {
        let st = (self.get)(s);
        let (Some(model), Some(at)) = (st.model(), st.at()) else {
            return el().absolute(0.0, 0.0);
        };
        let (get_mut, emit, dismissed) = (self.get_mut, self.emit, self.dismissed);
        let top_width = st.resolve_width(look.kit.ty.ui_compact.size, self.min_width, || {
            width_with_min(look, &model.header, &model.sections, self.min_width)
        });
        let open = st.submenu();
        let scroll_bars = (0..=open.len()).map(|depth| st.scroll_bar(depth)).collect();
        Render {
            key: &self.key,
            at,
            name: &self.name,
            header: &model.header,
            sections: &model.sections,
            open,
            concealed: st.is_concealed(),
            top_width,
            max_height: self.max_height,
            keeps_text_selection: self.keeps_text_selection,
            full_width_separators: self.full_width_separators,
            start_aligned: self.start_aligned,
            wheel_handoff: self.wheel_handoff,
            scroll_bars,
            look,
            before_keys: self.before_keys,
            on_select: Rc::new(move |s: &mut S, path: &[usize], tx: &mut Tx| {
                let st = get_mut(s);
                let action = st
                    .model()
                    .and_then(|m| m.item_at(path))
                    .map(|i| i.action.clone());
                let target = st.close();
                if let (Some(action), Some(target), Some(emit)) = (action, target, &emit) {
                    emit(s, MenuIntent::Activate { target, action }, tx);
                }
            }),
            on_submenu: Rc::new(move |s: &mut S, path: Vec<usize>| {
                get_mut(s).open_submenu(&path);
            }),
            close_to: Rc::new(move |s: &mut S, depth: usize| {
                get_mut(s).close_submenu(depth);
            }),
            on_dismiss: Rc::new(move |s: &mut S, tx: &mut Tx| {
                if let Some(target) = get_mut(s).close()
                    && let Some(f) = &dismissed
                {
                    f(s, target, tx);
                }
            }),
            hover: Some(HoverHooks {
                open_submenu: Rc::new(move |s: &mut S, path: &[usize]| {
                    get_mut(s).hover_open_submenu(path)
                }),
                close_to: Rc::new(move |s: &mut S, depth: usize| {
                    get_mut(s).hover_close_submenu(depth)
                }),
                suppress: Rc::new(move |s: &mut S| {
                    get_mut(s).suppress_hover();
                }),
                allow: Rc::new(move |s: &mut S| {
                    get_mut(s).allow_hover();
                }),
            }),
        }
        .build(layer)
    }
}
