// SPDX-License-Identifier: MIT

use std::{path::Path, rc::Rc};

use rune::{Key, Mods, Tx};
use strata_core::model::{ArchiveFormat, Location};
use strata_desktop::keys::bindings::ACTIONS_COMPRESS;
use strata_fs::{
    services::{PasteItem, TransferConflict},
    test_support::operations::{HeldOperations, entry},
};

use super::{Compress, PendingCompression, normalized_archive_name};
use crate::{
    App,
    commands::{self, Holds, On, Outcome},
    error_dialog,
    host::offscreen::Offscreen,
    shell,
    slots::Part,
    test_support::{
        PATIENCE, fixture, hosted,
        view::{self, idle, press},
    },
};

fn click_at(host: &mut Offscreen, x: f32, y: f32) {
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn click(host: &mut Offscreen, key: &str) {
    assert!(host.run_until(PATIENCE, |h| {
        h.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(key))
    }));
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .visible;
    click_at(host, x + w / 2.0, y + h / 2.0);
}

fn type_over(host: &mut Offscreen, text: &str) {
    press(
        host,
        Key::Command('a'),
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        },
    );
    press(host, Key::Text(text.to_owned()), Mods::default());
}

fn open_compress(host: &mut Offscreen, path: &Path) {
    let id = shell::id_of(host.app(), &Location::local(path));
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        assert_eq!(
            commands::run(app, "compress", On::Row((0, id)), tx),
            Outcome::Ran
        )
    });
    idle(host);
}

fn has_a11y(host: &Offscreen, role: &str, name: &str, state: Option<&str>) -> bool {
    let tree = host.tree();
    !view::all(&tree, &|n| {
        n["role"] == role
            && n["name"] == name
            && state.is_none_or(|s| {
                n["states"]
                    .as_array()
                    .is_some_and(|v| v.iter().any(|x| x == s))
            })
    })
    .is_empty()
}

#[test]
fn normalized_archive_name_strips_only_selected_suffix() {
    for (typed, fmt, exp) in [
        ("a.zip", ArchiveFormat::Zip, "a"),
        ("a.zip", ArchiveFormat::SevenZ, "a.zip"),
        ("a.7z", ArchiveFormat::SevenZ, "a"),
        ("a.tar.gz", ArchiveFormat::TarGz, "a"),
        ("a.tar.gz", ArchiveFormat::Tar, "a.tar.gz"),
    ] {
        assert_eq!(normalized_archive_name(typed, fmt), exp);
    }
}

#[test]
fn a_compression_does_not_start_over_a_running_move() {
    hosted(
        "compress::tests",
        "a_compression_does_not_start_over_a_running_move",
        |mut host| {
            let folder = fixture();
            let here = Location::local(folder.path());
            host.app().open(here.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            }));
            idle(&mut host);
            let held = Rc::new(HeldOperations::default());
            host.app().browser().set_operation_provider(held.clone());

            let source = Location::local(folder.path().join("todo.txt"));
            let into = Location::local(folder.path().join("archive"));
            host.runtime().update(move |app, _| {
                let item = PasteItem {
                    source,
                    conflict: TransferConflict::FailIfExists,
                    target_name: None,
                };
                app.browser.transfer(into, vec![item], true, false);
            });
            let moving = host.app().browser().last_started_operation().unwrap();
            let readme = entry(Location::local(folder.path().join("readme.md")));
            host.runtime().update(move |app, _| {
                let pending = PendingCompression {
                    entries: vec![readme],
                    destination: here,
                    archive_name: "bundle".into(),
                    format: ArchiveFormat::Zip,
                    password: None,
                };
                super::run_compression(app, pending, TransferConflict::FailIfExists);
            });

            assert!(host.app().browser().is_current_operation(moving) && !held.cancelled(moving));
            assert!(host.run_until(PATIENCE, |h| {
                error_dialog::shown_details(h.app())
                    .is_some_and(|d| d.2 == "Another operation is active")
            }));
        },
    );
}

#[test]
fn dialog_validation_password_collision_creation_tenxer_and_focus() {
    hosted(
        "compress::tests",
        "dialog_validation_password_collision_creation_tenxer_and_focus",
        test_compress,
    );
}

fn test_compress(mut host: Offscreen) {
    let plain = Mods::default();
    let folder = fixture();
    let readme = folder.path().join("readme.md");
    let existing = folder.path().join("taken.zip");
    std::fs::write(&existing, "keep").unwrap();
    host.app().open(Location::local(folder.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(&mut host);

    // Defaults, tar.gz hides password, clean backdrop closes.
    open_compress(&mut host, &readme);
    assert_eq!(
        <Compress as Part>::keyboard(host.app()),
        Some(Holds::Modal { field: true })
    );
    click(&mut host, "compress-1-protection-password");
    assert!(host.app().compress.form.as_ref().unwrap().shows_password());
    click(&mut host, "compress-1-format-tar-gz");
    assert!(!host.app().compress.form.as_ref().unwrap().shows_password());
    click_at(&mut host, 5.0, 5.0);
    assert!(!host.app().compress.open);

    // Validation errors, dirty backdrop stays open, password required & mismatch notices.
    open_compress(&mut host, &readme);
    for (bad, msg) in [
        ("../outside", "Names cannot contain /"),
        (".", "That name is reserved"),
    ] {
        type_over(&mut host, bad);
        press(&mut host, Key::Enter, plain);
        assert!(host.app().compress.open && has_a11y(&host, "label", msg, None));
    }
    assert!(
        has_a11y(&host, "text-input", "Archive name", Some("invalid"))
            && !folder.path().join("outside.zip").exists()
    );
    press(&mut host, Key::Backspace, plain);
    press(&mut host, Key::Enter, plain);
    assert!(has_a11y(&host, "label", "Enter a name", None));

    click_at(&mut host, 5.0, 5.0);
    assert!(host.app().compress.open);
    click(&mut host, "compress-2-name");
    type_over(&mut host, "bundle");
    assert!(!has_a11y(
        &host,
        "text-input",
        "Archive name",
        Some("invalid")
    ));

    click(&mut host, "compress-2-protection-password");
    click(&mut host, "compress-2-primary");
    assert_eq!(
        host.app().compress.notice.as_ref().unwrap().title,
        "Password required"
    );
    press(&mut host, Key::Escape, plain);
    click(&mut host, "compress-2-password");
    type_over(&mut host, "secret");
    click(&mut host, "compress-2-confirm");
    type_over(&mut host, "other");
    press(&mut host, Key::Enter, plain);
    assert_eq!(
        host.app().compress.notice.as_ref().unwrap().title,
        "Passwords do not match"
    );
    press(&mut host, Key::Escape, plain);
    press(&mut host, Key::Escape, plain);
    assert!(!host.app().compress.open);

    // Collision prompt preserves existing archive.
    open_compress(&mut host, &readme);
    type_over(&mut host, "taken.zip");
    press(&mut host, Key::Enter, plain);
    assert!(host.run_until(PATIENCE, |h| crate::conflict_dialog::is_open(h.app())));
    press(&mut host, Key::Escape, plain);

    // Shortcut blocked under 10xer mode, allowed when off, creates archive and selects it.
    let set_tenxer = |h: &mut Offscreen, on: bool| {
        h.runtime().update(move |app: &mut App, tx: &mut Tx| {
            shell::saved(app).change(|s| {
                s.keymap.default.insert(
                    ACTIONS_COMPRESS.id().into(),
                    toml::Value::Array(vec![toml::Value::String("<Control><Alt>c".into())]),
                );
                s.tenxer_mode = on;
            });
            app.browser
                .select_entries_by_name_at(0, &["readme.md".into(), "todo.txt".into()]);
            shell::settle(app, tx);
            tx.focus(crate::columns::VIEW, true);
        });
        idle(h);
    };
    let chord = Mods {
        ctrl: true,
        alt: true,
        ..plain
    };
    set_tenxer(&mut host, true);
    press(&mut host, Key::Text("c".into()), chord);
    assert!(!host.app().compress.open);

    set_tenxer(&mut host, false);
    press(&mut host, Key::Text("c".into()), chord);
    assert_eq!(
        host.app().compress.form.as_ref().unwrap().default_name,
        "archive"
    );
    type_over(&mut host, "bundle");
    press(&mut host, Key::Enter, plain);
    let archive = folder.path().join("bundle.zip");
    assert!(host.run_until(PATIENCE, |h| {
        archive.exists()
            && h.app()
                .browser()
                .selected_entries()
                .iter()
                .any(|e| e.display_name == "bundle.zip")
    }));
    assert_eq!(std::fs::read_to_string(&existing).unwrap(), "keep");
}
