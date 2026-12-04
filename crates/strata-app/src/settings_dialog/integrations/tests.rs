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
use strata_desktop::services::{
    integration_catalog::{Entry, RequirementResult, parse},
    package_manager::PackageManager,
};

use super::{Checker, Source};
use crate::{
    clipboard,
    host::offscreen::Offscreen,
    settings_dialog::{
        PageId,
        tests::{click, press, resize_window},
    },
    test_support::{
        PATIENCE, hosted,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::integrations::tests";

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}
fn esc(h: &mut Offscreen) {
    press(h, Key::Escape, Mods::default());
}
fn ig(h: &Offscreen) -> &super::IntegrationsState {
    &h.app().settings_dialog.integrations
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
fn entry_with_description(
    id: &str,
    name: &str,
    description: &str,
    category: &str,
    script: &[u8],
) -> Entry {
    let m = format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\ndescription = \"{description}\"\ncategory = \"{category}\"\nmaintainer = \"octocat\"\nruntime = \"sh\"\nentry = \"provider.sh\"\n[[requirements]]\ncommand = \"example-daemon\"\npackages = {{ pacman = \"example-pkg\" }}\n"
    );
    parse(
        id,
        [
            ("catalog.toml".into(), m.into_bytes()),
            ("provider.sh".into(), script.to_vec()),
        ]
        .into_iter()
        .collect(),
    )
    .unwrap()
}
fn entry(id: &str, name: &str, category: &str, script: &[u8]) -> Entry {
    entry_with_description(id, name, name, category, script)
}
fn rect(h: &Offscreen, key: &str) -> [f32; 4] {
    h.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
        .rect
}
fn example(script: &[u8]) -> Entry {
    entry("example", "Example Cloud", "cloud", script)
}
fn open_integrations(h: &mut Offscreen) {
    click(h, "header-settings");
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
fn wait_focus(h: &mut Offscreen, key: &str) {
    wait(h, |h| focus_key(h).as_deref() == Some(key));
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
fn catalog_lifecycle_manual_discovery_stale_scans_and_busy_locks() {
    hosted(
        MODULE,
        "catalog_lifecycle_manual_discovery_stale_scans_and_busy_locks",
        run_catalog_and_stale,
    );
}
fn run_catalog_and_stale(mut host: Offscreen) {
    let cfg1 = tempfile::tempdir().unwrap();
    let root1 = cfg1.path().join("strata/providers");
    let entry_data = example(b"#!/bin/sh\ncat\n");
    let ((stx, srx), (rtx, rrx)) = (mpsc::channel::<()>(), mpsc::channel::<()>());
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
        Some(root1.clone()),
        Arc::new(|_| Vec::new()),
        None,
        None,
    );

    open_integrations(&mut host);
    srx.recv_timeout(Duration::from_secs(5)).unwrap();
    let old_gen = ig(&host).scan_generation;
    esc(&mut host);
    assert!(ig(&host).scan_generation > old_gen);
    rtx.send(()).unwrap();
    host.wait(Duration::from_millis(100));
    idle(&mut host);
    assert!(!ig(&host).loaded && ig(&host).rows.is_empty());

    let start_mut = |h: &mut Offscreen, out: Result<(), String>| {
        let (tx, rx) = mpsc::channel::<()>();
        super::probe::run_mutation(h.app_mut(), "example".into(), None, move || {
            let _ = rx.recv();
            out
        });
        (tx, ig(h).busy["example"])
    };
    click(&mut host, "header-settings");
    wait(&mut host, |h| has(h, "integration-example-install"));
    let (stale_tx, stale_tok) = start_mut(&mut host, Err("stale".into()));
    esc(&mut host);
    assert!(ig(&host).busy.is_empty());

    click(&mut host, "header-settings");
    wait(&mut host, |h| has(h, "integration-example-install"));
    let (fresh_tx, fresh_tok) = start_mut(&mut host, Ok(()));
    assert_ne!(fresh_tok, stale_tok);
    stale_tx.send(()).unwrap();
    host.wait(Duration::from_millis(100));
    idle(&mut host);
    assert!(
        ig(&host).busy.get("example").copied() == Some(fresh_tok)
            && !ig(&host).row_messages.contains_key("example")
    );
    fresh_tx.send(()).unwrap();
    wait(&mut host, |h| !ig(h).busy.contains_key("example"));

    let (itx, irx) = mpsc::channel::<()>();
    super::probe::run_mutation(host.app_mut(), "example".into(), None, move || {
        let _ = irx.recv();
        strata_desktop::services::integration_catalog::install(&entry_data, &root1).map(|_| ())
    });
    let tok = ig(&host).busy["example"];
    click(&mut host, "integrations-refresh");
    assert_eq!(ig(&host).busy.get("example").copied(), Some(tok));
    itx.send(()).unwrap();
    wait(&mut host, |h| {
        has(h, "integration-example") && !ig(h).busy.contains_key("example")
    });
    esc(&mut host);

    let cfg = tempfile::tempdir().unwrap();
    let root = cfg.path().join("strata/providers");
    let cat = Arc::new(Mutex::new(vec![
        example(b"#!/bin/sh\ncat\n"),
        entry("phone", "Phone Link", "devices", b"#!/bin/sh\n"),
    ]));
    let (reloads, checks, opened) = (
        Rc::new(Cell::new(0usize)),
        Arc::new(AtomicUsize::new(0)),
        Rc::new(Mutex::new(None)),
    );
    let (cat_fn, open_fn, c_cnt) = (Arc::clone(&cat), Rc::clone(&opened), Arc::clone(&checks));
    let mut src = make_source(
        Arc::new(move || cat_fn.lock().unwrap().clone()),
        Some(root.clone()),
        Arc::new(move |e| {
            c_cnt.fetch_add(1, Ordering::SeqCst);
            e.requirements()
                .into_iter()
                .map(|r| RequirementResult {
                    satisfied: r.command.as_deref() == Some("sh"),
                    requirement: r,
                })
                .collect()
        }),
        Some(PackageManager::Pacman),
        Some(Rc::clone(&reloads)),
    );
    src.open_folder = Some(Rc::new(move |a, p| {
        crate::settings_dialog::close_settings(a);
        *open_fn.lock().unwrap() = Some(p);
    }));
    let ig_mut = &mut host.app_mut().settings_dialog.integrations;
    ig_mut.requirements.clear();
    ig_mut.loaded = false;
    ig_mut.source = src;

    open_integrations(&mut host);
    wait(&mut host, |h| {
        ig(h)
            .requirements
            .get("example")
            .is_some_and(|r| !r.is_empty())
    });

    click(&mut host, "integration-filter-devices");
    assert!(has(&host, "integration-phone-card") && !has(&host, "integration-example-card"));
    click(&mut host, "integration-filter-all");

    click(&mut host, "integration-example-requirements");
    click(&mut host, "integration-example-copy-cmd-0");
    assert_eq!(
        clipboard::fallback_text(host.app()),
        Some("sudo pacman -S --needed example-pkg")
    );

    click(&mut host, "integration-example-install");
    wait(&mut host, |h| has(h, "integration-example"));
    assert!(
        root.join("example/provider.json").exists()
            && reloads.get() == 1
            && label(&host, "integration-example-origin") == tr("Installed via catalog")
    );

    for (n, dis) in [(2, true), (3, false)] {
        click(&mut host, "integration-example-enabled");
        wait(&mut host, |_| {
            reloads.get() == n && root.join("example/disabled").exists() == dis
        });
    }

    *cat.lock().unwrap() = vec![example(b"#!/bin/sh\nexec cat\n")];
    fs::write(root.join("example/provider.sh"), b"edited").unwrap();
    click(&mut host, "settings-nav-general");
    click(&mut host, "settings-nav-integrations");
    wait(&mut host, |h| has(h, "integration-example-update"));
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

    write_manual(&root, "handmade", "Handmade");
    click(&mut host, "integrations-refresh");
    wait(&mut host, |h| {
        has(h, "integration-handmade") && checks.load(Ordering::SeqCst) == 3
    });
    assert_eq!(
        label(&host, "integration-handmade-origin"),
        tr("Manually installed")
    );
    click(&mut host, "integration-handmade-remove");
    click(&mut host, "integration-handmade-confirm");
    wait(&mut host, |h| !has(h, "integration-handmade"));
    assert!(!root.join("handmade").exists());

    cat.lock().unwrap().clear();
    click(&mut host, "integrations-refresh");
    wait(&mut host, |h| has(h, "integrations-empty"));
    assert!(!has(&host, "integrations-filters"));
    click(&mut host, "integrations-open-folder");
    assert!(!host.app().settings_dialog.is_open() && *opened.lock().unwrap() == Some(root));
}

#[test]
fn focus_preservation_menu_redraw_and_symlink_install_safety() {
    hosted(
        MODULE,
        "focus_preservation_menu_redraw_and_symlink_install_safety",
        run_focus_menu_and_security,
    );
}
fn run_focus_menu_and_security(mut host: Offscreen) {
    let folder = crate::test_support::fixture();
    let dir = strata_fs::services::file_providers::config_root()
        .unwrap()
        .join("oldcloud");
    fs::create_dir_all(&dir).unwrap();
    let script = "import json, sys\nfor l in sys.stdin:\n r=json.loads(l)\n print(json.dumps({'version':1,'id':r['id'],'actions':[{'id':'old-act','label':'Old'}]} if r.get('method')=='menu' else {'version':1,'id':r['id'],'decorations':[]}),flush=True)\n";
    let manifest = dir.join("provider.json");
    let json = serde_json::json!({"version":1,"id":"oldcloud","name":"Old Cloud","command":["/usr/bin/python3","-u","-c",script],"icons":{}});
    fs::write(&manifest, json.to_string()).unwrap();
    fs::set_permissions(&manifest, fs::Permissions::from_mode(0o600)).unwrap();

    let todo_loc = strata_core::model::Location::local(folder.path().join("todo.txt"));
    host.app()
        .open(strata_core::model::Location::local(folder.path()));
    wait(&mut host, |h| {
        h.app().columns.listing(0).is_some_and(|c| !c.is_empty())
    });
    let todo_id = crate::shell::known_id(host.app(), &todo_loc).unwrap();

    open_integrations(&mut host);
    let (rtx, rrx) = mpsc::channel::<()>();
    super::probe::run_mutation(host.app_mut(), "oldcloud".into(), None, move || {
        let _ = rrx.recv();
        fs::remove_dir_all(&dir).map_err(|e| e.to_string())
    });
    esc(&mut host);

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
    esc(&mut host);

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
        Some(root),
        Arc::new(|_| Vec::new()),
        None,
        Some(Rc::clone(&reloads)),
    );

    open_integrations(&mut host);
    wait(&mut host, |h| has(h, "integration-alpha-install"));
    for id in ["alpha", "beta"] {
        click(&mut host, &format!("integration-{id}-install"));
        wait_focus(&mut host, &format!("integration-{id}-enabled"));
    }
    click(&mut host, "integration-alpha-enabled");
    wait(&mut host, |h| {
        reloads.get() == 3 && focus_key(h).as_deref() == Some("integration-alpha-enabled")
    });
    assert!(!focus_visible(&host, "integration-alpha-enabled"));

    host.runtime()
        .update(|_, tx| tx.focus("integration-alpha-enabled", true));
    idle(&mut host);
    press(&mut host, Key::Text(" ".into()), Mods::default());
    wait(&mut host, |h| {
        reloads.get() == 4 && focus_key(h).as_deref() == Some("integration-alpha-enabled")
    });
    assert!(focus_visible(&host, "integration-alpha-enabled"));

    let ((stx, srx), (rtx, rrx)) = (mpsc::channel(), mpsc::channel());
    *gate.lock().unwrap() = Some((stx, rrx));
    click(&mut host, "integration-alpha-enabled");
    wait(&mut host, |_| srx.try_recv().is_ok());
    click(&mut host, "settings-search-field");
    rtx.send(()).unwrap();
    wait(&mut host, |h| ig(h).pending_focus.is_none());
    idle(&mut host);
    assert!(
        host.app().settings_dialog.page == PageId::Integrations
            && focus_key(&host).as_deref() == Some("settings-search-field")
    );

    click(&mut host, "integration-alpha-remove");
    wait_focus(&mut host, "integration-beta-enabled");
    click(&mut host, "integration-beta-remove");
    wait_focus(&mut host, "integration-beta-install");
    esc(&mut host);

    let cfg2 = tempfile::tempdir().unwrap();
    let root2 = cfg2.path().join("strata/providers");
    fs::create_dir_all(&root2).unwrap();
    fs::set_permissions(&root2, fs::Permissions::from_mode(0o700)).unwrap();
    let (target_file, target_dir) = (
        cfg2.path().join("target-file"),
        cfg2.path().join("target-dir"),
    );
    fs::write(&target_file, b"stray").unwrap();
    write_manual(cfg2.path(), "target-dir", "Linked Dir");
    fs::write(root2.join("strayfile"), b"file").unwrap();
    symlink(&target_file, root2.join("linkfile")).unwrap();
    symlink(&target_dir, root2.join("linkdir")).unwrap();
    fs::write(root2.join("example"), b"colliding file").unwrap();
    symlink(&target_dir, root2.join("linked")).unwrap();
    write_manual(&root2, "handmade", "Handmade");

    let reloads2 = Rc::new(Cell::new(0usize));
    host.app_mut().settings_dialog.integrations.source = make_source(
        Arc::new(|| {
            vec![
                example(b"#!/bin/sh\ncat\n"),
                entry("linked", "Linked Sync", "devices", b"#!/bin/sh\ncat\n"),
            ]
        }),
        Some(root2.clone()),
        Arc::new(|_| Vec::new()),
        None,
        Some(Rc::clone(&reloads2)),
    );
    open_integrations(&mut host);
    wait(&mut host, |h| {
        has(h, "integration-handmade") && has(h, "integration-example-install")
    });
    assert!(
        ["strayfile", "linkfile", "linkdir", "example", "linked"]
            .iter()
            .all(|id| !has(&host, &format!("integration-{id}")))
    );
    for id in ["example", "linked"] {
        click(&mut host, &format!("integration-{id}-install"));
        wait(&mut host, |h| {
            has(h, &format!("integration-{id}-card-message"))
        });
        assert!(has(&host, &format!("integration-{id}-install")));
    }
    assert!(
        reloads2.get() == 0
            && fs::read(root2.join("example")).unwrap().as_slice() == b"colliding file"
    );
    assert!(
        fs::symlink_metadata(root2.join("linked"))
            .unwrap()
            .file_type()
            .is_symlink()
            && !target_dir.join("provider.sh").exists()
    );
}

fn assert_independent_row_expansion(
    host: &mut Offscreen,
    (left, right): (&str, &str),
    stacked: bool,
) {
    let context = if stacked {
        "stacked 2-column row"
    } else {
        "wide 2-column row"
    };
    let left_card = format!("integration-{left}-card");
    let right_card = format!("integration-{right}-card");
    let left_req = format!("integration-{left}-requirements");
    let right_req = format!("integration-{right}-requirements");
    let left_details = format!("integration-{left}-requirements-details");

    let before_left = rect(host, &left_card);
    let before_right = rect(host, &right_card);
    let left_desc = rect(host, &format!("integration-{left}-description"));
    let left_install = rect(host, &format!("integration-{left}-install"));
    assert_eq!(
        left_install[1] >= left_desc[1] + left_desc[3],
        stacked,
        "{context}: action placement mismatch (desc={left_desc:?}, install={left_install:?})"
    );
    assert!(
        (before_left[1] - before_right[1]).abs() < 1.0 && before_right[0] > before_left[0],
        "{context}: cards must share a row ({before_left:?} vs {before_right:?})"
    );
    assert!(
        (before_left[3] - before_right[3]).abs() < 1.0,
        "{context}: collapsed sibling cards must stay balanced ({:.1} vs {:.1})",
        before_left[3],
        before_right[3]
    );

    click(host, &left_req);
    wait(host, |h| has(h, &left_details));
    idle(host);

    let after_left = rect(host, &left_card);
    let after_right = rect(host, &right_card);
    let right_footer = rect(host, &right_req);
    assert!(
        after_left[3] > before_left[3] + 20.0,
        "{context}: expanding requirements must grow the toggled card ({:.1} -> {:.1})",
        before_left[3],
        after_left[3]
    );
    assert!(
        (after_right[3] - before_right[3]).abs() < 1.0,
        "{context}: collapsed sibling card must not stretch ({:.1} -> {:.1})",
        before_right[3],
        after_right[3]
    );
    let right_bottom = after_right[1] + after_right[3];
    let footer_bottom = right_footer[1] + right_footer[3];
    assert!(
        (right_bottom - footer_bottom).abs() <= 2.0,
        "{context}: sibling footer ({footer_bottom:.1}) must stay flush at card bottom ({right_bottom:.1})"
    );

    click(host, &left_req);
    wait(host, |h| !has(h, &left_details));
    idle(host);
    let recollapsed_left = rect(host, &left_card);
    assert!(
        (recollapsed_left[3] - before_left[3]).abs() < 1.0,
        "{context}: collapsing must restore card height ({:.1} vs {:.1})",
        recollapsed_left[3],
        before_left[3]
    );
}

#[test]
fn expanding_catalog_requirements_does_not_stretch_collapsed_sibling_card() {
    hosted(
        MODULE,
        "expanding_catalog_requirements_does_not_stretch_collapsed_sibling_card",
        |mut host| {
            let cfg = tempfile::tempdir().unwrap();
            let root = cfg.path().join("strata/providers");
            let short = entry_with_description(
                "short",
                "Short Sync",
                "Send files to a phone.",
                "devices",
                b"#!/bin/sh\n",
            );
            let long = entry_with_description(
                "long",
                "Long Sync",
                "Open selected files and folders from the Send to menu to share them with nearby devices over the local network.",
                "devices",
                b"#!/bin/sh\n",
            );
            strata_desktop::services::integration_catalog::install(&long, &root).unwrap();
            let entries = vec![short, long];
            host.app_mut().settings_dialog.integrations.source = make_source(
                Arc::new(move || entries.clone()),
                Some(root),
                Arc::new(|e| {
                    e.requirements()
                        .into_iter()
                        .map(|r| RequirementResult {
                            satisfied: e.id == "long",
                            requirement: r,
                        })
                        .collect()
                }),
                Some(PackageManager::Pacman),
                None,
            );

            resize_window(&mut host, (1200.0, 760.0));
            open_integrations(&mut host);
            wait(&mut host, |h| {
                has(h, "integration-short-card")
                    && has(h, "integration-long-card")
                    && ig(h).requirements.contains_key("short")
                    && ig(h).requirements.contains_key("long")
            });
            idle(&mut host);

            assert_independent_row_expansion(&mut host, ("short", "long"), false);

            resize_window(&mut host, (1040.0, 760.0));
            idle(&mut host);
            assert_independent_row_expansion(&mut host, ("short", "long"), true);
        },
    );
}
