// SPDX-License-Identifier: MIT

//! The modal shell: backdrop, motion, dismissal, sizing and key routing around any panel.

use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use rune::{
    Anim, Color, Cursor, El, Key, KeyEvent, Mods, Spring, SpringPair, Transition, Tx, col, el,
};
use strata_kit::look::Look;

use super::keys::{self, Route};
use super::{
    BACKDROP_BLUR, BACKDROP_KEY, CLOSING_SHIELD_KEY, ENTRANCE_SCALE, MOTION_SECONDS, PANEL_RADIUS,
    WIDTH,
};

const MAX_KEPT_STANDALONE_SHIELDS: usize = 64;
/// Delay before querying `Tx::read_presented` for a closing shield's `Spring::new(MOTION_SECONDS, 0.0)`
/// opacity fade (`1.0 -> 0.0`). The spring crosses Rune's `0.001` hit-test cutoff at `~0.294 s`,
/// so waiting `0.31 s` avoids per-frame commits during the fade and usually unmounts in one read.
const SHIELD_POLL_INITIAL_DELAY: f64 = 0.31;
const SHIELD_POLL_RETRY_STEP: f64 = 1.0 / 60.0;
/// Hard safety cap for `ClosingShield::poll` so a hidden, covered, minimized, or frozen window
/// (`time_scale == 0.0`) whose presented opacity never advances still disarms cleanly instead of
/// rescheduling `wake_after` indefinitely.
const SHIELD_POLL_MAX_DURATION: f64 = 1.5;
const HIT_TEST_OPACITY_CUTOFF: f32 = 0.001;

type StandaloneKey = (TypeId, u64, String);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum InstantCover {
    #[default]
    None,
    Open,
    Closing,
}

#[derive(Clone, Copy, Default)]
struct ShieldPass {
    animated_open: bool,
    instant_open: bool,
    instant_after_animated: bool,
    animated_above_instant: bool,
    animated_insert_at: Option<usize>,
    cover_instant: InstantCover,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum ShieldPhase {
    #[default]
    Idle,
    Open,
    Closing {
        generation: u64,
        started_at: Option<f64>,
        next_check_at: Option<f64>,
    },
}

#[derive(Debug)]
struct ShieldCore {
    key: String,
    phase: Cell<ShieldPhase>,
    last_clock: Cell<Option<f64>>,
    generation: Cell<u64>,
    instant_was_open: Cell<bool>,
    above_instant: Cell<bool>,
    last_insert_at: Cell<Option<usize>>,
    cover_synced: Cell<bool>,
}

impl ShieldCore {
    fn reset_to_idle(&self) {
        self.phase.set(ShieldPhase::Idle);
        self.above_instant.set(false);
        self.last_insert_at.set(None);
        self.cover_synced.set(true);
    }
}

/// Tracks the lifecycle of a full-window non-modal closing shield for one dialog layer.
///
/// Nothing is mounted at startup or while idle. Once an animated dialog opens inside
/// [`ClosingShield::scope`], the shield mounts inert behind it (`opacity = 1.0`). When the last
/// animated dialog in that scope closes, the shield fades out on the same exit spring as the
/// backdrop (`MOTION_SECONDS`), swallowing pointer and wheel input until [`ClosingShield::poll`]
/// observes the presented shield drop to or below Rune's hit-test opacity cutoff (`0.001`) and
/// unmounts it cleanly.
#[derive(Debug)]
pub struct ClosingShield {
    core: Rc<ShieldCore>,
}

impl Default for ClosingShield {
    fn default() -> Self {
        Self::new(CLOSING_SHIELD_KEY)
    }
}

impl ClosingShield {
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            core: Rc::new(ShieldCore {
                key: key.into(),
                phase: Cell::new(ShieldPhase::Idle),
                last_clock: Cell::new(None),
                generation: Cell::new(0),
                instant_was_open: Cell::new(false),
                above_instant: Cell::new(false),
                last_insert_at: Cell::new(None),
                cover_synced: Cell::new(true),
            }),
        }
    }

    /// Runs `build` while tracking dialogs built inside it, returning `build`'s output together
    /// with an optional full-window closing shield to insert into the overlay layer at
    /// [`ClosingShield::insert_index`].
    ///
    /// Pass `animate = look.animations && !cx.is_reduced_motion()`. Disabling animations or newly
    /// opening an instant dialog to supersede a closing fade immediately disarms and unmounts the
    /// shield; an already-open instant sibling underneath an animated dialog never disarms it.
    pub fn scope<S: 'static, R>(
        &self,
        animate: bool,
        build: impl FnOnce() -> R,
    ) -> (R, Option<El>) {
        let cover_instant = if animate && self.core.above_instant.get() {
            match self.core.phase.get() {
                ShieldPhase::Idle => InstantCover::None,
                ShieldPhase::Open => InstantCover::Open,
                ShieldPhase::Closing { .. } => InstantCover::Closing,
            }
        } else {
            InstantCover::None
        };
        let initial = ShieldPass {
            cover_instant,
            ..ShieldPass::default()
        };
        let previous = SHIELD_PASS.replace(Some(initial));
        let _guard = RestoreShieldPass(previous);
        let value = build();
        let pass = SHIELD_PASS.get().unwrap_or_default();
        drop(_guard);

        let prev_instant = self.core.instant_was_open.replace(pass.instant_open);
        let superseded_by_instant = !pass.animated_open && pass.instant_open && !prev_instant;
        let still_covering = pass.animated_open
            && (!pass.instant_open
                || pass.animated_above_instant
                || !self.core.above_instant.get());

        let shield = if !animate || superseded_by_instant {
            self.disarm();
            None
        } else if still_covering {
            self.mark_open(pass.animated_above_instant, pass.animated_insert_at);
            Some(closing_shield::<S>(
                self.core.key.clone(),
                1.0,
                Anim::INSTANT,
            ))
        } else {
            self.begin_or_continue_closing::<S>()
        };
        (value, shield)
    }

    /// Layer index at which to insert the element returned by [`ClosingShield::scope`], given the
    /// layer length before (`base`) and after (`end`) building the scoped dialogs.
    ///
    /// When an animated dialog stacks above an open `.instant()` dialog, the shield sits right
    /// above that instant dialog (below the animated dialog while open, and at `end` while fading
    /// out) so clicks during the fade cannot fall through onto the instant dialog beneath.
    pub fn insert_index(&self, base: usize, end: usize) -> usize {
        if !self.core.above_instant.get() {
            return base.min(end);
        }
        match self.core.phase.get() {
            ShieldPhase::Open => self
                .core
                .last_insert_at
                .get()
                .unwrap_or(base)
                .clamp(base, end),
            ShieldPhase::Closing { .. } => end,
            ShieldPhase::Idle => base.min(end),
        }
    }

    /// Disarms any active or closing shield so the next view build omits it immediately.
    pub fn disarm(&self) {
        self.core.reset_to_idle();
    }

    /// Whether a closing shield fade is currently in progress.
    pub fn is_closing(&self) -> bool {
        matches!(self.core.phase.get(), ShieldPhase::Closing { .. })
    }

    /// Whether the shield is currently armed or fading out above an open `.instant()` dialog.
    pub fn is_above_instant(&self) -> bool {
        self.core.above_instant.get() && !self.is_idle()
    }

    /// Polls an active closing shield so it unmounts once its exit fade crosses Rune's hit-test
    /// cutoff (`opacity <= 0.001`), or after [`SHIELD_POLL_MAX_DURATION`] if animation progress is
    /// stalled (e.g. a hidden, covered, minimized, or frozen window). Call from the host's
    /// `poll(state, clock, tx)`.
    pub fn poll<S: 'static>(&self, clock: f64, tx: &mut Tx) -> bool {
        self.core.last_clock.set(Some(clock));
        let ShieldPhase::Closing {
            generation,
            started_at,
            next_check_at,
        } = self.core.phase.get()
        else {
            return !self.is_idle() && !self.core.cover_synced.replace(true);
        };
        let started = started_at.unwrap_or(clock);
        let due = next_check_at.unwrap_or(started + SHIELD_POLL_INITIAL_DELAY);
        if started_at.is_none() || next_check_at.is_none() {
            self.core.phase.set(ShieldPhase::Closing {
                generation,
                started_at: Some(started),
                next_check_at: Some(due),
            });
        }
        let deadline = started + SHIELD_POLL_MAX_DURATION;
        if clock + 1e-6 >= deadline {
            self.core.reset_to_idle();
            return true;
        }
        let sync_cover = !self.core.cover_synced.replace(true);
        if sync_cover {
            // Keep the inner panel cover's opacity spring animated even though this follow-up
            // commit originates from `poll` rather than direct input.
            tx.animated();
        }
        if clock + 1e-6 < due {
            let wait = (due - clock).max(SHIELD_POLL_RETRY_STEP);
            tx.wake_after(Duration::from_secs_f64(wait));
            return sync_cover;
        }
        let core = Rc::clone(&self.core);
        tx.read_presented(
            self.core.key.clone(),
            move |_: &mut S, drawn, tx: &mut Tx| {
                let ShieldPhase::Closing {
                    generation: current,
                    ..
                } = core.phase.get()
                else {
                    return;
                };
                if current != generation {
                    return;
                }
                let expired = clock + SHIELD_POLL_RETRY_STEP + 1e-6 >= deadline;
                if expired || drawn.is_none_or(|(_, opacity)| opacity <= HIT_TEST_OPACITY_CUTOFF) {
                    core.reset_to_idle();
                } else {
                    core.phase.set(ShieldPhase::Closing {
                        generation,
                        started_at: Some(started),
                        next_check_at: Some(clock + SHIELD_POLL_RETRY_STEP),
                    });
                    tx.wake_after(Duration::from_secs_f64(SHIELD_POLL_RETRY_STEP));
                }
            },
        );
        false
    }

    fn clone_handle(&self) -> Self {
        Self {
            core: Rc::clone(&self.core),
        }
    }

    fn is_idle(&self) -> bool {
        self.core.phase.get() == ShieldPhase::Idle
    }

    fn mark_open(&self, above_instant: bool, insert_at: Option<usize>) {
        let newly_above = above_instant && (!self.core.above_instant.get() || self.is_idle());
        self.core.phase.set(ShieldPhase::Open);
        self.core.above_instant.set(above_instant);
        self.core.last_insert_at.set(insert_at);
        if newly_above {
            self.core.cover_synced.set(false);
        }
    }

    fn begin_or_continue_closing<S: 'static>(&self) -> Option<El> {
        match self.core.phase.get() {
            ShieldPhase::Idle => None,
            ShieldPhase::Open => {
                let generation = self.core.generation.get().wrapping_add(1);
                self.core.generation.set(generation);
                let started_at = self.core.last_clock.get();
                let next_check_at = started_at.map(|t| t + SHIELD_POLL_INITIAL_DELAY);
                self.core.cover_synced.set(!self.core.above_instant.get());
                self.core.phase.set(ShieldPhase::Closing {
                    generation,
                    started_at,
                    next_check_at,
                });
                Some(closing_shield::<S>(
                    self.core.key.clone(),
                    0.0,
                    Spring::new(MOTION_SECONDS, 0.0).into(),
                ))
            }
            ShieldPhase::Closing { .. } => Some(closing_shield::<S>(
                self.core.key.clone(),
                0.0,
                Spring::new(MOTION_SECONDS, 0.0).into(),
            )),
        }
    }
}

thread_local! {
    static SHIELD_PASS: Cell<Option<ShieldPass>> = const { Cell::new(None) };
    static STANDALONE_SHIELDS: RefCell<HashMap<StandaloneKey, ClosingShield>> =
        RefCell::new(HashMap::new());
}

struct RestoreShieldPass(Option<ShieldPass>);

impl Drop for RestoreShieldPass {
    fn drop(&mut self) {
        SHIELD_PASS.set(self.0);
    }
}

/// Polls closing shields armed by standalone [`DialogShell`] callers for state type `S` (outside
/// [`ClosingShield::scope`]) so they unmount cleanly once their exit fade settles.
///
/// Multi-runtime hosts sharing the same state type `S` on one thread should own a per-window
/// [`ClosingShield`] with [`ClosingShield::scope`] and [`ClosingShield::poll`] instead.
pub fn poll_standalone_closing_shields<S: 'static>(clock: f64, tx: &mut Tx) -> bool {
    let state_type = TypeId::of::<S>();
    let active: Vec<ClosingShield> = STANDALONE_SHIELDS.with(|shields| {
        let mut shields = shields.borrow_mut();
        shields.retain(|_, shield| !shield.is_idle());
        shields
            .iter()
            .filter(|((ty, _, _), _)| *ty == state_type)
            .map(|(_, shield)| shield.clone_handle())
            .collect()
    });
    let mut changed = false;
    for shield in active {
        changed |= shield.poll::<S>(clock, tx);
    }
    changed
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ShellMotion {
    #[default]
    Scale,
    FadeOnly,
    Instant,
}

pub struct DialogShell<S> {
    key: String,
    label: String,
    description: Option<String>,
    children: Vec<El>,
    open: bool,
    blocking: bool,
    stacked: bool,
    width: f32,
    height: Option<f32>,
    margin: Option<f32>,
    fill: Option<Color>,
    panel_radius: Option<f32>,
    motion: ShellMotion,
    reduced_motion: bool,
    return_focus: Option<String>,
    footer: Vec<String>,
    dismiss: DismissFn<S>,
}

/// The shell's dismissal, with the change's `Tx`.
type DismissFn<S> = Rc<dyn Fn(&mut S, &mut Tx)>;

impl<S: 'static> DialogShell<S> {
    pub fn new(
        key: impl Into<String>,
        label: impl Into<String>,
        on_dismiss: impl Fn(&mut S) + 'static,
    ) -> Self {
        DialogShell {
            key: key.into(),
            label: label.into(),
            description: None,
            children: Vec::new(),
            open: false,
            blocking: false,
            stacked: false,
            width: WIDTH,
            height: None,
            margin: None,
            fill: None,
            panel_radius: None,
            motion: ShellMotion::Scale,
            reduced_motion: false,
            return_focus: None,
            footer: Vec::new(),
            dismiss: Rc::new(move |s, _| on_dismiss(s)),
        }
    }

    pub fn on_dismiss_tx(mut self, on_dismiss: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.dismiss = Rc::new(on_dismiss);
        self
    }

    /// Shown while true. Closing plays the exit motion while a closing shield swallows pointer
    /// input until the exit transition settles; the dialog's own controls are inert as it leaves.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn panel_width(&self) -> f32 {
        self.width
    }

    /// What assistive technology reads after the name: the subtitle.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Adds `child` to the panel, top to bottom.
    pub fn child(mut self, child: El) -> Self {
        self.children.push(child);
        self
    }

    pub fn blocking(mut self, blocking: bool) -> Self {
        self.blocking = blocking;
        self
    }

    pub fn stacked(mut self, stacked: bool) -> Self {
        self.stacked = stacked;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = Some(height);
        self
    }

    pub fn margin(mut self, margin: f32) -> Self {
        self.margin = Some(margin);
        self
    }

    pub fn fill(mut self, color: Color) -> Self {
        self.fill = Some(color);
        self
    }

    pub fn panel_radius(mut self, radius: f32) -> Self {
        self.panel_radius = Some(radius);
        self
    }

    /// Opens and closes with a fade alone, no scale.
    pub fn fade_only(mut self) -> Self {
        self.motion = ShellMotion::FadeOnly;
        self
    }

    /// Opens and closes immediately with no panel or backdrop transition: Settings' layer.
    pub fn instant(mut self) -> Self {
        self.motion = ShellMotion::Instant;
        self
    }

    pub fn reduced_motion(mut self, reduced: bool) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn return_focus(mut self, key: impl Into<String>) -> Self {
        self.return_focus = Some(key.into());
        self
    }

    pub fn footer_keys(mut self, keys: Vec<String>) -> Self {
        self.footer = keys;
        self
    }

    pub fn build(mut self, look: &Look, layer: &mut Vec<El>) {
        let animate = look.animations && !self.reduced_motion;
        let animated_shell = animate && self.motion != ShellMotion::Instant;
        let mut cover_instant = InstantCover::None;
        if let Some(mut pass) = SHIELD_PASS.get() {
            if self.open {
                if animated_shell {
                    if pass.animated_insert_at.is_none() || pass.instant_after_animated {
                        pass.animated_insert_at = Some(layer.len());
                    }
                    pass.animated_open = true;
                    pass.animated_above_instant |= pass.instant_open;
                    pass.instant_after_animated = false;
                } else {
                    pass.instant_open = true;
                    cover_instant = pass.cover_instant;
                    if pass.animated_open {
                        pass.instant_after_animated = true;
                    }
                }
                SHIELD_PASS.set(Some(pass));
            }
        } else if let Some(shield) = standalone_shield::<S>(&self.key, self.open, animated_shell) {
            layer.push(shield);
        }
        if !self.open {
            return;
        }
        if cover_instant != InstantCover::None {
            // An animated dialog stacked above this instant dialog is open or fading out.
            // Because Rune's modal scope ignores sibling overlays outside the active modal,
            // mount a matching cover inside this panel and suppress outside-click dismissal
            // until the exit fade settles.
            self.blocking = true;
            let (opacity, motion) = match cover_instant {
                InstantCover::Open => (1.0, Anim::INSTANT),
                InstantCover::Closing => (0.0, Spring::new(MOTION_SECONDS, 0.0).into()),
                InstantCover::None => unreachable!(),
            };
            self.children.push(closing_shield::<S>(
                format!("{}-panel-cover", self.key),
                opacity,
                motion,
            ));
        }
        let kit = &look.kit;
        let (panel_motion, backdrop_motion) = motion(animate, self.motion);
        if !self.stacked {
            layer.push(backdrop(kit, backdrop_motion));
        }

        let layer_key = format!("{}-layer", self.key);
        let padding = self.margin.unwrap_or(look.space.lg);
        let panel = self.build_panel(look);

        let mut layer_col = col()
            .key(layer_key)
            .role("none")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            // A narrow window: the panel fills its width less this margin.
            .padding(padding)
            .center()
            .transition(panel_motion)
            .child(panel);
        if !animated_shell {
            // `Transition::none()` mounts the layer as already present, so keyed descendants
            // would not ride an entering parent and would play Rune's default opacity fade.
            layer_col = layer_col.instant_entrances();
        }
        layer.push(layer_col);
    }

    fn build_panel(self, look: &Look) -> El {
        let kit = &look.kit;
        let panel_key = format!("{}-dialog", self.key);
        let mut panel = col()
            .key(panel_key.clone())
            .role("dialog")
            .label(self.label)
            .directional_focus()
            .w_full()
            .max_w(self.width)
            // Shrinks to the window's height; the body inside scrolls.
            .shrink()
            .min_h(0.0)
            .radius(
                self.panel_radius
                    .unwrap_or_else(|| look.round(PANEL_RADIUS)),
            )
            .fill(self.fill.unwrap_or(kit.c.layer_01))
            .border(1.0, look.transparency.frosted_border(kit.c.border_base))
            .children(self.children);
        if look.transparency.frosted_glass {
            panel = panel.backdrop_blur(look.transparency.backdrop_blur);
        }
        if let Some(height) = self.height {
            panel = panel.h_full().max_h(height);
        }
        if let Some(d) = self.description {
            panel = panel.description(d);
        }
        panel = apply_elevation(look, panel);
        let footer = self.footer;
        panel = panel.on_key(move |_s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let route = keys::route(ev, tx.key_repeat(), tx.focused(), &panel_key, &footer);
            match route {
                Route::Pass => false,
                Route::Consume => true,
                Route::Press => send(tx, Key::Text(" ".into()), false),
                Route::Focus(i) => {
                    tx.focus(footer[i].clone(), true);
                    true
                }
            }
        });
        if let Some(key) = self.return_focus {
            panel = panel.focus_return(key);
        }
        let dismiss = self.dismiss;
        crate::key_preview::attach_modal_key_preview(
            panel.modal_tx(!self.blocking, move |s: &mut S, tx: &mut Tx| dismiss(s, tx)),
        )
    }
}

fn backdrop(kit: &rune_kit::Kit, motion: Transition) -> El {
    el().key(BACKDROP_KEY)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(kit.c.scrim)
        .backdrop_blur(BACKDROP_BLUR)
        .transition(motion)
        .a11y_hidden()
}

fn standalone_shield<S: 'static>(dialog_key: &str, open: bool, animated_shell: bool) -> Option<El> {
    let state_type = TypeId::of::<S>();
    let runtime_id = rune::current_runtime_id();
    let shield_key = format!("{dialog_key}-closing-shield");
    let id = (state_type, runtime_id, shield_key.clone());
    STANDALONE_SHIELDS.with(|shields| {
        let mut shields = shields.borrow_mut();
        shields.retain(|_, shield| !shield.is_idle());
        if !animated_shell {
            shields.remove(&id);
            return None;
        }
        if open {
            if shields.len() >= MAX_KEPT_STANDALONE_SHIELDS && !shields.contains_key(&id) {
                shields.retain(|(ty, rt, _), _| *ty == state_type && *rt == runtime_id);
                if shields.len() >= MAX_KEPT_STANDALONE_SHIELDS {
                    shields.retain(|_, shield| !shield.is_closing());
                }
            }
            let shield = shields
                .entry(id)
                .or_insert_with(|| ClosingShield::new(shield_key));
            shield.mark_open(false, None);
            return Some(closing_shield::<S>(
                shield.core.key.clone(),
                1.0,
                Anim::INSTANT,
            ));
        }
        shields
            .get(&id)
            .and_then(ClosingShield::begin_or_continue_closing::<S>)
    })
}

fn closing_shield<S: 'static>(key: String, opacity: f32, opacity_motion: Anim) -> El {
    el().key(key)
        .role("none")
        .a11y_hidden()
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .opacity(opacity)
        .opacity_motion(opacity_motion)
        .transition(Transition::none())
        .cursor(Cursor::Default)
        .keeps_text_selection()
        .on_background_press_tx(|_: &mut S, tx: &mut Tx| tx.live_only())
        .on_secondary_press(|_: &mut S, _, tx: &mut Tx| tx.live_only())
        .on_middle_press(|_: &mut S, tx: &mut Tx| tx.live_only())
        .on_button(|_: &mut S, _, tx: &mut Tx| {
            tx.live_only();
            true
        })
        .on_wheel_any(|_, tx: &mut Tx| {
            tx.live_only();
            true
        })
}

fn apply_elevation(look: &Look, panel: El) -> El {
    if look.glow.on {
        panel.shadow(
            0.0,
            look.glow.radius,
            look.glow.color.alpha(look.glow.opacity),
        )
    } else {
        look.kit
            .shadow_layers(&look.kit.elevation.overlay)
            .fold(panel, |p, s| p.box_shadow(s))
    }
}

fn send(tx: &mut Tx, key: Key, shift: bool) -> bool {
    tx.send_key(KeyEvent {
        key,
        mods: Mods {
            shift,
            ..Mods::default()
        },
    });
    true
}

fn motion(animations: bool, style: ShellMotion) -> (Transition, Transition) {
    if !animations || style == ShellMotion::Instant {
        return (Transition::none(), Transition::none());
    }
    let spring = Spring::new(MOTION_SECONDS, 0.0);
    let springs = SpringPair::new(spring, spring);
    let panel = match style {
        ShellMotion::FadeOnly => Transition::opacity(),
        ShellMotion::Scale => Transition::scale(ENTRANCE_SCALE),
        ShellMotion::Instant => return (Transition::none(), Transition::none()),
    };
    (
        panel.springs(springs),
        Transition::opacity().springs(springs),
    )
}
