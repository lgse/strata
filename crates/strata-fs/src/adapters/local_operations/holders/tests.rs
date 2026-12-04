// SPDX-License-Identifier: MIT

use std::{
    error::Error,
    fs::{self, File},
    os::{fd::OwnedFd, unix::fs::MetadataExt},
    process::{Child, Command, Stdio},
};

use rustix::fs::{Mode, OFlags};

use super::*;

const NFS: &str = ".nfs000000000000002a00000001";
const FUSE: &str = ".fuse_hidden0000002a00000001";

fn open_folder(path: &Path) -> Result<OwnedFd, Box<dyn Error>> {
    Ok(rustix::fs::open(
        path,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}

struct Killed(Child);
impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Orphan(u32);
impl Drop for Orphan {
    fn drop(&mut self) {
        let _ = Command::new("kill").arg(self.0.to_string()).status();
    }
}

fn holding_sleep(
    through_sh: bool,
    own_pgrp: bool,
    file: &Path,
) -> Result<(Killed, Option<Orphan>, u32), Box<dyn Error>> {
    use std::{io::BufRead, os::unix::process::CommandExt};
    let mut cmd = if through_sh {
        let mut sh = Command::new("sh");
        sh.args(["-c", "sleep 30 <\"$1\" & echo $!; wait", "sh"])
            .arg(file)
            .stdout(Stdio::piped());
        sh
    } else {
        let mut s = Command::new("sleep");
        s.arg("30").stdin(File::open(file)?);
        s
    };
    if own_pgrp {
        cmd.process_group(0);
    }
    let mut child = cmd.spawn()?;
    let printed = child
        .stdout
        .take()
        .map(|out| -> Result<u32, Box<dyn Error>> {
            let mut line = String::new();
            std::io::BufReader::new(out).read_line(&mut line)?;
            Ok(line.trim().parse()?)
        })
        .transpose()?;
    let holder = printed.unwrap_or(child.id());
    let deadline = Instant::now() + Duration::from_secs(5);
    while fs::read_to_string(format!("/proc/{holder}/comm"))?.trim_end() != "sleep" {
        if Instant::now() > deadline {
            return Err("timeout".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok((Killed(child), printed.map(Orphan), holder))
}

#[test]
fn open_file_process_maps_cgroup_and_desktop_env_holder_detection() -> Result<(), Box<dyn Error>> {
    let left = |names: &[&str]| names.iter().map(OsString::from).collect::<Vec<_>>();

    // Self-held files below folder vs sibling/other file.
    for case in [
        "renamed",
        "unlinked_beside",
        "unlinked_unlisted",
        "sibling",
        "other",
    ] {
        let root = tempfile::tempdir()?;
        let (folder, sibling) = (root.path().join("folder"), root.path().join("sibling"));
        fs::create_dir(&folder)?;
        fs::create_dir(&sibling)?;
        let file = folder.join("open.txt");
        fs::write(&file, b"open")?;
        let (held, listed, exp) = match case {
            "renamed" => {
                let h = File::open(&file)?;
                fs::rename(&file, folder.join(NFS))?;
                (h, left(&[NFS]), Some(Holder::Strata))
            }
            "unlinked_beside" => {
                let h = File::open(&file)?;
                fs::hard_link(&file, folder.join(FUSE))?;
                fs::remove_file(&file)?;
                (h, left(&[FUSE]), Some(Holder::Strata))
            }
            "unlinked_unlisted" => {
                let h = File::open(&file)?;
                fs::remove_file(&file)?;
                (h, vec![], Some(Holder::Strata))
            }
            "sibling" => {
                fs::rename(&file, folder.join(NFS))?;
                fs::hard_link(folder.join(NFS), sibling.join("o"))?;
                (File::open(sibling.join("o"))?, left(&[NFS]), None)
            }
            _ => {
                fs::write(folder.join(NFS), b"h")?;
                (File::open(&file)?, left(&[NFS]), None)
            }
        };
        assert_eq!(
            scan(
                open_folder(&folder)?.as_fd(),
                &listed,
                &[std::process::id()]
            ),
            exp,
            "{case}"
        );
        drop(held);
    }

    // External helper vs user-launched processes.
    for (through_sh, own_pgrp) in [(false, true), (true, false)] {
        let root = tempfile::tempdir()?;
        let folder = root.path().join("folder");
        fs::create_dir(&folder)?;
        let file = folder.join("open.txt");
        fs::write(&file, b"open")?;
        let (_c, _o, holder) = holding_sleep(through_sh, own_pgrp, &file)?;
        fs::rename(&file, folder.join(NFS))?;
        let exp = if own_pgrp {
            Holder::Strata
        } else {
            Holder::Program("sleep".into())
        };
        assert_eq!(
            scan(open_folder(&folder)?.as_fd(), &left(&[NFS]), &[holder]),
            Some(exp)
        );
    }

    // /proc/pid/maps matching, systemd cgroup app_ids, & GIO desktop env matching.
    let root = tempfile::tempdir()?;
    let folder = root.path().join("folder");
    fs::create_dir(&folder)?;
    fs::write(folder.join(NFS), b"mapped")?;
    let target = Target::read(open_folder(&folder)?.as_fd(), &left(&[NFS])).ok_or("target")?;
    let ino = fs::metadata(folder.join(NFS))?.ino();
    let dev = format!("{:02x}:{:02x}", target.device.0, target.device.1);
    let line = |d: &str, i: u64, p: &Path| format!("7f00-7f10 r--s 0 {d} {i}  {}", p.display());
    let deleted = PathBuf::from(format!("{}/open.txt (deleted)", folder.display()));
    assert!(
        target.maps(&line(&dev, ino, &folder.join(NFS))) && target.maps(&line(&dev, ino, &deleted))
    );
    assert!(
        !target.maps(&line(&dev, ino + 1, &deleted))
            && !target.maps(&line("fff:ff", ino, &deleted))
            && !target.maps(&line(&dev, ino, &folder))
    );

    let user = "0::/user.slice/user-1000.slice/user@1000.service/app.slice";
    let session = "0::/user.slice/user-1000.slice/session-2.scope\n";
    let strata = format!("{user}/app-Hyprland-io.github.strata@0f9b1c.service\n");
    assert_eq!(
        app_ids(
            &format!("{user}/app-gnome-org.gnome.TextEditor-4242.scope\n"),
            session
        ),
        ["org.gnome.TextEditor", "gnome-org.gnome.TextEditor"]
    );
    assert_eq!(
        app_ids(
            &format!("{user}/app-Hyprland-org.libreoffice.LibreOffice\\x2dwriter@0f9b1c.service\n"),
            session
        ),
        [
            "org.libreoffice.LibreOffice-writer",
            "Hyprland-org.libreoffice.LibreOffice-writer"
        ]
    );
    assert_eq!(
        app_ids(
            &format!("{user}/app-org.gnome.Terminal.slice/vte-spawn-5a1f.scope\n"),
            session
        ),
        ["org.gnome.Terminal"]
    );
    assert!(app_ids(&strata, &strata).is_empty());
    assert_eq!(
        app_ids(&strata, session),
        ["io.github.strata", "Hyprland-io.github.strata"]
    );

    let env = b"GIO_LAUNCHED_DESKTOP_FILE=/usr/share/applications/org.gnome.TextEditor.desktop\0GIO_LAUNCHED_DESKTOP_FILE_PID=4242\0";
    assert_eq!(
        launched_desktop_file(env, 4242),
        Some(PathBuf::from(
            "/usr/share/applications/org.gnome.TextEditor.desktop"
        ))
    );
    assert_eq!(launched_desktop_file(env, 4343), None);
    Ok(())
}
