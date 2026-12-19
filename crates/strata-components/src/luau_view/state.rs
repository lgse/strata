// SPDX-License-Identifier: MIT

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rune::{Image, ImageCache, ImageLimits, Pixels, TextEdit, Tx};
use strata_plugin_ir::{IconSource, ImageSource, ScrollAxis, ViewNode};

use crate::code_view::highlight::{CodeBlocks, Highlighter};
use crate::controls::number_field::NumberFieldState;
use crate::controls::slider::{Range, SliderState};
use crate::scroll::Bar;
use crate::viewers::viewport::ViewportState;

/// Default logical pixel delta per discrete detent step on precise touchpads.
const WHEEL_STEP_THRESHOLD: f32 = 24.0;
/// Safe finite bound preventing `f64` overflow inside [`Range::new`].
const MAX_SAFE_BOUND: f64 = 1.0e12;
const MIN_SAFE_STEP: f64 = 1.0e-6;

/// Maximum accepted encoded image payload size (16 MiB).
pub const MAX_IMAGE_ENCODED_BYTES: usize = 16 * 1024 * 1024;
/// Maximum accepted image width or height in pixels.
pub const MAX_IMAGE_DIMENSION: u32 = 4096;
/// Maximum accepted decoded pixel count (`width * height`).
pub const MAX_IMAGE_PIXELS: u64 = 4096 * 4096;
/// Maximum accepted decoded RGBA8 buffer size (64 MiB).
pub const MAX_IMAGE_RGBA_BYTES: usize = 64 * 1024 * 1024;
/// Maximum accepted inline SVG icon markup size (256 KiB).
pub const MAX_SVG_BYTES: usize = 256 * 1024;
/// Maximum side length for inline `CanvasOp::Pixels` overlays.
pub const MAX_CANVAS_PIXELS_DIM: u32 = 2048;
/// Maximum byte length for inline `CanvasOp::Pixels` overlays (16 MiB).
pub const MAX_CANVAS_PIXELS_BYTES: usize = 16 * 1024 * 1024;
/// A plugin's column count sizes an allocation on every view build.
pub const MAX_GRID_COLUMNS: u32 = 64;

/// Returns strict per-load [`ImageLimits`] enforced on plugin-supplied images and SVGs.
#[must_use]
pub const fn plugin_image_limits() -> ImageLimits {
    ImageLimits::new()
        .with_max_side(MAX_IMAGE_DIMENSION)
        .with_max_pixels(MAX_IMAGE_PIXELS)
        .with_max_alloc(MAX_IMAGE_RGBA_BYTES as u64)
}

/// Validates encoded image bytes against size and PNG IHDR dimension limits before decoding.
#[must_use]
pub fn validate_encoded_image(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_ENCODED_BYTES {
        return false;
    }
    const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if bytes.len() >= 24 && bytes[..8] == PNG_SIG && &bytes[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return validate_dimensions(w, h, MAX_IMAGE_DIMENSION, MAX_IMAGE_PIXELS);
    }
    true
}

/// Validates raw RGBA8 buffer dimensions and byte count against plugin safety limits.
#[must_use]
pub fn validate_rgba_buffer(
    width: u32,
    height: u32,
    bytes: &[u8],
    max_dim: u32,
    max_bytes: usize,
) -> bool {
    let max_px = u64::from(max_dim).saturating_mul(u64::from(max_dim));
    if !validate_dimensions(width, height, max_dim, max_px) {
        return false;
    }
    let Some(expected) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        return false;
    };
    expected <= max_bytes && bytes.len() == expected
}

fn validate_dimensions(w: u32, h: u32, max_dim: u32, max_pixels: u64) -> bool {
    if w == 0 || h == 0 || w > max_dim || h > max_dim {
        return false;
    }
    let pixels = u64::from(w).saturating_mul(u64::from(h));
    pixels <= max_pixels && pixels.saturating_mul(4) <= MAX_IMAGE_RGBA_BYTES as u64
}

/// Stateful interactive UI storage held across frames for a rendered [`ViewNode`] tree.
pub struct LuauViewState {
    pub text_edits: HashMap<String, TextEdit>,
    pub number_fields: HashMap<String, NumberFieldState>,
    pub sliders: HashMap<String, SliderState>,
    pub scroll_bars: HashMap<String, Bar>,
    pub viewports: HashMap<String, ViewportState>,
    pub open_dropdown: Option<String>,
    pub focused_input: Option<String>,
    /// Keyed by node key: `(content_hash, pixels, [width, height], has_alpha)`.
    pub pixels_cache: HashMap<String, (u64, Pixels, [u32; 2], bool)>,
    pub(crate) image_handles: HashMap<String, (u64, Image)>,
    pub(crate) svg_icons: HashMap<String, (u64, Image)>,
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
            .field("open_dropdown", &self.open_dropdown)
            .field("focused_input", &self.focused_input)
            .field("pixels_cache", &self.pixels_cache.len())
            .field("svg_icons", &self.svg_icons.len())
            .finish_non_exhaustive()
    }
}

impl Default for LuauViewState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Default)]
struct LiveKeys {
    text_edits: HashSet<String>,
    number_fields: HashSet<String>,
    sliders: HashSet<String>,
    scroll_bars: HashSet<String>,
    viewports: HashSet<String>,
    images: HashSet<String>,
    svg_icons: HashSet<String>,
    wheel_nodes: HashSet<String>,
    enabled_dropdowns: HashSet<String>,
    enabled_inputs: HashSet<String>,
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
            open_dropdown: None,
            focused_input: None,
            pixels_cache: HashMap::new(),
            image_handles: HashMap::new(),
            svg_icons: HashMap::new(),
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
        self.open_dropdown = None;
        self.focused_input = None;
        self.pixels_cache.clear();
        self.image_handles.clear();
        self.svg_icons.clear();
        self.resolved_paths.clear();
        self.wheel_accum.clear();
    }

    /// Returns `true` only when a text or number input owned by this [`LuauViewState`] holds
    /// keyboard focus (ignoring unrelated text inputs elsewhere in the window).
    #[must_use]
    pub fn has_focused_text_input(&self, tx: &Tx) -> bool {
        if self.text_edits.values().any(|edit| edit.focused) {
            return true;
        }
        if self.number_fields.values().any(|nf| nf.edit().focused) {
            return true;
        }
        tx.focused().is_some_and(|fk| self.owns_input_key(fk))
    }

    fn owns_input_key(&self, focused_key: &str) -> bool {
        if let Some(stem) = focused_key.strip_suffix("-input")
            && (self.text_edits.contains_key(stem) || self.number_fields.contains_key(stem))
        {
            return true;
        }
        self.focused_input.as_deref() == Some(focused_key)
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

    /// Synchronizes widget state, pixel/SVG caches, and ranges with `node`, pruning entries for
    /// keys removed from the tree.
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
        let mut live = LiveKeys::default();
        self.sync_node(node, root_key, image_cache, &mut live);
        self.prune_stale(&live);
    }

    /// Polls asynchronous highlighters and propagates completed async image decodes into
    /// `pixels_cache` and matching [`ViewportState`]s.
    pub fn poll(&mut self, _tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(blocks) = &mut self.code_blocks {
            changed |= blocks.poll();
        }
        let ready: Vec<(String, u64, Pixels, [u32; 2])> = self
            .image_handles
            .iter()
            .filter_map(|(key, (hash, img))| {
                let dims = img.size()?;
                if dims[0] == 0 || dims[1] == 0 {
                    return None;
                }
                let already = self
                    .pixels_cache
                    .get(key)
                    .is_some_and(|(h, _, d, _)| *h == *hash && *d == dims);
                (!already).then(|| (key.clone(), *hash, img.pixels().clone(), dims))
            })
            .collect();
        for (key, hash, pixels, dims) in ready {
            self.pixels_cache
                .insert(key.clone(), (hash, pixels, dims, true));
            if let Some(vp) = self.viewports.get_mut(&key) {
                vp.set_content(Some([dims[0] as f32, dims[1] as f32]));
            }
            changed = true;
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
                    return Some((px, Some(*sz), *alpha));
                }
                let (_, img) = self.image_handles.get(node_key)?;
                if img.error().is_some() {
                    return None;
                }
                Some((img.pixels(), img.size(), true))
            }
        }
    }

    pub(crate) fn svg_icon_pixels(&self, node_key: &str) -> Option<&Pixels> {
        let (_, img) = self.svg_icons.get(node_key)?;
        img.error().is_none().then(|| img.pixels())
    }

    fn prune_stale(&mut self, live: &LiveKeys) {
        self.text_edits.retain(|k, _| live.text_edits.contains(k));
        self.number_fields
            .retain(|k, _| live.number_fields.contains(k));
        self.sliders.retain(|k, _| live.sliders.contains(k));
        self.scroll_bars.retain(|k, bar| {
            let keep = live.scroll_bars.contains(k);
            if !keep {
                bar.release();
            }
            keep
        });
        self.viewports.retain(|k, _| live.viewports.contains(k));
        self.pixels_cache.retain(|k, _| live.images.contains(k));
        self.image_handles.retain(|k, _| live.images.contains(k));
        self.svg_icons.retain(|k, _| live.svg_icons.contains(k));
        self.wheel_accum.retain(|k, _| live.wheel_nodes.contains(k));
        if self
            .open_dropdown
            .as_deref()
            .is_some_and(|k| !live.enabled_dropdowns.contains(k))
        {
            self.open_dropdown = None;
        }
        if self
            .focused_input
            .as_deref()
            .is_some_and(|k| !live.enabled_inputs.contains(k))
        {
            self.focused_input = None;
        }
    }

    fn sync_node(
        &mut self,
        node: &ViewNode,
        path: &str,
        image_cache: Option<&Arc<ImageCache>>,
        live: &mut LiveKeys,
    ) {
        let key = node_key(node, path);
        if node_props(node).events.on_wheel.is_some() {
            live.wheel_nodes.insert(key.clone());
        }
        match node {
            ViewNode::Row { children, .. }
            | ViewNode::Col { children, .. }
            | ViewNode::Stack { children, .. }
            | ViewNode::Box { children, .. }
            | ViewNode::Grid { children, .. } => {
                self.sync_children(children, &key, image_cache, live);
            }
            ViewNode::Scroll { children, axis, .. } => {
                self.sync_scroll_bars(&key, *axis, live);
                self.sync_children(children, &key, image_cache, live);
            }
            ViewNode::Icon {
                source: IconSource::Svg(svg),
                ..
            } => {
                live.svg_icons.insert(key.clone());
                self.sync_svg_icon(&key, svg, image_cache);
            }
            ViewNode::Image { source, .. } => {
                live.images.insert(key.clone());
                self.sync_image_source(&key, source, image_cache);
            }
            ViewNode::ImageViewport { source, .. } => {
                live.images.insert(key.clone());
                live.viewports.insert(key.clone());
                let dims = self.sync_image_source(&key, source, image_cache);
                let vp = self.viewports.entry(key).or_default();
                if let Some([w, h]) = dims {
                    vp.set_content(Some([w as f32, h as f32]));
                }
            }
            ViewNode::Dropdown { disabled, .. } if !*disabled => {
                live.enabled_dropdowns.insert(key);
            }
            ViewNode::TextField {
                value, disabled, ..
            } => {
                self.sync_text_field(&key, value, *disabled, live);
            }
            ViewNode::NumberField {
                value,
                min,
                max,
                step,
                unit,
                disabled,
                ..
            } => {
                self.sync_number_field(
                    &key,
                    *value,
                    (*min, *max, *step),
                    unit.as_deref(),
                    *disabled,
                    live,
                );
            }
            ViewNode::Slider {
                value,
                min,
                max,
                step,
                ..
            } => {
                self.sync_slider(&key, *value, *min, *max, *step, live);
            }
            _ => {}
        }
    }

    fn sync_scroll_bars(&mut self, key: &str, axis: ScrollAxis, live: &mut LiveKeys) {
        if matches!(axis, ScrollAxis::Vertical | ScrollAxis::Both) {
            let vk = format!("{key}-v");
            self.scroll_bars.entry(vk.clone()).or_default();
            live.scroll_bars.insert(vk);
        }
        if matches!(axis, ScrollAxis::Horizontal | ScrollAxis::Both) {
            let hk = format!("{key}-h");
            self.scroll_bars.entry(hk.clone()).or_default();
            live.scroll_bars.insert(hk);
        }
    }

    fn sync_text_field(&mut self, key: &str, value: &str, disabled: bool, live: &mut LiveKeys) {
        live.text_edits.insert(key.to_owned());
        if !disabled {
            live.enabled_inputs.insert(format!("{key}-input"));
        }
        let edit = self
            .text_edits
            .entry(key.to_owned())
            .or_insert_with(|| TextEdit::new(value));
        if disabled {
            edit.focused = false;
        }
        if !edit.focused && edit.text != value {
            edit.replace_text(value.to_owned());
        }
    }

    fn sync_number_field(
        &mut self,
        key: &str,
        value: f64,
        bounds: (Option<f64>, Option<f64>, Option<f64>),
        unit: Option<&str>,
        disabled: bool,
        live: &mut LiveKeys,
    ) {
        live.number_fields.insert(key.to_owned());
        if !disabled {
            live.enabled_inputs.insert(format!("{key}-input"));
        }
        let range = number_range(bounds.0, bounds.1, bounds.2);
        let suffix = unit.unwrap_or("");
        let needs_rebuild = self
            .number_fields
            .get(key)
            .is_none_or(|nf| nf.range() != range || nf.unit() != suffix);
        if needs_rebuild {
            let prev_focused = self
                .number_fields
                .get(key)
                .is_some_and(|nf| nf.edit().focused && !disabled);
            let mut st = NumberFieldState::new(value, range).suffix(suffix);
            if prev_focused {
                st.edit_mut().focused = true;
            }
            self.number_fields.insert(key.to_owned(), st);
            return;
        }
        if let Some(nf) = self.number_fields.get_mut(key) {
            if disabled {
                nf.edit_mut().focused = false;
            }
            if !nf.edit().focused {
                nf.set_value(value);
            }
        }
    }

    fn sync_slider(
        &mut self,
        key: &str,
        value: f64,
        min: f64,
        max: f64,
        step: Option<f64>,
        live: &mut LiveKeys,
    ) {
        live.sliders.insert(key.to_owned());
        let range = slider_range(min, max, step);
        let needs_rebuild = self.sliders.get(key).is_none_or(|st| st.range() != range);
        if needs_rebuild {
            let prev_width = self.sliders.get(key).map_or(0.0, SliderState::width);
            let mut st = SliderState::new(value, range);
            if prev_width > 0.0 {
                st.set_width(prev_width);
            }
            self.sliders.insert(key.to_owned(), st);
            return;
        }
        if let Some(st) = self.sliders.get_mut(key)
            && !st.dragging()
        {
            st.set_value(value);
        }
    }

    fn sync_children(
        &mut self,
        children: &[ViewNode],
        parent_key: &str,
        image_cache: Option<&Arc<ImageCache>>,
        live: &mut LiveKeys,
    ) {
        for (idx, child) in children.iter().enumerate() {
            let child_path = format!("{parent_key}/{idx}");
            self.sync_node(child, &child_path, image_cache, live);
        }
    }

    fn sync_svg_icon(&mut self, key: &str, svg: &str, image_cache: Option<&Arc<ImageCache>>) {
        let bytes = svg.as_bytes();
        if bytes.is_empty() || bytes.len() > MAX_SVG_BYTES {
            self.svg_icons.remove(key);
            return;
        }
        let hash = fnv1a64(bytes);
        if self.svg_icons.get(key).is_some_and(|(h, _)| *h == hash) {
            return;
        }
        let Some(cache) = image_cache else { return };
        let img = cache.load_with_limits(bytes.to_vec(), plugin_image_limits());
        self.svg_icons.insert(key.to_owned(), (hash, img));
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
        if !validate_rgba_buffer(
            width,
            height,
            bytes,
            MAX_IMAGE_DIMENSION,
            MAX_IMAGE_RGBA_BYTES,
        ) {
            self.pixels_cache.remove(key);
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
        if !validate_encoded_image(bytes) {
            self.image_handles.remove(key);
            self.pixels_cache.remove(key);
            return None;
        }
        let hash = fnv1a64(bytes);
        if let Some((cached, img)) = self.image_handles.get(key)
            && *cached == hash
        {
            return self.promote_ready_image(key, hash, img.clone());
        }
        let cache = image_cache?;
        let img = cache.load_with_limits(bytes.to_vec(), plugin_image_limits());
        self.pixels_cache.remove(key);
        self.image_handles
            .insert(key.to_owned(), (hash, img.clone()));
        self.promote_ready_image(key, hash, img)
    }

    fn promote_ready_image(&mut self, key: &str, hash: u64, img: Image) -> Option<[u32; 2]> {
        let dims = img.size()?;
        if dims[0] == 0 || dims[1] == 0 {
            return None;
        }
        self.pixels_cache
            .insert(key.to_owned(), (hash, img.pixels().clone(), dims, true));
        Some(dims)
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
    let lo = sanitize_bound(min, -1_000_000.0);
    let hi = sanitize_bound(max, 1_000_000.0);
    safe_range(lo, hi, step, 1.0)
}

pub(crate) fn slider_range(min: f64, max: f64, step: Option<f64>) -> Range {
    let lo = sanitize_bound(Some(min), 0.0);
    let hi = sanitize_bound(Some(max), lo + 1.0);
    let default_step = ((hi - lo).abs() / 100.0).max(0.01);
    safe_range(lo, hi, step, default_step)
}

fn sanitize_bound(v: Option<f64>, fallback: f64) -> f64 {
    v.filter(|x| x.is_finite())
        .unwrap_or(fallback)
        .clamp(-MAX_SAFE_BOUND, MAX_SAFE_BOUND)
}

fn safe_range(lo: f64, hi: f64, step: Option<f64>, default_step: f64) -> Range {
    let (lo, hi) = if hi > lo {
        (lo, hi)
    } else if lo < MAX_SAFE_BOUND {
        (lo, (lo + 1.0).min(MAX_SAFE_BOUND))
    } else {
        (MAX_SAFE_BOUND - 1.0, MAX_SAFE_BOUND)
    };
    let span = (hi - lo).max(MIN_SAFE_STEP);
    let raw_step = step
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(default_step);
    let st = raw_step.clamp(MIN_SAFE_STEP, span);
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
