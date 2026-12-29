// SPDX-License-Identifier: MIT

//! Whether an X11 display can show frames a GPU drew.
//!
//! Mesa's hardware Vulkan drivers present on X11 through DRI3. On a display without it, such as
//! an xrdp session, Rune moves on to Mesa's software Vulkan driver, which reports success but
//! shows a black window with Mesa 22.3 (Debian 12). Rune opens a transparent X11 window on its
//! CPU renderer only when GPU startup fails, so it keeps the black window
//! ([lgse/strata#3709](https://github.com/lgse/strata/issues/3709)). An app that asks
//! [`needs_cpu_renderer`] first can open an opaque window with `CpuFirst::Only` instead.

use rune::wgpu::AdapterInfo;
use x11rb::connection::RequestConnection as _;

const NVIDIA_VENDOR_ID: u32 = 0x10de;

/// Whether this process's windows open on an X11 display that only a software Vulkan driver can
/// present to. Always `false` on Wayland, or when the user picked an adapter with
/// `WGPU_ADAPTER_NAME`.
///
/// Asks the display server, and lists the GPUs when it has no DRI3: call it once and keep the
/// answer.
pub fn needs_cpu_renderer() -> bool {
    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") || set("WGPU_ADAPTER_NAME") {
        return false;
    }
    lacks_dri3() && only_software_presents(&rune::gpu_adapters())
}

/// `false` too when the display can't be asked: Rune then reports why it can't open a window.
fn lacks_dri3() -> bool {
    let Ok((conn, _)) = x11rb::connect(None) else {
        return false;
    };
    matches!(conn.extension_information("DRI3"), Ok(None))
}

/// Whether, without DRI3, none of `adapters` but a software one can present. With no adapter at
/// all GPU startup fails, and Rune falls back to its CPU renderer by itself.
fn only_software_presents(adapters: &[AdapterInfo]) -> bool {
    !adapters.is_empty() && !adapters.iter().any(is_nvidia_proprietary)
}

/// NVIDIA's own driver presents without DRI3; NVK, Mesa's driver for the same GPUs, does not.
/// Rune reports every Vulkan driver as "Vulkan", so only the adapter's name tells them apart.
fn is_nvidia_proprietary(adapter: &AdapterInfo) -> bool {
    adapter.vendor == NVIDIA_VENDOR_ID && !adapter.name.contains("NVK")
}

#[cfg(test)]
mod tests;
