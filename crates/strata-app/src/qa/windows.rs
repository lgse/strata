// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use serde_json::Value;
use strata_components::contract::EntryId;
use strata_qa::{Chord, EnvUpdate, Keymap, Modifier};

use super::{
    host::{Activated, Host},
    input_log::InputLog,
    staged::Staged,
    toplevel::{ChooserParts, Placement, Toplevel},
    tree::{Node, Snapshot},
};
use crate::{
    App, application,
    chooser::geometry::{SizeHints, chooser_initial_dimensions},
    host::offscreen::Offscreen,
    launch, shell,
};

/// The root path of the floating chooser's tree, beside the browser's `window`.
const FLOATING_ROOT: &str = "floating";
const FLOATING_X: i16 = 8000;
/// The root path of the standalone preview window's tree.
const PREVIEW_ROOT: &str = "preview";
const PREVIEW_X: i16 = 16000;

const OTHERS_PAUSE: Duration = Duration::from_millis(20);

/// A standalone preview window opened by the browser in offscreen QA.
struct PreviewToplevel {
    root: Node,
    browser_id: u64,
    staged: Rc<Staged>,
}

impl PreviewToplevel {
    fn open(
        pending: crate::preview::window::PendingOpen,
        ui: crate::startup::UiThread,
        log: &InputLog,
        keymap: Option<&Keymap>,
    ) -> (Self, bool) {
        let crate::preview::window::PendingOpen {
            generation,
            browser_id,
            browser_key,
            browser_later,
            browser_window,
            settings,
            focus_on_open,
            initial,
            link,
        } = pending;
        let host_link = crate::preview::window::PreviewWindowHost {
            generation,
            browser_id,
            browser_key,
            browser_later,
            browser_window,
            link: link.clone(),
            source_depth: None,
            source_listing: None,
            source_cursor: None,
        };
        let mut app = App::new_preview_window(&ui, settings, host_link, focus_on_open);
        crate::preview::window::init_app(&mut app, initial);
        let preview_later = shell::window_later(&app);
        crate::preview::window::attach_runtime(
            &link,
            crate::preview::window::RuntimeBinding {
                generation,
                later: preview_later,
                handle: None,
                window: None,
                key: Some(PREVIEW_ROOT.to_owned()),
            },
        );
        let host =
            Offscreen::from_app(ui, app, crate::preview::window::WINDOW_SIZE).without_animations();
        let staged = Rc::new(Staged::named(PREVIEW_ROOT.to_owned(), host, log.clone()));
        if let Some(keymap) = keymap {
            let _ = staged.set_layout(keymap);
        }
        staged.window_focus(focus_on_open);
        staged.turn();
        (
            Self {
                root: Node(PREVIEW_ROOT.into()),
                browser_id,
                staged,
            },
            focus_on_open,
        )
    }

    fn is_closed(&self) -> bool {
        !crate::preview::window::is_open_for(self.browser_id)
    }

    fn title(&self) -> String {
        self.staged.app(|app| app.title().to_owned())
    }
}

struct Merged {
    parts: Vec<Rc<Snapshot>>,
    preview_in_front: bool,
    both: Rc<Snapshot>,
}

impl Merged {
    /// Whether this merge is of these trees, which a window keeps while it is unchanged.
    fn is_of(&self, parts: &[Rc<Snapshot>], preview_in_front: bool) -> bool {
        self.preview_in_front == preview_in_front
            && self.parts.len() == parts.len()
            && self
                .parts
                .iter()
                .zip(parts)
                .all(|(kept, part)| Rc::ptr_eq(kept, part))
    }
}

/// A browser window a later launch opened.
struct Launched {
    root: Node,
    staged: Rc<Staged>,
}

pub(super) struct Windows {
    main: Rc<Staged>,
    log: InputLog,
    parent_size: (i32, i32),
    floating: RefCell<Option<Toplevel>>,
    preview: RefCell<Option<PreviewToplevel>>,
    adopted: RefCell<Option<Node>>,
    keymap: RefCell<Option<Keymap>>,
    /// The pointer's last move went to the floating chooser or preview window.
    pointer_in_floating: Cell<bool>,
    pointer_in_preview: Cell<bool>,
    /// Whether the standalone preview window currently has keyboard focus.
    preview_focused: Cell<bool>,
    merged: RefCell<Option<Merged>>,
    /// The browser windows later launches opened, and how many windows have opened.
    launched: RefCell<Vec<Launched>>,
    opened: Cell<u64>,
}

impl Windows {
    pub(super) fn new(main: Staged, log: InputLog, parent_size: (i32, i32)) -> Self {
        Self {
            main: Rc::new(main),
            log,
            parent_size,
            floating: RefCell::default(),
            preview: RefCell::default(),
            adopted: RefCell::default(),
            keymap: RefCell::default(),
            pointer_in_floating: Cell::new(false),
            pointer_in_preview: Cell::new(false),
            preview_focused: Cell::new(false),
            merged: RefCell::default(),
            launched: RefCell::default(),
            opened: Cell::new(1),
        }
    }

    /// The browser window's state, for a test to reach behind the steps.
    #[cfg(test)]
    pub(super) fn app<T>(&self, read: impl FnOnce(&App) -> T) -> T {
        self.main.app(read)
    }

    /// Runs `act` on the browser window's state as a handler would, then settles.
    pub(super) fn update(&self, act: impl FnOnce(&mut App, &mut rune::Tx)) {
        self.main.update(act);
    }

    /// The floating chooser while it is open.
    fn floating(&self) -> Option<Rc<Staged>> {
        let mut floating = self.floating.borrow_mut();
        if floating.as_ref().is_some_and(Toplevel::is_closed) {
            *floating = None;
            self.pointer_in_floating.set(false);
        }
        floating.as_ref().map(|open| open.staged.clone())
    }

    /// The standalone preview window while it is open.
    fn preview(&self) -> Option<Rc<Staged>> {
        let mut preview = self.preview.borrow_mut();
        if preview.as_ref().is_some_and(PreviewToplevel::is_closed) {
            *preview = None;
            self.pointer_in_preview.set(false);
            if self.preview_focused.replace(false) {
                self.main.window_focus(true);
            }
            let mut adopted = self.adopted.borrow_mut();
            if adopted.as_ref().is_some_and(is_preview) {
                *adopted = None;
            }
        }
        preview.as_ref().map(|open| open.staged.clone())
    }

    /// The window that takes the keys: the chooser in front, or focused preview, else the browser.
    fn keyed(&self) -> Rc<Staged> {
        if let Some(floating) = self.floating() {
            return floating;
        }
        if self.preview_focused.get()
            && let Some(preview) = self.preview()
        {
            return preview;
        }
        self.main.clone()
    }

    /// The window that draws `node`.
    fn drawing(&self, node: &Node) -> Rc<Staged> {
        let floating = is_floating(node).then(|| self.floating()).flatten();
        let preview = is_preview(node).then(|| self.preview()).flatten();
        floating
            .or(preview)
            .or_else(|| self.launched_drawing(node))
            .unwrap_or_else(|| self.main.clone())
    }

    /// The launch's window `node` is in, if it is in one.
    fn launched_drawing(&self, node: &Node) -> Option<Rc<Staged>> {
        let launched = self.launched.borrow();
        let open = launched.iter().find(|open| node.is_within(&open.root));
        open.map(|open| open.staged.clone())
    }

    fn launched(&self) -> Vec<Rc<Staged>> {
        let launched = self.launched.borrow();
        launched.iter().map(|open| open.staged.clone()).collect()
    }

    fn open_launched(&self) -> bool {
        let asked = application::take();
        let opened = !asked.is_empty();
        for opening in asked {
            self.open_launch(opening);
        }
        opened
    }

    fn open_launch(&self, opening: application::Opening) {
        let id = self.opened.get() + 1;
        self.opened.set(id);
        let root = format!("window-{id}");
        let ui = self.main.ui();
        let settings = self.main.app(shell::share_settings);
        let initial = launch::initial_for(opening, &settings);
        let size = crate::host::windowed::opening_size(settings.preferences().window_size);
        let app = App::new(&ui, settings);
        let mut host = Offscreen::from_app(ui, app, size).without_animations();
        host.start(initial);
        let staged = Rc::new(Staged::named(root.clone(), host, self.log.clone()));
        if let Some(keymap) = self.keymap.borrow().as_ref() {
            let _ = staged.set_layout(keymap);
        }
        self.main.window_focus(false);
        for launched in self.launched() {
            launched.window_focus(false);
        }
        staged.window_focus(true);
        staged.turn();
        self.launched.borrow_mut().push(Launched {
            root: Node(root.into()),
            staged,
        });
    }

    /// The window the pointer is over.
    fn pointed(&self) -> Rc<Staged> {
        if self.pointer_in_preview.get()
            && let Some(preview) = self.preview()
        {
            return preview;
        }
        let floating = self.pointer_in_floating.get().then(|| self.floating());
        floating.flatten().unwrap_or_else(|| self.main.clone())
    }

    /// Syncs open/focus/close requests for the browser's standalone preview window.
    fn sync_preview_window(&self) -> bool {
        let main_id = self.main.app(shell::window_id);
        let mut changed = false;
        if crate::preview::window::take_close_request(main_id) {
            let mut preview = self.preview.borrow_mut();
            if preview.take().is_some() {
                self.pointer_in_preview.set(false);
                if self.preview_focused.replace(false) {
                    self.main.window_focus(true);
                }
                let mut adopted = self.adopted.borrow_mut();
                if adopted.as_ref().is_some_and(is_preview) {
                    *adopted = None;
                }
                changed = true;
            }
        }
        if crate::preview::window::take_browser_focus_return(main_id) {
            self.preview_focused.set(false);
            if let Some(preview) = self.preview() {
                preview.window_focus(false);
            }
            self.main.window_focus(true);
            let mut adopted = self.adopted.borrow_mut();
            if adopted.as_ref().is_some_and(is_preview) {
                *adopted = None;
            }
            changed = true;
        }
        if let Some(pending) = crate::preview::window::take_pending_open(main_id) {
            let keymap = self.keymap.borrow();
            let (opened, focused) =
                PreviewToplevel::open(pending, self.main.ui(), &self.log, keymap.as_ref());
            drop(keymap);
            self.preview_focused.set(focused);
            self.main.window_focus(!focused);
            *self.preview.borrow_mut() = Some(opened);
            changed = true;
        }
        if crate::preview::window::take_focus_request(main_id)
            && let Some(preview) = self.preview()
        {
            self.preview_focused.set(true);
            self.main.window_focus(false);
            preview.window_focus(true);
            changed = true;
        }
        changed
    }

    /// Opens the chooser the browser asked for, if it asked.
    fn open_requested(&self) -> bool {
        let Some(request) = self.main.take_floating() else {
            return false;
        };
        let hints = SizeHints {
            saved: self.main.app(|app| shell::preferences(app).chooser_size),
            parent: request.request.parent_size_hint.or(Some(self.parent_size)),
        };
        let keymap = self.keymap.borrow();
        let placement = Placement {
            ui: self.main.ui(),
            log: &self.log,
            keymap: keymap.as_ref(),
            root: FLOATING_ROOT.to_owned(),
            size: chooser_initial_dimensions(None, hints),
        };
        let parts = ChooserParts {
            settings: self.main.app(shell::share_settings),
            request: request.request,
            initial: request.initial,
            source: request.source,
            destination: Some(request.destination),
            completion: request.completion,
        };
        let opened = Toplevel::open(placement, parts);
        drop(keymap);
        *self.floating.borrow_mut() = Some(opened);
        true
    }

    fn turn_all(&self) -> bool {
        let mut worked = self.main.turn();
        for launched in self.launched() {
            worked |= launched.turn();
        }
        worked |= self.open_requested();
        worked |= self.sync_preview_window();
        if let Some(floating) = self.floating() {
            worked |= floating.turn();
        }
        if let Some(preview) = self.preview() {
            worked |= preview.turn();
        }
        worked |= self.sync_preview_window();
        worked | self.open_launched()
    }

    /// The browser's tree with the launch's windows' behind it and the chooser's in front.
    fn merged(&self, floating: Option<&Staged>, preview: Option<&Staged>) -> Rc<Snapshot> {
        let mut parts = vec![self.main.snapshot()];
        parts.extend(self.launched().iter().map(|launched| launched.snapshot()));
        let preview_index = preview.map(|p| {
            parts.push(p.snapshot());
            parts.len() - 1
        });
        parts.extend(floating.map(Staged::snapshot));
        let preview_in_front = self.preview_focused.get();
        let mut kept = self.merged.borrow_mut();
        if let Some(merged) = kept
            .as_ref()
            .filter(|merged| merged.is_of(&parts, preview_in_front))
        {
            return merged.both.clone();
        }
        let last = parts.len() - 1;
        let mut both = Snapshot::default();
        for (at, part) in parts.iter().enumerate() {
            let in_front = (floating.is_some() && at == last)
                || (preview_in_front && preview_index == Some(at));
            both = match at {
                0 => continue,
                1 => join(&parts[0], part, in_front),
                _ => join(&both, part, in_front),
            };
        }
        let both = Rc::new(both);
        *kept = Some(Merged {
            parts,
            preview_in_front,
            both: both.clone(),
        });
        both
    }
}

fn is_floating(node: &Node) -> bool {
    node.is_within(&Node(FLOATING_ROOT.into()))
}

fn is_preview(node: &Node) -> bool {
    node.is_within(&Node(PREVIEW_ROOT.into()))
}

/// `other`'s tree beside `base`'s: in front, with the focus, or behind.
fn join(base: &Snapshot, other: &Snapshot, in_front: bool) -> Snapshot {
    if in_front {
        base.with_toplevel(other)
    } else {
        base.with_window_behind(other)
    }
}

impl Host for Windows {
    fn window(&self) -> Option<Node> {
        if let Some(adopted) = self.adopted.borrow().clone() {
            if is_preview(&adopted) && self.preview().is_some() {
                return Some(adopted);
            }
            if is_floating(&adopted) && self.floating().is_some() {
                return Some(adopted);
            }
            if !is_preview(&adopted) && !is_floating(&adopted) {
                return Some(adopted);
            }
        }
        self.main.window()
    }

    fn adopt(&self, window: &Node) {
        if is_preview(window)
            && let Some(preview) = self.preview()
        {
            self.preview_focused.set(true);
            self.main.window_focus(false);
            preview.window_focus(true);
            *self.adopted.borrow_mut() = Some(window.clone());
        } else {
            self.preview_focused.set(false);
            if let Some(preview) = self.preview() {
                preview.window_focus(false);
            }
            self.main.window_focus(true);
            *self.adopted.borrow_mut() = None;
        }
    }

    fn toplevels(&self) -> Vec<Node> {
        let main = self.main.window();
        let launched = self.launched.borrow();
        let floating = self.floating.borrow();
        let floating = floating.as_ref().filter(|open| !open.is_closed());
        let preview = self.preview.borrow();
        let preview = preview.as_ref().filter(|open| !open.is_closed());
        main.into_iter()
            .chain(launched.iter().map(|open| open.root.clone()))
            .chain(preview.map(|open| open.root.clone()))
            .chain(floating.map(|open| open.root.clone()))
            .collect()
    }

    fn title_of(&self, window: &Node) -> Option<String> {
        if let Some(launched) = self.launched_drawing(window) {
            return Some(launched.app(|app| app.title().to_owned()));
        }
        if is_preview(window) {
            let preview = self.preview.borrow();
            return preview.as_ref().map(PreviewToplevel::title);
        }
        if !is_floating(window) {
            return self.main.title_of(window);
        }
        let floating = self.floating.borrow();
        floating.as_ref().map(Toplevel::title)
    }

    fn idle_turn(&self) -> bool {
        self.turn_all()
    }

    fn snapshot(&self) -> Rc<Snapshot> {
        let floating = self.floating();
        let preview = self.preview();
        if floating.is_none() && preview.is_none() && self.launched.borrow().is_empty() {
            return self.main.snapshot();
        }
        self.merged(floating.as_deref(), preview.as_deref())
    }

    fn with_app<T: Send + 'static>(
        &self,
        read: impl FnOnce(&App) -> T + Send + 'static,
    ) -> Result<T, String> {
        self.main.with_app(read)
    }

    fn replacements(&self) -> u64 {
        self.main.replacements()
    }

    fn replaced_since(&self, entry: EntryId, since: u64) -> bool {
        self.main.replaced_since(entry, since)
    }

    async fn settle(&self) {
        self.open_launched();
        if let Some(floating) = self.floating() {
            floating.settle().await;
        }
        if let Some(preview) = self.preview() {
            preview.settle().await;
        }
        for launched in self.launched() {
            launched.settle().await;
        }
        self.main.settle().await;
        if self.open_requested()
            && let Some(floating) = self.floating()
        {
            floating.settle().await;
        }
        if self.sync_preview_window()
            && let Some(preview) = self.preview()
        {
            preview.settle().await;
        }
        if self.open_launched() {
            for launched in self.launched() {
                launched.settle().await;
            }
        }
    }

    async fn sleep(&self, time: Duration) {
        let deadline = Instant::now() + time;
        loop {
            let worked = self.turn_all();
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return;
            };
            if left.is_zero() {
                return;
            }
            if !worked {
                self.pause(left);
            }
        }
    }

    fn pause(&self, limit: Duration) {
        let limit = if self.launched.borrow().is_empty() {
            limit
        } else {
            limit.min(OTHERS_PAUSE)
        };
        self.main.pause(limit);
    }

    fn origin(&self, node: &Node) -> Result<(f64, f64), String> {
        if is_preview(node) {
            return Ok((f64::from(PREVIEW_X), 0.0));
        }
        if is_floating(node) {
            return Ok((f64::from(FLOATING_X), 0.0));
        }
        self.drawing(node).origin(node)
    }

    async fn resize(&self, width: f32, height: f32) -> Result<(), String> {
        self.main.resize(width, height).await
    }

    fn set_layout(&self, keymap: &Keymap) -> Result<(), String> {
        self.main.set_layout(keymap)?;
        for launched in self.launched() {
            launched.set_layout(keymap)?;
        }
        if let Some(floating) = self.floating() {
            floating.set_layout(keymap)?;
        }
        if let Some(preview) = self.preview() {
            preview.set_layout(keymap)?;
        }
        *self.keymap.borrow_mut() = Some(keymap.clone());
        Ok(())
    }

    async fn chord(&self, chord: &Chord) -> Result<(), String> {
        self.keyed().chord(chord).await
    }

    async fn text_input(&self, character: char) -> Result<(), String> {
        self.keyed().text_input(character).await
    }

    async fn hold(&self, modifiers: &[Modifier]) -> Result<(), String> {
        self.keyed().hold(modifiers).await
    }

    async fn release(&self, modifiers: &[Modifier]) {
        self.keyed().release(modifiers).await;
    }

    async fn key(&self, name: &str, pressed: bool) -> Result<(), String> {
        self.keyed().key(name, pressed).await
    }

    async fn pointer_move(&self, x: i16, y: i16) -> Result<(), String> {
        if let Some(preview) = self.preview().filter(|_| x >= PREVIEW_X) {
            self.pointer_in_preview.set(true);
            self.pointer_in_floating.set(false);
            return preview.pointer_move(x - PREVIEW_X, y).await;
        }
        self.pointer_in_preview.set(false);
        let floating = self.floating().filter(|_| x >= FLOATING_X);
        self.pointer_in_floating.set(floating.is_some());
        match floating {
            Some(floating) => floating.pointer_move(x - FLOATING_X, y).await,
            None => self.main.pointer_move(x, y).await,
        }
    }

    fn pointer_position(&self) -> (i16, i16) {
        let (x, y) = self.pointed().pointer_position();
        if self.pointer_in_preview.get() {
            (x.saturating_add(PREVIEW_X), y)
        } else if self.pointer_in_floating.get() {
            (x.saturating_add(FLOATING_X), y)
        } else {
            (x, y)
        }
    }

    async fn button(&self, number: u8, pressed: bool) -> Result<(), String> {
        self.pointed().button(number, pressed).await
    }

    fn activate(&self, target: &Activated) -> bool {
        self.drawing(&target.node).activate(target)
    }

    async fn scroll_to(&self, at: (&Node, &str), x: f32, y: f32) -> Result<(), String> {
        self.drawing(at.0).scroll_to(at, x, y).await
    }

    fn elements(&self, window: &Node) -> Result<Value, String> {
        self.drawing(window).elements(window)
    }

    async fn snap(&self, window: &Node, path: &Path, scale: Option<f32>) -> Result<Value, String> {
        self.drawing(window).snap(window, path, scale).await
    }

    async fn apply_env(&self, window: &Node, env: &EnvUpdate) -> Result<Value, String> {
        self.drawing(window).apply_env(window, env).await
    }

    async fn step_ms(&self, window: &Node, ms: u64, frames: u32) -> Result<Value, String> {
        self.drawing(window).step_ms(window, ms, frames).await
    }
}
