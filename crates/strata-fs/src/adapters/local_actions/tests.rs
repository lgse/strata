// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
};

use super::*;
use crate::{
    model::ActionError,
    services::actions::{ActionScript, ActionStore, ActionStoreError, ActionWriteRequest},
};

const MANIFEST: &str = "schema_version = 1\nid = \"resize-images\"\nname = \"Resize images\"\n\n[when]\nextensions = [\"png\"]\n\n[run]\nruntime = \"python\"\nentrypoint = \"main.py\"\nmode = \"per-item\"\n";
const PY: &str = "#!/usr/bin/env python3\nprint('hi')\n";

fn req(
    manifest: &str,
    script: Option<(&str, &str)>,
) -> Result<ActionWriteRequest, ActionStoreError> {
    Ok(ActionWriteRequest {
        definition: ActionDefinition::parse(manifest)?,
        script: script.map(|(f, c)| ActionScript {
            file_name: f.into(),
            contents: c.into(),
        }),
    })
}

fn modes(path: &Path) -> u32 {
    fs::symlink_metadata(path)
        .expect("exists")
        .permissions()
        .mode()
        & 0o777
}

#[test]
fn store_lifecycle_permissions_validation_symlinks_and_import_export() {
    let fixture = tempfile::tempdir().expect("fixture");
    let store = LocalActionStore::at(fixture.path().join("actions"));
    assert!(store.load().actions.is_empty());

    // Create enforces 0o700/0o600 permissions, resolves Python script, and refuses collisions (action/dir/file/symlink).
    store
        .create(&req(MANIFEST, Some(("main.py", PY))).expect("req"))
        .expect("create");
    let handle = store
        .locate(store.load())
        .get("resize-images")
        .cloned()
        .expect("loads");
    assert!(matches!(
        handle.program().expect("py"),
        ActionProgram::Script {
            family: InterpreterFamily::Python,
            ..
        }
    ));
    assert_eq!(
        [
            store.root().to_path_buf(),
            store.root().join("resize-images"),
            store.root().join("resize-images/action.toml"),
            store.root().join("resize-images/main.py")
        ]
        .map(|p| modes(&p)),
        [0o700, 0o700, 0o600, 0o600]
    );

    fs::create_dir(store.root().join("dir")).expect("d");
    fs::write(store.root().join("file"), "keep").expect("f");
    symlink("missing", store.root().join("link")).expect("s");
    let mut dup = req(MANIFEST, Some(("main.py", "print('x')\n"))).expect("req");
    for id in ["resize-images", "dir", "file", "link"] {
        dup.definition.id = id.into();
        assert!(matches!(
            store.create(&dup),
            Err(ActionStoreError::AlreadyExists(_))
        ));
    }

    // Metadata edit preserves script & checks entrypoint; delete refuses traversal, missing, symlinks, and blocks late writes.
    let renamed = MANIFEST.replace("Resize images", "Resized");
    store
        .write(&req(&renamed, None).expect("req"))
        .expect("edit");
    assert_eq!(
        store.load().get("resize-images").map(|h| h.name()),
        Some("Resized")
    );
    fs::remove_file(store.root().join("resize-images/main.py")).expect("rm");
    assert!(matches!(
        store.write(&req(&renamed, None).expect("req")),
        Err(ActionStoreError::MissingEntrypoint(_))
    ));

    assert!(matches!(
        store.delete("../escape"),
        Err(ActionStoreError::Invalid(_))
    ));
    assert!(matches!(
        store.delete("missing"),
        Err(ActionStoreError::NotFound(_))
    ));
    store.delete("resize-images").expect("del");
    assert!(matches!(
        store.write(&req(MANIFEST, Some(("main.py", PY))).expect("req")),
        Err(ActionStoreError::NotFound(_))
    ));

    let outside = fixture.path().join("outside");
    fs::create_dir(&outside).expect("d");
    fs::write(outside.join("keep.txt"), "keep").expect("f");
    symlink(&outside, store.root().join("linked")).expect("s");
    assert!(store.delete("linked").is_err() && outside.join("keep.txt").is_file());

    // Load reports invalid, empty, IdMismatch, and symlinked dir/script/manifest.
    let s2 = LocalActionStore::at(fixture.path().join("load-check"));
    fs::create_dir_all(s2.root().join("empty")).expect("d");
    fs::create_dir_all(s2.root().join("broken")).expect("d");
    fs::write(
        s2.root().join("broken/action.toml"),
        "schema_version = nope\n",
    )
    .expect("w");
    fs::create_dir_all(s2.root().join("wrong-name")).expect("d");
    fs::write(s2.root().join("wrong-name/action.toml"), MANIFEST).expect("w");
    fs::write(s2.root().join("wrong-name/main.py"), PY).expect("w");
    symlink(&outside, s2.root().join("linked-dir")).expect("s");
    let cat = s2.load();
    assert!(cat.actions.is_empty());
    assert!(
        cat.failures.iter().any(|f| f.directory == "empty"
            && matches!(f.error, ActionStoreError::NotAnActionDirectory(_)))
    );
    assert!(
        cat.failures.iter().any(|f| f.directory == "wrong-name"
            && matches!(f.error, ActionStoreError::IdMismatch { .. }))
    );
    assert!(cat.failures.iter().any(|f| f.directory == "linked-dir"));
    fs::rename(
        s2.root().join("wrong-name"),
        s2.root().join("resize-images"),
    )
    .expect("rn");
    fs::remove_file(s2.root().join("resize-images/main.py")).expect("rm");
    symlink("/bin/echo", s2.root().join("resize-images/main.py")).expect("s");
    assert!(
        s2.load()
            .failures
            .iter()
            .any(|f| f.directory == "resize-images"
                && matches!(f.error, ActionStoreError::NotARegularFile(_)))
    );

    // Write rejects shebang mismatch & traversal entrypoint; unavailable programs stay visible with reason.
    assert!(matches!(
        store.create(&req(MANIFEST, Some(("main.py", "#!/bin/bash\n"))).expect("r")),
        Err(ActionStoreError::Invalid(
            ActionError::ShebangMismatch { .. }
        ))
    ));
    assert!(matches!(
        store.create(&req(MANIFEST, Some(("../escape.py", PY))).expect("r")),
        Err(ActionStoreError::Invalid(ActionError::InvalidEntrypoint(_)))
    ));
    store
        .create(
            &req(
                MANIFEST,
                Some(("main.py", "#!/nonexistent/python-really-not-here\n")),
            )
            .expect("r"),
        )
        .expect("w");
    let cmd_m = "schema_version = 1\nid = \"bad\"\nname = \"bad\"\n\n[when]\n\n[run]\nruntime = \"command\"\nprogram = \"definitely-not-a-real-program-xyz\"\n";
    store.create(&req(cmd_m, None).expect("r")).expect("w");
    let located = store.locate(store.load());
    assert!(
        !located.get("resize-images").expect("py").is_available()
            && !located.get("bad").expect("cmd").is_available()
    );

    // Import disables by default, skips extra files, suffixes collisions, refuses symlinks; export round-trips & refuses overwrite.
    let s3 = LocalActionStore::at(fixture.path().join("io-store"));
    let src = fixture.path().join("incoming");
    fs::create_dir_all(src.join("extra")).expect("d");
    fs::write(src.join("action.toml"), MANIFEST).expect("m");
    fs::write(src.join("main.py"), PY).expect("s");
    fs::write(src.join("extra/skip.bin"), "x").expect("x");
    let id1 = s3.import(s3.read_import(&src).expect("ri")).expect("i1");
    let id2 = s3.import(s3.read_import(&src).expect("ri")).expect("i2");
    assert_eq!(
        (id1.as_str(), id2.as_str()),
        ("resize-images", "resize-images-1")
    );
    assert!(
        !s3.load().get(&id1).expect("l").definition.enabled
            && !s3.root().join("resize-images/extra").exists()
    );
    let link = fixture.path().join("in-link");
    symlink(&src, &link).expect("s");
    assert!(s3.read_import(&link).is_err());

    let exp_dir = fixture.path().join("exported");
    fs::create_dir(&exp_dir).expect("d");
    let exported = s3
        .export(&s3.read(&id1).expect("r"), &exp_dir)
        .expect("exp");
    assert!(
        exported == exp_dir.join("resize-images")
            && fs::read_to_string(exported.join("main.py")).expect("s") == PY
    );
    assert!(matches!(
        s3.export(&s3.read(&id1).expect("r"), &exp_dir),
        Err(ActionStoreError::AlreadyExists(_))
    ));
}

#[test]
fn a_mount_that_stopped_answering_is_not_waited_on() {
    let fixture = tempfile::tempdir().expect("fixture");
    let store = LocalActionStore::at(fixture.path().join("actions"));
    store
        .create(&req(MANIFEST, Some(("main.py", PY))).expect("r"))
        .expect("c");
    let exported = store.read("resize-images").expect("r");
    let mount = fixture.path().join("mount");
    let (program, incoming) = (mount.join("bin/tool"), mount.join("incoming"));
    fs::create_dir_all(program.parent().expect("parent")).expect("d");
    fs::write(&program, "#!/bin/sh\n").expect("w");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("p");
    fs::create_dir_all(&incoming).expect("d");
    fs::write(incoming.join("action.toml"), MANIFEST).expect("m");
    fs::write(incoming.join("main.py"), PY).expect("s");
    let tool = program.to_str().expect("utf8");
    assert_eq!(resolve_executable(tool), Some(program.clone()));

    let stuck = mount_lanes::admit(&mount, Class::Interactive).expect("admit");
    std::thread::sleep(mount_lanes::STALLED_AFTER + std::time::Duration::from_millis(100));
    assert!(
        resolve_executable(tool).is_none()
            && store.read_import(&incoming).is_err()
            && store.export(&exported, &mount).is_err()
    );
    drop(stuck);
    assert!(
        resolve_executable(tool) == Some(program)
            && store.read_import(&incoming).is_ok()
            && store.export(&exported, &mount).is_ok()
    );
}
