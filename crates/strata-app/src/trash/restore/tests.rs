// SPDX-License-Identifier: MIT

use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use rune::{Key, Mods};
use strata_components::contract::Rect;
use strata_core::model::{FileEntry, Location};

use super::{confirmed, request, set_test_lookup_delay, shown};
use crate::{
    App,
    host::offscreen::Offscreen,
    menus, shell,
    test_support::{PATIENCE, hosted, hosted_with_source, remote::RemoteFileSource},
    trash::tests::{
        click_role_named, dialog_info, file_entry, key, wait_dialog_title, wait_no_dialog,
    },
};

const MODULE: &str = "trash::restore::tests";

struct LookupDelayGuard;
impl LookupDelayGuard {
    fn hold() -> Self {
        set_test_lookup_delay(Some(Duration::from_secs(30)));
        Self
    }
}
impl Drop for LookupDelayGuard {
    fn drop(&mut self) {
        set_test_lookup_delay(None);
    }
}

fn trashed_entry(root: &Path, name: &str, orig: Option<&Path>) -> (FileEntry, PathBuf, PathBuf) {
    let trash = root.join(format!(".Trash-{}", rustix::process::getuid().as_raw()));
    fs::create_dir_all(trash.join("files")).expect("files");
    fs::create_dir_all(trash.join("info")).expect("info");
    let phys = trash.join("files").join(name);
    fs::write(&phys, format!("payload-{name}")).expect("payload");
    let info = trash.join("info").join(format!("{name}.trashinfo"));
    if let Some(orig) = orig {
        fs::write(&info, format!("[Trash Info]\nPath={}\n", orig.display())).expect("info");
    }
    (
        file_entry(
            name,
            Location::uri(format!("trash:///{name}")),
            Some(phys.clone()),
        ),
        phys,
        info,
    )
}

#[test]
fn restore_lookup_cancel_confirm_skip_tamper_and_modal_exclusivity() {
    hosted(
        MODULE,
        "restore_lookup_cancel_confirm_skip_tamper_and_modal_exclusivity",
        run_restore,
    );
}

fn run_restore(mut host: Offscreen) {
    let fixture = tempfile::tempdir().expect("fixture");

    // 1. Cancelling during destination lookup closes without confirming or restoring.
    let report_dest = fixture.path().join("report.txt");
    let (report, r_phys, r_info) = trashed_entry(fixture.path(), "report.txt", Some(&report_dest));
    {
        let _hold = LookupDelayGuard::hold();
        host.runtime().update(move |app: &mut App, _| {
            request(app, vec![report]);
            confirmed(app);
            assert_eq!(shown(app), Some((true, "finding")));
        });
        while host.turn() {}
        assert_eq!(
            wait_dialog_title(&mut host, "Finding restore destinations…")
                .focused
                .as_deref(),
            Some("Cancel")
        );
        key(&mut host, Key::Escape, Mods::default());
        wait_no_dialog(&mut host);
        host.run_until(Duration::from_millis(80), |_| false);
        assert!(
            dialog_info(&host).is_none()
                && r_phys.exists()
                && r_info.exists()
                && !report_dest.exists()
        );
    }

    // 2. Single item shows destination and Enter restores.
    let s_dest = fixture.path().join("restored.txt");
    let (single, s_phys, s_info) = trashed_entry(fixture.path(), "restored.txt", Some(&s_dest));
    host.runtime()
        .update(move |app: &mut App, _| request(app, vec![single]));
    let d = wait_dialog_title(&mut host, "Restore 1 item?");
    assert!(
        d.focused.as_deref() == Some("Restore")
            && d.texts
                .iter()
                .any(|t| t.contains(&*s_dest.to_string_lossy()))
    );
    key(&mut host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |_| s_dest.exists()));
    wait_no_dialog(&mut host);
    assert!(!s_phys.exists() && !s_info.exists());

    // 3. Multi-item with skipped entry restores valid ones; all-skipped opens Unable to restore.
    let (da, db, d_miss) = (
        fixture.path().join("alpha.txt"),
        fixture.path().join("beta.txt"),
        fixture.path().join("gone-parent/orphan.txt"),
    );
    let (ea, pa, _) = trashed_entry(fixture.path(), "alpha.txt", Some(&da));
    let (eb, pb, _) = trashed_entry(fixture.path(), "beta.txt", Some(&db));
    let (ebad, pbad, _) = trashed_entry(fixture.path(), "orphan.txt", Some(&d_miss));
    host.runtime()
        .update(move |app: &mut App, _| request(app, vec![ea, eb, ebad]));
    let d = wait_dialog_title(&mut host, "Restore 2 items?");
    assert_eq!(d.focused.as_deref(), Some("Restore 2 items"));
    assert!(
        d.texts
            .iter()
            .any(|t| t.contains("orphan.txt") && t.contains("parent folder no longer exists"))
    );
    key(&mut host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |_| da.exists() && db.exists()));
    wait_no_dialog(&mut host);
    assert!(!pa.exists() && !pb.exists() && pbad.exists() && !d_miss.exists());

    let (m1, m2) = (
        fixture.path().join("ga/a.txt"),
        fixture.path().join("gb/b.txt"),
    );
    let (em1, pm1, _) = trashed_entry(fixture.path(), "a.txt", Some(&m1));
    let (em2, pm2, _) = trashed_entry(fixture.path(), "b.txt", Some(&m2));
    host.runtime()
        .update(move |app: &mut App, _| request(app, vec![em1, em2]));
    let d = wait_dialog_title(&mut host, "Unable to restore");
    assert!(
        d.texts
            .iter()
            .any(|t| t.contains("2 items could not be restored.")
                && t.contains("a.txt")
                && t.contains("b.txt"))
    );
    assert!(pm1.exists() && pm2.exists() && !m1.exists() && !m2.exists());
    key(&mut host, Key::Escape, Mods::default());
    wait_no_dialog(&mut host);

    // 4. Tampering with .trashinfo after confirmation refuses restore.
    let (conf_d, chg_d) = (
        fixture.path().join("confirmed.txt"),
        fixture.path().join("changed.txt"),
    );
    let (safe, safe_phys, safe_info) = trashed_entry(fixture.path(), "safe.txt", Some(&conf_d));
    host.runtime()
        .update(move |app: &mut App, _| request(app, vec![safe]));
    wait_dialog_title(&mut host, "Restore 1 item?");
    fs::write(
        &safe_info,
        format!("[Trash Info]\nPath={}\n", chg_d.display()),
    )
    .expect("tamper");
    key(&mut host, Key::Enter, Mods::default());
    let d = wait_dialog_title(&mut host, "Completed with errors");
    assert!(
        d.texts
            .iter()
            .any(|t| t.contains("no longer matches the confirmed destination"))
    );
    assert!(safe_phys.exists() && safe_info.exists() && !conf_d.exists() && !chg_d.exists());
    key(&mut host, Key::Escape, Mods::default());
    wait_no_dialog(&mut host);

    // 5. Modal exclusivity queues delete, ignores overlapping requests, and confirm beats clobbering request.
    let (xd, yd, local_p) = (
        fixture.path().join("x.txt"),
        fixture.path().join("y.txt"),
        fixture.path().join("local.txt"),
    );
    fs::write(&local_p, b"keep").expect("local");
    let (ex, px, _) = trashed_entry(fixture.path(), "x.txt", Some(&xd));
    let (ey, py, _) = trashed_entry(fixture.path(), "y.txt", Some(&yd));
    let local_e = file_entry("local.txt", Location::local(&local_p), None);

    let ex1 = ex.clone();
    host.runtime()
        .update(move |app: &mut App, _| request(app, vec![ex1]));
    wait_dialog_title(&mut host, "Restore 1 item?");
    let ey1 = ey.clone();
    host.runtime().update(move |app: &mut App, tx| {
        request(app, vec![ey1]);
        let _ = crate::commands::run(app, "empty-trash", crate::commands::On::Focus, tx);
        crate::trash::show(app, vec![local_e], crate::trash::dialog::Kind::Permanent);
    });
    while host.turn() {}
    let d = dialog_info(&host).expect("restore");
    assert_eq!(
        (
            d.title.as_str(),
            d.count,
            crate::trash::empty::shown(host.app())
        ),
        ("Restore 1 item?", 1, None)
    );

    key(&mut host, Key::Escape, Mods::default());
    wait_dialog_title(&mut host, "Permanently delete 1 item?");
    key(&mut host, Key::Escape, Mods::default());
    wait_no_dialog(&mut host);
    assert!(local_p.exists() && px.exists() && py.exists());

    host.runtime()
        .update(move |app: &mut App, _| request(app, vec![ex]));
    wait_dialog_title(&mut host, "Restore 1 item?");
    host.runtime().update(move |app: &mut App, _| {
        confirmed(app);
        request(app, vec![ey]);
    });
    assert!(host.run_until(PATIENCE, |_| xd.exists()));
    host.run_until(Duration::from_millis(80), |_| false);
    assert!(dialog_info(&host).is_none() && !px.exists() && py.exists() && !yd.exists());
}

#[test]
fn context_menu_restore_on_trash_entry_opens_confirmation_and_restores() {
    let fixture = tempfile::tempdir().expect("fixture");
    let dest = fixture.path().join("from-menu.txt");
    let (entry, physical, _) = trashed_entry(fixture.path(), "from-menu.txt", Some(&dest));
    let source = RemoteFileSource::new();
    source.mark_mounted("trash:///");
    source.set_listing("trash:///", vec![entry.clone()]);

    hosted_with_source(
        MODULE,
        "context_menu_restore_on_trash_entry_opens_confirmation_and_restores",
        move || Rc::new(source),
        |mut host| {
            host.app().open(Location::uri("trash:///"));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 1)
            }));
            while host.turn() {}
            let loc = entry.location.clone();
            host.runtime().update(move |app: &mut App, tx| {
                menus::open(
                    app,
                    menus::Request {
                        depth: 0,
                        entry: Some(shell::id_of(app, &loc)),
                        anchor: Rect::new(60.0, 60.0, 0.0, 0.0),
                    },
                    tx,
                );
            });
            while host.turn() {}
            click_role_named(&mut host, &["menu-item"], "Restore");
            wait_dialog_title(&mut host, "Restore 1 item?");
            key(&mut host, Key::Enter, Mods::default());
            assert!(host.run_until(PATIENCE, |_| dest.exists()) && !physical.exists());
        },
    );
}
