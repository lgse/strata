// SPDX-License-Identifier: MIT

use super::*;
use crate::adapters::local_operations::trashed_merge_original;

mod partial;

struct ReplacingMove {
    _root: tempfile::TempDir,
    record: MoveRecord,
    trash_source: Location,
    staged: PathBuf,
}

impl ReplacingMove {
    fn new(dir: bool) -> Result<Self, Box<dyn Error>> {
        if dir {
            Self::with_folders(&[("c.txt", b"in")], &[("c.txt", b"orig")])
        } else {
            Self::create(|s, t| {
                fs::write(s, b"in")?;
                fs::write(t, b"orig")
            })
        }
    }

    fn with_folders(inc: &[(&str, &[u8])], orig: &[(&str, &[u8])]) -> Result<Self, Box<dyn Error>> {
        Self::create(|s, t| {
            fs::create_dir(s)?;
            fs::create_dir(t)?;
            for (n, b) in inc {
                fs::write(s.join(n), b)?;
            }
            for (n, b) in orig {
                fs::write(t.join(n), b)?;
            }
            Ok(())
        })
    }

    fn create(seed: impl FnOnce(&Path, &Path) -> io::Result<()>) -> Result<Self, Box<dyn Error>> {
        let root = tempfile::tempdir()?;
        let (src, tgt) = (root.path().join("b/note"), root.path().join("a/note"));
        fs::create_dir_all(src.parent().expect("ok"))?;
        fs::create_dir_all(tgt.parent().expect("ok"))?;
        seed(&src, &tgt)?;
        let ev = paste1(
            tgt.parent().expect("ok"),
            &src,
            TransferConflict::ReplaceExisting,
            true,
        );
        assert_pasted(&ev, "replacing move");
        let mut rec = record(&src, &tgt);
        rec.replaced = ev.iter().find_map(|e| match e {
            OperationEvent::ItemTrashed {
                location, identity, ..
            } if *location == rec.current => Some(*identity),
            _ => None,
        });
        let id = rec.replaced.ok_or("not staged")?;
        let entry = glib::MainContext::default().block_on(trashed_merge_original(
            rec.current.clone(),
            gio::Cancellable::new(),
            HashMap::from([(rec.current.clone(), id)]),
        ))?;
        Ok(Self {
            _root: root,
            record: rec,
            trash_source: entry.source,
            staged: entry.physical_path.ok_or("staged")?,
        })
    }

    fn undo(&self) -> Vec<OperationEvent> {
        undo_move(undo_request(
            2078,
            vec![fail_if_exists(self.record.clone())],
        ))
    }
    fn undo_pair(a: &Self, b: &Self) -> Vec<OperationEvent> {
        undo_move(undo_request(
            2078,
            vec![
                fail_if_exists(a.record.clone()),
                fail_if_exists(b.record.clone()),
            ],
        ))
    }
    fn source(&self) -> &Path {
        self.record.original.native_path().expect("src")
    }
    fn target(&self) -> &Path {
        self.record.current.native_path().expect("tgt")
    }
}

#[test]
fn undoing_a_replacing_move_restores_originals_without_clobbering_arrivals() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::undo::replacements::undoing_a_replacing_move_restores_originals_without_clobbering_arrivals",
        || {
            for dir in [false, true] {
                let f = ReplacingMove::new(dir).expect("rm");
                let ev = f.undo();
                assert_pasted(&ev, "undo");
                let p = |d: &Path| {
                    if dir {
                        d.join("c.txt")
                    } else {
                        d.to_path_buf()
                    }
                };
                assert!(
                    fs::read(p(f.source())).expect("ok") == b"in"
                        && fs::read(p(f.target())).expect("ok") == b"orig"
                );
                assert!(!f.staged.exists());
                assert!(ev.iter().any(|e| matches!(
                    e,
                    OperationEvent::ItemRestored { source, location, identity, .. }
                        if *source == f.trash_source
                            && *location == f.record.current
                            && Some(*identity) == f.record.replaced
                )));
            }

            let f = ReplacingMove::new(false).expect("rm");
            let tgt = f.target().to_path_buf();
            let req = undo_request(2078, vec![fail_if_exists(f.record.clone())]);
            let (_op, ev) = start_undo_move_observing(req, move |e| {
                if matches!(e, OperationEvent::ItemMoved { .. }) {
                    fs::write(&tgt, b"arrival").expect("ok");
                }
            });
            drive_until_transfer_settles(&ev);
            assert_eq!(
                completed_before_failing(&ev.take()),
                std::slice::from_ref(&f.record.current)
            );
            assert!(
                fs::read(f.source()).expect("ok") == b"in"
                    && fs::read(f.target()).expect("ok") == b"arrival"
            );
            assert_eq!(fs::read(&f.staged).expect("ok"), b"orig");
        },
    );
}
