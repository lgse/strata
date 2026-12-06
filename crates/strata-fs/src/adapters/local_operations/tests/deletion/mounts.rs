// SPDX-License-Identifier: MIT

use super::*;

const MOUNT_BOUNDARY_CHILD: &str = "STRATA_TEST_DELETE_MOUNT_BOUNDARY";

struct MountGuard(PathBuf);

impl MountGuard {
    fn bind(source: &Path, target: &Path) -> io::Result<Self> {
        Self::run(&["--bind"], source, target)
    }

    fn tmpfs(target: &Path) -> io::Result<Self> {
        Self::run(&["-t", "tmpfs"], Path::new("tmpfs"), target)
    }

    fn run(args: &[&str], source: &Path, target: &Path) -> io::Result<Self> {
        let status = std::process::Command::new("mount")
            .args(args)
            .arg(source)
            .arg(target)
            .status()?;
        if !status.success() {
            return Err(io::Error::other(format!("mount {args:?} failed: {status}")));
        }
        Ok(Self(target.to_path_buf()))
    }
}

impl Drop for MountGuard {
    fn drop(&mut self) {
        let _ = std::process::Command::new("umount").arg(&self.0).status();
    }
}

fn unshare_available() -> bool {
    std::process::Command::new("unshare")
        .args(["-Ur", "-m", "true"])
        .status()
        .is_ok_and(|status| status.success())
}

fn assert_device_boundary_refusal() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let tree = root.path().join("tree");
    let subvol = tree.join("sub/subvol");
    fs::create_dir_all(&subvol)?;
    fs::write(subvol.join("sentinel"), b"keep")?;
    let scope = FsQuirks::install(
        &subvol,
        Quirks {
            own_device: true,
            ..Quirks::default()
        },
    );
    let events = delete_and_wait(vec![directory_entry(&tree)], true);
    let Some(OperationEvent::CompletedWithErrors {
        message,
        blocker,
        deleted_locations,
        ..
    }) = events.last()
    else {
        panic!("expected CompletedWithErrors, got {events:?}");
    };
    assert!(deleted_locations.is_empty());
    assert!(
        message.contains("tree/sub/subvol: The folder is a mount point or a separate volume"),
        "{message}"
    );
    assert!(!message.contains("changed"), "{message}");
    assert_eq!(
        *blocker,
        Some(crate::services::DeleteBlocker {
            root: tree,
            child: "sub/subvol".into(),
            one_of_several: false,
        })
    );
    assert_eq!(scope.count(Op::Names), 0);
    assert_eq!(fs::read(subvol.join("sentinel"))?, b"keep");

    perm_del(subvol.clone(), None)?;
    assert!(!subvol.exists());
    Ok(())
}

fn assert_xdev_open_refusal() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let tree = root.path().join("tree");
    let mnt = tree.join("mnt");
    fs::create_dir_all(&mnt)?;
    fs::write(mnt.join("sentinel"), b"keep")?;
    let _scope = FsQuirks::install(
        root.path(),
        Quirks {
            fail: vec![(Op::OpenAt, "mnt", 0, rustix::io::Errno::XDEV)],
            ..Quirks::ext4()
        },
    );
    let err = perm_del(tree, None).expect_err("must refuse EXDEV");
    let text = err.to_string();
    assert!(
        text.contains("mnt") && text.contains("mount point"),
        "{text}"
    );
    assert!(!text.contains("changed"), "{text}");
    assert_eq!(fs::read(mnt.join("sentinel"))?, b"keep");
    Ok(())
}

#[test]
fn permanent_delete_refuses_to_cross_mount_and_device_boundaries() -> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    assert_device_boundary_refusal()?;
    assert_xdev_open_refusal()?;
    if unshare_available() {
        let inner = "adapters::local_operations::tests::deletion::mounts::bind_mount_boundary_in_mount_namespace";
        let out = std::process::Command::new("unshare")
            .args(["-Ur", "-m", "--"])
            .arg(std::env::current_exe()?)
            .args([inner, "--exact", "--ignored", "--test-threads=1"])
            .env(MOUNT_BOUNDARY_CHILD, "1")
            .output()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(())
}

#[test]
#[ignore = "run by permanent_delete_refuses_to_cross_mount_and_device_boundaries"]
fn bind_mount_boundary_in_mount_namespace() -> Result<(), Box<dyn Error>> {
    if std::env::var_os(MOUNT_BOUNDARY_CHILD).is_none() {
        return Ok(());
    }
    let _serial = serial()?;
    let root = tempfile::tempdir()?;
    let outside = root.path().join("outside");
    let tree = root.path().join("tree");
    let nested_mnt = tree.join("mnt");
    let direct_mnt = root.path().join("direct_mnt");
    let tmpfs_tree = root.path().join("tmpfs_tree");
    let tmpfs_mnt = tmpfs_tree.join("mnt");
    for dir in [&outside, &nested_mnt, &direct_mnt, &tmpfs_mnt] {
        fs::create_dir_all(dir)?;
    }
    fs::write(outside.join("sentinel"), b"keep")?;

    let _nested = MountGuard::bind(&outside, &nested_mnt)?;
    let _direct = MountGuard::bind(&outside, &direct_mnt)?;
    let _tmpfs = MountGuard::tmpfs(&tmpfs_mnt)?;
    fs::write(tmpfs_mnt.join("sentinel"), b"tmpfs-keep")?;

    // Nested same-filesystem bind mount inside a deleted tree must not be descended into.
    let events = delete_and_wait(vec![directory_entry(&tree)], true);
    let Some(OperationEvent::CompletedWithErrors {
        message, blocker, ..
    }) = events.last()
    else {
        panic!("expected CompletedWithErrors, got {events:?}");
    };
    assert!(
        message.contains("tree/mnt: The folder is a mount point or a separate volume"),
        "{message}"
    );
    assert_eq!(
        *blocker,
        Some(crate::services::DeleteBlocker {
            root: tree.clone(),
            child: "mnt".into(),
            one_of_several: false,
        })
    );
    assert_eq!(fs::read(outside.join("sentinel"))?, b"keep");
    assert_eq!(fs::read(nested_mnt.join("sentinel"))?, b"keep");

    // Nested mount of a different filesystem must also not be descended into.
    let err = perm_del(tmpfs_tree, None).expect_err("must refuse nested tmpfs mount");
    assert!(err.to_string().contains("mount point"), "{err}");
    assert_eq!(fs::read(tmpfs_mnt.join("sentinel"))?, b"tmpfs-keep");

    // Deleting a mountpoint directly must fail before wiping its contents.
    let err = perm_del(direct_mnt.clone(), None).expect_err("must refuse mountpoint root");
    assert!(err.to_string().contains("mount point"), "{err}");
    assert_eq!(fs::read(outside.join("sentinel"))?, b"keep");

    // Deleting a normal directory *inside* a bind mount must still succeed.
    let inside_dir = direct_mnt.join("inner");
    fs::create_dir_all(inside_dir.join("sub"))?;
    fs::write(inside_dir.join("sub/file.txt"), b"remove")?;
    perm_del(inside_dir.clone(), None)?;
    assert!(!inside_dir.exists() && !outside.join("inner").exists());
    assert_eq!(fs::read(outside.join("sentinel"))?, b"keep");

    Ok(())
}
