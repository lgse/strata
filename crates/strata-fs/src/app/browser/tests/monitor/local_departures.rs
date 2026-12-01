// SPDX-License-Identifier: MIT

use std::time::{Duration, Instant};

use super::*;

fn pump_for(cond: impl Fn() -> bool) {
    let ctx = glib::MainContext::default();
    let dl = Instant::now() + Duration::from_secs(5);
    while !cond() && Instant::now() < dl {
        while ctx.iteration(false) {}
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn open_directory_follows_outside_renames_and_leaves_outside_removals() {
    #[derive(Debug, Clone, Copy)]
    enum Dep {
        Delete,
        Rename,
        MoveOut,
        RenameParent,
        DeleteParent,
        DeleteWithChild,
        Recreate,
    }
    use Dep::*;
    let _serial = lock_async();

    for dep in [
        Delete,
        Rename,
        MoveOut,
        RenameParent,
        DeleteParent,
        DeleteWithChild,
        Recreate,
    ] {
        let fix = tempfile::tempdir().expect("ok");
        let parent = fix.path().join("parent");
        let open = parent.join("open");
        std::fs::create_dir_all(open.join("inner")).expect("ok");
        std::fs::write(open.join("kept.txt"), "kept").expect("ok");
        std::fs::create_dir(parent.join("elsewhere")).expect("ok");

        let browser = Browser::new(Rc::new(crate::adapters::LocalFileSource));
        let events = observe_events(&browser);
        browser.navigate(Location::local(&open));
        pump_for(|| {
            has_ev!(events, BrowserEvent::LoadFinished { depth: 0, .. })
                && browser.root_identity.borrow().is_some()
        });
        if matches!(dep, DeleteWithChild) {
            browser.show_child(0, Location::local(open.join("inner")));
            pump_for(|| has_ev!(events, BrowserEvent::LoadFinished { depth: 1, .. }));
        }
        let back = browser.can_go_back();
        let expected = Location::local(match dep {
            Delete | DeleteWithChild => {
                std::fs::remove_dir_all(&open).expect("ok");
                parent.clone()
            }
            Rename => {
                let r = parent.join("open-renamed");
                std::fs::rename(&open, &r).expect("ok");
                r
            }
            MoveOut => {
                std::fs::rename(&open, parent.join("elsewhere/open")).expect("ok");
                parent.clone()
            }
            RenameParent => {
                let r = fix.path().join("parent-renamed");
                std::fs::rename(&parent, &r).expect("ok");
                let t = r.join("open");
                std::fs::write(t.join("two.txt"), "2").expect("ok");
                t
            }
            DeleteParent => {
                std::fs::remove_dir_all(&parent).expect("ok");
                fix.path().to_path_buf()
            }
            Recreate => {
                std::fs::remove_dir_all(&open).expect("ok");
                std::fs::create_dir(&open).expect("ok");
                std::fs::write(open.join("fresh.txt"), "fresh").expect("ok");
                open.clone()
            }
        });
        pump_for(|| browser.location_at(0).as_ref() == Some(&expected));
        if matches!(dep, Recreate) {
            pump_for(|| column_names(&browser, 0) == ["fresh.txt"]);
            std::fs::write(open.join("later.txt"), "later").expect("ok");
            pump_for(|| column_names(&browser, 0) == ["fresh.txt", "later.txt"]);
            assert_eq!(column_names(&browser, 0), ["fresh.txt", "later.txt"]);
        } else if matches!(dep, RenameParent) {
            pump_for(|| column_names(&browser, 0) == ["inner", "kept.txt", "two.txt"]);
            assert_eq!(column_names(&browser, 0), ["inner", "kept.txt", "two.txt"]);
        }
        assert_eq!(
            (open_path(&browser), browser.can_go_back()),
            (vec![expected], back),
            "{dep:?}"
        );
    }
}
