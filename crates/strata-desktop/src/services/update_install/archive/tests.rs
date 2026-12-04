// SPDX-License-Identifier: MIT

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use super::{MAX_ENTRIES, extract_release_archive};

const PACKAGE: &str = "strata-0.11.2-x86_64-unknown-linux-gnu";

struct Archive(tar::Builder<flate2::write::GzEncoder<fs::File>>, PathBuf);

impl Archive {
    fn new(dir: &Path) -> Self {
        let path = dir.join("update.tar.gz");
        let enc = flate2::write::GzEncoder::new(
            fs::File::create(&path).expect("ok"),
            flate2::Compression::fast(),
        );
        Self(tar::Builder::new(enc), path)
    }
    fn file(&mut self, name: &str, data: &[u8]) -> &mut Self {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_entry_type(tar::EntryType::Regular);
        h.set_cksum();
        self.0.append_data(&mut h, name, data).expect("ok");
        self
    }
    fn required(&mut self) -> &mut Self {
        self.file(&format!("{PACKAGE}/strata"), b"binary")
            .file(&format!("{PACKAGE}/SOURCE_COMMIT"), b"abc123\n")
    }
    fn special(&mut self, name: &str, kind: tar::EntryType, link: &str) -> &mut Self {
        let mut h = tar::Header::new_gnu();
        h.set_size(0);
        h.set_mode(0o777);
        h.set_entry_type(kind);
        if !link.is_empty() {
            h.set_link_name(link).expect("ok");
        }
        h.set_cksum();
        self.0
            .append_data(&mut h, name, std::io::empty())
            .expect("ok");
        self
    }
    fn raw_named(&mut self, name: &str, data: &[u8]) -> &mut Self {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_entry_type(tar::EntryType::Regular);
        h.as_gnu_mut().expect("ok").name[..name.len()].copy_from_slice(name.as_bytes());
        h.set_cksum();
        self.0.append(&h, data).expect("ok");
        self
    }
    fn finish(self) -> PathBuf {
        self.0.into_inner().expect("ok").finish().expect("ok");
        self.1
    }
}

fn extract_into(dir: &Path, archive: &Path) -> Result<PathBuf, String> {
    let dest = dir.join("extracted");
    fs::create_dir_all(&dest).expect("ok");
    extract_release_archive(archive, &dest)
}

#[test]
fn valid_ustar_and_hostile_archive_rejection() {
    let dir = tempfile::tempdir().expect("ok");
    let mut ab = Archive::new(dir.path());
    ab.required()
        .file(&format!("{PACKAGE}/portal/strata.portal"), b"portal");
    let pkg = extract_into(dir.path(), &ab.finish()).expect("ok");
    assert!(
        pkg.file_name().expect("ok") == PACKAGE
            && fs::read_to_string(pkg.join("SOURCE_COMMIT")).expect("ok") == "abc123\n"
            && pkg.join("portal/strata.portal").is_file()
    );

    // Real `tar`: ustar handles long prerelease portal paths; gnu extension records are rejected.
    let d = tempfile::tempdir().expect("ok");
    let name = "strata-0.12.0-nightly.20260907-aarch64-unknown-linux-gnu";
    let root = d.path().join(name);
    let portal = "portal/dbus-1/services/io.github.lgse.Strata.FileChooser.service";
    fs::create_dir_all(root.join(portal).parent().expect("ok")).expect("ok");
    fs::write(root.join("strata"), b"binary").expect("ok");
    fs::write(root.join("SOURCE_COMMIT"), b"abc123\n").expect("ok");
    fs::write(root.join(portal), b"portal").expect("ok");
    for fmt in ["gnu", "ustar"] {
        let arc = d.path().join(format!("{fmt}.tar.gz"));
        assert!(
            std::process::Command::new("tar")
                .arg(format!("--format={fmt}"))
                .arg("-C")
                .arg(d.path())
                .args(["-czf"])
                .arg(&arc)
                .arg(name)
                .status()
                .expect("ok")
                .success()
        );
        let dest = d.path().join(format!("out-{fmt}"));
        fs::create_dir(&dest).expect("ok");
        let res = extract_release_archive(&arc, &dest);
        if fmt == "gnu" {
            assert!(res.is_err());
        } else {
            assert_eq!(
                fs::read(res.expect("ok").join(portal)).expect("ok"),
                b"portal"
            );
        }
    }

    enum Bad {
        Dup,
        Special(tar::EntryType, &'static str),
        Raw(&'static str),
        TwoPkgs,
        Missing(&'static str),
    }
    for (bad, needle) in [
        (Bad::Dup, ""),
        (Bad::Special(tar::EntryType::XHeader, ""), ""),
        (
            Bad::Special(tar::EntryType::Symlink, "/etc/passwd"),
            "symbolic link",
        ),
        (
            Bad::Special(
                tar::EntryType::Link,
                "strata-0.11.2-x86_64-unknown-linux-gnu/strata",
            ),
            "hard link",
        ),
        (Bad::Special(tar::EntryType::Char, ""), "device"),
        (
            Bad::Raw("strata-0.11.2-x86_64-unknown-linux-gnu/../escaped"),
            "outside its directory",
        ),
        (Bad::Raw("/etc/strata-owned"), "outside its directory"),
        (Bad::TwoPkgs, "more than one package directory"),
        (Bad::Missing("SOURCE_COMMIT"), "no strata"),
        (Bad::Missing("strata"), "no SOURCE_COMMIT"),
    ] {
        let dir = tempfile::tempdir().expect("ok");
        let mut a = Archive::new(dir.path());
        match bad {
            Bad::Dup => {
                a.required().file(&format!("{PACKAGE}/strata"), b"other");
            }
            Bad::Special(k, link) => {
                a.required().special(&format!("{PACKAGE}/bad"), k, link);
            }
            Bad::Raw(p) => {
                a.required().raw_named(p, b"x");
            }
            Bad::TwoPkgs => {
                a.required().file("strata-other/strata", b"x");
            }
            Bad::Missing(keep) => {
                a.file(&format!("{PACKAGE}/{keep}"), b"x");
            }
        }
        let arc = a.finish();
        assert!(
            extract_into(dir.path(), &arc)
                .expect_err("err")
                .contains(needle)
        );
        assert!(!dir.path().join("escaped").exists() && !Path::new("/etc/strata-owned").exists());
    }

    let dir = tempfile::tempdir().expect("ok");
    let mut ab = Archive::new(dir.path());
    ab.required();
    for i in 0..=MAX_ENTRIES {
        ab.file(&format!("{PACKAGE}/f-{i}"), b"x");
    }
    assert!(
        extract_into(dir.path(), &ab.finish())
            .expect_err("err")
            .contains("more than")
    );

    let bomb = dir.path().join("bomb.tar.gz");
    let mut tb = tar::Builder::new(flate2::write::GzEncoder::new(
        fs::File::create(&bomb).expect("ok"),
        flate2::Compression::best(),
    ));
    let mut h = tar::Header::new_gnu();
    h.set_size(super::MAX_TOTAL_BYTES + 1);
    h.set_mode(0o644);
    h.set_entry_type(tar::EntryType::Regular);
    h.set_path(format!("{PACKAGE}/bomb")).expect("ok");
    h.set_cksum();
    tb.append(&h, std::io::empty()).expect("ok");
    tb.into_inner().expect("ok").flush().expect("ok");
    assert!(
        extract_into(dir.path(), &bomb)
            .expect_err("err")
            .contains("oversized")
    );
}
