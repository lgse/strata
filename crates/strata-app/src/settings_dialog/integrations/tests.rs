// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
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
use strata_components::contract::EntrySource as _;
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
        PageId,
        responsive::ResponsiveLayout,
        tests::{click, has_state, press, type_text},
    },
    test_support::{
        PATIENCE, hosted,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::integrations::tests";

fn run(name: &str, f: impl FnOnce(Offscreen)) {
    hosted(MODULE, name, f);
}

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn find<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|n| n["key"] == key).into_iter().next()
}

fn has(h: &Offscreen, key: &str) -> bool {
    find(&h.tree(), key).is_some()
}

fn label(h: &Offscreen, key: &str) -> String {
    view::text(find(&h.tree(), key).unwrap(), "name").to_owned()
}

fn entry(id: &str, name: &str, category: &str, script: &[u8]) -> Entry {
    let manifest = format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\ndescription = \"Share links for {name}.\"\ncategory = \"{category}\"\nmaintainer = \"octocat\"\nruntime = \"sh\"\nentry = \"provider.sh\"\n[[requirements]]\ncommand = \"example-daemon\"\npackages = {{ pacman = \"example-pkg\" }}\n"
    );
    parse(
        id,
        [
            ("catalog.toml".into(), manifest.into_bytes()),
            ("provider.sh".into(), script.to_vec()),
        ]
        .into_iter()
        .collect(),
    )
    .unwrap()
}

fn example(script: &[u8]) -> Entry {
    entry("example", "Example Cloud", "cloud", script)
}

fn checker(checks: &Arc<AtomicUsize>) -> Checker {
    let checks = Arc::clone(checks);
    Arc::new(move |e| {
        checks.fetch_add(1, Ordering::SeqCst);
        e.requirements()
            .into_iter()
            .map(|r| RequirementResult {
                satisfied: r.command.as_deref() == Some("sh"),
                requirement: r,
            })
            .collect()
    })
}

fn open_integrations(h: &mut Offscreen) {
    click(h, "header-settings");
    click(h, "settings-nav-integrations");
}

fn revisit(h: &mut Offscreen) {
    click(h, "settings-nav-general");
    click(h, "settings-nav-integrations");
}

fn focus_key(h: &Offscreen) -> Option<String> {
    h.elements()
        .into_iter()
        .find(|e| !e.exiting && e.focused)
        .and_then(|e| e.key)
}

fn focus_visible(h: &Offscreen, key: &str) -> bool {
    h.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .is_some_and(|e| e.focused && e.focus_visible)
}

fn kb_focus(h: &mut Offscreen, key: &str) {
    let target = key.to_owned();
    h.runtime().update(move |_, tx| tx.focus(target, true));
    idle(h);
}

fn write_manual(root: &Path, id: &str, name: &str) {
    fs::create_dir_all(root.join(id)).unwrap();
    fs::write(
        root.join(id).join("provider.json"),
        format!(r#"{{"version":1,"id":"{id}","name":"{name}","command":["/bin/sh"]}}"#),
    )
    .unwrap();
}

fn make_source(
    catalog: Arc<dyn Fn() -> Vec<Entry> + Send + Sync>,
    root: Option<PathBuf>,
    check: Checker,
    pm: Option<PackageManager>,
    reloads: Option<Rc<Cell<usize>>>,
) -> Source {
    Source {
        catalog,
        root,
        check,
        detect_manager: Arc::new(move || pm),
        reload: Some(Rc::new(move |_| {
            if let Some(r) = &reloads {
                r.set(r.get() + 1);
            }
        })),
        open_folder: None,
    }
}

#[test]
fn catalog_installs_toggles_updates_removes_and_discovers_manual_integrations() {
    run(
        "catalog_installs_toggles_updates_removes_and_discovers_manual_integrations",
        |mut host| {
            let cfg = tempfile::tempdir().unwrap();
            let root = cfg.path().join("strata/providers");
            let cat = Arc::new(Mutex::new(vec![example(b"#!/bin/sh\ncat\n")]));
            let reloads = Rc::new(Cell::new(0usize));
            let checks = Arc::new(AtomicUsize::new(0));
            let cat_fn = Arc::clone(&cat);
            host.app_mut().settings_dialog.integrations.source = make_source(
                Arc::new(move || cat_fn.lock().unwrap().clone()),
                Some(root.clone()),
                checker(&checks),
                Some(PackageManager::Pacman),
                Some(Rc::clone(&reloads)),
            );

            open_integrations(&mut host);
            wait(&mut host, |h| {
                h.app()
                    .settings_dialog
                    .integrations
                    .requirements
                    .contains_key("example")
            });
            idle(&mut host);

            // Requirements expander, copy command timer, and cache reuse on revisit.
            let tree = host.tree();
            let req = find(&tree, "integration-example-requirements").unwrap();
            assert!(
                !has_state(req, "expanded")
                    && view::text(req, "description") == tr("Some requirements are missing.")
            );
            click(&mut host, "integration-example-requirements");
            assert!(has_state(
                find(&host.tree(), "integration-example-requirements").unwrap(),
                "expanded"
            ));

            click(&mut host, "integration-example-copy-cmd-0");
            assert_eq!(
                clipboard::fallback_text(host.app()),
                Some("sudo pacman -S --needed example-pkg")
            );
            assert_eq!(
                label(&host, "integration-example-copy-cmd-0"),
                tr("Install command copied")
            );
            host.runtime().frame(2.5);
            idle(&mut host);
            assert_eq!(
                label(&host, "integration-example-copy-cmd-0"),
                tr("Copy install command")
            );

            revisit(&mut host);
            wait(&mut host, |h| has(h, "integration-example-card"));
            assert_eq!(checks.load(Ordering::SeqCst), 1);
            assert!(has(&host, "integration-example-requirements-details"));

            // Install, toggle off/on.
            click(&mut host, "integration-example-install");
            wait(&mut host, |h| has(h, "integration-example"));
            assert!(root.join("example/provider.json").exists() && reloads.get() == 1);
            assert_eq!(
                label(&host, "integration-example-origin"),
                tr("Installed via catalog")
            );

            click(&mut host, "integration-example-enabled");
            wait(&mut host, |_| {
                reloads.get() == 2 && root.join("example/disabled").exists()
            });
            click(&mut host, "integration-example-enabled");
            wait(&mut host, |_| {
                reloads.get() == 3 && !root.join("example/disabled").exists()
            });

            // Update with local edits confirms; cancel keeps edit, confirm overwrites; unmodified removes immediately.
            *cat.lock().unwrap() = vec![example(b"#!/bin/sh\nexec cat\n")];
            fs::write(root.join("example/provider.sh"), b"edited").unwrap();
            revisit(&mut host);
            wait(&mut host, |h| has(h, "integration-example-update"));
            click(&mut host, "integration-example-update");
            assert!(has(&host, "integration-example-confirm"));
            click(&mut host, "integration-example-cancel");
            assert_eq!(
                fs::read(root.join("example/provider.sh")).unwrap(),
                b"edited"
            );
            click(&mut host, "integration-example-update");
            click(&mut host, "integration-example-confirm");
            wait(&mut host, |h| !has(h, "integration-example-update"));
            assert_eq!(
                fs::read(root.join("example/provider.sh")).unwrap(),
                b"#!/bin/sh\nexec cat\n"
            );

            click(&mut host, "integration-example-remove");
            wait(&mut host, |h| has(h, "integration-example-install"));
            assert!(!root.join("example").exists());

            // Manual provider discovered on Refresh and confirms before removal.
            write_manual(&root, "handmade", "Handmade");
            let before = reloads.get();
            click(&mut host, "integrations-refresh");
            wait(&mut host, |h| {
                has(h, "integration-handmade") && checks.load(Ordering::SeqCst) == 2
            });
            assert_eq!(
                (reloads.get(), label(&host, "integration-handmade-origin")),
                (before + 1, tr("Manually installed"))
            );
            click(&mut host, "integration-handmade-remove");
            click(&mut host, "integration-handmade-confirm");
            wait(&mut host, |h| !has(h, "integration-handmade"));
            assert!(!root.join("handmade").exists());
        },
    );
}

#[test]
fn category_filters_empty_catalog_open_folder_and_search() {
    run(
        "category_filters_empty_catalog_open_folder_and_search",
        |mut host| {
            let cfg = tempfile::tempdir().unwrap();
            let root = cfg.path().join("providers");
            let opened = Rc::new(Mutex::new(None));
            let cat = Arc::new(Mutex::new(vec![
                example(b"#!/bin/sh\n"),
                entry("phone", "Phone Link", "devices", b"#!/bin/sh\n"),
            ]));
            let (cat_fn, opened_fn) = (Arc::clone(&cat), Rc::clone(&opened));
            let mut src = make_source(
                Arc::new(move || cat_fn.lock().unwrap().clone()),
                Some(root.clone()),
                checker(&Arc::new(AtomicUsize::new(0))),
                None,
                None,
            );
            src.open_folder = Some(Rc::new(move |a, p| {
                crate::settings_dialog::close_settings(a);
                *opened_fn.lock().unwrap() = Some(p);
            }));
            host.app_mut().settings_dialog.integrations.source = src;

            click(&mut host, "header-settings");
            click(&mut host, "settings-search-field");
            type_text(&mut host, "localsend");
            assert!(has(&host, "integrations-refresh"));
            click(&mut host, "settings-search-clear");

            wait(&mut host, |h| has(h, "integration-phone-card"));
            click(&mut host, "integration-filter-devices");
            assert!(
                has(&host, "integration-phone-card") && !has(&host, "integration-example-card")
            );
            click(&mut host, "integration-filter-all");
            assert!(has(&host, "integration-example-card"));

            cat.lock().unwrap().clear();
            click(&mut host, "integrations-refresh");
            wait(&mut host, |h| has(h, "integrations-empty"));
            assert!(!has(&host, "integrations-filters"));

            click(&mut host, "integrations-open-folder");
            assert!(!host.app().settings_dialog.is_open() && *opened.lock().unwrap() == Some(root));
        },
    );
}

#[test]
fn stale_scans_and_mutations_preserve_busy_locks_and_rescan_cleanly() {
    run(
        "stale_scans_and_mutations_preserve_busy_locks_and_rescan_cleanly",
        |mut host| {
            let cfg = tempfile::tempdir().unwrap();
            let root = cfg.path().join("strata/providers");
            let entry_data = example(b"#!/bin/sh\ncat\n");

            // 1. Closing Settings discards an in-flight scan result.
            let (stx, srx) = mpsc::channel::<()>();
            let (rtx, rrx) = mpsc::channel::<()>();
            let (gs, gr, e1) = (
                Arc::new(Mutex::new(Some(stx))),
                Arc::new(Mutex::new(Some(rrx))),
                entry_data.clone(),
            );
            host.app_mut().settings_dialog.integrations.source = make_source(
                Arc::new(move || {
                    if let Some(tx) = gs.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    if let Some(rx) = gr.lock().unwrap().take() {
                        let _ = rx.recv();
                    }
                    vec![e1.clone()]
                }),
                Some(root.clone()),
                Arc::new(|_| Vec::new()),
                None,
                None,
            );

            open_integrations(&mut host);
            srx.recv_timeout(Duration::from_secs(5)).unwrap();
            let old_gen = host.app().settings_dialog.integrations.scan_generation;
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.app().settings_dialog.integrations.scan_generation > old_gen);
            rtx.send(()).unwrap();
            host.wait(Duration::from_millis(120));
            idle(&mut host);
            assert!(
                !host.app().settings_dialog.integrations.loaded
                    && host.app().settings_dialog.integrations.rows.is_empty()
            );

            // 2. Stale mutation from closed session must not clear new busy lock or surface error.
            click(&mut host, "header-settings");
            wait(&mut host, |h| has(h, "integration-example-install"));
            let (stale_tx, stale_rx) = mpsc::channel::<()>();
            super::probe::run_mutation(host.app_mut(), "example".into(), None, move || {
                let _ = stale_rx.recv();
                Err("stale".into())
            });
            let stale_tok = host.app().settings_dialog.integrations.busy["example"];
            press(&mut host, Key::Escape, Mods::default());
            assert!(host.app().settings_dialog.integrations.busy.is_empty());

            click(&mut host, "header-settings");
            wait(&mut host, |h| has(h, "integration-example-install"));
            let (fresh_tx, fresh_rx) = mpsc::channel::<()>();
            super::probe::run_mutation(host.app_mut(), "example".into(), None, move || {
                let _ = fresh_rx.recv();
                Ok(())
            });
            let fresh_tok = host.app().settings_dialog.integrations.busy["example"];
            assert_ne!(fresh_tok, stale_tok);

            stale_tx.send(()).unwrap();
            host.wait(Duration::from_millis(120));
            idle(&mut host);
            assert_eq!(
                host.app()
                    .settings_dialog
                    .integrations
                    .busy
                    .get("example")
                    .copied(),
                Some(fresh_tok)
            );
            assert!(
                !host
                    .app()
                    .settings_dialog
                    .integrations
                    .row_messages
                    .contains_key("example")
            );
            fresh_tx.send(()).unwrap();
            wait(&mut host, |h| {
                !h.app()
                    .settings_dialog
                    .integrations
                    .busy
                    .contains_key("example")
            });

            // 3. Refresh mid-mutation preserves busy lock and completing rescans & unlocks row.
            let (itx, irx) = mpsc::channel::<()>();
            super::probe::run_mutation(host.app_mut(), "example".into(), None, move || {
                let _ = irx.recv();
                strata_desktop::services::integration_catalog::install(&entry_data, &root)
                    .map(|_| ())
            });
            let tok = host.app().settings_dialog.integrations.busy["example"];
            click(&mut host, "integrations-refresh");
            assert_eq!(
                host.app()
                    .settings_dialog
                    .integrations
                    .busy
                    .get("example")
                    .copied(),
                Some(tok)
            );
            itx.send(()).unwrap();
            wait(&mut host, |h| {
                has(h, "integration-example")
                    && !h
                        .app()
                        .settings_dialog
                        .integrations
                        .busy
                        .contains_key("example")
            });
        },
    );
}

#[test]
fn mutations_confirmations_and_async_rescans_preserve_focus_without_stealing() {
    run(
        "mutations_confirmations_and_async_rescans_preserve_focus_without_stealing",
        |mut host| {
            let cfg = tempfile::tempdir().unwrap();
            let root = cfg.path().join("strata/providers");
            let cat = Arc::new(Mutex::new(vec![
                entry("alpha", "Alpha Cloud", "cloud", b"#!/bin/sh\ncat\n"),
                entry("beta", "Beta Sync", "devices", b"#!/bin/sh\ncat\n"),
            ]));
            type GatePair = (mpsc::Sender<()>, mpsc::Receiver<()>);
            let gate: Arc<Mutex<Option<GatePair>>> = Arc::new(Mutex::new(None));
            let reloads = Rc::new(Cell::new(0usize));
            let (cat_fn, gate_fn) = (Arc::clone(&cat), Arc::clone(&gate));
            host.app_mut().settings_dialog.integrations.source = make_source(
                Arc::new(move || {
                    if let Some((stx, rrx)) = gate_fn.lock().unwrap().take() {
                        let _ = stx.send(());
                        glib::MainContext::default().wakeup();
                        let _ = rrx.recv();
                    }
                    cat_fn.lock().unwrap().clone()
                }),
                Some(root.clone()),
                Arc::new(|_| Vec::new()),
                None,
                Some(Rc::clone(&reloads)),
            );

            open_integrations(&mut host);
            wait(&mut host, |h| has(h, "integration-alpha-install"));
            press(&mut host, Key::Escape, Mods::default());
            press(
                &mut host,
                Key::Text(",".into()),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            wait(&mut host, |h| has(h, "integration-alpha-install"));
            idle(&mut host);
            assert_eq!(
                focus_key(&host).as_deref(),
                Some("settings-nav-integrations")
            );

            // Install, pointer vs keyboard toggle focus-visible, and failed toggle focus retention.
            for id in ["alpha", "beta"] {
                click(&mut host, &format!("integration-{id}-install"));
                let want = format!("integration-{id}-enabled");
                wait(&mut host, |h| {
                    focus_key(h).as_deref() == Some(want.as_str())
                });
            }
            click(&mut host, "integration-alpha-enabled");
            wait(&mut host, |h| {
                reloads.get() == 3 && focus_key(h).as_deref() == Some("integration-alpha-enabled")
            });
            assert!(!focus_visible(&host, "integration-alpha-enabled"));

            kb_focus(&mut host, "integration-alpha-enabled");
            press(&mut host, Key::Text(" ".into()), Mods::default());
            wait(&mut host, |h| {
                reloads.get() == 4 && focus_key(h).as_deref() == Some("integration-alpha-enabled")
            });
            assert!(focus_visible(&host, "integration-alpha-enabled"));

            fs::create_dir(root.join("alpha/disabled")).unwrap();
            kb_focus(&mut host, "integration-alpha-enabled");
            press(&mut host, Key::Text(" ".into()), Mods::default());
            wait(&mut host, |h| {
                has(h, "integration-alpha-message")
                    && focus_key(h).as_deref() == Some("integration-alpha-enabled")
            });
            fs::remove_dir(root.join("alpha/disabled")).unwrap();

            // Settling async rescan never steals focus moved to search or another page.
            for (target, page) in [
                ("settings-search-field", PageId::Integrations),
                ("settings-nav-general", PageId::General),
            ] {
                let ((stx, srx), (rtx, rrx)) = (mpsc::channel(), mpsc::channel());
                *gate.lock().unwrap() = Some((stx, rrx));
                click(&mut host, "integration-alpha-enabled");
                wait(&mut host, |_| srx.try_recv().is_ok());
                click(&mut host, target);
                rtx.send(()).unwrap();
                wait(&mut host, |h| {
                    h.app().settings_dialog.integrations.pending_focus.is_none()
                });
                idle(&mut host);
                assert_eq!(
                    (host.app().settings_dialog.page, focus_key(&host).as_deref()),
                    (page, Some(target))
                );
                if page != PageId::Integrations {
                    click(&mut host, "settings-nav-integrations");
                }
            }

            // Update confirmation & row removal focus handoff chain.
            *cat.lock().unwrap() = vec![
                entry("alpha", "Alpha Cloud", "cloud", b"#!/bin/sh\nexec cat\n"),
                entry("beta", "Beta Sync", "devices", b"#!/bin/sh\ncat\n"),
            ];
            fs::write(root.join("alpha/provider.sh"), b"local edit").unwrap();
            revisit(&mut host);
            wait(&mut host, |h| has(h, "integration-alpha-update"));
            kb_focus(&mut host, "integration-alpha-update");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                focus_key(&host).as_deref(),
                Some("integration-alpha-cancel")
            );
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                focus_key(&host).as_deref(),
                Some("integration-alpha-update")
            );
            press(&mut host, Key::Enter, Mods::default());
            press(&mut host, Key::Tab, Mods::default());
            press(&mut host, Key::Enter, Mods::default());
            wait(&mut host, |h| {
                focus_key(h).as_deref() == Some("integration-alpha-enabled")
            });

            click(&mut host, "integration-alpha-remove");
            wait(&mut host, |h| {
                focus_key(h).as_deref() == Some("integration-beta-enabled")
            });
            click(&mut host, "integration-beta-remove");
            wait(&mut host, |h| {
                focus_key(h).as_deref() == Some("integration-beta-install")
            });

            write_manual(&root, "handmade", "Handmade");
            click(&mut host, "integrations-refresh");
            wait(&mut host, |h| has(h, "integration-handmade-remove"));
            kb_focus(&mut host, "integration-handmade-remove");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                focus_key(&host).as_deref(),
                Some("integration-handmade-cancel")
            );
            press(&mut host, Key::Tab, Mods::default());
            press(&mut host, Key::Enter, Mods::default());
            wait(&mut host, |h| {
                focus_key(h).as_deref() == Some("integrations-refresh")
            });
        },
    );
}

#[test]
fn mutation_completing_after_settings_close_redraws_open_context_menu() {
    run(
        "mutation_completing_after_settings_close_redraws_open_context_menu",
        |mut host| {
            let folder = crate::test_support::fixture();
            let dir = strata_fs::services::file_providers::config_root()
                .unwrap()
                .join("oldcloud");
            fs::create_dir_all(&dir).unwrap();
            let script = "import json, sys\nfor line in sys.stdin:\n req=json.loads(line)\n reply={'version':1,'id':req['id'],'actions':[{'id':'old-act','label':'Old Cloud Action'}]} if req.get('method')=='menu' else {'version':1,'id':req['id'],'decorations':[]}\n sys.stdout.write(json.dumps(reply)+'\\n'); sys.stdout.flush()\n";
            let manifest = dir.join("provider.json");
            fs::write(&manifest, serde_json::json!({"version":1,"id":"oldcloud","name":"Old Cloud","command":["/usr/bin/python3","-u","-c",script],"icons":{}}).to_string()).unwrap();
            fs::set_permissions(&manifest, fs::Permissions::from_mode(0o600)).unwrap();

            let todo_loc = strata_core::model::Location::local(folder.path().join("todo.txt"));
            host.app()
                .open(strata_core::model::Location::local(folder.path()));
            wait(&mut host, |h| {
                h.app().columns.listing(0).is_some_and(|c| !c.is_empty())
            });
            idle(&mut host);
            let todo_id = crate::shell::known_id(host.app(), &todo_loc).unwrap();

            open_integrations(&mut host);
            let (rtx, rrx) = mpsc::channel::<()>();
            super::probe::run_mutation(host.app_mut(), "oldcloud".into(), None, move || {
                let _ = rrx.recv();
                fs::remove_dir_all(&dir).map_err(|e| e.to_string())
            });
            press(&mut host, Key::Escape, Mods::default());

            let req = crate::menus::Request {
                depth: 0,
                entry: Some(todo_id),
                anchor: strata_components::contract::Rect::new(10.0, 10.0, 0.0, 0.0),
            };
            host.runtime()
                .update(move |a, tx| crate::menus::open(a, req, tx));
            wait(&mut host, |h| has(h, "menu-item-provider:0:old-act"));
            rtx.send(()).unwrap();
            wait(&mut host, |h| !has(h, "menu-item-provider:0:old-act"));
            assert!(host.app().menu.state.is_open());
        },
    );
}

#[test]
fn stray_files_and_symlinks_in_providers_are_ignored_and_block_unsafe_install() {
    run(
        "stray_files_and_symlinks_in_providers_are_ignored_and_block_unsafe_install",
        |mut host| {
            let cfg = tempfile::tempdir().unwrap();
            let root = cfg.path().join("strata/providers");
            fs::create_dir_all(&root).unwrap();
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
            let (target_file, target_dir) = (
                cfg.path().join("target-file"),
                cfg.path().join("target-dir"),
            );
            fs::write(&target_file, b"stray").unwrap();
            write_manual(cfg.path(), "target-dir", "Linked Dir");
            fs::write(root.join("strayfile"), b"file").unwrap();
            symlink(&target_file, root.join("linkfile")).unwrap();
            symlink(&target_dir, root.join("linkdir")).unwrap();
            fs::write(root.join("example"), b"colliding file").unwrap();
            symlink(&target_dir, root.join("linked")).unwrap();
            write_manual(&root, "handmade", "Handmade");

            let reloads = Rc::new(Cell::new(0usize));
            host.app_mut().settings_dialog.integrations.source = make_source(
                Arc::new(|| {
                    vec![
                        example(b"#!/bin/sh\ncat\n"),
                        entry("linked", "Linked Sync", "devices", b"#!/bin/sh\ncat\n"),
                    ]
                }),
                Some(root.clone()),
                Arc::new(|_| Vec::new()),
                None,
                Some(Rc::clone(&reloads)),
            );

            open_integrations(&mut host);
            wait(&mut host, |h| {
                has(h, "integration-handmade")
                    && has(h, "integration-example-install")
                    && has(h, "integration-linked-install")
            });
            idle(&mut host);
            for ignored in ["strayfile", "linkfile", "linkdir", "example", "linked"] {
                assert!(!has(&host, &format!("integration-{ignored}")));
            }

            for id in ["example", "linked"] {
                click(&mut host, &format!("integration-{id}-install"));
                wait(&mut host, |h| {
                    has(h, &format!("integration-{id}-card-message"))
                });
                assert!(has(&host, &format!("integration-{id}-install")));
            }
            assert_eq!(
                (
                    reloads.get(),
                    fs::read(root.join("example")).unwrap().as_slice()
                ),
                (0, b"colliding file".as_slice())
            );
            assert!(
                fs::symlink_metadata(root.join("linked"))
                    .unwrap()
                    .file_type()
                    .is_symlink()
                    && !target_dir.join("provider.sh").exists()
            );
        },
    );
}

#[test]
fn catalog_grid_columns_and_card_stacking_scale_with_text_size() {
    let default = ResponsiveLayout::from_dimensions(Some(1020), 24.0, TextSize::DEFAULT, 1.0);
    let large = ResponsiveLayout::from_dimensions(Some(1020), 24.0, TextSize::new(20), 1.0);
    let dc = catalog::grid_columns(default, 4);
    let lc = catalog::grid_columns(large, 4);
    assert!(dc >= 2 && lc < dc);
    assert!(!catalog::card_stacks_action(default, 1));
    let narrow = ResponsiveLayout::from_dimensions(Some(420), 24.0, TextSize::new(20), 1.0);
    assert!(catalog::card_stacks_action(narrow, 1));
}
