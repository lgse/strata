// SPDX-License-Identifier: MIT

use super::*;

fn pin(path: &Path) -> String {
    format!("{} Pin\n", gio::File::for_path(path).uri())
}

fn pin_both(a: &Path, b: &Path) -> io::Result<PathBuf> {
    let bm = crate::adapters::bookmarks::pinned_places_path();
    fs::create_dir_all(bm.parent().expect("dir"))?;
    fs::write(&bm, format!("{}{}", pin(a), pin(b)))?;
    Ok(bm)
}

#[test]
fn deletion_pin_cleanup_on_failure_cancel_browser_drop_and_bookmark_error() {
    crate::test_support::isolated_test(
        "adapters::local_operations::tests::deletion::pins::deletion_pin_cleanup_on_failure_cancel_browser_drop_and_bookmark_error",
        || {
            for cancel in [false, true] {
                let d = tempfile::tempdir().expect("ok");
                let (a, b) = (d.path().join("first"), d.path().join("second"));
                fs::create_dir(&a).expect("ok");
                if cancel {
                    fs::create_dir(&b).expect("ok");
                }
                let bm = pin_both(&a, &b).expect("ok");
                let (ev, op) = (
                    Rc::new(RefCell::new(Vec::new())),
                    Rc::new(RefCell::new(None::<LoadHandle>)),
                );
                let (em, opc) = (ev.clone(), op.clone());
                let req = DeleteRequest {
                    expected: None,
                    id: OperationRequestId(1),
                    entries: vec![directory_entry(&a), directory_entry(&b)],
                    permanent: true,
                };
                op.replace(Some(LocalOperationProvider.delete(
                    req,
                    Rc::new(move |e| {
                        if cancel
                            && matches!(e, OperationEvent::DeleteProgress { completed: 1, .. })
                        {
                            opc.borrow_mut().take();
                        }
                        em.borrow_mut().push(e);
                    }),
                )));
                wait_for_operation(&ev, delete_settled);
                crate::storage::writer::settle();
                assert!(
                    !a.exists()
                        && b.exists() == cancel
                        && fs::read_to_string(&bm).expect("ok") == pin(&b)
                );
                let ev = ev.borrow();
                assert!(if cancel {
                    ev.iter().any(|e| matches!(e, OperationEvent::Cancelled { result, .. } if result.completed == [Location::local(&a)] && result.not_attempted == [Location::local(&b)]))
                } else {
                    ev.iter().any(|e| matches!(e, OperationEvent::CompletedWithErrors { deleted_locations, .. } if deleted_locations == &[Location::local(&a)]))
                });
            }

            let d = tempfile::tempdir().expect("ok");
            let (a, b) = (d.path().join("first"), d.path().join("second"));
            fs::create_dir(&a).expect("ok");
            fs::create_dir(&b).expect("ok");
            let bm = pin_both(&a, &b).expect("ok");
            let browser = crate::app::Browser::new(Rc::new(crate::adapters::LocalFileSource));
            browser.set_operation_provider(Rc::new(LocalOperationProvider));
            let weak = Rc::downgrade(&browser);
            let owner = Rc::new(RefCell::new(Some(browser.clone())));
            let rel = owner.clone();
            browser.observe(move |e| {
                if matches!(
                    e,
                    crate::app::BrowserEvent::DeletionProgress { completed: 1, .. }
                ) {
                    rel.borrow_mut().take().expect("ok").clear_observer();
                }
            });
            browser.delete(vec![directory_entry(&a), directory_entry(&b)], true);
            drop(browser);
            let dl = Instant::now() + Duration::from_secs(10);
            while weak.upgrade().is_some() {
                assert!(Instant::now() < dl);
                glib::MainContext::default().iteration(false);
                thread::sleep(Duration::from_millis(5));
            }
            crate::storage::writer::settle();
            assert!(!a.exists() && b.exists() && fs::read_to_string(&bm).expect("ok") == pin(&b));

            fs::remove_file(&bm).expect("ok");
            fs::create_dir_all(&bm).expect("ok");
            let gone = d.path().join("gone");
            fs::create_dir(&gone).expect("ok");
            let fails = Rc::new(RefCell::new(Vec::new()));
            let obs = fails.clone();
            let _w = crate::adapters::bookmarks::watch_changes(move |r| {
                obs.borrow_mut().push(r.is_err());
                true
            });
            let ev = delete_and_wait(vec![directory_entry(&gone)], true);
            crate::storage::writer::settle();
            assert!(!gone.exists() && *fails.borrow() == [true]);
            assert!(
                matches!(ev.last(), Some(OperationEvent::Deleted { locations, .. }) if locations == &[Location::local(&gone)])
            );
        },
    );
}
