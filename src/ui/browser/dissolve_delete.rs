// SPDX-License-Identifier: MIT

use super::entry_animation::{animate, bounds_in_overlay, collect_entry_targets};
use crate::model::FileEntry;
use crate::ui::modal::window_overlay;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{cairo, glib};
use std::cell::{Cell, RefCell};
use std::time::Duration;

const DURATION: Duration = Duration::from_millis(560);
const MIN_FRAGMENT_BUDGET: usize = 80;
const MAX_FRAGMENT_BUDGET: usize = 192;
const FRAGMENTS_PER_ROW: usize = 48;
const FALL_DISTANCE: f64 = 14.0;

pub(super) struct PreparedDissolve {
    overlay: gtk::Overlay,
    canvas: DissolveCanvas,
    source: glib::WeakRef<gtk::Widget>,
    source_presentation: Option<(f64, bool)>,
}

impl Drop for PreparedDissolve {
    fn drop(&mut self) {
        if self.canvas.parent().is_some() {
            self.overlay.remove_overlay(&self.canvas);
        }
        if let Some((opacity, can_target)) = self.source_presentation
            && let Some(source) = self.source.upgrade()
        {
            source.set_opacity(opacity);
            source.set_can_target(can_target);
        }
    }
}

struct FragmentMotion {
    source: gtk::graphene::Rect,
    offset: (f64, f64),
    delay: f64,
}

struct DissolveRow {
    origin: gtk::graphene::Point,
    image: cairo::ImageSurface,
    fragments: Vec<FragmentMotion>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub(super) struct DissolveCanvas {
        pub(super) rows: RefCell<Vec<DissolveRow>>,
        pub(super) paint_bounds: Cell<gtk::graphene::Rect>,
        pub(super) backdrop: RefCell<Option<gtk::gsk::RenderNode>>,
        pub(super) progress: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DissolveCanvas {
        const NAME: &'static str = "StrataDissolveCanvas";
        type Type = super::DissolveCanvas;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for DissolveCanvas {}

    impl WidgetImpl for DissolveCanvas {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let Some(backdrop) = self.backdrop.borrow().as_ref() {
                snapshot.append_node(backdrop);
            }
            // One bounded node for every tile instead of a transformed opacity node per tile.
            let cr = snapshot.append_cairo(&self.paint_bounds.get());
            cr.set_antialias(cairo::Antialias::None);
            let progress = self.progress.get();
            for row in self.rows.borrow().iter() {
                for tile in &row.fragments {
                    if tile.paint(&cr, row, progress).is_err() {
                        return;
                    }
                }
            }
        }
    }
}

glib::wrapper! {
    struct DissolveCanvas(ObjectSubclass<imp::DissolveCanvas>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl DissolveCanvas {
    fn new(rows: Vec<DissolveRow>, paint_bounds: gtk::graphene::Rect) -> Self {
        let canvas: Self = glib::Object::new();
        canvas.imp().rows.replace(rows);
        canvas.imp().paint_bounds.set(paint_bounds);
        canvas.set_halign(gtk::Align::Fill);
        canvas.set_valign(gtk::Align::Fill);
        canvas.set_hexpand(true);
        canvas.set_vexpand(true);
        canvas.set_can_target(false);
        canvas
    }

    fn set_progress(&self, progress: f64) {
        self.imp().progress.set(progress);
        self.queue_draw();
    }
}

pub(super) fn prepare_dissolve(
    source: &gtk::Widget,
    entries: &[FileEntry],
) -> Option<PreparedDissolve> {
    if !crate::ui::motion::animations_enabled() {
        return None;
    }
    let overlay = window_overlay(source)?;
    let targets = collect_entry_targets(source, entries);
    let measured: Vec<_> = targets
        .into_iter()
        .filter_map(|target| {
            let bounds = bounds_in_overlay(&target.row, &overlay)?;
            bounds_intersect_viewport(bounds, overlay.width(), overlay.height())
                .then_some((target.row, bounds))
        })
        .collect();
    if measured.is_empty() {
        return None;
    }

    let fragment_budget = fragment_budget(measured.len());
    let tile_size = tile_size_for_budget(
        measured
            .iter()
            .map(|(_, bounds)| f64::from(bounds.width() * bounds.height()))
            .sum(),
        fragment_budget,
    );
    let mut random = Random::new(0x9E37_79B9_7F4A_7C15);
    let mut rendered_rows = Vec::with_capacity(measured.len());
    let mut rendered_bounds = Vec::with_capacity(measured.len());
    for (index, (row, bounds)) in measured.iter().enumerate() {
        let Some(image) = rasterize_row(row, bounds) else {
            continue;
        };
        let fragments = fragments_for_size(
            bounds.width(),
            bounds.height(),
            tile_size,
            index,
            &mut random,
        );
        rendered_bounds.push(*bounds);
        rendered_rows.push(DissolveRow {
            origin: gtk::graphene::Point::new(bounds.x(), bounds.y()),
            image,
            fragments,
        });
    }
    let bleed = rendered_rows
        .iter()
        .flat_map(|row| &row.fragments)
        .fold(0.0_f64, |max, tile| {
            max.max(tile.offset.0.abs())
                .max(tile.offset.1.abs() + FALL_DISTANCE)
        }) as f32;
    let paint_bounds = rendered_bounds
        .iter()
        .copied()
        .reduce(|all, bounds| all.union(&bounds))?
        .inset_r(-bleed, -bleed);

    let source_bounds = bounds_in_overlay(source, &overlay)?;
    let source_node = snapshot_row(source, source_bounds.width(), source_bounds.height())?;
    let mut regions = vec![source_bounds];
    for bounds in rendered_bounds {
        regions = regions
            .into_iter()
            .flat_map(|region| subtract_rect(region, bounds))
            .collect();
    }
    let backdrop = gtk::Snapshot::new();
    for region in regions {
        backdrop.push_clip(&region);
        backdrop.save();
        backdrop.translate(&gtk::graphene::Point::new(
            source_bounds.x(),
            source_bounds.y(),
        ));
        backdrop.append_node(&source_node);
        backdrop.restore();
        backdrop.pop();
    }
    let canvas = DissolveCanvas::new(rendered_rows, paint_bounds);
    canvas.imp().backdrop.replace(
        backdrop
            .to_node()
            .map(|node| flatten(source, node, &source_bounds)),
    );
    Some(PreparedDissolve {
        overlay,
        canvas,
        source: source.downgrade(),
        source_presentation: None,
    })
}

impl PreparedDissolve {
    pub(super) fn play(mut self, on_done: impl FnOnce() + 'static) {
        if !crate::ui::motion::animations_enabled() {
            drop(self);
            on_done();
            return;
        }

        // Overlapping freezes would restore the second animation's disabled source state.
        let Some(source) = self
            .source
            .upgrade()
            .filter(|source| source.is_mapped() && source.can_target())
        else {
            drop(self);
            on_done();
            return;
        };
        self.source_presentation = Some((source.opacity(), source.can_target()));
        // Freeze only during playback; frozen rows must not target the reconciled model.
        source.set_can_target(false);
        source.set_opacity(0.0);
        self.overlay.add_overlay(&self.canvas);
        let canvas = self.canvas.clone();
        canvas.add_css_class("delete-dissolving");
        let canvas_for_tick = canvas.clone();
        animate(
            &canvas,
            DURATION,
            move |elapsed| {
                let progress = (elapsed.as_secs_f64() / DURATION.as_secs_f64()).clamp(0.0, 1.0);
                canvas_for_tick.set_progress(progress);
            },
            move || {
                drop(self);
                on_done();
            },
        );
    }
}

fn subtract_rect(
    region: gtk::graphene::Rect,
    cut: gtk::graphene::Rect,
) -> Vec<gtk::graphene::Rect> {
    let Some(overlap) = region.intersection(&cut) else {
        return vec![region];
    };
    let right = region.x() + region.width();
    let bottom = region.y() + region.height();
    let cut_right = overlap.x() + overlap.width();
    let cut_bottom = overlap.y() + overlap.height();
    [
        gtk::graphene::Rect::new(
            region.x(),
            region.y(),
            region.width(),
            overlap.y() - region.y(),
        ),
        gtk::graphene::Rect::new(region.x(), cut_bottom, region.width(), bottom - cut_bottom),
        gtk::graphene::Rect::new(
            region.x(),
            overlap.y(),
            overlap.x() - region.x(),
            overlap.height(),
        ),
        gtk::graphene::Rect::new(cut_right, overlap.y(), right - cut_right, overlap.height()),
    ]
    .into_iter()
    .filter(|rect| rect.width() > 0.0 && rect.height() > 0.0)
    .collect()
}

fn snapshot_row(row: &gtk::Widget, width: f32, height: f32) -> Option<gtk::gsk::RenderNode> {
    let paintable = gtk::WidgetPaintable::new(Some(row));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
    snapshot.to_node()
}

fn rasterize_row(row: &gtk::Widget, bounds: &gtk::graphene::Rect) -> Option<cairo::ImageSurface> {
    let node = snapshot_row(row, bounds.width(), bounds.height())?;
    let scale = row.native()?.surface()?.scale();
    let image = cairo::ImageSurface::create(
        cairo::Format::ARgb32,
        (f64::from(bounds.width()) * scale).ceil() as i32,
        (f64::from(bounds.height()) * scale).ceil() as i32,
    )
    .ok()?;
    image.set_device_scale(scale, scale);
    let cr = cairo::Context::new(&image).ok()?;
    node.draw(&cr);
    cr.status().ok()?;
    Some(image)
}

// Every frame redraws the frozen list under the tiles; one texture costs far less than its nodes.
fn flatten(
    widget: &gtk::Widget,
    node: gtk::gsk::RenderNode,
    bounds: &gtk::graphene::Rect,
) -> gtk::gsk::RenderNode {
    let Some((renderer, scale)) = widget
        .native()
        .and_then(|native| Some((native.renderer()?, native.surface()?.scale() as f32)))
    else {
        return node;
    };
    let scaled =
        gtk::gsk::TransformNode::new(&node, Some(&gtk::gsk::Transform::new().scale(scale, scale)));
    let viewport = gtk::graphene::Rect::new(
        bounds.x() * scale,
        bounds.y() * scale,
        bounds.width() * scale,
        bounds.height() * scale,
    );
    let texture = renderer.render_texture(&scaled, Some(&viewport));
    gtk::gsk::TextureNode::new(&texture, bounds).upcast()
}

impl FragmentMotion {
    fn paint(
        &self,
        cr: &cairo::Context,
        row: &DissolveRow,
        progress: f64,
    ) -> Result<(), cairo::Error> {
        let local = ((progress - self.delay) / (1.0 - self.delay)).clamp(0.0, 1.0);
        if local >= 1.0 {
            return Ok(());
        }
        let movement = ease_out_cubic(local);
        let x = f64::from(row.origin.x()) + self.offset.0 * movement;
        let y =
            f64::from(row.origin.y()) + self.offset.1 * movement + FALL_DISTANCE * local * local;
        cr.save()?;
        cr.rectangle(
            x + f64::from(self.source.x()),
            y + f64::from(self.source.y()),
            self.source.width().into(),
            self.source.height().into(),
        );
        cr.clip();
        cr.set_source_surface(&row.image, x, y)?;
        cr.paint_with_alpha(1.0 - ease_in_cubic(local))?;
        cr.restore()
    }
}

fn bounds_intersect_viewport(bounds: gtk::graphene::Rect, width: i32, height: i32) -> bool {
    bounds.width() > 0.0
        && bounds.height() > 0.0
        && bounds.x() < width as f32
        && bounds.y() < height as f32
        && bounds.x() + bounds.width() > 0.0
        && bounds.y() + bounds.height() > 0.0
}

fn fragment_budget(row_count: usize) -> usize {
    (row_count * FRAGMENTS_PER_ROW).clamp(MIN_FRAGMENT_BUDGET, MAX_FRAGMENT_BUDGET)
}

fn tile_size_for_budget(area: f64, budget: usize) -> f32 {
    (area / budget.max(1) as f64).sqrt().max(4.0) as f32
}

fn fragments_for_size(
    width: f32,
    height: f32,
    tile_size: f32,
    row_index: usize,
    random: &mut Random,
) -> Vec<FragmentMotion> {
    let columns = (width / tile_size).ceil().max(1.0) as usize;
    let rows = (height / tile_size).ceil().max(1.0) as usize;
    let row_delay = (row_index as f64 * 0.018).min(0.06);
    let mut fragments = Vec::with_capacity(rows * columns);
    for row in 0..rows {
        for column in 0..columns {
            let x = column as f32 * tile_size;
            let y = row as f32 * tile_size;
            let fragment_width = tile_size.min(width - x);
            let fragment_height = tile_size.min(height - y);
            let horizontal = (f64::from(x) + f64::from(fragment_width) / 2.0) / f64::from(width);
            let outward = (horizontal - 0.5) * 32.0;
            let offset_x = outward + random.centered(34.0);
            let offset_y = if random.next() < 0.18 {
                3.0 + random.next() * 13.0
            } else {
                -10.0 - random.next() * 38.0
            };
            fragments.push(FragmentMotion {
                source: gtk::graphene::Rect::new(x, y, fragment_width, fragment_height),
                offset: (offset_x, offset_y),
                delay: (row_delay + horizontal * 0.36 + random.next() * 0.13).min(0.55),
            });
        }
    }
    fragments
}

fn ease_in_cubic(progress: f64) -> f64 {
    progress * progress * progress
}

fn ease_out_cubic(progress: f64) -> f64 {
    1.0 - (1.0 - progress).powi(3)
}

struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 32) as f64 / u32::MAX as f64
    }

    fn centered(&mut self, spread: f64) -> f64 {
        (self.next() - 0.5) * spread
    }
}
