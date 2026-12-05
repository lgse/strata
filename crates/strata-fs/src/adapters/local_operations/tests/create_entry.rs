// SPDX-License-Identifier: MIT

use super::fs_quirks::Preset;
use super::*;
use crate::services::{CreateDirectoryRequest, CreateFileRequest};

fn create(
    parent: &Path,
    name: &str,
    unique_name: bool,
    count: usize,
    dir: bool,
) -> Vec<OperationEvent> {
    let _guard = ASYNC_MAIN_CONTEXT_DEFAULT.lock();
    let ctx = glib::MainContext::default();
    let _owner = ctx.acquire().expect("ok");
    let events = Rc::new(RefCell::new(Vec::new()));
    let _loads: Vec<_> = (0..count)
        .map(|id| {
            let rec = events.clone();
            let emit: Rc<dyn Fn(OperationEvent)> = Rc::new(move |e| rec.borrow_mut().push(e));
            let (id, parent, name) = (
                OperationRequestId(id as u64),
                Location::local(parent),
                name.into(),
            );
            if dir {
                LocalOperationProvider.create_directory(
                    CreateDirectoryRequest {
                        id,
                        parent,
                        name,
                        unique_name,
                    },
                    emit,
                )
            } else {
                LocalOperationProvider.create_file(
                    CreateFileRequest {
                        id,
                        parent,
                        name,
                        unique_name,
                    },
                    emit,
                )
            }
        })
        .collect();
    let dl = Instant::now() + Duration::from_secs(5);
    while events.borrow().len() < count {
        assert!(Instant::now() < dl);
        ctx.iteration(false);
        thread::sleep(Duration::from_millis(1));
    }
    events.take()
}

#[test]
fn entry_creation_collisions_length_and_mount_refusals() -> Result<(), Box<dyn Error>> {
    for dir in [false, true] {
        let fx = tempfile::tempdir()?;
        let name = if dir { "new folder" } else { "new file" };
        fs::write(fx.path().join(name), b"keep")?;
        std::os::unix::fs::symlink("missing", fx.path().join(format!("{name} (1)")))?;
        fs::create_dir(fx.path().join(format!("{name} (2)")))?;
        let created: HashSet<_> = create(fx.path(), name, true, 2, dir)
            .into_iter()
            .map(|e| match e {
                OperationEvent::EntryCreated { location, .. } => location,
                o => panic!("{o:?}"),
            })
            .collect();
        assert_eq!(
            created,
            HashSet::from([
                Location::local(fx.path().join(format!("{name} (3)"))),
                Location::local(fx.path().join(format!("{name} (4)")))
            ])
        );
        assert!(fx.path().join(format!("{name} (3)")).is_dir() == dir);

        if !dir {
            let long = "n".repeat(253);
            fs::write(fx.path().join(&long), b"keep")?;
            let num = fx.path().join(format!("{} (1)", "n".repeat(251)));
            assert!(
                matches!(create(fx.path(), &long, true, 1, false).as_slice(), [OperationEvent::EntryCreated { location, .. }] if location == &Location::local(&num))
            );
            for bad in ["", "..", "a/b", "a\0b"] {
                assert!(matches!(
                    create(fx.path(), bad, true, 1, false).as_slice(),
                    [OperationEvent::Failed { .. }]
                ));
            }
        }
        assert!(matches!(
            create(fx.path(), name, false, 1, dir).as_slice(),
            [OperationEvent::Failed { .. }]
        ));
        assert!(matches!(
            create(fx.path(), "exact", false, 1, dir).as_slice(),
            [OperationEvent::Created { .. }]
        ));
    }

    let err = glib::Error::new(gio::IOErrorEnum::IsDirectory, "fail");
    assert!(
        super::super::create_entry::name_taken(&err, false)
            && !super::super::create_entry::name_taken(&err, true)
    );

    let long_f = "f".repeat(214);
    for (quirks, name, dir, refused) in [
        (Quirks::vfat as Preset, "a:b", false, true),
        (Quirks::cifs, long_f.as_str(), true, true),
        (Quirks::cifs, &long_f, false, false),
        (Quirks::ext4, "a:b", true, false),
    ] {
        let r = tempfile::tempdir()?;
        let _s = FsQuirks::install(r.path(), quirks());
        let ev = create(r.path(), name, false, 1, dir);
        assert_eq!(
            matches!(ev.as_slice(), [OperationEvent::Failed { .. }]),
            refused
        );
        assert_eq!(names(r.path())?.is_empty(), refused);
    }
    Ok(())
}
