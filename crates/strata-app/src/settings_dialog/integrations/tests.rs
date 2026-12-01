// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::i18n::tr;
use strata_desktop::{
    services::{
        integration_catalog::{Entry, RequirementResult, parse},
        package_manager::PackageManager,
    },
    settings::TextSize,
};

use super::{Checker, Source, catalog};
use crate::{
    clipboard,
    host::offscreen::Offscreen,
    settings_dialog::{
        responsive::ResponsiveLayout,
        tests::{click, has_state, node_bounds, press, resize_window},
    },
    shell,
    test_support::{
        PATIENCE, hosted,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::integrations::tests";

fn entry_with_description(
    id: &str,
    name: &str,
    description: &str,
    category: &str,
    script: &[u8],
) -> Entry {
    let manifest = format!(
        r#"
schema_version = 1
id = "{id}"
name = "{name}"
description = {description:?}
category = "{category}"
maintainer = "octocat"
runtime = "sh"
entry = "provider.sh"

[[requirements]]
command = "example-daemon"
packages = {{ pacman = "example-pkg" }}
"#
    );
    let files = [
        ("catalog.toml", manifest.into_bytes()),
        ("provider.sh", script.to_vec()),
    ]
    .into_iter()
    .map(|(name, bytes)| (name.to_owned(), bytes))
    .collect();
    parse(id, files).expect("valid entry")
}

fn entry(id: &str, name: &str, category: &str, script: &[u8]) -> Entry {
    entry_with_description(
        id,
        name,
        &format!("Share links for {name}."),
        category,
        script,
    )
}

fn example(script: &[u8]) -> Entry {
    entry("example", "Example Cloud", "cloud", script)
}

fn checker(checks: &Arc<AtomicUsize>) -> Checker {
    let checks = Arc::clone(checks);
    Arc::new(move |entry| {
        checks.fetch_add(1, Ordering::SeqCst);
        entry
            .requirements()
            .into_iter()
            .map(|requirement| RequirementResult {
                satisfied: requirement.command.as_deref() == Some("sh"),
                requirement,
            })
            .collect()
    })
}

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|node| node["key"] == key)
        .into_iter()
        .next()
}

fn open_integrations(host: &mut Offscreen) {
    click(host, "header-settings");
    click(host, "settings-nav-integrations");
}

fn revisit_integrations(host: &mut Offscreen) {
    click(host, "settings-nav-general");
    click(host, "settings-nav-integrations");
}

#[test]
fn catalog_installs_toggles_updates_removes_and_discovers_manual_integrations() {
    hosted(
        MODULE,
        "catalog_installs_toggles_updates_removes_and_discovers_manual_integrations",
        |mut host| {
            let config = tempfile::tempdir().expect("config");
            let root = config.path().join("strata/providers");
            let catalog = Arc::new(Mutex::new(vec![example(b"#!/bin/sh\ncat\n")]));
            let reloads = Rc::new(Cell::new(0usize));
            let checks = Arc::new(AtomicUsize::new(0));

            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new({
                    let catalog = Arc::clone(&catalog);
                    move || catalog.lock().expect("catalog").clone()
                }),
                root: Some(root.clone()),
                check: checker(&checks),
                detect_manager: Arc::new(|| Some(PackageManager::Pacman)),
                reload: Some(Rc::new({
                    let reloads = Rc::clone(&reloads);
                    move |_| reloads.set(reloads.get() + 1)
                })),
                open_folder: None,
            };

            open_integrations(&mut host);
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .settings_dialog
                        .integrations
                        .requirements
                        .contains_key("example")
                }),
                "catalog and requirements probed off-thread"
            );
            idle(&mut host);

            let tree = host.tree();
            assert!(find_by_key(&tree, "integration-example-card").is_some());
            assert!(find_by_key(&tree, "integration-example-install").is_some());
            assert!(
                find_by_key(&tree, "integration-example").is_none(),
                "nothing is listed as installed yet"
            );
            let req_toggle =
                find_by_key(&tree, "integration-example-requirements").expect("requirements");
            assert_eq!(
                view::text(req_toggle, "description"),
                tr("Some requirements are missing.")
            );
            assert_eq!(reloads.get(), 0, "no reload before a change");

            // Expand requirements, verify chips and copyable install command feedback timer.
            click(&mut host, "integration-example-requirements");
            let tree = host.tree();
            assert!(find_by_key(&tree, "integration-example-requirements-details").is_some());
            let copy_btn =
                find_by_key(&tree, "integration-example-copy-cmd-0").expect("copy cmd button");
            assert_eq!(view::text(copy_btn, "name"), tr("Copy install command"));

            click(&mut host, "integration-example-copy-cmd-0");
            assert_eq!(
                clipboard::fallback_text(host.app()),
                Some("sudo pacman -S --needed example-pkg")
            );
            let tree = host.tree();
            let copy_btn =
                find_by_key(&tree, "integration-example-copy-cmd-0").expect("copy cmd button");
            assert_eq!(view::text(copy_btn, "name"), tr("Install command copied"));

            host.runtime().frame(0.5);
            idle(&mut host);
            let tree = host.tree();
            let copy_btn =
                find_by_key(&tree, "integration-example-copy-cmd-0").expect("copy cmd button");
            assert_eq!(view::text(copy_btn, "name"), tr("Install command copied"));

            host.runtime().frame(2.0);
            idle(&mut host);
            let tree = host.tree();
            let copy_btn =
                find_by_key(&tree, "integration-example-copy-cmd-0").expect("copy cmd button");
            assert_eq!(view::text(copy_btn, "name"), tr("Copy install command"));

            // Revisiting the page reuses requirement results and keeps requirements expanded.
            revisit_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-example-card").is_some()
            }));
            assert_eq!(
                checks.load(Ordering::SeqCst),
                1,
                "revisiting reuses cached requirements"
            );
            assert!(
                find_by_key(&host.tree(), "integration-example-requirements-details").is_some(),
                "expanded requirements stay open across revisits"
            );

            // Install from catalog.
            click(&mut host, "integration-example-install");
            assert!(
                host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), "integration-example").is_some()
                }),
                "installed row appears"
            );
            idle(&mut host);
            assert!(root.join("example/provider.json").exists());
            assert_eq!(reloads.get(), 1, "install reloads running providers");
            let tree = host.tree();
            assert!(find_by_key(&tree, "integration-example-install").is_none());
            assert!(find_by_key(&tree, "integration-example-installed").is_some());
            assert!(find_by_key(&tree, "integration-example-requirements-details").is_some());
            let origin = find_by_key(&tree, "integration-example-origin").expect("origin");
            assert_eq!(view::text(origin, "name"), tr("Installed via catalog"));

            // Toggle enabled -> disabled -> enabled.
            let switch = find_by_key(&tree, "integration-example-enabled").expect("switch");
            assert!(has_state(switch, "checked"));
            click(&mut host, "integration-example-enabled");
            assert!(host.run_until(PATIENCE, |h| {
                reloads.get() == 2
                    && find_by_key(&h.tree(), "integration-example-enabled")
                        .is_some_and(|n| !has_state(n, "checked"))
            }));
            assert!(root.join("example/disabled").exists());
            click(&mut host, "integration-example-enabled");
            assert!(host.run_until(PATIENCE, |h| {
                reloads.get() == 3
                    && find_by_key(&h.tree(), "integration-example-enabled")
                        .is_some_and(|n| has_state(n, "checked"))
            }));
            assert!(!root.join("example/disabled").exists());

            // Update with local edits requires inline confirmation before replacing.
            *catalog.lock().expect("catalog") = vec![example(b"#!/bin/sh\nexec cat\n")];
            fs::write(root.join("example/provider.sh"), b"edited").expect("edit");
            revisit_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-example-update").is_some()
            }));
            click(&mut host, "integration-example-update");
            assert!(find_by_key(&host.tree(), "integration-example-confirm").is_some());
            assert_eq!(
                fs::read(root.join("example/provider.sh")).expect("script"),
                b"edited",
                "local edit is confirmed before replacing"
            );
            click(&mut host, "integration-example-cancel");
            assert!(find_by_key(&host.tree(), "integration-example-confirm").is_none());
            click(&mut host, "integration-example-update");
            click(&mut host, "integration-example-confirm");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-example").is_some()
                    && find_by_key(&h.tree(), "integration-example-update").is_none()
            }));
            assert_eq!(
                fs::read(root.join("example/provider.sh")).expect("script"),
                b"#!/bin/sh\nexec cat\n"
            );

            // Remove unmodified catalog integration immediately.
            click(&mut host, "integration-example-remove");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-example-install").is_some()
            }));
            assert!(find_by_key(&host.tree(), "integration-example").is_none());
            assert!(!root.join("example").exists());

            // Manual installation appears on Refresh and confirms before removal.
            fs::create_dir_all(root.join("handmade")).expect("manual provider");
            fs::write(
                root.join("handmade/provider.json"),
                br#"{"version":1,"id":"handmade","name":"Handmade","command":["/bin/sh"]}"#,
            )
            .expect("manifest");
            let before_reloads = reloads.get();
            click(&mut host, "integrations-refresh");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-handmade").is_some()
                    && checks.load(Ordering::SeqCst) == 2
            }));
            assert_eq!(reloads.get(), before_reloads + 1);
            let tree = host.tree();
            let origin = find_by_key(&tree, "integration-handmade-origin").expect("manual origin");
            assert_eq!(view::text(origin, "name"), tr("Manually installed"));
            click(&mut host, "integration-handmade-remove");
            assert!(find_by_key(&host.tree(), "integration-handmade-confirm").is_some());
            assert!(root.join("handmade").exists());
            click(&mut host, "integration-handmade-confirm");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-handmade").is_none()
            }));
            assert!(!root.join("handmade").exists());
        },
    );
}

#[test]
fn category_filters_and_empty_catalog() {
    hosted(MODULE, "category_filters_and_empty_catalog", |mut host| {
        let config = tempfile::tempdir().expect("config");
        let root = config.path().join("providers");
        let checks = Arc::new(AtomicUsize::new(0));
        let catalog = Arc::new(Mutex::new(vec![
            example(b"#!/bin/sh\n"),
            entry("phone", "Phone Link", "devices", b"#!/bin/sh\n"),
        ]));
        host.app_mut().settings_dialog.integrations.source = Source {
            catalog: Arc::new({
                let catalog = Arc::clone(&catalog);
                move || catalog.lock().expect("catalog").clone()
            }),
            root: Some(root),
            check: checker(&checks),
            detect_manager: Arc::new(|| None),
            reload: Some(Rc::new(|_| {})),
            open_folder: None,
        };

        open_integrations(&mut host);
        assert!(host.run_until(PATIENCE, |h| {
            let tree = h.tree();
            find_by_key(&tree, "integration-example-card").is_some()
                && find_by_key(&tree, "integration-phone-card").is_some()
        }));
        assert!(find_by_key(&host.tree(), "integrations-filters").is_some());

        click(&mut host, "integration-filter-devices");
        let tree = host.tree();
        assert!(find_by_key(&tree, "integration-phone-card").is_some());
        assert!(find_by_key(&tree, "integration-example-card").is_none());

        click(&mut host, "integration-filter-all");
        let tree = host.tree();
        assert!(find_by_key(&tree, "integration-phone-card").is_some());
        assert!(find_by_key(&tree, "integration-example-card").is_some());

        // Empty catalog explains itself and keeps Refresh available.
        catalog.lock().expect("catalog").clear();
        click(&mut host, "integrations-refresh");
        assert!(host.run_until(PATIENCE, |h| {
            find_by_key(&h.tree(), "integrations-empty").is_some()
        }));
        let tree = host.tree();
        let empty = find_by_key(&tree, "integrations-empty").expect("empty label");
        assert_eq!(
            view::text(empty, "name"),
            tr("No integrations are bundled with this build.")
        );
        assert!(find_by_key(&tree, "integrations-refresh").is_some());
        assert!(find_by_key(&tree, "integrations-filters").is_none());
    });
}

#[test]
fn open_folder_closes_settings_and_navigates_to_providers_root() {
    hosted(
        MODULE,
        "open_folder_closes_settings_and_navigates_to_providers_root",
        |mut host| {
            let dir = tempfile::tempdir().expect("providers dir");
            let root = dir.path().to_path_buf();
            let opened = Rc::new(Mutex::new(None));
            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new(Vec::new),
                root: Some(root.clone()),
                check: Arc::new(|_| Vec::new()),
                detect_manager: Arc::new(|| None),
                reload: Some(Rc::new(|_| {})),
                open_folder: Some(Rc::new({
                    let opened = Rc::clone(&opened);
                    move |app, path| {
                        crate::settings_dialog::close_settings(app);
                        *opened.lock().expect("opened") = Some(path);
                    }
                })),
            };

            open_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integrations-open-folder").is_some()
            }));
            click(&mut host, "integrations-open-folder");
            assert!(!host.app().settings_dialog.is_open());
            assert_eq!(*opened.lock().expect("opened"), Some(root));
        },
    );
}

#[test]
fn settings_search_reveals_integrations_page() {
    hosted(
        MODULE,
        "settings_search_reveals_integrations_page",
        |mut host| {
            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new(Vec::new),
                root: None,
                check: Arc::new(|_| Vec::new()),
                detect_manager: Arc::new(|| None),
                reload: Some(Rc::new(|_| {})),
                open_folder: None,
            };

            click(&mut host, "header-settings");
            click(&mut host, "settings-search-field");
            for ch in "localsend".chars() {
                press(&mut host, Key::Text(ch.to_string()), Mods::default());
            }
            host.runtime().frame(0.2);
            idle(&mut host);

            assert!(
                find_by_key(&host.tree(), "integrations-refresh").is_some(),
                "searching localsend navigates to and displays the Integrations page"
            );
        },
    );
}

#[test]
fn closing_settings_discards_in_flight_scan_results() {
    hosted(
        MODULE,
        "closing_settings_discards_in_flight_scan_results",
        |mut host| {
            let config = tempfile::tempdir().expect("config");
            let (started_tx, started_rx) = mpsc::channel::<()>();
            let (release_tx, release_rx) = mpsc::channel::<()>();
            let release_rx = Arc::new(Mutex::new(Some(release_rx)));
            let started_tx = Arc::new(Mutex::new(Some(started_tx)));

            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new(move || {
                    if let Some(tx) = started_tx.lock().expect("started").take() {
                        let _ = tx.send(());
                    }
                    if let Some(rx) = release_rx.lock().expect("release").take() {
                        let _ = rx.recv();
                    }
                    vec![example(b"#!/bin/sh\n")]
                }),
                root: Some(config.path().join("providers")),
                check: Arc::new(|_| Vec::new()),
                detect_manager: Arc::new(|| Some(PackageManager::Pacman)),
                reload: Some(Rc::new(|_| {})),
                open_folder: None,
            };

            open_integrations(&mut host);
            started_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("background scan started");
            let old_gen = host.app().settings_dialog.integrations.scan_generation;

            // Close Settings while the off-thread scan is still running.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            assert!(host.app().settings_dialog.integrations.scan_generation > old_gen);

            // Release the stale worker and pump the loop; stale payload must be discarded.
            release_tx.send(()).expect("release worker");
            host.wait(Duration::from_millis(120));
            idle(&mut host);

            let state = &host.app().settings_dialog.integrations;
            assert!(!state.loaded);
            assert!(state.rows.is_empty());
            assert!(state.requirements.is_empty());
        },
    );
}

#[test]
fn stale_mutation_keeps_new_busy_lock_and_refresh_mid_mutation_rescans() {
    hosted(
        MODULE,
        "stale_mutation_keeps_new_busy_lock_and_refresh_mid_mutation_rescans",
        |mut host| {
            let config = tempfile::tempdir().expect("config");
            let root = config.path().join("strata/providers");
            let entry_data = example(b"#!/bin/sh\ncat\n");
            let reloads = Rc::new(Cell::new(0usize));

            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new({
                    let entry_data = entry_data.clone();
                    move || vec![entry_data.clone()]
                }),
                root: Some(root.clone()),
                check: Arc::new(|_| Vec::new()),
                detect_manager: Arc::new(|| None),
                reload: Some(Rc::new({
                    let reloads = Rc::clone(&reloads);
                    move |_| reloads.set(reloads.get() + 1)
                })),
                open_folder: None,
            };

            open_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-example-install").is_some()
            }));

            let (stale_tx, stale_rx) = mpsc::channel::<()>();
            super::probe::run_mutation(host.app_mut(), "example".to_owned(), None, move || {
                let _ = stale_rx.recv();
                Err("stale failure".to_owned())
            });
            let stale_token = host
                .app()
                .settings_dialog
                .integrations
                .busy
                .get("example")
                .copied()
                .expect("stale busy token");

            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            assert!(host.app().settings_dialog.integrations.busy.is_empty());

            click(&mut host, "header-settings");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-example-install").is_some()
            }));
            let (fresh_tx, fresh_rx) = mpsc::channel::<()>();
            super::probe::run_mutation(host.app_mut(), "example".to_owned(), None, move || {
                let _ = fresh_rx.recv();
                Ok(())
            });
            let fresh_token = host
                .app()
                .settings_dialog
                .integrations
                .busy
                .get("example")
                .copied()
                .expect("fresh busy token");
            assert_ne!(fresh_token, stale_token);

            stale_tx.send(()).expect("release stale mutation");
            host.wait(Duration::from_millis(120));
            idle(&mut host);

            let state = &host.app().settings_dialog.integrations;
            assert_eq!(
                state.busy.get("example").copied(),
                Some(fresh_token),
                "stale mutation must not unlock a newer mutation on the same id"
            );
            assert!(
                !state.row_messages.contains_key("example"),
                "stale mutation error must not surface in the newer session"
            );

            fresh_tx.send(()).expect("release fresh mutation");
            assert!(host.run_until(PATIENCE, |h| {
                !h.app()
                    .settings_dialog
                    .integrations
                    .busy
                    .contains_key("example")
            }));

            let (install_tx, install_rx) = mpsc::channel::<()>();
            let install_entry = entry_data.clone();
            let install_root = root.clone();
            super::probe::run_mutation(host.app_mut(), "example".to_owned(), None, move || {
                let _ = install_rx.recv();
                strata_desktop::services::integration_catalog::install(
                    &install_entry,
                    &install_root,
                )
                .map(|_| ())
            });
            let inflight_token = host
                .app()
                .settings_dialog
                .integrations
                .busy
                .get("example")
                .copied()
                .expect("in-flight busy token");

            click(&mut host, "integrations-refresh");
            assert_eq!(
                host.app()
                    .settings_dialog
                    .integrations
                    .busy
                    .get("example")
                    .copied(),
                Some(inflight_token),
                "refresh preserves in-flight mutation busy lock"
            );

            install_tx.send(()).expect("finish in-flight install");
            assert!(
                host.run_until(PATIENCE, |h| {
                    find_by_key(&h.tree(), "integration-example").is_some()
                        && !h
                            .app()
                            .settings_dialog
                            .integrations
                            .busy
                            .contains_key("example")
                }),
                "completing a mutation after mid-flight refresh rescans and unlocks the row"
            );
        },
    );
}

fn focus_key(host: &Offscreen) -> Option<String> {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.focused)
        .and_then(|el| el.key)
}

fn is_focus_visible(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .is_some_and(|el| el.focused && el.focus_visible)
}

fn keyboard_focus(host: &mut Offscreen, key: &str) {
    let target = key.to_owned();
    host.runtime().update(move |_, tx| tx.focus(target, true));
    idle(host);
}

fn write_manual_provider(root: &std::path::Path, id: &str, name: &str) {
    fs::create_dir_all(root.join(id)).expect("manual provider dir");
    fs::write(
        root.join(id).join("provider.json"),
        format!(r#"{{"version":1,"id":"{id}","name":"{name}","command":["/bin/sh"]}}"#),
    )
    .expect("manual manifest");
}

fn verify_update_confirmation_focus(
    host: &mut Offscreen,
    catalog: &Arc<Mutex<Vec<Entry>>>,
    root: &std::path::Path,
) {
    *catalog.lock().expect("catalog") = vec![
        entry("alpha", "Alpha Cloud", "cloud", b"#!/bin/sh\nexec cat\n"),
        entry("beta", "Beta Sync", "devices", b"#!/bin/sh\ncat\n"),
    ];
    fs::write(root.join("alpha/provider.sh"), b"local edit").expect("edit");
    revisit_integrations(host);
    assert!(host.run_until(PATIENCE, |h| {
        find_by_key(&h.tree(), "integration-alpha-update").is_some()
    }));
    keyboard_focus(host, "integration-alpha-update");
    press(host, Key::Enter, Mods::default());
    assert!(find_by_key(&host.tree(), "integration-alpha-confirm").is_some());
    assert_eq!(
        focus_key(host).as_deref(),
        Some("integration-alpha-cancel"),
        "opening Update confirmation focuses Cancel"
    );
    assert!(is_focus_visible(host, "integration-alpha-cancel"));

    press(host, Key::Enter, Mods::default());
    assert!(find_by_key(&host.tree(), "integration-alpha-confirm").is_none());
    assert_eq!(
        host.app().settings_dialog.page,
        crate::settings_dialog::PageId::Integrations,
        "pressing Enter on Cancel stays on Integrations instead of switching to General"
    );
    assert_eq!(
        focus_key(host).as_deref(),
        Some("integration-alpha-update"),
        "cancelling Update confirmation restores focus to Update"
    );
    assert!(is_focus_visible(host, "integration-alpha-update"));

    press(host, Key::Enter, Mods::default());
    press(host, Key::Tab, Mods::default());
    assert_eq!(
        focus_key(host).as_deref(),
        Some("integration-alpha-confirm")
    );
    press(host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |h| {
        find_by_key(&h.tree(), "integration-alpha-update").is_none()
            && focus_key(h).as_deref() == Some("integration-alpha-enabled")
    }));
    assert!(is_focus_visible(host, "integration-alpha-enabled"));
}

fn verify_manual_remove_confirmation_focus(host: &mut Offscreen, root: &std::path::Path) {
    write_manual_provider(root, "handmade", "Handmade");
    click(host, "integrations-refresh");
    assert!(host.run_until(PATIENCE, |h| {
        find_by_key(&h.tree(), "integration-handmade-remove").is_some()
    }));
    keyboard_focus(host, "integration-handmade-remove");
    press(host, Key::Enter, Mods::default());
    assert_eq!(
        focus_key(host).as_deref(),
        Some("integration-handmade-cancel"),
        "opening Remove confirmation focuses Cancel"
    );
    assert!(is_focus_visible(host, "integration-handmade-cancel"));

    press(host, Key::Enter, Mods::default());
    assert!(find_by_key(&host.tree(), "integration-handmade-confirm").is_none());
    assert_eq!(
        focus_key(host).as_deref(),
        Some("integration-handmade-remove"),
        "cancelling Remove confirmation restores focus to Remove"
    );
    assert!(is_focus_visible(host, "integration-handmade-remove"));

    press(host, Key::Enter, Mods::default());
    press(host, Key::Tab, Mods::default());
    assert_eq!(
        focus_key(host).as_deref(),
        Some("integration-handmade-confirm")
    );
    press(host, Key::Enter, Mods::default());
    assert!(host.run_until(PATIENCE, |h| {
        find_by_key(&h.tree(), "integration-handmade").is_none()
            && focus_key(h).as_deref() == Some("integrations-refresh")
    }));
    assert!(is_focus_visible(host, "integrations-refresh"));
}

#[test]
fn mutations_and_confirmations_preserve_in_page_focus() {
    hosted(
        MODULE,
        "mutations_and_confirmations_preserve_in_page_focus",
        |mut host| {
            let config = tempfile::tempdir().expect("config");
            let root = config.path().join("strata/providers");
            let catalog = Arc::new(Mutex::new(vec![
                entry("alpha", "Alpha Cloud", "cloud", b"#!/bin/sh\ncat\n"),
                entry("beta", "Beta Sync", "devices", b"#!/bin/sh\ncat\n"),
            ]));
            let reloads = Rc::new(Cell::new(0usize));

            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new({
                    let catalog = Arc::clone(&catalog);
                    move || catalog.lock().expect("catalog").clone()
                }),
                root: Some(root.clone()),
                check: Arc::new(|_| Vec::new()),
                detect_manager: Arc::new(|| None),
                reload: Some(Rc::new({
                    let reloads = Rc::clone(&reloads);
                    move |_| reloads.set(reloads.get() + 1)
                })),
                open_folder: None,
            };

            // Opening Settings on a non-General page focuses that page's nav button.
            open_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-alpha-install").is_some()
            }));
            press(&mut host, Key::Escape, Mods::default());
            press(
                &mut host,
                Key::Text(",".into()),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-alpha-install").is_some()
            }));
            idle(&mut host);
            assert_eq!(
                focus_key(&host).as_deref(),
                Some("settings-nav-integrations"),
                "reopening Settings on Integrations focuses its nav button"
            );

            // Install moves focus to the newly installed integration's Enabled switch.
            click(&mut host, "integration-alpha-install");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-alpha-enabled").is_some()
                    && focus_key(h).as_deref() == Some("integration-alpha-enabled")
            }));
            click(&mut host, "integration-beta-install");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-beta-enabled").is_some()
                    && focus_key(h).as_deref() == Some("integration-beta-enabled")
            }));

            // Pointer toggle restores focus to the switch without flashing a focus ring.
            click(&mut host, "integration-alpha-enabled");
            assert!(host.run_until(PATIENCE, |h| {
                reloads.get() == 3
                    && find_by_key(&h.tree(), "integration-alpha-enabled")
                        .is_some_and(|n| !has_state(n, "checked"))
                    && focus_key(h).as_deref() == Some("integration-alpha-enabled")
            }));
            assert!(
                !is_focus_visible(&host, "integration-alpha-enabled"),
                "pointer toggle does not flash a keyboard focus ring"
            );

            // Keyboard toggle restores focus to the switch with the focus ring preserved.
            keyboard_focus(&mut host, "integration-alpha-enabled");
            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                reloads.get() == 4
                    && find_by_key(&h.tree(), "integration-alpha-enabled")
                        .is_some_and(|n| has_state(n, "checked"))
                    && focus_key(h).as_deref() == Some("integration-alpha-enabled")
            }));
            assert!(
                is_focus_visible(&host, "integration-alpha-enabled"),
                "keyboard toggle preserves the visible focus ring"
            );

            // Failed toggle restores focus to the switch alongside the row error message.
            fs::create_dir(root.join("alpha/disabled")).expect("blocking directory");
            keyboard_focus(&mut host, "integration-alpha-enabled");
            press(&mut host, Key::Text(" ".into()), Mods::default());
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-alpha-message").is_some()
                    && focus_key(h).as_deref() == Some("integration-alpha-enabled")
            }));
            assert!(is_focus_visible(&host, "integration-alpha-enabled"));
            fs::remove_dir(root.join("alpha/disabled")).expect("cleanup blocking directory");

            verify_update_confirmation_focus(&mut host, &catalog, &root);

            // Removing one installed row moves focus to the remaining installed row's switch.
            click(&mut host, "integration-alpha-remove");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-alpha").is_none()
                    && focus_key(h).as_deref() == Some("integration-beta-enabled")
            }));

            // Removing the last catalog row moves focus to its catalog Install button.
            click(&mut host, "integration-beta-remove");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-beta").is_none()
                    && focus_key(h).as_deref() == Some("integration-beta-install")
            }));

            verify_manual_remove_confirmation_focus(&mut host, &root);
        },
    );
}

#[test]
fn async_mutation_does_not_yank_to_general_or_steal_moved_focus() {
    hosted(
        MODULE,
        "async_mutation_does_not_yank_to_general_or_steal_moved_focus",
        |mut host| {
            let config = tempfile::tempdir().expect("config");
            let root = config.path().join("strata/providers");
            let entry_data = entry("alpha", "Alpha Cloud", "cloud", b"#!/bin/sh\ncat\n");
            strata_desktop::services::integration_catalog::install(&entry_data, &root)
                .expect("preinstall alpha");

            struct ScanGate {
                started: mpsc::Sender<()>,
                release: mpsc::Receiver<()>,
            }
            let gate: Arc<Mutex<Option<ScanGate>>> = Arc::new(Mutex::new(None));

            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new({
                    let entry_data = entry_data.clone();
                    let gate = Arc::clone(&gate);
                    move || {
                        if let Some(pair) = gate.lock().expect("gate").take() {
                            let _ = pair.started.send(());
                            glib::MainContext::default().wakeup();
                            let _ = pair.release.recv();
                        }
                        vec![entry_data.clone()]
                    }
                }),
                root: Some(root.clone()),
                check: Arc::new(|_| Vec::new()),
                detect_manager: Arc::new(|| None),
                reload: Some(Rc::new(|_| {})),
                open_folder: None,
            };

            open_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-alpha-enabled").is_some()
            }));

            // Gate the post-toggle rescan and move focus to Settings search while it runs.
            let (started_tx, started_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            *gate.lock().expect("gate") = Some(ScanGate {
                started: started_tx,
                release: release_rx,
            });

            click(&mut host, "integration-alpha-enabled");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .settings_dialog
                        .integrations
                        .pending_focus
                        .as_ref()
                        .and_then(|p| p.await_scan)
                        .is_some()
                }),
                "first toggle finished and started post-toggle rescan"
            );
            idle(&mut host);
            assert!(
                host.run_until(PATIENCE, |_| started_rx.try_recv().is_ok()),
                "post-toggle scan started"
            );
            assert_ne!(
                focus_key(&host).as_deref(),
                Some("settings-nav-general"),
                "in-flight mutation never yanks focus to General"
            );

            click(&mut host, "settings-search-field");
            assert_eq!(focus_key(&host).as_deref(), Some("settings-search-field"));

            release_tx.send(()).expect("release post-toggle scan");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-alpha-enabled")
                    .is_some_and(|n| !has_state(n, "checked"))
            }));
            idle(&mut host);
            assert_eq!(
                focus_key(&host).as_deref(),
                Some("settings-search-field"),
                "settling scan must not steal focus the user moved elsewhere"
            );

            // Gate another toggle and navigate to General before the scan settles.
            let (started_tx, started_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            *gate.lock().expect("gate") = Some(ScanGate {
                started: started_tx,
                release: release_rx,
            });

            click(&mut host, "integration-alpha-enabled");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .settings_dialog
                        .integrations
                        .pending_focus
                        .as_ref()
                        .and_then(|p| p.await_scan)
                        .is_some()
                }),
                "second toggle finished and started post-toggle rescan"
            );
            idle(&mut host);
            assert!(
                host.run_until(PATIENCE, |_| started_rx.try_recv().is_ok()),
                "second post-toggle scan started"
            );
            click(&mut host, "settings-nav-general");
            assert_eq!(
                host.app().settings_dialog.page,
                crate::settings_dialog::PageId::General
            );
            assert_eq!(focus_key(&host).as_deref(), Some("settings-nav-general"));

            release_tx.send(()).expect("release second scan");
            assert!(
                host.run_until(PATIENCE, |h| {
                    h.app()
                        .settings_dialog
                        .integrations
                        .rows
                        .first()
                        .is_some_and(|r| r.enabled)
                }),
                "second scan applied after navigating away"
            );
            idle(&mut host);
            assert_eq!(
                host.app().settings_dialog.page,
                crate::settings_dialog::PageId::General
            );
            assert_eq!(
                focus_key(&host).as_deref(),
                Some("settings-nav-general"),
                "settling scan must not steal focus after switching away from Integrations"
            );
        },
    );
}

fn write_menu_provider(root: &std::path::Path, id: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let dir = root.join(id);
    fs::create_dir_all(&dir).expect("provider dir");
    let script = r#"import json, sys
for line in sys.stdin:
    req = json.loads(line)
    if req.get("method") == "menu":
        reply = {"version": 1, "id": req["id"], "actions": [{"id": "old-act", "label": "Old Cloud Action"}]}
    else:
        reply = {"version": 1, "id": req["id"], "decorations": []}
    sys.stdout.write(json.dumps(reply) + "\n")
    sys.stdout.flush()
"#;
    let manifest_path = dir.join("provider.json");
    let manifest = serde_json::json!({
        "version": 1,
        "id": id,
        "name": "Old Cloud",
        "command": ["/usr/bin/python3", "-u", "-c", script],
        "icons": {},
    });
    fs::write(&manifest_path, manifest.to_string()).expect("write manifest");
    fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o600)).expect("chmod manifest");
    dir
}

#[test]
fn mutation_completing_after_settings_close_redraws_open_context_menu() {
    use strata_components::contract::EntrySource as _;

    hosted(
        MODULE,
        "mutation_completing_after_settings_close_redraws_open_context_menu",
        |mut host| {
            let folder = crate::test_support::fixture();
            let providers_root =
                strata_fs::services::file_providers::config_root().expect("isolated root");
            let provider_dir = write_menu_provider(&providers_root, "oldcloud");

            let todo_loc = strata_core::model::Location::local(folder.path().join("todo.txt"));
            host.app()
                .open(strata_core::model::Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().columns.listing(0).is_some_and(|c| !c.is_empty())
            }));
            idle(&mut host);
            let todo_id = crate::shell::known_id(host.app(), &todo_loc).expect("todo.txt id");

            // Start an Integrations mutation while Settings is open, then close Settings before
            // completion so `finish_mutation` runs with `owned == false` and `show_in_page == false`.
            open_integrations(&mut host);
            let (release_tx, release_rx) = mpsc::channel::<()>();
            super::probe::run_mutation(host.app_mut(), "oldcloud".to_owned(), None, move || {
                let _ = release_rx.recv();
                fs::remove_dir_all(&provider_dir).map_err(|err| err.to_string())
            });
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().settings_dialog.is_open());
            assert!(host.app().settings_dialog.integrations.busy.is_empty());

            // Open the file context menu in the same window and confirm the provider row is painted.
            let request = crate::menus::Request {
                depth: 0,
                entry: Some(todo_id),
                anchor: strata_components::contract::Rect::new(10.0, 10.0, 0.0, 0.0),
            };
            host.runtime()
                .update(move |app, tx| crate::menus::open(app, request, tx));
            let has_old_item =
                |h: &Offscreen| find_by_key(&h.tree(), "menu-item-provider:0:old-act").is_some();
            assert!(host.run_until(PATIENCE, has_old_item));

            // Completing the mutation removing the last provider must rebuild the painted menu
            // immediately so the stale provider row disappears from the rendered element tree.
            release_tx.send(()).expect("release mutation");
            assert!(
                host.run_until(PATIENCE, |h| !has_old_item(h)),
                "completing a reload mutation after closing Settings must redraw the open context menu"
            );
            assert!(host.app().menu.state.is_open());
        },
    );
}

fn seed_stray_provider_entries(config: &std::path::Path, root: &std::path::Path) {
    use std::os::unix::fs::{PermissionsExt, symlink};

    fs::create_dir_all(root).expect("providers root");
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).expect("root perms");
    let target_file = config.join("target-file");
    let target_dir = config.join("target-dir");
    fs::write(&target_file, b"stray target").expect("target file");
    write_manual_provider(config, "target-dir", "Linked Dir");
    fs::write(root.join("strayfile"), b"not a directory").expect("stray regular file");
    symlink(&target_file, root.join("linkfile")).expect("symlink to file");
    symlink(&target_dir, root.join("linkdir")).expect("symlink to dir");
    fs::write(root.join("example"), b"catalog slug file").expect("colliding catalog file");
    symlink(&target_dir, root.join("linked")).expect("colliding catalog symlink");
    write_manual_provider(root, "handmade", "Handmade");
}

#[test]
fn stray_files_and_symlinks_in_providers_are_ignored_in_installed_list() {
    hosted(
        MODULE,
        "stray_files_and_symlinks_in_providers_are_ignored_in_installed_list",
        |mut host| {
            let config = tempfile::tempdir().expect("config");
            let root = config.path().join("strata/providers");
            seed_stray_provider_entries(config.path(), &root);
            let reloads = Rc::new(Cell::new(0usize));

            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new(|| {
                    vec![
                        example(b"#!/bin/sh\ncat\n"),
                        entry("linked", "Linked Sync", "devices", b"#!/bin/sh\ncat\n"),
                    ]
                }),
                root: Some(root.clone()),
                check: Arc::new(|_| Vec::new()),
                detect_manager: Arc::new(|| None),
                reload: Some(Rc::new({
                    let reloads = Rc::clone(&reloads);
                    move |_| reloads.set(reloads.get() + 1)
                })),
                open_folder: None,
            };

            open_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                let tree = h.tree();
                find_by_key(&tree, "integration-handmade").is_some()
                    && find_by_key(&tree, "integration-example-install").is_some()
                    && find_by_key(&tree, "integration-linked-install").is_some()
            }));
            idle(&mut host);

            let tree = host.tree();
            for ignored in ["strayfile", "linkfile", "linkdir", "example", "linked"] {
                assert!(
                    find_by_key(&tree, &format!("integration-{ignored}")).is_none(),
                    "{ignored} must not appear in INSTALLED"
                );
                assert!(
                    find_by_key(&tree, &format!("integration-{ignored}-enabled")).is_none(),
                    "{ignored} must not expose an Enabled switch"
                );
            }

            // Installing onto a colliding regular file or symlink reports the path error on the
            // catalog card without touching the symlink target.
            click(&mut host, "integration-example-install");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-example-card-message")
                    .is_some_and(|node| view::text(node, "name").contains("is not a folder"))
            }));
            click(&mut host, "integration-linked-install");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-linked-card-message")
                    .is_some_and(|node| view::text(node, "name").contains("is a symbolic link"))
            }));
            assert!(config.path().join("target-dir/provider.json").exists());

            // Real manual provider directories still appear in INSTALLED with a working toggle.
            let tree = host.tree();
            let switch = find_by_key(&tree, "integration-handmade-enabled").expect("manual switch");
            assert!(has_state(switch, "checked"));
            click(&mut host, "integration-handmade-enabled");
            assert!(host.run_until(PATIENCE, |h| {
                reloads.get() == 1
                    && find_by_key(&h.tree(), "integration-handmade-enabled")
                        .is_some_and(|node| !has_state(node, "checked"))
            }));
            assert!(root.join("handmade/disabled").exists());
            assert!(find_by_key(&host.tree(), "integration-handmade-message").is_none());

            click(&mut host, "integration-handmade-enabled");
            assert!(host.run_until(PATIENCE, |h| {
                reloads.get() == 2
                    && find_by_key(&h.tree(), "integration-handmade-enabled")
                        .is_some_and(|node| has_state(node, "checked"))
            }));
            assert!(!root.join("handmade/disabled").exists());
        },
    );
}

fn card_bounds(tree: &Value, id: &str) -> [f32; 4] {
    node_bounds(tree, &format!("integration-{id}-card")).expect("catalog card bounds")
}

fn label_bounds(node: &Value, expected_name: &str) -> [f32; 4] {
    let found = view::all(node, &|n| n["name"] == expected_name)
        .into_iter()
        .next()
        .expect("card label");
    let b = &found["bounds"];
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    [
        b[0].as_f64().expect("x") as f32,
        b[1].as_f64().expect("y") as f32,
        b[2].as_f64().expect("w") as f32,
        b[3].as_f64().expect("h") as f32,
    ]
}

fn set_text_size(host: &mut Offscreen, pixels: u32) {
    host.runtime().update(move |app, tx| {
        shell::saved(app).change(|s| s.text_size = TextSize::new(pixels));
        shell::follow_look_tx(app, tx);
    });
    idle(host);
}

#[test]
fn catalog_grid_columns_and_card_stacking_scale_with_text_size() {
    let margin = 24.0;

    // Default desktop text sizes at 1200 px keep a 2-column grid with inline Install actions.
    for size in [TextSize::DEFAULT, TextSize::new(14)] {
        let layout = ResponsiveLayout::from_dimensions(Some(1200), margin, size, 1.0);
        let cols = catalog::grid_columns(layout, 4);
        assert_eq!(cols, 2, "normal desktop {size:?} keeps 2 columns");
        assert!(
            !catalog::card_stacks_action(layout, cols),
            "normal desktop {size:?} keeps card action inline"
        );
    }

    // Small text never shrinks the column floor below MIN_COLUMN_WIDTH into 3 cramped columns.
    let small = ResponsiveLayout::from_dimensions(Some(1200), margin, TextSize::new(8), 1.0);
    assert_eq!(catalog::grid_columns(small, 4), 2);

    // At text_size=24 in 1200 px, compact_nav opens the rail, but scaled columns drop to 1
    // instead of squeezing 3 narrow ribbons across the dialog.
    let large = ResponsiveLayout::from_dimensions(Some(1200), margin, TextSize::new(24), 1.0);
    assert!(large.compact_nav);
    assert!(!large.narrow_controls);
    let large_cols = catalog::grid_columns(large, 4);
    assert_eq!(large_cols, 1);
    assert!(!catalog::card_stacks_action(large, large_cols));

    // At 1.5x desktop text_scale or text_size=20 in 1200 px, 2 columns fit and individual cards
    // are narrow enough in scaled units to stack their action button even while dialog-wide
    // narrow_controls remains false.
    for (size, desktop_scale) in [(TextSize::DEFAULT, 1.5), (TextSize::new(20), 1.0)] {
        let scaled = ResponsiveLayout::from_dimensions(Some(1200), margin, size, desktop_scale);
        assert!(!scaled.narrow_controls);
        let cols = catalog::grid_columns(scaled, 4);
        assert_eq!(cols, 2);
        assert!(
            catalog::card_stacks_action(scaled, cols),
            "narrow scaled card stacks action independently of dialog narrow_controls"
        );
    }

    // At 800 px and default text size, 2 side-by-side cards stack their action, while filtering
    // down to a single full-width card keeps its action inline.
    let compact = ResponsiveLayout::from_dimensions(Some(800), margin, TextSize::DEFAULT, 1.0);
    assert!(!compact.narrow_controls);
    assert_eq!(catalog::grid_columns(compact, 4), 2);
    assert!(catalog::card_stacks_action(compact, 2));
    assert_eq!(catalog::grid_columns(compact, 1), 1);
    assert!(!catalog::card_stacks_action(compact, 1));
}

#[test]
fn catalog_grid_reflows_columns_and_stacks_card_actions_live() {
    hosted(
        MODULE,
        "catalog_grid_reflows_columns_and_stacks_card_actions_live",
        |mut host| {
            let config = tempfile::tempdir().expect("config");
            let root = config.path().join("strata/providers");
            let catalog_entries = vec![
                entry("alpha", "Alpha Cloud", "cloud", b"#!/bin/sh\ncat\n"),
                entry("beta", "Beta Sync", "devices", b"#!/bin/sh\ncat\n"),
                entry("gamma", "Gamma Drive", "cloud", b"#!/bin/sh\ncat\n"),
                entry("delta", "Delta Share", "other", b"#!/bin/sh\ncat\n"),
            ];
            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new(move || catalog_entries.clone()),
                root: Some(root),
                check: Arc::new(|_| Vec::new()),
                detect_manager: Arc::new(|| None),
                reload: Some(Rc::new(|_| {})),
                open_folder: None,
            };

            resize_window(&mut host, (1200.0, 760.0));
            set_text_size(&mut host, 14);
            open_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                let tree = h.tree();
                find_by_key(&tree, "integration-alpha-card").is_some()
                    && find_by_key(&tree, "integration-delta-card").is_some()
            }));
            idle(&mut host);

            // At text_size=14 in 1200x760: 2 columns (alpha + beta share row 1, gamma on row 2)
            // and the Install button sits inline beside copy rather than stacked below it.
            let tree = host.tree();
            let alpha = card_bounds(&tree, "alpha");
            let beta = card_bounds(&tree, "beta");
            let gamma = card_bounds(&tree, "gamma");
            assert!(
                (alpha[1] - beta[1]).abs() < 1.0 && beta[0] > alpha[0],
                "text_size=14 places first two cards side-by-side in row 1"
            );
            assert!(
                gamma[1] > alpha[1] && (gamma[0] - alpha[0]).abs() < 1.0,
                "text_size=14 wraps third card to row 2 in column 1"
            );
            let alpha_node = find_by_key(&tree, "integration-alpha-card").expect("alpha card");
            let desc = label_bounds(alpha_node, "Share links for Alpha Cloud.");
            let install =
                node_bounds(&tree, "integration-alpha-install").expect("alpha install bounds");
            assert!(
                install[0] >= desc[0] + desc[2] && install[1] < desc[1] + desc[3],
                "text_size=14 keeps Install button inline to the right of card copy"
            );

            // Switching live to text_size=24 drops the grid to a single column instead of 3.
            set_text_size(&mut host, 24);
            let tree = host.tree();
            let alpha = card_bounds(&tree, "alpha");
            let beta = card_bounds(&tree, "beta");
            let gamma = card_bounds(&tree, "gamma");
            assert!(
                (alpha[0] - beta[0]).abs() < 1.0
                    && (beta[0] - gamma[0]).abs() < 1.0
                    && beta[1] > alpha[1]
                    && gamma[1] > beta[1],
                "text_size=24 reflows catalog into a single vertical column"
            );

            // At text_size=20 in 1200x760, dialog narrow_controls is still false and 2 columns fit,
            // yet each card stacks its Install button below copy to preserve readable copy width.
            set_text_size(&mut host, 20);
            assert!(!ResponsiveLayout::for_app(host.app()).narrow_controls);
            let tree = host.tree();
            let alpha = card_bounds(&tree, "alpha");
            let beta = card_bounds(&tree, "beta");
            let gamma = card_bounds(&tree, "gamma");
            assert!(
                (alpha[1] - beta[1]).abs() < 1.0 && beta[0] > alpha[0] && gamma[1] > alpha[1],
                "text_size=20 keeps 2 columns across 1200x760"
            );
            let alpha_node = find_by_key(&tree, "integration-alpha-card").expect("alpha card");
            let desc = label_bounds(alpha_node, "Share links for Alpha Cloud.");
            let install =
                node_bounds(&tree, "integration-alpha-install").expect("alpha install bounds");
            assert!(
                install[1] >= desc[1] + desc[3],
                "narrow scaled card stacks Install button below card copy"
            );
        },
    );
}

fn visible_text_under(host: &Offscreen, key: &str) -> String {
    let elements = host.elements();
    let container = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected element keyed {key:?}"));
    let prefix = format!("{}/", container.path);
    elements
        .iter()
        .find_map(|el| {
            (!el.exiting && el.path.starts_with(&prefix))
                .then_some(el.text.as_deref())
                .flatten()
        })
        .unwrap_or_else(|| panic!("expected visible text child under {key:?}"))
        .to_owned()
}

#[test]
fn requirements_toggle_keeps_accessible_name_aligned_with_visible_label() {
    hosted(
        MODULE,
        "requirements_toggle_keeps_accessible_name_aligned_with_visible_label",
        |mut host| {
            let config = tempfile::tempdir().expect("config");
            let root = config.path().join("strata/providers");
            let checks = Arc::new(AtomicUsize::new(0));
            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new(|| vec![example(b"#!/bin/sh\ncat\n")]),
                root: Some(root),
                check: checker(&checks),
                detect_manager: Arc::new(|| Some(PackageManager::Pacman)),
                reload: Some(Rc::new(|_| {})),
                open_folder: None,
            };

            open_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-example-requirements").is_some()
            }));
            idle(&mut host);

            let collapsed_visible = tr("Requirements");
            let collapsed_name =
                rust_i18n::t!("Requirements for %{name}", name = "Example Cloud").into_owned();
            let expanded_visible = tr("Hide requirements");
            let expanded_name =
                rust_i18n::t!("Hide requirements for %{name}", name = "Example Cloud").into_owned();

            // Collapsed initially.
            let tree = host.tree();
            let toggle =
                find_by_key(&tree, "integration-example-requirements").expect("requirements");
            assert!(!has_state(toggle, "expanded"));
            assert!(find_by_key(&tree, "integration-example-requirements-details").is_none());
            assert_eq!(
                visible_text_under(&host, "integration-example-requirements"),
                collapsed_visible
            );
            assert_eq!(view::text(toggle, "name"), collapsed_name);
            assert!(view::text(toggle, "name").contains(&collapsed_visible));

            // Expanded: visible text and AccessKit name both switch to "Hide requirements".
            click(&mut host, "integration-example-requirements");
            let tree = host.tree();
            let toggle =
                find_by_key(&tree, "integration-example-requirements").expect("requirements");
            assert!(has_state(toggle, "expanded"));
            assert!(find_by_key(&tree, "integration-example-requirements-details").is_some());
            assert_eq!(
                visible_text_under(&host, "integration-example-requirements"),
                expanded_visible
            );
            assert_eq!(view::text(toggle, "name"), expanded_name);
            assert!(view::text(toggle, "name").contains(&expanded_visible));

            // Collapsing restores both visible text and AccessKit name.
            click(&mut host, "integration-example-requirements");
            let tree = host.tree();
            let toggle =
                find_by_key(&tree, "integration-example-requirements").expect("requirements");
            assert!(!has_state(toggle, "expanded"));
            assert!(find_by_key(&tree, "integration-example-requirements-details").is_none());
            assert_eq!(
                visible_text_under(&host, "integration-example-requirements"),
                collapsed_visible
            );
            assert_eq!(view::text(toggle, "name"), collapsed_name);
        },
    );
}

fn element_by_key(host: &Offscreen, key: &str) -> rune::ElementInfo {
    host.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected element keyed {key:?}"))
}

fn assert_catalog_descriptions_clamped(host: &Offscreen, short_desc: &str, long_desc: &str) -> f32 {
    let short_card = element_by_key(host, "integration-short-card");
    let long_card = element_by_key(host, "integration-long-card");
    let token_card = element_by_key(host, "integration-token-card");
    let short_el = element_by_key(host, "integration-short-description");
    let long_el = element_by_key(host, "integration-long-description");
    let token_el = element_by_key(host, "integration-token-description");

    let one_line_h = short_el.rect[3];
    assert!(one_line_h > 0.0, "short description has positive height");
    assert!(short_el.wrap && short_el.truncate && !short_el.text_cut);
    assert_eq!(short_el.label.as_deref(), Some(short_desc));

    assert!(
        long_el.wrap && long_el.truncate && long_el.text_cut,
        "long description must wrap and elide when exceeding two lines"
    );
    assert!(
        long_el.rect[3] > one_line_h * 1.5 && long_el.rect[3] <= one_line_h * 2.0 + 1.0,
        "long description height {:.1} must span two lines (1-line={one_line_h:.1})",
        long_el.rect[3]
    );
    assert!(
        long_card.rect[3] <= short_card.rect[3] + one_line_h + 2.0,
        "clamped card height {:.1} must not stretch past one extra line over {:.1}",
        long_card.rect[3],
        short_card.rect[3]
    );
    assert_eq!(
        long_el.label.as_deref(),
        Some(long_desc),
        "clamped description preserves the full accessible text"
    );

    assert!(
        token_el.wrap && token_el.truncate && token_el.text_cut,
        "unbroken long token must wrap and elide within two lines"
    );
    assert!(
        token_el.rect[3] <= one_line_h * 2.0 + 1.0,
        "unbroken token height {:.1} exceeded two-line cap (1-line={one_line_h:.1})",
        token_el.rect[3]
    );
    assert!(
        token_el.rect[0] + token_el.rect[2] <= token_card.rect[0] + token_card.rect[2] + 0.5,
        "unbroken token {:?} must stay inside card {:?}",
        token_el.rect,
        token_card.rect
    );
    one_line_h
}

fn assert_inline_notes_unclamped(host: &mut Offscreen, one_line_h: f32) {
    click(host, "integration-short-install");
    assert!(host.run_until(PATIENCE, |h| {
        find_by_key(&h.tree(), "integration-short-card-message").is_some()
    }));
    idle(host);
    let err_el = element_by_key(host, "integration-short-card-message");
    assert!(
        err_el.wrap && !err_el.truncate && !err_el.text_cut,
        "inline error note must wrap without line-clamping"
    );
    assert!(
        err_el.rect[3] > one_line_h * 2.5,
        "long inline error note height {:.1} must expand past 2 lines (1-line={one_line_h:.1})",
        err_el.rect[3]
    );

    click(host, "integration-long-requirements");
    assert!(host.run_until(PATIENCE, |h| {
        find_by_key(&h.tree(), "integration-long-requirements-details").is_some()
    }));
    idle(host);
    let hint_text = tr("Install missing dependencies with:");
    let hint_el = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.label.as_deref() == Some(hint_text.as_str()))
        .expect("expanded requirements install hint note");
    assert!(
        hint_el.wrap && !hint_el.truncate && !hint_el.text_cut,
        "expanded requirements note must remain unclamped"
    );
}

#[test]
fn catalog_card_descriptions_clamp_to_two_lines_while_inline_notes_stay_unclamped() {
    hosted(
        MODULE,
        "catalog_card_descriptions_clamp_to_two_lines_while_inline_notes_stay_unclamped",
        |mut host| {
            let config = tempfile::tempdir().expect("config");
            let root = config
                .path()
                .join("very-long-integration-providers-directory-name-for-error-wrapping")
                .join("nested-subdir-segment-to-ensure-multi-line-error-message-output")
                .join("providers");
            fs::create_dir_all(&root).expect("providers root");
            fs::write(root.join("short"), b"blocking file").expect("colliding file");

            let short_desc = "Sync files quickly.";
            let long_desc = "Synchronize files, folders, and collaborative project workspaces across every desktop, laptop, and phone on your network with automatic conflict detection, bandwidth throttling, version history browsing, and instant shareable links directly from the context menu.";
            let token_desc = format!(
                "https://sync.example.invalid/integrations/{}",
                "unbroken-segment-".repeat(12)
            );
            assert!(long_desc.len() > 240 && long_desc.len() < 400);
            assert!(token_desc.len() > 200 && token_desc.len() < 400);

            let catalog_entries = vec![
                entry_with_description("short", "Short Sync", short_desc, "cloud", b"#!/bin/sh\n"),
                entry_with_description("long", "Long Sync", long_desc, "cloud", b"#!/bin/sh\n"),
                entry_with_description(
                    "token",
                    "Token Sync",
                    &token_desc,
                    "devices",
                    b"#!/bin/sh\n",
                ),
            ];
            let checks = Arc::new(AtomicUsize::new(0));
            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new(move || catalog_entries.clone()),
                root: Some(root),
                check: checker(&checks),
                detect_manager: Arc::new(|| Some(PackageManager::Pacman)),
                reload: Some(Rc::new(|_| {})),
                open_folder: None,
            };

            resize_window(&mut host, (1200.0, 760.0));
            open_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                let tree = h.tree();
                find_by_key(&tree, "integration-short-card").is_some()
                    && find_by_key(&tree, "integration-long-card").is_some()
                    && find_by_key(&tree, "integration-token-card").is_some()
                    && h.app()
                        .settings_dialog
                        .integrations
                        .requirements
                        .contains_key("long")
            }));
            idle(&mut host);

            let one_line_h = assert_catalog_descriptions_clamped(&host, short_desc, long_desc);
            assert_inline_notes_unclamped(&mut host, one_line_h);

            set_text_size(&mut host, 24);
            let short_large = element_by_key(&host, "integration-short-description");
            let long_large = element_by_key(&host, "integration-long-description");
            assert!(long_large.truncate && long_large.text_cut);
            assert!(
                long_large.rect[3] <= short_large.rect[3] * 2.0 + 1.0,
                "text_size=24 long description height {:.1} exceeded two-line cap (1-line={:.1})",
                long_large.rect[3],
                short_large.rect[3]
            );
        },
    );
}

fn assert_row_cards_aligned(host: &Offscreen, left: &str, right: &str, context: &str) {
    let a = element_by_key(host, &format!("integration-{left}-card")).rect;
    let b = element_by_key(host, &format!("integration-{right}-card")).rect;
    let a_req = element_by_key(host, &format!("integration-{left}-requirements")).rect;
    let b_req = element_by_key(host, &format!("integration-{right}-requirements")).rect;
    assert!(
        (a[1] - b[1]).abs() < 1.0 && b[0] > a[0],
        "{context}: cards must sit side-by-side in the same row ({a:?} vs {b:?})"
    );
    assert!(
        (a[3] - b[3]).abs() < 1.0,
        "{context}: sibling cards must share equal height ({:.1} vs {:.1})",
        a[3],
        b[3]
    );
    assert!(
        (a_req[1] - b_req[1]).abs() < 1.0,
        "{context}: collapsed requirements footers must align ({:.1} vs {:.1})",
        a_req[1],
        b_req[1]
    );
    let a_bottom = a[1] + a[3];
    let a_req_bottom = a_req[1] + a_req[3];
    assert!(
        (a_bottom - a_req_bottom).abs() <= 2.0,
        "{context}: requirements footer ({a_req_bottom:.1}) must sit flush at card bottom ({a_bottom:.1})"
    );
}

#[test]
fn catalog_grid_row_siblings_equalize_height_and_align_requirements_footer() {
    hosted(
        MODULE,
        "catalog_grid_row_siblings_equalize_height_and_align_requirements_footer",
        |mut host| {
            let config = tempfile::tempdir().expect("config");
            let root = config.path().join("strata/providers");
            let short_desc = "Send to phone.";
            let long_desc = "Send files and folders to nearby devices over your local network with instant peer discovery and direct transfers.";
            let catalog_entries = vec![
                entry_with_description(
                    "short",
                    "Short Sync",
                    short_desc,
                    "devices",
                    b"#!/bin/sh\n",
                ),
                entry_with_description("long", "Long Sync", long_desc, "devices", b"#!/bin/sh\n"),
                entry_with_description("solo", "Solo Sync", short_desc, "cloud", b"#!/bin/sh\n"),
            ];
            let checks = Arc::new(AtomicUsize::new(0));
            host.app_mut().settings_dialog.integrations.source = Source {
                catalog: Arc::new(move || catalog_entries.clone()),
                root: Some(root),
                check: checker(&checks),
                detect_manager: Arc::new(|| Some(PackageManager::Pacman)),
                reload: Some(Rc::new(|_| {})),
                open_folder: None,
            };

            resize_window(&mut host, (1200.0, 760.0));
            open_integrations(&mut host);
            assert!(host.run_until(PATIENCE, |h| {
                let tree = h.tree();
                find_by_key(&tree, "integration-short-card").is_some()
                    && find_by_key(&tree, "integration-solo-card").is_some()
                    && h.app()
                        .settings_dialog
                        .integrations
                        .requirements
                        .contains_key("long")
            }));
            idle(&mut host);

            let short_desc_h = element_by_key(&host, "integration-short-description").rect[3];
            let long_desc_h = element_by_key(&host, "integration-long-description").rect[3];
            assert!(
                long_desc_h > short_desc_h + 1.0,
                "row siblings must differ in intrinsic description height ({short_desc_h:.1} vs {long_desc_h:.1})"
            );
            assert_row_cards_aligned(&host, "short", "long", "collapsed 2-column row");
            let collapsed_h = element_by_key(&host, "integration-short-card").rect[3];

            // Expanding one card stretches its row sibling cleanly without leaving dead space below
            // the sibling's collapsed Requirements footer, and leaves row 2 compact.
            click(&mut host, "integration-long-requirements");
            assert!(host.run_until(PATIENCE, |h| {
                find_by_key(&h.tree(), "integration-long-requirements-details").is_some()
            }));
            idle(&mut host);
            let expanded_short = element_by_key(&host, "integration-short-card").rect;
            let expanded_long = element_by_key(&host, "integration-long-card").rect;
            let expanded_solo = element_by_key(&host, "integration-solo-card").rect;
            let short_req = element_by_key(&host, "integration-short-requirements").rect;
            assert!(expanded_long[3] > collapsed_h + 10.0);
            assert!((expanded_short[3] - expanded_long[3]).abs() < 1.0);
            assert!(
                ((expanded_short[1] + expanded_short[3]) - (short_req[1] + short_req[3])).abs()
                    <= 2.0,
                "collapsed sibling requirements footer must remain flush at card bottom"
            );
            assert!(
                expanded_solo[3] < expanded_long[3] - 10.0,
                "row 2 card ({:.1}) must not stretch to row 1 expanded height ({:.1})",
                expanded_solo[3],
                expanded_long[3]
            );

            // Collapsing returns row 1 to equal compact height; stacked narrow cards align too.
            click(&mut host, "integration-long-requirements");
            idle(&mut host);
            assert_row_cards_aligned(&host, "short", "long", "re-collapsed row");

            set_text_size(&mut host, 20);
            assert_row_cards_aligned(&host, "short", "long", "stacked 2-column row");
        },
    );
}
