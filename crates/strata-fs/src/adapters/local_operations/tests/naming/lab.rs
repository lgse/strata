// SPDX-License-Identifier: MIT

use rustix::fs::Mode;

use super::super::super::{
    fs_ops::{Entry, fs},
    mount_profile::Profiles,
};
use super::super::fs_quirks::skips_malformed_name_on_fuse;
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Rules {
    Posix,
    Bare,
    Full,
    SmbNocase,
}
use Rules::*;

const WIN: &[Rules] = &[Bare, Full, SmbNocase];

type Row = (OsString, bool, Vec<(&'static [Rules], String, RenameCause)>);

fn row(n: impl AsRef<[u8]>, dir: bool, rs: &[(&'static [Rules], &str, RenameCause)]) -> Row {
    (
        OsString::from_vec(n.as_ref().to_vec()),
        dir,
        rs.iter().map(|(r, s, c)| (*r, (*s).into(), *c)).collect(),
    )
}

#[test]
fn each_mount_gets_a_name_it_stores_as_is_for_every_lab_name() -> Result<(), Box<dyn Error>> {
    use RenameCause::{Invalid as Inv, TooLong as Long};
    let corpus = [
        row("x:y", false, &[(WIN, "x_y", Inv)]),
        row("x. ", false, &[(WIN, "x", Inv)]),
        row("CON.txt", false, &[(&[Full, SmbNocase], "CON_.txt", Inv)]),
        row("NUL.txt", false, &[(WIN, "NUL_.txt", Inv)]),
        row(b"x\xffy", false, &[(WIN, "x_y", Inv)]),
        row("x\u{f022}y", false, &[(&[SmbNocase], "x_y", Inv)]),
        row("a\u{1f600}b", false, &[(&[SmbNocase], "a_b", Inv)]),
        row(
            "a".repeat(255),
            true,
            &[(&[SmbNocase], &"a".repeat(213), Long)],
        ),
    ];
    let root = tempfile::tempdir()?;
    let mounts: [(Preset, Rules); 4] = [
        (Quirks::ext4, Posix),
        (Quirks::vfat, Bare),
        (Quirks::ntfs_3g, Full),
        (Quirks::cifs_nocase, SmbNocase),
    ];
    for (i, (preset, rules)) in mounts.into_iter().enumerate() {
        let qr = root.path().join(i.to_string());
        fs::create_dir(&qr)?;
        let _q = FsQuirks::install(&qr, preset());
        let prof = Profiles::default()
            .of(fs(), open_local_parent_directory(&qr)?.as_fd())
            .names;
        for (k, (n, dir, exp)) in corpus.iter().enumerate() {
            let want = exp
                .iter()
                .find(|(r, ..)| r.contains(&rules))
                .map_or((n.as_os_str(), None), |(_, s, c)| (OsStr::new(s), Some(*c)));
            let (stored, cause) = fixed(n, &prof, *dir);
            assert_eq!((stored.as_os_str(), cause), want, "{rules:?}: {n:?}");
            if stored.len() > 255 || skips_malformed_name_on_fuse(&qr, &stored) {
                continue;
            }
            let d = qr.join(k.to_string());
            fs::create_dir(&d)?;
            let p = open_local_parent_directory(&d)?;
            let at = Entry::new(&p, &stored);
            let res = if *dir {
                fs().mkdir(at, Mode::from_raw_mode(0o755))
            } else {
                fs().create_exclusive(at, Mode::from_raw_mode(0o644))
                    .map(drop)
            };
            assert_eq!(res, Ok(()));
            let listed: Vec<_> = fs::read_dir(&d)?
                .map(|e| Ok(e?.file_name()))
                .collect::<io::Result<_>>()?;
            assert_eq!(listed, [stored]);
        }
    }
    Ok(())
}
