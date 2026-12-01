// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn validated_children_and_parent_resolution_confinement() -> Result<(), Box<dyn Error>> {
    use std::os::fd::AsRawFd;

    let native = gio::File::for_path("/fixture/parent");
    let remote = gio::File::for_uri("sftp://host.example/home/user/");
    assert!(
        validated_child(&native, "folder")
            .is_ok_and(|c| c.equal(&gio::File::for_path("/fixture/parent/folder")))
    );
    assert!(
        validated_child(&remote, "folder")
            .is_ok_and(|c| c.equal(&gio::File::for_uri("sftp://host.example/home/user/folder")))
    );
    for bad in ["../escaped", "nested/child", "/tmp/absolute", ".", ".."] {
        assert!(validated_child(&native, bad).is_err() && validated_child(&remote, bad).is_err());
    }

    let root = tempfile::tempdir()?;
    let actual = root.path().join("actual");
    fs::create_dir_all(actual.join("nested"))?;
    std::os::unix::fs::symlink(&actual, root.path().join("absolute"))?;
    std::os::unix::fs::symlink("actual", root.path().join("relative"))?;
    std::os::unix::fs::symlink("relative", root.path().join("chain"))?;
    std::os::unix::fs::symlink("../relative", actual.join("up"))?;
    let expected = LocalFileIdentity::from_stat(&rustix::fs::stat(&actual)?);
    for name in [
        "actual",
        "absolute",
        "relative",
        "chain",
        "actual/up",
        "chain/nested/..",
    ] {
        let p = open_local_parent_directory(&root.path().join(name))?;
        assert_eq!(
            LocalFileIdentity::from_stat(&rustix::fs::fstat(&p)?),
            expected,
            "{name}"
        );
    }
    assert_eq!(
        LocalFileIdentity::from_stat(&rustix::fs::fstat(open_local_parent_directory(
            Path::new("/")
        )?)?),
        LocalFileIdentity::from_stat(&rustix::fs::stat(c"/")?)
    );

    // Rejects procfs magic links, symlink loops, dangling aliases, and relative paths.
    let handle = fs::File::open(root.path())?;
    let magic = PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()));
    assert!(magic.is_dir());
    std::os::unix::fs::symlink(&magic, root.path().join("magic"))?;
    std::os::unix::fs::symlink("loop", root.path().join("loop"))?;
    std::os::unix::fs::symlink("missing", root.path().join("dangling"))?;
    for bad in [
        magic,
        root.path().join("magic"),
        root.path().join("loop"),
        root.path().join("dangling"),
        PathBuf::from("relative"),
    ] {
        assert!(
            open_local_parent_directory(&bad).is_err(),
            "{}",
            bad.display()
        );
    }
    Ok(())
}
