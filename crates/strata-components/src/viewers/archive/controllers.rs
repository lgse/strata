// SPDX-License-Identifier: MIT

use rune::PointerButton;

use crate::collection::element::{
    Activation, Ctx, Effect, Flow, Intent, KeyController, KeyInput, PointerController,
    PointerInput, PointerPhase,
};
use crate::collection::keyboard::{Command, KeyMap, KeySettings, Keyboard, Letters, Target};
use crate::collection::selection::Extend;
use crate::contract::{Direction, EntryId, Rect};

const DRAG_THRESHOLD: f32 = rune::drag_out::DRAG_THRESHOLD;

/// How far (points) a release may land from its press and still click: Rune's click slop.
const CLICK_SLOP: f32 = 4.0;

pub fn key_map() -> KeyMap {
    let mut map = KeyMap::default_map();
    // Left and Right leave and enter folders; Escape belongs to the host.
    map.unbind(Command::Extend(Target::Step(Direction::Left)))
        .unbind(Command::Extend(Target::Step(Direction::Right)))
        .unbind(Command::Nudge(Direction::Left))
        .unbind(Command::Nudge(Direction::Right))
        .unbind(Command::Clear);
    map
}

/// The keyboard settings for the archive tree: its map, with `h j k l` moving when `letters`.
pub fn key_settings(letters: bool) -> KeySettings {
    KeySettings {
        map: key_map(),
        ..KeySettings::default()
    }
    .letters(if letters {
        Letters::Arrows
    } else {
        Letters::Pass
    })
}

#[derive(Debug, Default)]
pub struct ArchivePointer {
    pressed: Option<EntryId>,
}

impl ArchivePointer {
    /// Selects the row unless the selection already holds it.
    fn hold(cx: &mut Ctx<'_>, index: usize) {
        if !cx.selection().is_selected_at(cx.source, index) {
            cx.apply(|sel, src| sel.select_only(src, index));
        }
    }

    fn menu(input: &PointerInput, cx: &mut Ctx<'_>) -> Flow {
        let Some(i) = input.hit.index.filter(|&i| i < cx.source.len()) else {
            return Flow::Pass;
        };
        Self::hold(cx, i);
        cx.emit(Effect::Intent(Intent::ContextMenu {
            target: Some(cx.source.entry(i).id),
            anchor: Rect::new(input.window.x, input.window.y, 0.0, 0.0),
        }));
        Flow::Handled
    }

    fn drag(&mut self, input: &PointerInput, cx: &mut Ctx<'_>) {
        let far = input.travel.x.abs().max(input.travel.y.abs()) > DRAG_THRESHOLD;
        if !far && !input.cancelled {
            return;
        }
        let Some(i) = self
            .pressed
            .take()
            .filter(|_| !input.cancelled)
            .and_then(|id| cx.source.index_of(id))
        else {
            return;
        };
        Self::hold(cx, i);
        cx.emit(Effect::Intent(Intent::BeginDrag {
            ids: cx.selection().selected_ids(cx.source),
            window: input.window,
        }));
    }

    fn release(&mut self, input: &PointerInput, cx: &mut Ctx<'_>) {
        let pressed = self.pressed.take();
        let still = input.travel.x.abs() <= CLICK_SLOP && input.travel.y.abs() <= CLICK_SLOP;
        let Some(i) = input.hit.index.filter(|&i| {
            i < cx.source.len()
                && pressed == Some(cx.source.id_at(i))
                && still
                && !input.cancelled
                && input.clicks == 1
        }) else {
            return;
        };
        if input.mods.ctrl {
            cx.apply(|sel, src| sel.toggle(src, i));
            return;
        }
        if input.mods.shift {
            cx.apply(|sel, src| sel.extend_to(src, i, Extend::Replace));
            return;
        }
        cx.apply(|sel, src| sel.select_only(src, i));
        let entry = cx.source.entry(i);
        if entry.kind.is_folder_like() {
            cx.emit(Effect::Intent(Intent::Activate {
                id: entry.id,
                how: Activation::Click,
            }));
        }
    }
}

impl PointerController for ArchivePointer {
    fn pointer(&mut self, input: &PointerInput, cx: &mut Ctx<'_>) -> Flow {
        if input.button == PointerButton::Secondary && input.phase == PointerPhase::Down {
            return Self::menu(input, cx);
        }
        if input.button != PointerButton::Primary {
            return Flow::Pass;
        }
        match input.phase {
            PointerPhase::Down => {
                self.pressed = input
                    .hit
                    .index
                    .filter(|&i| i < cx.source.len())
                    .map(|i| cx.source.id_at(i))
            }
            PointerPhase::Move => self.drag(input, cx),
            PointerPhase::Up => self.release(input, cx),
        }
        Flow::Handled
    }

    fn reset(&mut self) {
        self.pressed = None;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftPasses(pub bool);

#[derive(Debug, Default)]
pub struct ArchiveKeys {
    inner: Keyboard,
}

impl ArchiveKeys {
    fn left(input: &KeyInput<'_>, cx: &Ctx<'_>) -> bool {
        cx.settings::<KeySettings>().is_some_and(|k| {
            k.map
                .chords_for(Command::Select(Target::Step(Direction::Left)))
                .iter()
                .any(|c| input.matches(c))
        })
    }
}

impl KeyController for ArchiveKeys {
    fn key(&mut self, input: &KeyInput<'_>, cx: &mut Ctx<'_>) -> Flow {
        if cx.settings::<LeftPasses>().is_some_and(|l| l.0) && Self::left(input, cx) {
            return Flow::Pass;
        }
        self.inner.key(input, cx)
    }

    fn tick(&mut self, cx: &mut Ctx<'_>) -> Flow {
        self.inner.tick(cx)
    }

    fn pointer_seen(&mut self, input: &PointerInput) {
        self.inner.pointer_seen(input);
    }

    fn reset(&mut self) {
        self.inner.reset();
    }
}
