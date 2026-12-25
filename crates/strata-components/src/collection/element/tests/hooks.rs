// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::rc::Rc;

use rune::{Color, Cx, Env, Key, KeyEvent, Mods, Runtime, WheelEvent};
use strata_kit::look::Look;

use super::fixture::FastSource;
use crate::collection::element::{Collection, CollectionState, Lines, Roles, Slot};
use crate::contract::{CollectionGeometry, EntryId, EntrySource, IndexRanges, Point, Rect};

const W: f32 = 500.0;
const H: f32 = 400.0;
const INSET: f32 = 50.0;

struct Inset;
impl Lines for Inset {
    fn per_line(&self, w: f32) -> usize {
        (((w - 2.0 * INSET) / 100.0) as usize).max(1)
    }
    fn inset(&self) -> f32 {
        INSET
    }
    fn geometry(&self, len: usize, h: f32, w: f32, _: f32) -> Box<dyn CollectionGeometry> {
        let per = self.per_line(w);
        Box::new(Grid {
            len,
            per,
            cw: (w - 2.0 * INSET) / per as f32,
            h,
        })
    }
}

struct Grid {
    len: usize,
    per: usize,
    cw: f32,
    h: f32,
}
impl CollectionGeometry for Grid {
    fn rect_of(&self, i: usize) -> Rect {
        Rect::new(
            INSET + (i % self.per) as f32 * self.cw,
            (i / self.per) as f32 * self.h,
            self.cw,
            self.h,
        )
    }
    fn index_at(&self, p: Point) -> Option<usize> {
        let x = p.x - INSET;
        if x < 0.0 || p.y < 0.0 || x >= self.cw * self.per as f32 {
            return None;
        }
        let i = (p.y / self.h) as usize * self.per + (x / self.cw) as usize;
        (i < self.len).then_some(i)
    }
    fn range_in(&self, _: Rect) -> IndexRanges {
        IndexRanges::new()
    }
    fn neighbor(&self, i: usize, d: crate::contract::Direction) -> Option<usize> {
        match d {
            crate::contract::Direction::Down => Some(i + self.per).filter(|&n| n < self.len),
            crate::contract::Direction::Up => i.checked_sub(self.per),
            _ => None,
        }
    }
    fn page_step(&self) -> usize {
        self.per
    }
}

struct Host {
    src: FastSource,
    coll: CollectionState,
    look: Look,
    bare: bool,
    grid: bool,
    sibling: bool,
    wheels: Vec<WheelEvent>,
    hover_seen: Rc<RefCell<Vec<bool>>>,
}

fn runtime(n: usize, bare: bool, grid: bool, sibling: bool) -> Runtime<Host> {
    let mut coll = CollectionState::new();
    coll.controllers.keyboard = Some(Box::new(crate::collection::keyboard::Keyboard::default()));
    let h = Host {
        src: FastSource::new(n),
        coll,
        look: Look::fallback(false),
        bare,
        grid,
        sibling,
        wheels: Vec::new(),
        hover_seen: Rc::default(),
    };
    let mut rt = Runtime::new(
        h,
        |s: &Host, _: &mut Cx<Host>| {
            let seen = s.hover_seen.clone();
            let mut c = Collection::new(
                "list",
                |s: &Host| (&s.src as &dyn EntrySource, &s.coll),
                |s: &mut Host| (&s.src as &dyn EntrySource, &mut s.coll),
                |s: &Host| &s.look,
                |_: &Host| 1,
            )
            .label(Slot::pure(move |_: &Host, rcx| {
                seen.borrow_mut().push(rcx.hover_live);
                rune::text(rcx.entry.name.to_owned())
            }))
            .on_wheel(|s: &mut Host, e, _| {
                s.wheels.push(e);
                e.mods.ctrl
            });
            if s.bare {
                c = c.bare_items();
            }
            if s.grid {
                c = c.lines(Inset).roles(Roles::GRID_CELLS);
            }
            if s.sibling {
                rune::col()
                    .size(W, H)
                    .child(rune::el().key("other").size(W, 24.0).focusable(true))
                    .child(rune::col().w(W).h(H - 24.0).child(c.build(s)))
            } else {
                rune::row().size(W, H).child(c.build(s))
            }
        },
        (W, H),
        Env::new(false, 1.0),
    );
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

fn filled_under_row_0(rt: &Runtime<Host>) -> usize {
    let row = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("row-0"))
        .unwrap()
        .path;
    rt.elements()
        .into_iter()
        .filter(|e| e.path.starts_with(&row) && e.fill != Color::TRANSPARENT && e.fill.a > 0.0)
        .count()
}

fn paints_focus_outline(rt: &Runtime<Host>, key: &str) -> bool {
    let [rx, ry, rw, rh] = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .rect;
    crate::test_paint::drawn(rt).iter().any(|i| {
        i.params[1] == rune::render::KIND_RECT
            && i.fill[3] == 0.0
            && i.border[3] > 0.5
            && i.rect[0] >= rx - 1.0
            && i.rect[1] >= ry - 1.0
            && i.rect[0] + i.rect[2] <= rx + rw + 1.0
            && i.rect[1] + i.rect[3] <= ry + rh + 1.0
    })
}

#[test]
fn bare_items_hover_live_wheel_inset_and_focus_ring() {
    // bare_items skips row fill; keyboard turns hover_live off; on_wheel intercepts Ctrl-wheel.
    let mut rt = runtime(5, false, false, false);
    rt.update(|s, _| {
        s.coll.selection.select_only(&s.src, 0);
    });
    rt.frame(1.0 / 60.0);
    assert!(filled_under_row_0(&rt) > 0);

    let mut rt = runtime(5, true, false, false);
    rt.update(|s, _| {
        s.coll.selection.select_only(&s.src, 0);
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(filled_under_row_0(&rt), 0);
    rt.pointer_down(W / 2.0, 10.0);
    rt.pointer_up(W / 2.0, 10.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.hover_seen.borrow().iter().all(|&h| h));
    rt.state.hover_seen.borrow_mut().clear();
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state.hover_seen.borrow().is_empty()
            && rt.state.hover_seen.borrow().iter().all(|&h| !h)
    );

    let mut rt = runtime(1_000, false, false, false);
    for (mods, scrolled) in [
        (
            Mods {
                ctrl: true,
                ..Mods::default()
            },
            false,
        ),
        (Mods::default(), true),
    ] {
        rt.wheel_event(WheelEvent::new(0.0, -120.0).at(W / 2.0, H / 2.0).mods(mods));
        for _ in 0..20 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.coll.scroll_offset() > 0.0, scrolled);
    }
    assert_eq!(rt.state.wheels.len(), 2);

    // Lines::inset excludes side margins from hits & layout.
    let mut rt = runtime(40, false, true, false);
    assert_eq!(rt.state.coll.per_line(), 4);
    let picked = |x: f32| {
        rt.element_at(x, 20.0)?
            .path()
            .split('/')
            .find(|s| s.starts_with("row-"))
            .map(str::to_owned)
    };
    for (x, exp) in [
        (INSET - 5.0, None),
        (INSET + 5.0, Some("row-0")),
        (W - INSET - 5.0, Some("row-3")),
        (W - INSET + 5.0, None),
    ] {
        assert_eq!(picked(x).as_deref(), exp);
    }
    rt.pointer_down(INSET + 5.0, 20.0);
    rt.pointer_up(INSET + 5.0, 20.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.coll.selection.cursor(), Some(EntryId::new(0)));

    // Cursor focus ring paints only while collection owns focus.
    let mut rt = runtime(6, false, false, true);
    rt.update(|s, _| {
        s.coll
            .selection
            .move_cursor(&s.src, 0, crate::collection::selection::AnchorRule::Keep);
        s.coll.keyboard_moved();
    });
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state.coll.focused()
            && !rt.state.coll.cursor_shown()
            && !paints_focus_outline(&rt, "row-0")
    );
    for (target, exp) in [("list", true), ("other", false), ("list", true)] {
        rt.update(move |_, tx| tx.focus(target, true));
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.coll.focused() == exp
                && rt.state.coll.cursor_shown() == exp
                && paints_focus_outline(&rt, "row-0") == exp
        );
    }
}
