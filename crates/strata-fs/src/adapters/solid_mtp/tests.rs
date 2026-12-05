// SPDX-License-Identifier: MIT

use std::{fs, os::unix::fs::symlink, path::Path};

use super::*;

fn write_usb_node(dir: &Path, bus: &str, dev: &str) {
    fs::create_dir_all(dir).expect("create mock sysfs dir");
    fs::write(dir.join("busnum"), bus).expect("write busnum");
    fs::write(dir.join("devnum"), dev).expect("write devnum");
}

#[test]
fn translates_direct_device_interface_walk_and_scheme_variants() {
    let sysfs = tempfile::tempdir().expect("tempdir");
    let root_hub = sysfs.path().join("devices/pci0000:00/0000:00:14.0/usb1");
    write_usb_node(&root_hub, "1\n", "1\n");

    let phone = root_hub.join("1-10/1-10.2");
    write_usb_node(&phone, "1\n", "2\n");

    let iface = phone.join("1-10.2:1.0");
    fs::create_dir_all(&iface).expect("create iface");

    let sub_iface = iface.join("ep_01");
    fs::create_dir_all(&sub_iface).expect("create sub_iface");

    let too_deep = sub_iface.join("too_deep");
    fs::create_dir_all(&too_deep).expect("create too_deep");

    for uri in [
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/1-10/1-10.2",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/1-10/1-10.2/",
        "mtp://udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/1-10/1-10.2",
        "mtp:///udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/1-10/1-10.2/",
        "MTP:udi=/org/kde/solid/udev/sys/devices/pci0000%3A00/0000%3A00%3A14.0/usb1/1-10/1-10.2/",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/1-10/1-10.2/1-10.2:1.0",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/1-10/1-10.2/1-10.2:1.0/ep_01",
    ] {
        assert!(is_solid_mtp_uri(uri), "{uri}");
        assert_eq!(
            translate_solid_mtp_uri_in(uri, sysfs.path()),
            Some("mtp://[usb:001,002]/".to_owned()),
            "{uri}"
        );
    }

    assert_eq!(
        translate_solid_mtp_uri_in(
            "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/1-10/1-10.2/1-10.2:1.0/ep_01/too_deep",
            sysfs.path(),
        ),
        None
    );
}

#[test]
fn rejects_traversal_symlinks_missing_nodes_and_invalid_usb_numbers() {
    let sysfs = tempfile::tempdir().expect("tempdir");
    let devices = sysfs.path().join("devices");
    let root_hub = devices.join("pci0000:00/0000:00:14.0/usb1");
    write_usb_node(&root_hub, "1\n", "1\n");

    let outside = sysfs.path().join("outside_usb");
    write_usb_node(&outside, "9\n", "9\n");
    symlink(&outside, devices.join("escape_link")).expect("create escape symlink");

    // Even if devices/ itself had busnum/devnum, parent walk must stop strictly inside devices/.
    fs::write(devices.join("busnum"), "7\n").expect("write devices busnum");
    fs::write(devices.join("devnum"), "7\n").expect("write devices devnum");
    fs::create_dir_all(devices.join("bare_child")).expect("create bare_child");

    write_usb_node(&root_hub.join("zero_bus"), "0\n", "2\n");
    write_usb_node(&root_hub.join("zero_dev"), "1\n", "0\n");
    write_usb_node(&root_hub.join("bad_num"), "abc\n", "2\n");
    write_usb_node(&root_hub.join("plus_bus"), "+1\n", "2\n");
    write_usb_node(&root_hub.join("plus_dev"), "1\n", "+2\n");
    let partial = root_hub.join("partial_bus_only");
    fs::create_dir_all(&partial).expect("create partial_bus_only");
    fs::write(partial.join("busnum"), "2\n").expect("write partial busnum");

    for bad in [
        "mtp://[usb:001,002]/",
        "sftp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1",
        "mtp:udi=/org/kde/solid/udisks2/block_devices/sdb1",
        "mtp:udi=/org/kde/solid/udev/sys/devices/",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/../pci0000:00/0000:00:14.0/usb1",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/%2e%2e/outside_usb",
        "mtp:udi=/org/kde/solid/udev/sys/devices/./pci0000:00/0000:00:14.0/usb1",
        "mtp:udi=/org/kde/solid/udev/sys/devices/escape_link",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1?q=1",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1#frag",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1%00",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/missing_phone",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/zero_bus",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/zero_dev",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/bad_num",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/plus_bus",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/plus_dev",
        "mtp:udi=/org/kde/solid/udev/sys/devices/pci0000:00/0000:00:14.0/usb1/partial_bus_only",
        "mtp:udi=/org/kde/solid/udev/sys/devices/bare_child",
    ] {
        assert_eq!(translate_solid_mtp_uri_in(bad, sysfs.path()), None, "{bad}");
    }
}
