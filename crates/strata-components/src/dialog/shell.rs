// SPDX-License-Identifier: MIT

//! The modal shell: backdrop, motion, dismissal, sizing and key routing around any panel.

use std::cell::Cell;
use std::rc::Rc;

use rune::{
    Anim, Color, Cursor, El, Key, KeyEvent, Mods, Spring, SpringPair, Transition, Tx, col, el,
};
use strata_kit::look::Look;

use super::keys::{self, Route};
use super::{
    BACKDROP_BLUR, BACKDROP_KEY, CLOSING_SHIELD_KEY, ENTRANCE_SCALE, MOTION_SECONDS, PANEL_RADIUS,
    WIDTH,
};

#[derive(Clone, Copy, Default)]
struct ShieldPass {
    animated_open: bool,
    instant_open: bool,
}

thread_local! {
    static SHIELD_PASS: Cell<Option<ShieldPass>> = const { Cell::new(None) };
}

struct RestoreShieldPass(Option<ShieldPass>);

impl Drop for RestoreShieldPass {
    fn drop(&mut self) {
        SHIELD_PASS.set(self.0);
    }
}

/// Runs `build` while tracking open dialogs built inside it, returning `build`'s output together
/// with an optional full-window closing shield to place in the overlay layer before the dialogs.
///
/// While any animated dialog is open the shield sits inert behind it (`opacity = 1.0`). When the
/// last animated dialog closes, the shield fades out on the same exit spring as the backdrop
/// (`MOTION_SECONDS`), swallowing pointer and wheel input over the window until the exit
/// transition finishes without blocking focus restoration or keyboard input. Returning `None`
/// while an instant dialog is open or animations are disabled immediately unmounts any in-flight
/// closing shield.
pub fn with_closing_shield<S: 'static, R>(
    look: &Look,
    build: impl FnOnce() -> R,
) -> (R, Option<El>) {
    let previous = SHIELD_PASS.replace(Some(ShieldPass::default()));
    let _guard = RestoreShieldPass(previous);
    let value = build();
    let pass = SHIELD_PASS.get().unwrap_or_default();
    drop(_guard);
    let shield = shield_for_pass::<S>(CLOSING_SHIELD_KEY.to_owned(), pass, look.animations);
    (value, shield)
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

    pub fn build(self, look: &Look, layer: &mut Vec<El>) {
        let animate = look.animations && !self.reduced_motion;
        let animated_shell = animate && self.motion != ShellMotion::Instant;
        if let Some(mut pass) = SHIELD_PASS.get() {
            if self.open {
                if animated_shell {
                    pass.animated_open = true;
                } else {
                    pass.instant_open = true;
                }
                SHIELD_PASS.set(Some(pass));
            }
        } else {
            let shield_key = format!("{}-closing-shield", self.key);
            let pass = ShieldPass {
                animated_open: self.open && animated_shell,
                instant_open: self.open && !animated_shell,
            };
            if let Some(shield) = shield_for_pass::<S>(shield_key, pass, animated_shell) {
                layer.push(shield);
            }
        }
        if !self.open {
            return;
        }
        let kit = &look.kit;
        let (panel_motion, backdrop_motion) = motion(animate, self.motion);
        if !self.stacked {
            layer.push(backdrop(kit, backdrop_motion));
        }

        let layer_key = format!("{}-layer", self.key);
        let padding = self.margin.unwrap_or(look.space.lg);
        let panel = self.build_panel(look);

        layer.push(
            col()
                .key(layer_key)
                .role("none")
                .absolute(0.0, 0.0)
                .w_full()
                .h_full()
                // A narrow window: the panel fills its width less this margin.
                .padding(padding)
                .center()
                .transition(panel_motion)
                .child(panel),
        );
    }

    fn build_panel(self, look: &Look) -> El {
        let kit = &look.kit;
        let panel_key = format!("{}-dialog", self.key);
        let mut panel = col()
            .key(panel_key.clone())
            .role("dialog")
            .label(self.label)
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

fn shield_for_pass<S: 'static>(key: String, pass: ShieldPass, animate: bool) -> Option<El> {
    let (opacity, opacity_motion) = if pass.animated_open {
        (1.0, Anim::INSTANT)
    } else if pass.instant_open || !animate {
        return None;
    } else {
        (0.0, Spring::new(MOTION_SECONDS, 0.0).into())
    };
    Some(closing_shield::<S>(key, opacity, opacity_motion))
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
