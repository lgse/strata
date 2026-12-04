// SPDX-License-Identifier: MIT

use std::{
    os::unix::{
        ffi::OsStringExt,
        fs::{MetadataExt, symlink},
    },
    process::Command,
};

use super::*;
use crate::model::action::examples::{ACTION_EXAMPLES, ActionExample};

fn example(name: &str) -> &'static ActionExample {
    ACTION_EXAMPLES
        .iter()
        .find(|e| e.name == name)
        .expect("recipe")
}

fn example_action(f: &Fixture, name: &str) -> Rc<ActionHandle> {
    let ex = example(name);
    let a = f.script("example", ex.runtime(), &ex.script(), ex.mode);
    assert!(a.is_available(), "runtime missing");
    a
}

fn shell_action(f: &Fixture, name: &str, prelude: &str) -> Rc<ActionHandle> {
    let ex = example(name);
    f.script(
        "shell-ex",
        ex.runtime(),
        &format!("#!/usr/bin/env bash\n{prelude}\n{}", ex.script()),
        ex.mode,
    )
}

fn rename_pattern(pattern: &str) -> String {
    example("Batch rename").script().replace(
        "PATTERN = \"{index:03d}_{filename}\"",
        &format!("PATTERN = {}", serde_json::to_string(pattern).expect("p")),
    )
}

#[test]
fn checksum_converter_exif_and_batch_rename_recipes_enforce_safety() {
    let f = Fixture::new();

    // SHA-256 checksums handle native names and refuse existing files and dangling symlinks.
    let native = f
        .path()
        .join(OsString::from_vec(b"-name\\with\n\xff.txt".to_vec()));
    fs::write(&native, b"original").expect("w");
    let sha = example_action(&f, "SHA-256 checksums");
    assert_eq!(
        f.run(sha.clone(), std::slice::from_ref(&native)).ended().0,
        Some(0)
    );
    let mut sum_name = native.as_os_str().to_os_string();
    sum_name.push(".sha256");
    let checksum = PathBuf::from(sum_name);
    assert!(
        Command::new("sha256sum")
            .args(["--check"])
            .arg(&checksum)
            .current_dir(f.path())
            .output()
            .expect("sha")
            .status
            .success()
    );
    assert_ne!(
        f.run(sha.clone(), std::slice::from_ref(&native)).ended().0,
        Some(0)
    );
    fs::remove_file(&checksum).expect("rm");
    let missing = f.path().join("must-not-create");
    symlink(&missing, &checksum).expect("sym");
    assert!(f.run(sha, &[native]).ended().0 != Some(0) && !missing.exists());

    // Image converter avoids shell injection, suffixes collisions, and fails cleanly when tool is missing.
    let img = f.path().join("-img [0]; $(touch injected).ppm");
    fs::write(&img, b"P6\n2 2\n255\n\xff\0\0\xff\0\0\xff\0\0\xff\0\0").expect("ppm");
    let webp = example_action(&f, "Convert images to WebP");
    let o1 = f.run(webp.clone(), std::slice::from_ref(&img));
    let o2 = f.run(webp, std::slice::from_ref(&img));
    assert!(o1.ended().0 == Some(0) && o2.ended().0 == Some(0) && o1.created() != o2.created());
    assert!(
        fs::read(&o1.created()[0]).expect("r").starts_with(b"RIFF")
            && !f.path().join("injected").exists()
    );
    let no_tool = f.py("no-tool", &format!("#!/usr/bin/env python3\nimport strata_actions\nstrata_actions.find_tool = lambda name: None\n{}", example("Convert images to WebP").script()));
    let out = f.run(no_tool, &[img]);
    assert!(
        out.ended().0 != Some(0)
            && out.ended().2.contains("was not found on your PATH")
            && out.created().is_empty()
    );

    // Strip EXIF metadata: avoids injection, creates 0o700 backup, refuses symlinks/backup failure/missing tool.
    let sf = Fixture::new();
    let photo = sf.path().join("-photo $(touch injected)\n.jpg");
    fs::write(&photo, b"meta").expect("w");
    let exif = shell_action(
        &sf,
        "Strip EXIF metadata",
        "exiftool() { [[ $# == 4 && $3 == -- ]] || return 9; printf 'clean' > \"$4\"; }",
    );
    assert_eq!(
        sf.run(exif.clone(), std::slice::from_ref(&photo)).ended().0,
        Some(0)
    );
    assert!(fs::read(&photo).expect("r") == b"clean" && !sf.path().join("injected").exists());
    let backup_dir = fs::read_dir(sf.path())
        .expect("d")
        .map(|e| e.expect("e").path())
        .find(|p| {
            p.file_name()
                .expect("name")
                .to_string_lossy()
                .starts_with("strata-original-")
        })
        .expect("bak");
    assert!(
        fs::metadata(&backup_dir).expect("m").permissions().mode() & 0o077 == 0
            && fs::read(backup_dir.join(photo.file_name().expect("name"))).expect("r") == b"meta"
    );
    let link = sf.path().join("link.jpg");
    symlink(&photo, &link).expect("s");
    assert_ne!(sf.run(exif, &[link]).ended().0, Some(0));
    let fail_bak = shell_action(
        &sf,
        "Strip EXIF metadata",
        "cat() { return 19; }\nexiftool() { printf 'bad' > \"$4\"; }",
    );
    fs::write(&photo, b"orig").expect("w");
    assert!(
        sf.run(fail_bak, std::slice::from_ref(&photo)).ended().0 == Some(19)
            && fs::read(&photo).expect("r") == b"orig"
    );
    assert!(
        sf.run(
            shell_action(&sf, "Strip EXIF metadata", "PATH=\"\""),
            &[photo]
        )
        .ended()
        .2
        .contains("exiftool was not found")
    );

    // Batch rename: native names/inodes, per-item global position, preflight rejections, races, and directory aliases.
    let bf = Fixture::new();
    let names = [
        OsString::from("-z\n.txt"),
        OsString::from_vec(b"a-\xff.md".to_vec()),
    ];
    let inputs: Vec<_> = names.iter().map(|n| bf.path().join(n)).collect();
    for p in &inputs {
        fs::write(p, b"orig").expect("w");
    }
    let inos: Vec<_> = inputs
        .iter()
        .map(|p| fs::metadata(p).expect("m").ino())
        .collect();
    assert_eq!(
        bf.run(example_action(&bf, "Batch rename"), &inputs)
            .ended()
            .0,
        Some(0)
    );
    for (i, n) in names.iter().enumerate() {
        let mut out_name = OsString::from(format!("{:03}_", i + 1));
        out_name.push(n);
        assert_eq!(
            fs::metadata(bf.path().join(out_name)).expect("m").ino(),
            inos[i]
        );
    }
    let photo = bf.path().join("Photo.jpeg");
    fs::write(&photo, b"p").expect("w");
    let mut inv = request(
        bf.script(
            "pat",
            ActionRuntime::Python,
            &rename_pattern("{stem}-{index:02d}-of-{total}{suffix}"),
            ExecutionMode::PerItem,
        ),
        &[photo],
        bf.path(),
    );
    inv.position = Some((7, 12));
    assert!(
        run(&bf.runner, inv).ended().0 == Some(0)
            && bf.path().join("Photo-07-of-12.jpeg").is_file()
    );

    for pattern in ["../escape", "bad\0name", "second.txt"] {
        let f = Fixture::new();
        let inputs = [f.path().join("first.txt"), f.path().join("second.txt")];
        for p in &inputs {
            fs::write(p, b"keep").expect("w");
        }
        assert!(
            f.run(f.py("bad", &rename_pattern(pattern)), &inputs)
                .ended()
                .0
                != Some(0)
        );
        assert!(inputs.iter().all(|p| fs::read(p).expect("r") == b"keep"));
    }
    let df = Fixture::new();
    let (first, second, target, missing) = (
        df.path().join("first.txt"),
        df.path().join("second.txt"),
        df.path().join("2.txt"),
        df.path().join("missing"),
    );
    fs::write(&first, b"1").expect("w");
    fs::write(&second, b"2").expect("w");
    symlink(&missing, &target).expect("s");
    assert_ne!(
        df.run(
            df.py("conf", &rename_pattern("{index}.txt")),
            &[first.clone(), second]
        )
        .ended()
        .0,
        Some(0)
    );
    assert!(fs::read(&first).expect("r") == b"1" && !missing.exists());

    let rf = Fixture::new();
    let input = rf.path().join("file.txt");
    fs::write(&input, b"orig").expect("w");
    let race_src = format!(
        "#!/usr/bin/env python3\nfrom pathlib import Path\nimport strata_actions\norig = strata_actions.Context.progress\ndef r(self, p, t=None, m=None):\n    if p == 0: (Path(self.parent) / '001_file.txt').write_bytes(b'other')\n    orig(self, p, t, m)\nstrata_actions.Context.progress = r\n{}",
        example("Batch rename").script()
    );
    assert_ne!(
        rf.run(rf.py("race", &race_src), std::slice::from_ref(&input))
            .ended()
            .0,
        Some(0)
    );
    assert!(
        fs::read(&input).expect("r") == b"orig"
            && fs::read(rf.path().join("001_file.txt")).expect("r") == b"other"
    );

    let af = Fixture::new();
    let folder = af.path().join("files");
    fs::create_dir(&folder).expect("d");
    let alias = af.path().join("alias");
    symlink(&folder, &alias).expect("s");
    let first = folder.join("first.txt");
    fs::write(&first, b"1").expect("w");
    assert_ne!(
        af.run(
            example_action(&af, "Batch rename"),
            &[first.clone(), alias.join("first.txt")]
        )
        .ended()
        .0,
        Some(0)
    );
    assert_eq!(fs::read(&first).expect("r"), b"1");
}
