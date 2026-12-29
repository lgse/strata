// SPDX-License-Identifier: MIT

use rune::wgpu::{AdapterInfo, Backend, DeviceType};

use super::only_software_presents;

/// An adapter as Rune reports it: its `driver` is "Vulkan" whichever driver it is.
fn adapter(device_type: DeviceType, vendor: u32, name: &str) -> AdapterInfo {
    AdapterInfo {
        name: name.to_owned(),
        vendor,
        driver: "Vulkan".to_owned(),
        ..AdapterInfo::new(device_type, Backend::Vulkan)
    }
}

#[test]
fn only_the_proprietary_nvidia_driver_presents_without_dri3() {
    let llvmpipe = || adapter(DeviceType::Cpu, 0x10005, "llvmpipe (LLVM 15.0.6, 256 bits)");
    let v3d = || adapter(DeviceType::IntegratedGpu, 0x14e4, "V3D 7.1.7");
    let radv = || {
        adapter(
            DeviceType::IntegratedGpu,
            0x1002,
            "AMD Radeon Graphics (RADV GFX1036)",
        )
    };
    let nvk = || {
        adapter(
            DeviceType::DiscreteGpu,
            0x10de,
            "NVIDIA GeForce RTX 3060 (NVK GA106)",
        )
    };
    let nvidia = || adapter(DeviceType::DiscreteGpu, 0x10de, "NVIDIA GeForce RTX 5080");
    for (adapters, expected) in [
        (vec![llvmpipe()], true),
        (vec![v3d(), llvmpipe()], true),
        (vec![nvk(), llvmpipe()], true),
        (vec![nvidia()], false),
        (vec![radv(), nvidia(), llvmpipe()], false),
        // GPU startup fails, and Rune's own fallback keeps the window transparent.
        (vec![], false),
    ] {
        assert_eq!(only_software_presents(&adapters), expected, "{adapters:?}");
    }
}
