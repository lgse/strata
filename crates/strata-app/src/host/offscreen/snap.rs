// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::{
    Runtime,
    compose::{Compositor as _, Frame},
    render::{
        Gpu, Instance, KIND_EFFECT, OFFSCREEN_FORMAT, OFFSCREEN_FORMAT_LINEAR,
        Offscreen as RenderTarget, Renderer,
    },
};

use crate::{App, fx::FxCompositor};

/// Metadata returned when a snapshot PNG is captured.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SnapMeta {
    pub(crate) path: PathBuf,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) scale: f32,
}

/// Lazily-initialized offscreen GPU resources held by [`super::Offscreen`].
pub(super) struct OffscreenGpu {
    gpu: Gpu,
    renderer: Renderer,
    target: RenderTarget,
    format: rune::gpu::TextureFormat,
    compositor: FxCompositor<App>,
}

#[derive(Clone, Copy)]
struct TargetSpec {
    size: (u32, u32),
    format: rune::gpu::TextureFormat,
    srgb_blend: bool,
}

struct SnapRequest<'a> {
    path: &'a Path,
    size: (u32, u32),
    scale: f32,
}

impl OffscreenGpu {
    fn ensure<'a>(
        slot: &'a mut Option<Self>,
        rt: &mut Runtime<App>,
        spec: TargetSpec,
    ) -> Result<&'a mut Self, String> {
        if slot.is_none() {
            let gpu = Gpu::try_new(Gpu::instance(), None)
                .map_err(|error| format!("cannot initialize offscreen GPU: {error}"))?;
            let mut renderer = Renderer::try_new(&gpu.device, spec.format)
                .map_err(|error| format!("cannot initialize offscreen renderer: {error}"))?;
            renderer.set_srgb_blend(spec.srgb_blend);
            renderer.attach_text(rt.paint_buffers_mut().atlas);
            let target =
                RenderTarget::with_format(&gpu.device, spec.size.0, spec.size.1, spec.format);
            *slot = Some(Self {
                gpu,
                renderer,
                target,
                format: spec.format,
                compositor: FxCompositor::with_look(|app: &App| &app.look),
            });
        }
        let state = slot.as_mut().expect("OffscreenGpu just initialized");
        state.reconfigure(rt, spec)?;
        Ok(state)
    }

    fn reconfigure(&mut self, rt: &mut Runtime<App>, spec: TargetSpec) -> Result<(), String> {
        if self.format != spec.format {
            self.renderer = Renderer::try_new(&self.gpu.device, spec.format)
                .map_err(|error| format!("cannot rebuild offscreen renderer: {error}"))?;
            self.target =
                RenderTarget::with_format(&self.gpu.device, spec.size.0, spec.size.1, spec.format);
            self.format = spec.format;
        } else if (self.target.width, self.target.height) != spec.size {
            self.target =
                RenderTarget::with_format(&self.gpu.device, spec.size.0, spec.size.1, spec.format);
        }
        self.renderer.set_srgb_blend(spec.srgb_blend);
        self.renderer.attach_text(rt.paint_buffers_mut().atlas);
        Ok(())
    }

    fn render_composited(&mut self, rt: &mut Runtime<App>) {
        let size = (self.target.width, self.target.height);
        self.renderer.upload_images(
            &self.gpu.device,
            &self.gpu.queue,
            rt.paint_buffers_mut().images,
        );
        #[cfg(feature = "previews")]
        self.renderer
            .prepare_surfaces(&self.gpu.device, &self.gpu.queue, rt.surfaces(), size);
        self.renderer.set_fade_stops(rt.fade_stops());
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let mut frame = Frame {
            device: &self.gpu.device,
            queue: &self.gpu.queue,
            encoder: &mut encoder,
            target: &self.target.view,
            format: self.format,
            size,
            dt: 0.0,
            update_ms: 0.0,
            rt,
            ui: &mut self.renderer,
        };
        self.compositor.render(&mut frame);
        self.target.copy(&mut encoder);
        self.renderer.submit(&self.gpu.queue, encoder);
    }

    fn capture_rgba(&mut self, rt: &mut Runtime<App>, srgb_blend: bool) -> Vec<u8> {
        if has_effect_instances(rt.instances()) {
            self.render_composited(rt);
        } else {
            self.renderer.render_runtime_to_offscreen(
                &self.gpu.device,
                &self.gpu.queue,
                &self.target,
                rt,
            );
        }
        let mut rgba = self.target.read(&self.gpu.device);
        if rt.transparent() {
            unpremultiply_rgba(&mut rgba, srgb_blend);
        }
        rgba
    }
}

pub(super) fn capture(
    slot: &mut Option<OffscreenGpu>,
    rt: &mut Runtime<App>,
    path: &Path,
    scale_override: Option<f32>,
) -> Result<SnapMeta, String> {
    let orig_viewport = rt.window_viewport();
    let orig_scale = rt.window_scale();
    let scale = scale_override.unwrap_or(orig_scale);
    let overridden = (scale - orig_scale).abs() > f32::EPSILON;
    if overridden {
        rt.set_viewport(orig_viewport, scale);
    }
    rt.track_marks = true;
    rt.frame(0.0);
    let size = pixel_size(rt.window_viewport(), scale);
    let result = render_and_write(slot, rt, SnapRequest { path, size, scale });
    if overridden {
        rt.set_viewport(orig_viewport, orig_scale);
        rt.frame(0.0);
    }
    result
}

fn render_and_write(
    slot: &mut Option<OffscreenGpu>,
    rt: &mut Runtime<App>,
    request: SnapRequest<'_>,
) -> Result<SnapMeta, String> {
    let srgb_blend = rt.srgb_blend();
    let format = if srgb_blend {
        OFFSCREEN_FORMAT
    } else {
        OFFSCREEN_FORMAT_LINEAR
    };
    let spec = TargetSpec {
        size: request.size,
        format,
        srgb_blend,
    };
    let gpu = OffscreenGpu::ensure(slot, rt, spec)?;
    let rgba = gpu.capture_rgba(rt, srgb_blend);
    write_png(request.path, request.size.0, request.size.1, &rgba)?;
    Ok(SnapMeta {
        path: request.path.to_path_buf(),
        width: request.size.0,
        height: request.size.1,
        scale: request.scale,
    })
}

/// Writes tightly-packed straight-alpha RGBA8 pixels to `path`, creating parent directories.
pub(crate) fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
    let target = match path.parent() {
        Some(parent) if parent.as_os_str().is_empty() => Path::new(".").join(path),
        _ => path.to_path_buf(),
    };
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    rune::render::write_png(&target, width, height, rgba)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

fn has_effect_instances(instances: &[Instance]) -> bool {
    instances
        .iter()
        .any(|instance| instance.params[1] == KIND_EFFECT)
}

fn pixel_size(viewport: (f32, f32), scale: f32) -> (u32, u32) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped positive pixel dimension fits u32"
    )]
    let dim = |pts: f32| (pts * scale).round().max(1.0) as u32;
    (dim(viewport.0), dim(viewport.1))
}

fn unpremultiply_rgba(pixels: &mut [u8], srgb_blend: bool) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let a = pixel[3];
        if a == 0 {
            pixel[..3].fill(0);
        } else if a < 255 {
            let alpha = f32::from(a) / 255.0;
            for channel in &mut pixel[..3] {
                *channel = unpremultiply_channel(*channel, alpha, srgb_blend);
            }
        }
    }
}

fn unpremultiply_channel(byte: u8, alpha: f32, srgb_blend: bool) -> u8 {
    let encoded = f32::from(byte) / 255.0;
    let straight = if srgb_blend {
        (encoded / alpha).clamp(0.0, 1.0)
    } else {
        srgb_encode((srgb_decode(encoded) / alpha).clamp(0.0, 1.0))
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped [0, 1] channel scaled by 255 fits u8"
    )]
    let out = (straight * 255.0).round() as u8;
    out
}

fn srgb_decode(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_encode(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}
