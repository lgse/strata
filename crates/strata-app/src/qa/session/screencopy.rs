// SPDX-License-Identifier: MIT

use std::{
    fs::File,
    io::{Read as _, Seek as _, SeekFrom},
    path::Path,
};

use rustix::fd::AsFd as _;
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_output::{self, WlOutput},
        wl_registry,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
    },
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, Flags, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

use crate::host::offscreen::snap::{SnapMeta, write_png};

#[cfg(test)]
mod tests;

/// Pixel layout advertised by a `zwlr_screencopy_frame_v1` `Buffer` event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BufferSpec {
    pub(super) format: wl_shm::Format,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) stride: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CopyStatus {
    #[default]
    Pending,
    Ready,
    Failed,
}

#[derive(Default)]
struct CaptureState {
    output_scale: Option<i32>,
    buffer: Option<BufferSpec>,
    buffer_received: bool,
    offered_formats: Vec<String>,
    buffer_done: bool,
    y_invert: bool,
    status: CopyStatus,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for CaptureState {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlOutput, ()> for CaptureState {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Scale { factor } = event {
            state.output_scale = Some(factor.max(1));
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for CaptureState {
    fn event(
        state: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                state.buffer_received = true;
                state.offered_formats.push(format!("{format:?}"));
                if let WEnum::Value(fmt) = format
                    && is_supported_format(fmt)
                {
                    state.buffer.get_or_insert(BufferSpec {
                        format: fmt,
                        width,
                        height,
                        stride,
                    });
                }
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => {
                state.buffer_done = true;
            }
            zwlr_screencopy_frame_v1::Event::Flags {
                flags: WEnum::Value(flags),
            } => {
                state.y_invert = flags.contains(Flags::YInvert);
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                state.status = CopyStatus::Ready;
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                state.status = CopyStatus::Failed;
            }
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(CaptureState: ignore WlShm);
wayland_client::delegate_noop!(CaptureState: ignore WlShmPool);
wayland_client::delegate_noop!(CaptureState: ignore WlBuffer);
wayland_client::delegate_noop!(CaptureState: ZwlrScreencopyManagerV1);

/// Captures the Wayland session's headless output via `wlr-screencopy-unstable-v1`
/// and writes a straight-alpha PNG to `path`.
pub(super) fn capture(path: &Path, scale_override: Option<f32>) -> Result<SnapMeta, String> {
    let connection = Connection::connect_to_env()
        .map_err(|error| format!("screencopy cannot connect to Wayland: {error}"))?;
    let (globals, mut queue) = registry_queue_init::<CaptureState>(&connection)
        .map_err(|error| format!("screencopy cannot list Wayland globals: {error}"))?;
    let qh = queue.handle();
    let shm: WlShm = globals
        .bind(&qh, 1..=1, ())
        .map_err(|error| format!("screencopy needs wl_shm: {error}"))?;
    let output: WlOutput = globals
        .bind(&qh, 1..=4, ())
        .map_err(|error| format!("screencopy needs wl_output: {error}"))?;
    let manager: ZwlrScreencopyManagerV1 = globals
        .bind(&qh, 1..=3, ())
        .map_err(|error| format!("screencopy needs zwlr_screencopy_manager_v1: {error}"))?;

    let mut state = CaptureState::default();
    queue
        .roundtrip(&mut state)
        .map_err(|error| format!("screencopy roundtrip failed: {error}"))?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "Wayland output scale factors are small positive integers"
    )]
    let output_scale = state.output_scale.unwrap_or(1) as f32;
    validate_session_scale(scale_override, output_scale)?;

    let frame = manager.capture_output(0, &output, &qh, ());
    let wait_done = wayland_client::Proxy::version(&manager) >= 3;
    let spec = negotiate_buffer(&mut queue, &mut state, &frame, wait_done)?;
    let raw = copy_pixels(
        &mut queue,
        &mut state,
        CopyTarget {
            shm: &shm,
            frame: &frame,
            spec,
        },
    )?;
    let rgba = convert_to_rgba(&raw, spec, state.y_invert)?;
    write_png(path, spec.width, spec.height, &rgba)?;
    Ok(SnapMeta {
        path: path.to_path_buf(),
        width: spec.width,
        height: spec.height,
        scale: output_scale,
    })
}

struct CopyTarget<'a> {
    shm: &'a WlShm,
    frame: &'a ZwlrScreencopyFrameV1,
    spec: BufferSpec,
}

fn negotiate_buffer(
    queue: &mut wayland_client::EventQueue<CaptureState>,
    state: &mut CaptureState,
    frame: &ZwlrScreencopyFrameV1,
    wait_done: bool,
) -> Result<BufferSpec, String> {
    while state.status == CopyStatus::Pending
        && ((wait_done && !state.buffer_done) || (!wait_done && !state.buffer_received))
    {
        queue
            .blocking_dispatch(state)
            .map_err(|error| format!("screencopy buffer negotiation failed: {error}"))?;
    }
    if state.status == CopyStatus::Failed {
        frame.destroy();
        return Err("compositor reported screencopy failure".to_owned());
    }
    state.buffer.ok_or_else(|| {
        frame.destroy();
        format!(
            "compositor offered no supported SHM screencopy format (offered: {:?})",
            state.offered_formats
        )
    })
}

fn copy_pixels(
    queue: &mut wayland_client::EventQueue<CaptureState>,
    state: &mut CaptureState,
    target: CopyTarget<'_>,
) -> Result<Vec<u8>, String> {
    let spec = target.spec;
    let byte_len = shm_byte_len(spec)?;
    let mut file = create_shm_file(byte_len)?;
    let pool_len = i32::try_from(byte_len).map_err(|_| "screencopy buffer exceeds i32")?;
    let width_i32 = i32::try_from(spec.width).map_err(|_| "screencopy width exceeds i32")?;
    let height_i32 = i32::try_from(spec.height).map_err(|_| "screencopy height exceeds i32")?;
    let stride_i32 = i32::try_from(spec.stride).map_err(|_| "screencopy stride exceeds i32")?;
    let qh = queue.handle();
    let pool = target.shm.create_pool(file.as_fd(), pool_len, &qh, ());
    let buffer = pool.create_buffer(0, width_i32, height_i32, stride_i32, spec.format, &qh, ());
    target.frame.copy(&buffer);

    while state.status == CopyStatus::Pending {
        queue
            .blocking_dispatch(state)
            .map_err(|error| format!("screencopy transfer failed: {error}"))?;
    }
    target.frame.destroy();
    buffer.destroy();
    pool.destroy();
    let _ = queue.flush();
    if state.status != CopyStatus::Ready {
        return Err("compositor failed to copy the output frame".to_owned());
    }
    read_shm_bytes(&mut file, byte_len)
}

fn validate_session_scale(scale_override: Option<f32>, output_scale: f32) -> Result<(), String> {
    if let Some(requested) = scale_override
        && (requested - output_scale).abs() > 0.01
    {
        return Err(format!(
            "snap scale override {requested} is not supported on the session host \
             (compositor output scale is {output_scale})"
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum PixelLayout {
    Rgba4 { order: [usize; 4], opaque: bool },
    Rgb3 { order: [usize; 3] },
}

impl PixelLayout {
    const fn bpp(self) -> usize {
        match self {
            Self::Rgba4 { .. } => 4,
            Self::Rgb3 { .. } => 3,
        }
    }
}

const FORMAT_LAYOUTS: &[(wl_shm::Format, PixelLayout)] = &[
    (
        wl_shm::Format::Xrgb8888,
        PixelLayout::Rgba4 {
            order: [2, 1, 0, 3],
            opaque: true,
        },
    ),
    (
        wl_shm::Format::Argb8888,
        PixelLayout::Rgba4 {
            order: [2, 1, 0, 3],
            opaque: false,
        },
    ),
    (
        wl_shm::Format::Xbgr8888,
        PixelLayout::Rgba4 {
            order: [0, 1, 2, 3],
            opaque: true,
        },
    ),
    (
        wl_shm::Format::Abgr8888,
        PixelLayout::Rgba4 {
            order: [0, 1, 2, 3],
            opaque: false,
        },
    ),
    (
        wl_shm::Format::Bgr888,
        PixelLayout::Rgb3 { order: [0, 1, 2] },
    ),
    (
        wl_shm::Format::Rgb888,
        PixelLayout::Rgb3 { order: [2, 1, 0] },
    ),
];

fn pixel_layout(format: wl_shm::Format) -> Option<PixelLayout> {
    FORMAT_LAYOUTS
        .iter()
        .find(|(candidate, _)| *candidate == format)
        .map(|(_, layout)| *layout)
}

fn is_supported_format(format: wl_shm::Format) -> bool {
    pixel_layout(format).is_some()
}

fn shm_byte_len(spec: BufferSpec) -> Result<usize, String> {
    if spec.width == 0 || spec.height == 0 {
        return Err("screencopy reported an empty frame".to_owned());
    }
    let bpp = pixel_layout(spec.format)
        .ok_or_else(|| format!("unsupported screencopy SHM format: {:?}", spec.format))?
        .bpp();
    let row_bytes = usize::try_from(spec.width)
        .ok()
        .and_then(|w| w.checked_mul(bpp))
        .ok_or("screencopy row size overflow")?;
    let stride = usize::try_from(spec.stride).map_err(|_| "screencopy stride overflow")?;
    if stride < row_bytes {
        return Err(format!(
            "screencopy stride {stride} is smaller than row width {row_bytes}"
        ));
    }
    let height = usize::try_from(spec.height).map_err(|_| "screencopy height overflow")?;
    stride
        .checked_mul(height)
        .ok_or_else(|| "screencopy buffer size overflow".to_owned())
}

fn create_shm_file(byte_len: usize) -> Result<File, String> {
    let fd = rustix::fs::memfd_create("strata-qa-screencopy", rustix::fs::MemfdFlags::CLOEXEC)
        .map_err(|error| format!("cannot create screencopy memfd: {error}"))?;
    let file = File::from(fd);
    let len = u64::try_from(byte_len).map_err(|_| "screencopy buffer exceeds u64")?;
    file.set_len(len)
        .map_err(|error| format!("cannot size screencopy memfd: {error}"))?;
    Ok(file)
}

fn read_shm_bytes(file: &mut File, byte_len: usize) -> Result<Vec<u8>, String> {
    file.seek(SeekFrom::Start(0))
        .map_err(|error| format!("cannot rewind screencopy memfd: {error}"))?;
    let mut raw = vec![0_u8; byte_len];
    file.read_exact(&mut raw)
        .map_err(|error| format!("cannot read screencopy pixels: {error}"))?;
    Ok(raw)
}

/// Converts a Wayland SHM pixel buffer into tightly-packed RGBA8 bytes, handling
/// padded row strides and vertical inversion (`Flags::YInvert`).
pub(super) fn convert_to_rgba(
    raw: &[u8],
    spec: BufferSpec,
    y_invert: bool,
) -> Result<Vec<u8>, String> {
    let required = shm_byte_len(spec)?;
    if raw.len() < required {
        return Err(format!(
            "screencopy buffer truncated: got {} bytes, expected at least {required}",
            raw.len()
        ));
    }
    let layout = pixel_layout(spec.format)
        .ok_or_else(|| format!("unsupported screencopy SHM format: {:?}", spec.format))?;
    let width = spec.width as usize;
    let height = spec.height as usize;
    let stride = spec.stride as usize;
    let src_row_bytes = width * layout.bpp();
    let out_len = width
        .checked_mul(4)
        .and_then(|row| row.checked_mul(height))
        .ok_or("screencopy RGBA buffer size overflow")?;
    let mut rgba = Vec::with_capacity(out_len);
    for y in 0..height {
        let src_y = if y_invert { height - 1 - y } else { y };
        let start = src_y * stride;
        convert_row(&raw[start..start + src_row_bytes], layout, &mut rgba);
    }
    Ok(rgba)
}

fn convert_row(row: &[u8], layout: PixelLayout, out: &mut Vec<u8>) {
    match layout {
        PixelLayout::Rgba4 { order, opaque } => {
            for px in row.as_chunks::<4>().0 {
                let alpha = if opaque { 255 } else { px[order[3]] };
                out.extend_from_slice(&[px[order[0]], px[order[1]], px[order[2]], alpha]);
            }
        }
        PixelLayout::Rgb3 { order } => {
            for px in row.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[order[0]], px[order[1]], px[order[2]], 255]);
            }
        }
    }
}
