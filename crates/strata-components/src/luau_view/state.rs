// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::sync::Arc;

use rune::{Image, ImageCache, Pixels, TextEdit, Tx};
use strata_plugin_ir::{ImageSource, ViewNode};

use crate::code_view::CodeState;
use crate::code_view::highlight::{CodeBlocks, Highlighter};
use crate::controls::number_field::NumberFieldState;
use crate::controls::slider::{Range, SliderState};
use crate::scroll::Bar;
use crate::viewers::viewport::ViewportState;

/// Default logical pixel delta per discrete detent step on precise touchpads.
const WHEEL_STEP_THRESHOLD: f32 = 24.0;

/// Stateful interactive UI storage held across frames for a rendered [`ViewNode`] tree.
pub struct LuauViewState {
    pub text_edits: HashMap<String, TextEdit>,
    pub number_fields: HashMap<String, NumberFieldState>,
    pub sliders: HashMap<String, SliderState>,
    pub scroll_bars: HashMap<String, Bar>,
    pub viewports: HashMap<String, ViewportState>,
    pub code_views: HashMap<String, CodeState>,
    pub open_dropdown: Option<String>,
    pub focused_input: Option<String>,
    /// Keyed by node key: `(content_hash, pixels, [width, height], has_alpha)`.
    pub pixels_cache: HashMap<String, (u64, Pixels, [u32; 2], bool)>,
    pub(crate) image_handles: HashMap<String, (u64, Image)>,
    pub(crate) resolved_paths: HashMap<String, (Pixels, [u32; 2], bool)>,
    pub(crate) wheel_accum: HashMap<String, [f32; 2]>,
    pub(crate) code_blocks: Option<CodeBlocks>,
}

impl std::fmt::Debug for LuauViewState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LuauViewState")
            .field("text_edits", &self.text_edits.len())
            .field("number_fields", &self.number_fields.len())
            .field("sliders", &self.sliders.len())
            .field("scroll_bars", &self.scroll_bars.len())
            .field("viewports", &self.viewports.len())
            .field("code_views", &self.code_views.len())
            .field("open_dropdown", &self.open_dropdown)
            .field("focused_input", &self.focused_input)
            .field("pixels_cache", &self.pixels_cache.len())
            .finish_non_exhaustive()
    }
}

impl Default for LuauViewState {
    fn default() -> Self {
        Self::new()
    }
}

impl LuauViewState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            text_edits: HashMap::new(),
            number_fields: HashMap::new(),
            sliders: HashMap::new(),
            scroll_bars: HashMap::new(),
            viewports: HashMap::new(),
            code_views: HashMap::new(),
            open_dropdown: None,
            focused_input: None,
            pixels_cache: HashMap::new(),
            image_handles: HashMap::new(),
            resolved_paths: HashMap::new(),
            wheel_accum: HashMap::new(),
            code_blocks: None,
        }
    }

    /// Clears all per-file interactive widget state and cached pixels.
    pub fn reset(&mut self) {
        self.text_edits.clear();
        self.number_fields.clear();
        self.sliders.clear();
        for bar in self.scroll_bars.values() {
            bar.release();
        }
        self.scroll_bars.clear();
        self.viewports.clear();
        self.code_views.clear();
        self.open_dropdown = None;
        self.focused_input = None;
        self.pixels_cache.clear();
        self.image_handles.clear();
        self.resolved_paths.clear();
        self.wheel_accum.clear();
    }

    /// Returns `true` when any text or number input inside this plugin panel holds keyboard focus.
    ///
    /// Preview hosts consult this to keep `Left` / `Escape` inside text inputs instead of leaving
    /// the preview drawer.
    #[must_use]
    pub fn has_focused_text_input(&self, tx: &Tx) -> bool {
        if tx.text_focused() {
            return true;
        }
        if self.text_edits.values().any(|edit| edit.focused) {
            return true;
        }
        if self.number_fields.values().any(|nf| nf.edit().focused) {
            return true;
        }
        self.focused_input
            .as_deref()
            .is_some_and(|key| tx.focused() == Some(key))
    }

    /// Registers decoded pixels for a host-resolved [`ImageSource::Path`] without performing I/O
    /// inside `strata-components`.
    pub fn insert_resolved_image(
        &mut self,
        path: impl Into<String>,
        pixels: Pixels,
        size: [u32; 2],
        has_alpha: bool,
    ) {
        self.resolved_paths
            .insert(path.into(), (pixels, size, has_alpha));
    }

    /// Synchronizes cached pixels, viewports, scroll bars, inputs, and syntax highlighter pool
    /// with a newly received [`ViewNode`] tree.
    pub fn sync(
        &mut self,
        node: &ViewNode,
        root_key: &str,
        image_cache: Option<&Arc<ImageCache>>,
        highlighter: Option<&Highlighter>,
    ) {
        if self.code_blocks.is_none()
            && let Some(hl) = highlighter
        {
            self.code_blocks = Some(hl.blocks());
        }
        self.sync_node(node, root_key, image_cache);
    }

    /// Polls asynchronous highlighters and deferred input blur commits.
    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(blocks) = &mut self.code_blocks {
            changed |= blocks.poll();
        }
        for code in self.code_views.values_mut() {
            changed |= code.poll(tx);
        }
        for nf in self.number_fields.values_mut() {
            if nf.blurred().is_some() {
                changed = true;
            }
        }
        changed
    }

    pub(crate) fn text_edit_mut(&mut self, key: &str, initial: &str) -> &mut TextEdit {
        self.text_edits
            .entry(key.to_owned())
            .or_insert_with(|| TextEdit::new(initial))
    }

    pub(crate) fn number_field_mut(
        &mut self,
        key: &str,
        value: f64,
        min: Option<f64>,
        max: Option<f64>,
        step: Option<f64>,
        unit: Option<&str>,
    ) -> &mut NumberFieldState {
        let range = number_range(min, max, step);
        self.number_fields.entry(key.to_owned()).or_insert_with(|| {
            let mut st = NumberFieldState::new(value, range);
            if let Some(suffix) = unit {
                st = st.suffix(suffix);
            }
            st
        })
    }

    pub(crate) fn slider_mut(
        &mut self,
        key: &str,
        value: f64,
        min: f64,
        max: f64,
        step: Option<f64>,
    ) -> &mut SliderState {
        let range = slider_range(min, max, step);
        self.sliders
            .entry(key.to_owned())
            .or_insert_with(|| SliderState::new(value, range))
    }

    pub(crate) fn viewport_mut(&mut self, key: &str) -> &mut ViewportState {
        self.viewports.entry(key.to_owned()).or_default()
    }

    pub(crate) fn push_wheel(
        &mut self,
        key: &str,
        dx: f32,
        dy: f32,
        precise: bool,
        notch: bool,
        ended: bool,
    ) -> (i32, i32) {
        let acc = self.wheel_accum.entry(key.to_owned()).or_insert([0.0, 0.0]);
        if !precise || notch {
            *acc = [0.0, 0.0];
            return (discrete_step(dx), discrete_step(dy));
        }
        acc[0] += dx;
        acc[1] += dy;
        let sx = (acc[0] / WHEEL_STEP_THRESHOLD).trunc() as i32;
        let sy = (acc[1] / WHEEL_STEP_THRESHOLD).trunc() as i32;
        if sx != 0 {
            acc[0] -= sx as f32 * WHEEL_STEP_THRESHOLD;
        }
        if sy != 0 {
            acc[1] -= sy as f32 * WHEEL_STEP_THRESHOLD;
        }
        if ended {
            *acc = [0.0, 0.0];
        }
        (sx, sy)
    }

    pub(crate) fn resolve_image_pixels(
        &self,
        node_key: &str,
        source: &ImageSource,
    ) -> Option<(&Pixels, Option<[u32; 2]>, bool)> {
        match source {
            ImageSource::Path(path) => self
                .resolved_paths
                .get(path)
                .map(|(px, sz, alpha)| (px, Some(*sz), *alpha)),
            ImageSource::PngBytes(_) | ImageSource::Rgba { .. } => {
                if let Some((_, px, sz, alpha)) = self.pixels_cache.get(node_key) {
                    let dims = (sz[0] > 0 && sz[1] > 0).then_some(*sz);
                    return Some((px, dims, *alpha));
                }
                self.image_handles
                    .get(node_key)
                    .map(|(_, img)| (img.pixels(), img.size(), true))
            }
        }
    }

    fn sync_node(&mut self, node: &ViewNode, path: &str, image_cache: Option<&Arc<ImageCache>>) {
        let key = node_key(node, path);
        match node {
            ViewNode::Row { children, .. }
            | ViewNode::Col { children, .. }
            | ViewNode::Stack { children, .. }
            | ViewNode::Box { children, .. }
            | ViewNode::Grid { children, .. } => {
                self.sync_children(children, &key, image_cache);
            }
            ViewNode::Scroll { children, axis, .. } => {
                self.scroll_bars.entry(format!("{key}-v")).or_default();
                if matches!(
                    axis,
                    strata_plugin_ir::ScrollAxis::Horizontal | strata_plugin_ir::ScrollAxis::Both
                ) {
                    self.scroll_bars.entry(format!("{key}-h")).or_default();
                }
                self.sync_children(children, &key, image_cache);
            }
            ViewNode::Image { source, .. } => {
                self.sync_image_source(&key, source, image_cache);
            }
            ViewNode::ImageViewport { source, .. } => {
                let dims = self.sync_image_source(&key, source, image_cache);
                let vp = self.viewports.entry(key).or_default();
                if let Some([w, h]) = dims {
                    vp.set_content(Some([w as f32, h as f32]));
                }
            }
            ViewNode::TextField { value, .. } => {
                let edit = self
                    .text_edits
                    .entry(key)
                    .or_insert_with(|| TextEdit::new(value));
                if !edit.focused && edit.text != *value {
                    edit.replace_text(value.clone());
                }
            }
            ViewNode::NumberField {
                value,
                min,
                max,
                step,
                unit,
                ..
            } => {
                let nf = self.number_field_mut(&key, *value, *min, *max, *step, unit.as_deref());
                if !nf.edit().focused {
                    nf.set_value(*value);
                }
            }
            ViewNode::Slider {
                value,
                min,
                max,
                step,
                ..
            } => {
                let st = self.slider_mut(&key, *value, *min, *max, *step);
                if !st.dragging() {
                    st.set_value(*value);
                }
            }
            _ => {}
        }
    }

    fn sync_children(
        &mut self,
        children: &[ViewNode],
        parent_key: &str,
        image_cache: Option<&Arc<ImageCache>>,
    ) {
        for (idx, child) in children.iter().enumerate() {
            let child_path = format!("{parent_key}/{idx}");
            self.sync_node(child, &child_path, image_cache);
        }
    }

    fn sync_image_source(
        &mut self,
        key: &str,
        source: &ImageSource,
        image_cache: Option<&Arc<ImageCache>>,
    ) -> Option<[u32; 2]> {
        match source {
            ImageSource::Path(path) => self.resolved_paths.get(path).map(|(_, sz, _)| *sz),
            ImageSource::Rgba {
                width,
                height,
                bytes,
            } => self.sync_rgba(key, *width, *height, bytes),
            ImageSource::PngBytes(bytes) => self.sync_encoded(key, bytes, image_cache),
        }
    }

    fn sync_rgba(&mut self, key: &str, width: u32, height: u32, bytes: &[u8]) -> Option<[u32; 2]> {
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if width == 0 || height == 0 || bytes.len() != expected {
            return None;
        }
        let hash = hash_rgba(width, height, bytes);
        if let Some((cached, _, dims, _)) = self.pixels_cache.get(key)
            && *cached == hash
        {
            return Some(*dims);
        }
        let pixels = Pixels::new();
        pixels.set(width, height, bytes.to_vec());
        let has_alpha = bytes.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
        let dims = [width, height];
        self.pixels_cache
            .insert(key.to_owned(), (hash, pixels, dims, has_alpha));
        Some(dims)
    }

    fn sync_encoded(
        &mut self,
        key: &str,
        bytes: &[u8],
        image_cache: Option<&Arc<ImageCache>>,
    ) -> Option<[u32; 2]> {
        if bytes.is_empty() {
            return None;
        }
        let hash = fnv1a64(bytes);
        if let Some((cached, img)) = self.image_handles.get(key)
            && *cached == hash
        {
            let dims = img.size().unwrap_or([0, 0]);
            if dims[0] > 0 && dims[1] > 0 {
                self.pixels_cache
                    .insert(key.to_owned(), (hash, img.pixels().clone(), dims, true));
                return Some(dims);
            }
            return None;
        }
        let cache = image_cache?;
        let img = cache.load(bytes.to_vec());
        let dims = img.size().unwrap_or([0, 0]);
        self.pixels_cache
            .insert(key.to_owned(), (hash, img.pixels().clone(), dims, true));
        self.image_handles.insert(key.to_owned(), (hash, img));
        (dims[0] > 0 && dims[1] > 0).then_some(dims)
    }
}

pub(crate) fn node_key(node: &ViewNode, fallback_path: &str) -> String {
    let custom = node_props(node).events.key.as_deref();
    match custom.map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) => k.to_owned(),
        None => fallback_path.to_owned(),
    }
}

pub(crate) fn node_props(node: &ViewNode) -> &strata_plugin_ir::NodeProps {
    match node {
        ViewNode::Row { props, .. }
        | ViewNode::Col { props, .. }
        | ViewNode::Stack { props, .. }
        | ViewNode::Box { props, .. }
        | ViewNode::Scroll { props, .. }
        | ViewNode::Grid { props, .. }
        | ViewNode::Spacer { props, .. }
        | ViewNode::Text { props, .. }
        | ViewNode::Icon { props, .. }
        | ViewNode::Image { props, .. }
        | ViewNode::ImageViewport { props, .. }
        | ViewNode::CodeBlock { props, .. }
        | ViewNode::Canvas { props, .. }
        | ViewNode::InfoRow { props, .. }
        | ViewNode::Badge { props, .. }
        | ViewNode::SectionHeader { props, .. }
        | ViewNode::Separator { props, .. }
        | ViewNode::Progress { props, .. }
        | ViewNode::Button { props, .. }
        | ViewNode::Toggle { props, .. }
        | ViewNode::Slider { props, .. }
        | ViewNode::Dropdown { props, .. }
        | ViewNode::Segmented { props, .. }
        | ViewNode::TextField { props, .. }
        | ViewNode::NumberField { props, .. }
        | ViewNode::MenuRow { props, .. } => props,
    }
}

pub(crate) fn number_range(min: Option<f64>, max: Option<f64>, step: Option<f64>) -> Range {
    let lo = min.filter(|v| v.is_finite()).unwrap_or(-1_000_000.0);
    let hi = max.filter(|v| v.is_finite()).unwrap_or(1_000_000.0);
    let (lo, hi) = if hi > lo { (lo, hi) } else { (lo, lo + 1.0) };
    let st = step.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
    Range::new(lo, hi, st)
}

pub(crate) fn slider_range(min: f64, max: f64, step: Option<f64>) -> Range {
    let lo = if min.is_finite() { min } else { 0.0 };
    let hi = if max.is_finite() && max > lo {
        max
    } else {
        lo + 1.0
    };
    let default_step = ((hi - lo) / 100.0).max(0.01);
    let st = step
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(default_step);
    Range::new(lo, hi, st)
}

pub(crate) fn hash_rgba(width: u32, height: u32, bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for b in width.to_le_bytes().into_iter().chain(height.to_le_bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn discrete_step(delta: f32) -> i32 {
    if !delta.is_finite() || delta.abs() < f32::EPSILON {
        0
    } else if delta > 0.0 {
        1
    } else {
        -1
    }
}
