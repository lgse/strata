// SPDX-License-Identifier: MIT

#[cfg(feature = "qa")]
use std::path::Path;
use std::time::{Duration, Instant};

use rune::{AppSpec, Env, Mods, PhysicalInput, Runtime, WindowOptions};
use strata_kit::fonts::{FAMILIES, FONTS};

use crate::{App, commands, menus, settings::Saved, shell, slots::Entry, startup::UiThread};

#[cfg(feature = "qa")]
pub(crate) mod snap;

/// `AppSpec` needs a plain function; `App::init` supplies the state, so Rune never calls it.
fn unused() -> App {
    unreachable!("the window's state comes from App::init")
}

#[inline(never)]
fn build_runtime(app: Box<App>, size: (f32, f32)) -> Box<Runtime<App>> {
    Box::new(
        rune::App::new(AppSpec {
            poll: Some(shell::poll),
            on_key: Some(commands::on_key),
            fonts: FONTS,
            families: FAMILIES,
            ..AppSpec::new("Strata", size, unused, shell::view)
        })
        .init(move || *app)
        .on_field_menu(menus::open_field_menu)
        .on_modifiers(shell::modifiers)
        .on_visibility(shell::window_shown)
        .window_options(WindowOptions::default().borderless(true).transparent(true))
        .headless_runtime(size, Env::new(true, 1.0)),
    )
}

/// The QA runner's offscreen viewport (1440x900): what the tests draw on.
#[cfg(test)]
const SIZE: (f32, f32) = (1440.0, 900.0);

pub(crate) struct Offscreen {
    runtime: Box<Runtime<App>>,
    context: glib::MainContext,
    stepped: Instant,
    ui: UiThread,
    #[cfg(feature = "qa")]
    gpu: Option<snap::OffscreenGpu>,
}

impl Offscreen {
    #[cfg(test)]
    pub(crate) fn new(ui: UiThread, settings: Saved) -> Self {
        Self::sized(ui, settings, SIZE)
    }

    /// A host whose window is made of a test's table `parts`.
    #[cfg(test)]
    pub(crate) fn with_parts(parts: &'static [Entry<App>], ui: UiThread, settings: Saved) -> Self {
        Self::over(parts, ui, settings, SIZE)
    }

    #[cfg(test)]
    pub(crate) fn with_source(
        source: std::rc::Rc<dyn strata_fs::services::FileSource>,
        ui: UiThread,
        settings: Saved,
    ) -> Self {
        let app = App::with_source(source, &ui, settings);
        Self::from_app(ui, app, SIZE)
    }

    /// A host that draws at `size`, in points.
    pub(crate) fn sized(ui: UiThread, settings: Saved, size: (f32, f32)) -> Self {
        Self::over(crate::PARTS, ui, settings, size)
    }

    fn over(parts: &'static [Entry<App>], ui: UiThread, settings: Saved, size: (f32, f32)) -> Self {
        let app = App::over(parts, &ui, settings);
        Self::from_app(ui, app, size)
    }

    pub(crate) fn from_app(ui: UiThread, app: App, size: (f32, f32)) -> Self {
        let runtime = build_runtime(Box::new(app), size);
        Self {
            runtime,
            context: glib::MainContext::default(),
            stepped: Instant::now(),
            ui,
            #[cfg(feature = "qa")]
            gpu: None,
        }
    }

    pub(crate) fn app(&self) -> &App {
        &self.runtime.state
    }

    /// The proof this host's thread owns the default GLib context, for another host beside it.
    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn ui(&self) -> UiThread {
        self.ui
    }

    /// The window's size, in whole points.
    #[cfg(feature = "qa")]
    pub(crate) fn size(&self) -> (i32, i32) {
        let (width, height) = self.runtime.viewport;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a window's size in points fits i32"
        )]
        (width.round() as i32, height.round() as i32)
    }

    /// The window's state, for what the host takes out of it outside a handler.
    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn app_mut(&mut self) -> &mut App {
        &mut self.runtime.state
    }

    /// Starts the window from `initial`, as the windowed host's `App::init` does.
    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn start(&mut self, initial: crate::launch::Initial) {
        self.runtime.state.start(initial);
    }

    #[cfg(feature = "qa")]
    pub(crate) fn without_animations(mut self) -> Self {
        self.runtime.update(|app, _| shell::disable_animations(app));
        self
    }

    /// Rune's side of the host: where input goes in, and the tree comes out.
    pub(crate) fn runtime(&mut self) -> &mut Runtime<App> {
        &mut self.runtime
    }

    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn runtime_ref(&self) -> &Runtime<App> {
        &self.runtime
    }

    /// Lands every running motion and any fading dialog closing shield before the next frame.
    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn settle_all(&mut self) {
        shell::disarm_closing_dialog_shield(&self.runtime.state);
        self.runtime.settle_all();
    }

    /// Captures the current offscreen window to a PNG file, initializing the GPU lazily on first call.
    #[cfg(feature = "qa")]
    pub(crate) fn snap_png(
        &mut self,
        path: &Path,
        scale_override: Option<f32>,
    ) -> Result<snap::SnapMeta, String> {
        snap::capture(&mut self.gpu, &mut self.runtime, path, scale_override)
    }

    /// Advances the virtual clock by `dt_secs` after pumping ready GLib callbacks, without
    /// calling `settle_all()` or sleeping wall time. Returns whether Rune is still animating.
    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn step_virtual(&mut self, dt_secs: f64) -> bool {
        shell::publish(&mut self.runtime.state);
        let _ = self.dispatch_ready();
        let animating = self.runtime.frame(dt_secs);
        self.stepped = Instant::now();
        animating
    }

    /// Pumps ready GLib callbacks and runs a zero-dt frame only when non-animation work is
    /// pending (yielded GLib sources, queued browser changes, or a due wake), without advancing
    /// virtual time or calling `settle_all()`. Returns whether any such work ran or remains pending.
    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn turn_virtual_zero(&mut self) -> bool {
        shell::publish(&mut self.runtime.state);
        let yielded = self.dispatch_ready();
        let queued = self.runtime.state.has_queued_changes();
        let due_before = self
            .runtime
            .wake_deadline()
            .is_some_and(|deadline| deadline <= self.runtime.clock);
        if !(yielded || queued || due_before) {
            return false;
        }
        let _ = self.runtime.frame(0.0);
        self.stepped = Instant::now();
        let left = self.runtime.state.has_queued_changes();
        let due_after = self
            .runtime
            .wake_deadline()
            .is_some_and(|deadline| deadline <= self.runtime.clock);
        yielded || queued || left || due_after
    }

    /// Blocks on GLib for up to `limit` without advancing or consulting wall-clock Rune timers.
    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn wait_glib(&mut self, limit: Duration) {
        let timer = glib::timeout_source_new(limit, None, glib::Priority::DEFAULT, || {
            glib::ControlFlow::Break
        });
        timer.attach(Some(&self.context));
        self.context.iteration(true);
        timer.destroy();
    }

    pub(crate) fn modifiers(&mut self, mods: Mods) {
        self.runtime.physical_input(PhysicalInput::Modifiers(mods));
        // `physical_input` defers `on_modifiers` until the next frame; apply immediately so
        // callers reading `held_modifiers` before `turn()` see `mods` (`shell::modifiers` is
        // idempotent when the queued `on_modifiers` hook later fires).
        self.runtime.update_if(|app, tx| {
            let changed = shell::held_modifiers(app) != mods;
            shell::modifiers(app, mods, tx);
            changed
        });
    }

    /// The accessibility tree, as an assistive client and the QA harness read it.
    pub(crate) fn tree(&self) -> serde_json::Value {
        snapshot_json(self.runtime.accessibility_json())
    }

    /// The elements as drawn, the ones the accessibility tree leaves out among them.
    #[cfg(any(test, feature = "qa"))]
    pub(crate) fn elements(&self) -> Vec<rune::ElementInfo> {
        self.runtime.elements()
    }

    /// Dispatches the sources GLib has ready. Returns whether it yielded early with more work waiting.
    fn dispatch_ready(&self) -> bool {
        let started = Instant::now();
        while self.context.iteration(false) {
            if self.runtime.state.take_yield_paint() || started.elapsed() >= super::DISPATCH_BUDGET
            {
                return self.context.pending();
            }
        }
        false
    }

    /// Runs one frame of real time. True while there is more to do: GLib or Rune work, or motion
    /// that ends. Loops that never end, such as a spinner's, are not more to do.
    pub(crate) fn turn(&mut self) -> bool {
        shell::publish(&mut self.runtime.state);
        let yielded = self.dispatch_ready();
        let queued = self.runtime.state.has_queued_changes();
        let now = Instant::now();
        let animating = self.runtime.frame((now - self.stepped).as_secs_f64());
        self.stepped = now;
        // What a handler queued during the frame, or an immediately due wake, is work for the next turn.
        let left = self.runtime.state.has_queued_changes();
        let due = self
            .runtime
            .wake_deadline()
            .is_some_and(|deadline| deadline <= self.runtime.clock);
        // Reports Rune queued during the frame (a drawn layout, a scroll) reach handlers next frame.
        let reports = self.runtime.has_pending_input();
        yielded || queued || left || due || reports || (animating && !self.only_loops_move())
    }

    /// Whether every element in motion is a loop or inside one, and one is. Rune animates every
    /// frame a spinner shows, so a frame still animating may have nothing left to finish.
    fn only_loops_move(&self) -> bool {
        let elements = self.runtime.elements();
        let mut in_loop: Vec<bool> = Vec::with_capacity(elements.len());
        for element in &elements {
            let inherited = element
                .parent
                .is_some_and(|parent| in_loop.get(parent).copied().unwrap_or(false));
            in_loop.push(element.loop_phase.is_some() || inherited);
        }
        in_loop.contains(&true)
            && elements
                .iter()
                .zip(&in_loop)
                .all(|(element, &looping)| looping || !element.moving)
    }

    /// Blocks until GLib has work or Rune's next timer is due, and for `limit` at most.
    pub(crate) fn wait(&mut self, limit: Duration) {
        let since_frame = self.stepped.elapsed().as_secs_f64();
        let until_timer = self.runtime.wake_deadline().map(|deadline| {
            Duration::from_secs_f64((deadline - self.runtime.clock - since_frame).max(0.0))
        });
        let wait = until_timer.map_or(limit, |until| until.min(limit));
        let timer = glib::timeout_source_new(wait, None, glib::Priority::DEFAULT, || {
            glib::ControlFlow::Break
        });
        timer.attach(Some(&self.context));
        self.context.iteration(true);
        timer.destroy();
    }

    /// Turns until `done`, waiting whenever a turn finds nothing to do. False on a timeout.
    #[cfg(test)]
    pub(crate) fn run_until(&mut self, timeout: Duration, done: impl Fn(&Self) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let worked = self.turn();
            if done(self) {
                return true;
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            if !worked {
                self.wait(left);
            }
        }
    }
}

/// Transfer Rune's accessibility snapshot into the JSON type used by the QA protocol
/// without serializing and parsing the full tree on every frame.
pub(crate) fn snapshot_json(mut value: rune::rune_json::Value) -> serde_json::Value {
    use rune::rune_json::Value;
    match &mut value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(v) => (*v).into(),
        Value::Int(v) => (*v).into(),
        Value::Uint(v) => (*v).into(),
        Value::Float(v) => (*v).into(),
        Value::String(v) => std::mem::take(v).into(),
        Value::Array(items) => items.drain(..).map(snapshot_json).collect(),
        Value::Object(fields) => fields
            .drain(..)
            .map(|(k, v)| (k, snapshot_json(v)))
            .collect(),
    }
}

#[cfg(test)]
mod tests;
