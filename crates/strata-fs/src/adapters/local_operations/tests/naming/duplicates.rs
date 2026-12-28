// SPDX-License-Identifier: MIT

use super::*;

fn dup(dest: &Path, src: &Path) {
    run_paste(PasteRequest {
        id: OperationRequestId(11),
        destination: Location::local(dest),
        items: vec![PasteItem {
            source: Location::local(src),
            conflict: TransferConflict::FailIfExists,
            target_name: None,
        }],
        move_sources: false,
        link_sources: false,
    });
}

#[test]
fn duplicating_entries_generates_numbered_names_and_preserves_non_utf8()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;
    let cases: [(&[u8], Option<&str>, &[u8]); 5] = [
        (b"photo-\xff.jpg", None, b"photo-\xff (1).jpg"),
        (b"photo (1).jpg", None, b"photo (2).jpg"),
        (b"photo.jpg", Some("photo (1).jpg"), b"photo (2).jpg"),
        (b".gitignore", None, b".gitignore (1)"),
        (b"backup.tar.gz", None, b"backup.tar (1).gz"),
    ];
    for (src_name, existing, expected_dup) in cases {
        let root = tempfile::tempdir()?;
        if let Some(ex) = existing {
            fs::write(root.path().join(ex), b"existing")?;
        }
        let source = root.path().join(OsString::from_vec(src_name.to_vec()));
        fs::write(&source, b"orig")?;
        dup(root.path(), &source);
        assert_eq!(fs::read(&source)?, b"orig");
        assert_eq!(
            fs::read(root.path().join(OsString::from_vec(expected_dup.to_vec())))?,
            b"orig"
        );
    }

    let root = tempfile::tempdir()?;
    let dir = root.path().join("documents");
    fs::create_dir(&dir)?;
    fs::write(dir.join("notes.txt"), b"nested")?;
    dup(root.path(), &dir);
    assert_eq!(
        fs::read(root.path().join("documents (1)/notes.txt"))?,
        b"nested"
    );
    Ok(())
}
