// SPDX-License-Identifier: MIT

use std::{fs, os::unix::fs::symlink, path::Path};

use super::is_external;

fn disk(devices: &Path, path: &str, removable: &str) -> std::io::Result<()> {
    let disk = devices.join(path);
    fs::create_dir_all(disk.join("part1"))?;
    fs::create_dir_all(disk.join("slaves"))?;
    fs::write(disk.join("removable"), removable)
}

#[test]
fn usb_memory_cards_and_what_is_stacked_on_them_are_external()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let devices = root.path().canonicalize()?;
    disk(&devices, "pci/nvme0n1", "0\n")?;
    disk(&devices, "pci/usb2/2-1/sda", "0\n")?;
    disk(&devices, "pci/ata3/sdb", "1\n")?;
    for (card, kind) in [("mmc0/mmcblk0", "SD\n"), ("mmc1/mmcblk1", "MMC\n")] {
        disk(&devices, card, "0\n")?;
        fs::create_dir(devices.join(card).join("device"))?;
        fs::write(devices.join(card).join("device/type"), kind)?;
    }
    for (mapped, below) in [
        ("dm-0", "pci/nvme0n1/part1"),
        ("dm-1", "pci/usb2/2-1/sda/part1"),
        ("dm-2", "dm-1"),
    ] {
        fs::create_dir_all(devices.join(mapped).join("slaves"))?;
        symlink(
            devices.join(below),
            devices.join(mapped).join("slaves/below"),
        )?;
    }

    for (node, external) in [
        ("pci/nvme0n1", false),
        ("pci/nvme0n1/part1", false),
        ("pci/usb2/2-1/sda/part1", true),
        ("pci/ata3/sdb/part1", true),
        ("mmc0/mmcblk0/part1", true),
        ("mmc1/mmcblk1/part1", false),
        ("dm-0", false),
        ("dm-1", true),
        ("dm-2", true),
    ] {
        assert_eq!(is_external(&devices.join(node)), external, "{node}");
    }
    Ok(())
}
