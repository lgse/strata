// SPDX-License-Identifier: MIT

use std::cell::{Cell, RefCell};

use super::super::{
    Backend, Chord, EntryRow, FieldState, Labels, Mark, Modifier, Orientation, Rect, Scroll, States,
};

#[derive(Clone, Default)]
pub(super) struct Node {
    pub(super) role: &'static str,
    pub(super) name: &'static str,
    pub(super) description: &'static str,
    pub(super) mark: Option<Mark>,
    pub(super) states: States,
    pub(super) text: Option<&'static str>,
    pub(super) frame: Option<[f64; 4]>,
    pub(super) hidden: bool,
    pub(super) field: bool,
}

type ChordHook = Box<dyn Fn(&Fake, &Chord)>;

#[derive(Default)]
pub(super) struct Fake {
    nodes: Vec<Node>,
    parents: Vec<Option<usize>>,
    pub(super) focus: Option<usize>,
    pub(super) live_focus: Cell<Option<usize>>,
    pub(super) shown_later: RefCell<Vec<usize>>,
    pub(super) on_chord: Option<ChordHook>,
    pub(super) sent: RefCell<Vec<String>>,
    pointer: Cell<(i16, i16)>,
    pub(super) rows: Vec<usize>,
    pub(super) nests_dialogs: bool,
    windows: Vec<usize>,
}

pub(super) const WINDOW: usize = 0;

impl Fake {
    pub(super) fn new() -> Self {
        let mut fake = Self::default();
        fake.nodes
            .push(drawn("frame", "", [0.0, 0.0, 800.0, 600.0]));
        fake.parents.push(None);
        fake
    }
    pub(super) fn add_window(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.parents.push(None);
        let id = self.nodes.len() - 1;
        self.windows.push(id);
        id
    }
    pub(super) fn add(&mut self, parent: usize, node: Node) -> usize {
        self.nodes.push(node);
        self.parents.push(Some(parent));
        self.nodes.len() - 1
    }
    pub(super) fn add_pane(
        &mut self,
        name: &'static str,
        view: &'static str,
        x: f64,
    ) -> (usize, usize) {
        let pane = self.add(
            WINDOW,
            Node {
                mark: Some(Mark::Pane(view)),
                ..drawn("grouping", name, [x, 0.0, 200.0, 600.0])
            },
        );
        let list = self.add(
            pane,
            Node {
                mark: Some(Mark::EntryContainer),
                ..drawn("list", name, [x, 40.0, 200.0, 560.0])
            },
        );
        (pane, list)
    }
    pub(super) fn add_entry(
        &mut self,
        list: usize,
        name: &'static str,
        at: [f64; 2],
        selected: bool,
    ) -> usize {
        self.add(
            list,
            Node {
                mark: Some(Mark::Entry),
                states: States {
                    selected,
                    ..States::default()
                },
                ..drawn("list item", name, [at[0], at[1], 90.0, 30.0])
            },
        )
    }
}

pub(super) fn drawn(role: &'static str, name: &'static str, frame: [f64; 4]) -> Node {
    Node {
        role,
        name,
        frame: Some(frame),
        ..Node::default()
    }
}

impl Backend for Fake {
    type Node = usize;
    type Kept = usize;

    async fn ready(&self) -> Result<(), String> {
        Ok(())
    }
    fn nests_dialogs(&self) -> bool {
        self.nests_dialogs
    }
    fn quit(&self) {
        self.sent.borrow_mut().push("quit".into());
    }
    fn criticals(&self) -> Vec<String> {
        Vec::new()
    }
    fn window(&self) -> Option<usize> {
        Some(WINDOW)
    }
    fn toplevels(&self) -> Vec<usize> {
        std::iter::once(WINDOW)
            .chain(self.windows.iter().copied())
            .collect()
    }
    fn title(&self, window: &usize) -> Option<String> {
        Some(
            if *window == WINDOW {
                "Strata"
            } else {
                self.nodes.get(*window)?.name
            }
            .to_owned(),
        )
    }
    fn window_width(&self, _: &usize) -> i32 {
        800
    }
    fn focus(&self, _: &usize) -> Option<usize> {
        self.live_focus.get().or(self.focus)
    }
    fn parent(&self, node: &usize) -> Option<usize> {
        self.parents[*node]
    }
    fn children(&self, node: &usize) -> Vec<usize> {
        (0..self.nodes.len())
            .filter(|c| self.parents[*c] == Some(*node))
            .collect()
    }
    fn visible(&self, node: &usize) -> bool {
        !self.nodes[*node].hidden || self.shown_later.borrow().contains(node)
    }
    fn attached(&self, _: &usize) -> bool {
        true
    }
    fn role(&self, node: &usize) -> &'static str {
        self.nodes[*node].role
    }
    fn name(&self, node: &usize) -> String {
        self.nodes[*node].name.to_owned()
    }
    fn description(&self, node: &usize) -> String {
        self.nodes[*node].description.to_owned()
    }
    fn mark(&self, node: &usize) -> Option<Mark> {
        self.nodes[*node].mark
    }
    fn entry(&self, node: &usize) -> Option<EntryRow<usize>> {
        let st = self.states(node);
        (self.nodes[*node].mark == Some(Mark::Entry) || self.rows.contains(node)).then(|| {
            EntryRow {
                node: *node,
                name: self.name(node),
                selected: st.selected,
                focused: st.focused,
            }
        })
    }
    fn states(&self, node: &usize) -> States {
        States {
            focused: self.live_focus.get().or(self.focus) == Some(*node),
            ..self.nodes[*node].states
        }
    }
    fn orientation(&self, _: &usize) -> Option<Orientation> {
        None
    }
    fn text(&self, node: &usize) -> Option<String> {
        self.nodes[*node].text.map(str::to_owned)
    }
    fn field(&self, node: &usize) -> Option<FieldState> {
        let n = &self.nodes[*node];
        n.field.then(|| FieldState {
            name: n.name.to_owned(),
            text: n.text.unwrap_or_default().to_owned(),
            focused: self.focus == Some(*node),
            showing: n.frame.is_some(),
            ..FieldState::default()
        })
    }
    fn value(&self, _: &usize) -> Option<f64> {
        None
    }
    fn frame(&self, node: &usize) -> Option<Rect> {
        self.nodes[*node].frame.map(|[x, y, width, height]| Rect {
            x,
            y,
            width,
            height,
        })
    }
    fn origin(&self, _: &usize) -> Result<(f64, f64), String> {
        Ok((0.0, 0.0))
    }
    fn layout(&self, node: &usize, _: &usize) -> Option<Rect> {
        self.frame(node)
    }
    fn scroll(&self, _: &usize, _: Orientation) -> Option<Scroll> {
        None
    }
    fn scroll_position(&self, _: &usize) -> Option<f64> {
        None
    }
    fn labels(&self) -> Labels {
        Labels {
            preview: "Preview".into(),
            peek: "Folder peek".into(),
            search_results: "Search results".into(),
        }
    }
    fn settings_file(&self) -> std::path::PathBuf {
        "/nonexistent/strata-qa-fake/settings.toml".into()
    }
    fn keep(&self, node: &usize) -> usize {
        *node
    }
    fn recall(&self, kept: &usize) -> Option<usize> {
        Some(*kept)
    }
    fn dump(&self, _: &usize) -> String {
        String::new()
    }
    async fn settle(&self, _: &usize) {}
    async fn sleep(&self, _: std::time::Duration) {}
    fn adopt(&self, _: &usize) {}
    async fn resize(&self, _: &usize, _: u16, _: Option<u16>) -> Result<(), String> {
        Ok(())
    }
    async fn chord(&self, _: &usize, chord: &Chord) -> Result<(), String> {
        self.sent.borrow_mut().push(format!("chord {}", chord.key));
        if let Some(f) = &self.on_chord {
            f(self, chord);
        }
        Ok(())
    }
    async fn text_input(&self, _: &usize, ch: char) -> Result<(), String> {
        self.sent.borrow_mut().push(format!("type {ch}"));
        Ok(())
    }
    async fn hold(&self, _: &usize, mods: &[Modifier]) -> Result<(), String> {
        if !mods.is_empty() {
            self.sent.borrow_mut().push(format!("hold {mods:?}"));
        }
        Ok(())
    }
    async fn release(&self, _: &usize, mods: &[Modifier]) {
        if !mods.is_empty() {
            self.sent.borrow_mut().push(format!("release {mods:?}"));
        }
    }
    async fn key(&self, name: &str, pressed: bool) -> Result<(), String> {
        self.sent.borrow_mut().push(format!("key {name} {pressed}"));
        Ok(())
    }
    async fn pointer_move(&self, x: i16, y: i16) -> Result<(), String> {
        self.pointer.set((x, y));
        self.sent.borrow_mut().push(format!("move {x} {y}"));
        Ok(())
    }
    fn pointer_position(&self) -> Result<(i16, i16), String> {
        Ok(self.pointer.get())
    }
    async fn button(&self, number: u8, pressed: bool) -> Result<(), String> {
        let st = if pressed { "down" } else { "up" };
        self.sent.borrow_mut().push(format!("button {number} {st}"));
        Ok(())
    }
    fn activate(&self, node: &usize) -> bool {
        self.sent
            .borrow_mut()
            .push(format!("activate {}", self.nodes[*node].name));
        true
    }
}
