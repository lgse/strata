// SPDX-License-Identifier: MIT

mod download_progress;
mod filter_confirm;
mod name_suggestions;
mod path_input;
mod sidebar;
mod tenxer_hints;
mod tenxer_tab;
mod transfer_files;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use rune::{Key, Mods, Tx};
use strata_core::model::{EntryKind, FileEntry, Location};
use strata_desktop::keys::{
    Binding, Key as DK, Map,
    bindings::{DOWN, ENTER, ESCAPE, SORT_BY_SIZE},
};

use super::{
    NAME_KEY, accept,
    source::{ChooserFileSource, CompiledFilter, Scope, chooser_entry_allowed, glob_matches},
};
use crate::{
    App,
    host::offscreen::Offscreen,
    portal::{
        ChooserKind, ChooserRequest, FilterRule, PortalChoice, PortalError, PortalFileFilter,
        SelectedResult, local_uri,
    },
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, in_own_process,
        remote::remote_file_entry,
        view::{all, idle, press},
    },
};

const MODULE: &str = "chooser::tests";
const EMPTY_ZIP: &[u8] = b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
const CHANGED: &str = "The name or filter changed. Press Open to try again.";

type Chosen = Rc<RefCell<Option<Result<SelectedResult, PortalError>>>>;

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Default::default()
    }
}
fn upd(h: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx)) {
    h.runtime().update(f);
    idle(h);
}
fn open_req(dir: &Path, directory: bool, multiple: bool) -> ChooserRequest {
    chooser_request(
        dir.to_path_buf(),
        ChooserKind::Open {
            directory,
            multiple,
        },
        vec![],
    )
}
fn open_one(dir: &Path, filters: Vec<PortalFileFilter>) -> ChooserRequest {
    chooser_request(
        dir.to_path_buf(),
        ChooserKind::Open {
            directory: false,
            multiple: false,
        },
        filters,
    )
}
fn pat_filter(label: &str, pat: &str) -> PortalFileFilter {
    PortalFileFilter {
        label: label.into(),
        rules: vec![FilterRule::Pattern(pat.into())],
    }
}
fn key(h: &mut Offscreen, k: Key) {
    press(h, k, Mods::default());
}
fn active(h: &Offscreen) -> &super::ActiveChooser {
    h.app().chooser.active.as_ref().unwrap()
}

#[test]
fn glob_mime_filters_and_root_confinement_validate_entries() {
    let fe = |p: &str, kind| {
        let pb = PathBuf::from(p);
        let n = pb
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        FileEntry {
            kind,
            ..remote_file_entry(Location::local(&pb), &n)
        }
    };
    assert!(
        glob_matches("*.rs", "main.rs")
            && !glob_matches("report-[!0-9].csv", "report-3.csv")
            && glob_matches("[ü]", "ü")
    );
    let png_f = CompiledFilter::new(PortalFileFilter {
        label: "PNG".into(),
        rules: vec![FilterRule::MimeType("image/png".into())],
    });
    let (png, txt) = (
        fe("/tmp/p.png", EntryKind::File),
        fe("/tmp/r.txt", EntryKind::File),
    );
    let usb = PathBuf::from("/media/usb");
    let local = Scope::default();
    let on_usb = Scope {
        root_limit: Some(&usb),
        ..local
    };
    assert!(
        chooser_entry_allowed(Some(&png_f), false, local, &png)
            && !chooser_entry_allowed(Some(&png_f), false, local, &txt)
            && !chooser_entry_allowed(None, true, local, &png)
            && chooser_entry_allowed(
                None,
                false,
                on_usb,
                &fe("/media/usb/p.png", EntryKind::File)
            )
            && !chooser_entry_allowed(None, false, on_usb, &png)
    );
}

fn spawn_chooser(
    ui: UiThread,
    mode: &str,
    extra: &str,
    req: ChooserRequest,
    limit: Option<PathBuf>,
) -> (Offscreen, Chosen) {
    spawn_chooser_over(ui, mode, extra, req, ChooserFileSource::new(limit))
}
fn spawn_chooser_over(
    ui: UiThread,
    mode: &str,
    extra: &str,
    req: ChooserRequest,
    source: Rc<ChooserFileSource>,
) -> (Offscreen, Chosen) {
    let cfg = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(
        cfg,
        format!("mode = \"theme\"\ntheme = \"azure-glow\"\nreduce_motion = true\nshow_thumbnails = false\nbrowser_mode = \"{mode}\"\n{extra}"),
    )
    .unwrap();
    let initial = req.initial_directory.clone();
    let chosen: Chosen = Rc::default();
    let slot = chosen.clone();
    let cb: Box<dyn FnOnce(Result<SelectedResult, PortalError>)> =
        Box::new(move |r| *slot.borrow_mut() = Some(r));
    let app = App::new_chooser(&ui, startup::load_settings(), (req, source, None, cb));
    let mut h = Offscreen::from_app(ui, app, (1200.0, 800.0));
    h.app().open(Location::local(&initial));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(&mut h);
    (h, chosen)
}
fn run_chooser(
    name: &str,
    extra: &str,
    build: impl FnOnce(&Path) -> (ChooserRequest, Option<PathBuf>),
    body: impl FnOnce(Offscreen, Chosen, tempfile::TempDir),
) {
    in_own_process(&format!("{MODULE}::{name}"), &[], || {
        let ui = UiThread::claim().expect("UI thread");
        let folder = fixture();
        let (req, limit) = build(folder.path());
        let (h, chosen) = spawn_chooser(ui, "list", extra, req, limit);
        body(h, chosen, folder);
    });
}
fn type_text(h: &mut Offscreen, text: &str) {
    for ch in text.chars() {
        key(h, Key::Text(ch.to_string()));
    }
}
fn chooser_request(
    initial_directory: PathBuf,
    kind: ChooserKind,
    filters: Vec<PortalFileFilter>,
) -> ChooserRequest {
    let current_filter = filters.first().cloned();
    ChooserRequest {
        token: "chooser-test".into(),
        title: "Choose".into(),
        accept_label: "Accept".into(),
        modal: true,
        parent: None,
        parent_size_hint: None,
        initial_directory,
        kind,
        filters,
        current_filter,
        choices: vec![],
    }
}
fn search_and_wait(h: &mut Offscreen, q: &str) {
    press(h, Key::Text("k".into()), ctrl());
    assert!(h.app().palette.state().is_open());
    type_text(h, q);
    assert!(h.run_until(PATIENCE, |h| !h.app().palette.state().busy()
        && !h.app().palette.state().items().is_empty()));
}
fn finish_uris(h: &mut Offscreen, chosen: &Chosen) -> Vec<String> {
    assert!(h.run_until(PATIENCE, |_| chosen.borrow().is_some()));
    chosen
        .borrow()
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap()
        .uris
        .clone()
}
fn accept_uris(h: &mut Offscreen, chosen: &Chosen) -> Vec<String> {
    h.runtime()
        .update(|a: &mut App, tx: &mut Tx| accept::accept(a, tx));
    finish_uris(h, chosen)
}
fn click_node_by_key(h: &mut Offscreen, key: &str) {
    let tree = h.tree();
    let b = &all(&tree, &|n| n["key"] == key)[0]["bounds"];
    let at = |i: usize| b[i].as_f64().unwrap();
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let (x, y) = ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32);
    let rt = h.runtime();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    idle(h);
}
fn focus_name_field(h: &mut Offscreen) {
    upd(h, |a, tx| {
        if let Some(c) = a.chooser.active.as_mut() {
            c.name.focused = true;
        }
        tx.focus(NAME_KEY, true);
    });
}
fn stall_http_server() -> (String, mpsc::Sender<()>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Ok((_s, _)) = l.accept() {
            let _ = rx.recv();
        }
    });
    (format!("http://127.0.0.1:{port}/slow.txt"), tx)
}
fn pick_filter(h: &mut Offscreen, opt: &str) {
    click_node_by_key(h, "chooser-filter-trigger");
    click_node_by_key(h, opt);
}
fn set_name(h: &mut Offscreen, text: &str, edited: bool) {
    let owned = text.to_owned();
    upd(h, move |a, _| {
        let c = a.chooser.active.as_mut().unwrap();
        c.name.replace_text(owned);
        if edited {
            c.filename_edited = true;
        }
    });
}
fn start_url_download_from_name(h: &mut Offscreen, url: &str) -> Arc<AtomicBool> {
    focus_name_field(h);
    set_name(h, url, true);
    key(h, Key::Enter);
    let c = active(h);
    assert!(c.download_in_progress() && !c.accept_sensitive);
    c.download_cancel.clone().unwrap()
}

#[test]
fn chooser_search_filters_outside_wheel_archive_jobs_escape_and_aliases() {
    let path =
        format!("{MODULE}::chooser_search_filters_outside_wheel_archive_jobs_escape_and_aliases");
    in_own_process(&path, &[], run_chooser_hosted);
}
fn run_chooser_hosted() {
    let ui = UiThread::claim().expect("UI thread");
    let folder = fixture();
    let home = crate::launch::home_directory();
    let (dest, reports) = (home.join("report-archive"), home.join("reports"));
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::create_dir_all(&reports).unwrap();
    let txt = reports.join("quarterly.txt");
    std::fs::write(&txt, "summary").unwrap();
    std::fs::write(reports.join("quarterly.png"), "x").unwrap();
    for (f, b) in [
        ("photo.png", b"p".as_slice()),
        ("photo.jpg", b"j"),
        ("helper.skill", EMPTY_ZIP),
        ("alpha.png", b"a"),
        ("beta.png", b"b"),
    ] {
        std::fs::write(folder.path().join(f), b).unwrap();
    }

    {
        let req = chooser_request(
            folder.path().to_path_buf(),
            ChooserKind::SaveFile {
                current_name: Some("report.md".into()),
            },
            vec![],
        );
        let (mut h, chosen) = spawn_chooser(ui, "list", "", req, None);
        focus_name_field(&mut h);
        set_name(&mut h, "new-report.md", false);
        search_and_wait(&mut h, "report-archive");
        key(&mut h, Key::Enter);
        assert!(h.run_until(PATIENCE, |h| {
            !h.app().palette.state().is_open()
                && h.app().browser().active_location() == Some(Location::local(&dest))
        }));
        assert!(chosen.borrow().is_none() && active(&h).name.text == "new-report.md");
        assert_eq!(
            accept_uris(&mut h, &chosen),
            [local_uri(&dest.join("new-report.md")).unwrap()]
        );
    }

    {
        let many = tempfile::tempdir().unwrap();
        for i in 0..40 {
            std::fs::write(many.path().join(format!("item-{i:03}.txt")), "x").unwrap();
        }
        let txt_f = pat_filter("Text", "*.txt");
        let mut req = open_one(
            many.path(),
            vec![txt_f.clone(), pat_filter("Images", "*.png")],
        );
        req.choices = vec![PortalChoice {
            id: "fmt".into(),
            label: "Format".into(),
            pairs: vec![
                ("a".into(), "Default".into()),
                ("b".into(), "Default".into()),
            ],
            initial_selection: "a".into(),
        }];
        let (mut h, chosen) =
            spawn_chooser(ui, "list", "search_open_files_directly = true\n", req, None);

        click_node_by_key(&mut h, "chooser-filter-trigger");
        press(&mut h, Key::Text("k".into()), ctrl());
        assert!(!h.app().palette.state().is_open());
        let r = h
            .runtime()
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("list"))
            .unwrap()
            .rect;
        h.runtime()
            .wheel_xy(r[0] + r[2] * 0.5, r[1] + 60.0, 0.0, -180.0);
        idle(&mut h);
        assert!(
            !active(&h).filter_open && h.app().list.single.pane.collection().scroll_offset() > 0.0
        );

        click_node_by_key(&mut h, "chooser-choice-0-fmt-trigger");
        click_node_by_key(&mut h, "option1");
        pick_filter(&mut h, "option0");
        search_and_wait(&mut h, "quarterly");
        let labels: Vec<_> = h
            .app()
            .palette
            .state()
            .items()
            .iter()
            .map(|i| i.label.as_str())
            .collect();
        assert!(labels.contains(&"quarterly.txt") && !labels.contains(&"quarterly.png"));
        key(&mut h, Key::Enter);
        let rep_loc = Location::local(&reports);
        assert!(h.run_until(PATIENCE, |h| {
            !h.app().palette.state().is_open()
                && h.app().browser().active_location() == Some(rep_loc.clone())
                && h.app()
                    .browser()
                    .focused_entry()
                    .is_some_and(|e| e.display_name == "quarterly.txt")
        }));
        assert!(
            chosen.borrow().is_none() && accept_uris(&mut h, &chosen) == [local_uri(&txt).unwrap()]
        );
        let res = chosen.borrow();
        let res = res.as_ref().unwrap().as_ref().unwrap();
        assert!(res.current_filter == Some(txt_f) && res.choices == [("fmt".into(), "b".into())]);
    }

    {
        let (mut h, chosen) = spawn_chooser(
            ui,
            "columns",
            "single_click_previews = true\n",
            open_req(folder.path(), false, false),
            None,
        );
        press(&mut h, Key::Text("\\".into()), ctrl());
        assert!(!crate::shell::preferences(h.app()).arrow_navigation_scoped);
        let cfg = strata_core::storage::config_directory().join("settings.toml");
        assert!(
            !std::fs::read_to_string(cfg)
                .unwrap_or_default()
                .contains("arrow_navigation_scoped = true")
        );
        let skill = folder.path().join("helper.skill");
        let sloc = Location::local(&skill);
        upd(&mut h, move |a, tx| {
            let id = crate::shell::id_of(a, &sloc);
            (crate::shell::shown_view(a).unwrap().rows.select_only)(a, (0, id), tx);
            crate::shell::publish(a);
            tx.focus(crate::shell::view_focus(a).unwrap().to_owned(), true);
        });
        key(&mut h, Key::Enter);
        assert_eq!(finish_uris(&mut h, &chosen), [local_uri(&skill).unwrap()]);
        assert!(!crate::preview::owns_focus(h.app()));
    }

    {
        let png_all = vec![pat_filter("PNG", "*.png"), pat_filter("All", "*")];
        let (mut h, chosen) = spawn_chooser(
            ui,
            "list",
            "tenxer_mode = true\n",
            open_one(&folder.path().join("documents"), png_all),
            None,
        );

        let (url, stop) = stall_http_server();
        let dl = start_url_download_from_name(&mut h, &url);
        h.app_mut().chooser.active.as_mut().unwrap().filter_open = true;
        key(&mut h, Key::Escape);
        assert!(!active(&h).filter_open);
        key(&mut h, Key::Escape);
        let vf = crate::shell::view_focus(h.app());
        assert_eq!(h.runtime().presented_focus_key(), vf);
        assert!(active(&h).download_in_progress());
        key(&mut h, Key::Backspace);
        pick_filter(&mut h, "option1");
        assert!(!dl.load(Ordering::SeqCst));
        key(&mut h, Key::Escape);
        assert!(dl.load(Ordering::SeqCst));
        drop(stop);

        let (rel, rx) = mpsc::channel();
        let (saw, ran) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (s, r, o) = (
            saw.clone(),
            ran.clone(),
            folder.path().join("converted.png"),
        );
        focus_name_field(&mut h);
        set_name(&mut h, "https://x/p.jpg", true);
        upd(&mut h, move |a, _| {
            super::image_conversion::image_job(
                a,
                "Converting…",
                move |c| {
                    let _ = rx.recv();
                    s.store(c.is_cancelled(), Ordering::SeqCst);
                    Ok(o)
                },
                move |a, p, tx| {
                    r.store(true, Ordering::SeqCst);
                    super::download::finish_remote(a, p, tx);
                },
            );
        });
        let cancel = active(&h).download_cancel.clone().unwrap();
        key(&mut h, Key::Backspace);
        assert!(
            cancel.load(Ordering::SeqCst)
                && !active(&h).download_in_progress()
                && active(&h).error.as_deref() == Some(CHANGED)
        );
        rel.send(()).unwrap();
        assert!(h.run_until(PATIENCE, |_| saw.load(Ordering::SeqCst)));
        idle(&mut h);
        assert!(!ran.load(Ordering::SeqCst));

        upd(&mut h, |a, _| {
            crate::shell::saved(a).change(|s| {
                s.tenxer_mode = false;
                for (cmd, bs) in [
                    (
                        ESCAPE,
                        vec![Binding::plain(DK::Escape), Binding::ctrl(DK::bracketleft)],
                    ),
                    (
                        DOWN,
                        vec![
                            Binding::plain(DK::Down),
                            Binding::plain(DK::j),
                            Binding::ctrl(DK::j),
                        ],
                    ),
                    (
                        ENTER,
                        vec![Binding::plain(DK::Return), Binding::plain(DK::o)],
                    ),
                    (SORT_BY_SIZE, vec![Binding::plain(DK::F9)]),
                ] {
                    s.keymap.set_bindings(Map::Default, cmd, bs);
                }
            });
            crate::shell::live_keys(a).follow(crate::shell::preferences(a));
        });
        focus_name_field(&mut h);
        set_name(&mut h, "", false);
        type_text(&mut h, "oj");
        assert!(active(&h).name.text == "oj" && chosen.borrow().is_none());

        let dir = Location::local(folder.path());
        if h.app().browser().active_location().as_ref() != Some(&dir) {
            h.app().open(dir.clone());
        }
        assert!(h.run_until(PATIENCE, |h| {
            h.app().browser().active_location().as_ref() == Some(&dir)
                && h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total > 1)
        }));
        idle(&mut h);
        upd(&mut h, |a, tx| {
            a.chooser.active.as_mut().unwrap().name.focused = false;
            tx.focus(crate::shell::view_focus(a).unwrap().to_owned(), true);
        });
        let sort = |h: &Offscreen| h.app().browser().requested_column_preferences(0);
        let before = sort(&h);
        key(&mut h, Key::Function(9));
        assert_eq!(sort(&h), before, "a direct sort key in the chooser");
        key(&mut h, Key::Home);
        let cur = |h: &Offscreen| h.app().browser().focused_entry().map(|e| e.display_name);
        let first = cur(&h);
        press(&mut h, Key::Command('j'), ctrl());
        assert!(first.is_some() && cur(&h) != first);

        click_node_by_key(&mut h, "chooser-filter-trigger");
        let before_opt = h.runtime().presented_focus_key().map(str::to_owned);
        press(&mut h, Key::Command('j'), ctrl());
        press(&mut h, Key::Command('j'), ctrl());
        assert_ne!(
            h.runtime().presented_focus_key().map(str::to_owned),
            before_opt
        );
        press(&mut h, Key::Command('['), ctrl());
        assert!(!active(&h).filter_open && chosen.borrow().is_none());
        focus_name_field(&mut h);
        press(&mut h, Key::Escape, ctrl());
        assert!(chosen.borrow().is_none());
        press(&mut h, Key::Command('['), ctrl());
        assert!(matches!(
            chosen.borrow().as_ref(),
            Some(Err(PortalError::Cancelled(_)))
        ));
    }
}

#[test]
fn a_floating_footer_card_replaces_the_line_over_the_chooser_footer() {
    let name = "a_floating_footer_card_replaces_the_line_over_the_chooser_footer";
    let save = |dir: &Path| {
        let kind = ChooserKind::SaveFile {
            current_name: Some("report.md".into()),
        };
        (chooser_request(dir.to_path_buf(), kind, vec![]), None)
    };
    run_chooser(name, "", save, |mut h, _, _folder| {
        let line = |h: &Offscreen, key: &str| {
            let mut elements = h.runtime_ref().elements().into_iter();
            let section = elements.find(|e| !e.exiting && e.key.as_deref() == Some(key));
            section.expect("a footer section").border_color
        };
        assert!(line(&h, "chooser-details").is_some());
        upd(&mut h, |app, tx| {
            app.look.slots.footer.card.margin = Some([0.0, 10.0, 10.0, 10.0]);
            tx.instant();
        });
        idle(&mut h);
        assert_eq!(line(&h, "chooser-details"), None);
        assert!(
            line(&h, "chooser-actions").is_some(),
            "between the sections"
        );
    });
}

#[test]
fn save_name_keeps_focus_when_a_folder_loads() {
    let path = format!("{MODULE}::save_name_keeps_focus_when_a_folder_loads");
    in_own_process(&path, &[], || {
        let ui = UiThread::claim().expect("UI thread");
        let folder = fixture();
        let documents = Location::local(folder.path().join("documents"));
        for mode in ["columns", "list", "icons"] {
            let req = chooser_request(
                folder.path().to_path_buf(),
                ChooserKind::SaveFile {
                    current_name: Some("report.md".into()),
                },
                vec![],
            );
            let (mut h, _chosen) = spawn_chooser(ui, mode, "", req, None);
            // A folder that lists after the name took focus, as a slow first listing does.
            h.app().open(documents.clone());
            assert!(
                h.run_until(PATIENCE, |h| {
                    h.app().browser().active_location() == Some(documents.clone())
                        && h.app().browser().column_entry_counts(0).is_some()
                }),
                "{mode}: the chooser enters documents"
            );
            idle(&mut h);
            type_text(&mut h, "notes");
            idle(&mut h);
            assert_eq!(
                active(&h).name.text,
                "notes.md",
                "{mode}: typing replaces the stem"
            );
        }
    });
}
