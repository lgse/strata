// SPDX-License-Identifier: MIT

mod download_progress;
mod filter_confirm;
mod sidebar;
mod tenxer_hints;
mod tenxer_tab;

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
use strata_components::search_palette::Hint;
use strata_core::{
    i18n::tr,
    model::{EntryKind, FileEntry, Location},
};
use strata_kit::icons::IconName;

use super::{
    NAME_KEY, accept,
    options::{build_choices, normalize_portal_filters},
    source::{ChooserFileSource, CompiledFilter, chooser_entry_allowed, glob_matches},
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
fn pat_filter(label: &str, pat: &str) -> PortalFileFilter {
    PortalFileFilter {
        label: label.into(),
        rules: vec![FilterRule::Pattern(pat.into())],
    }
}
fn file_entry(path: &str, kind: EntryKind) -> FileEntry {
    let pb = PathBuf::from(path);
    let name = pb
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    FileEntry {
        kind,
        ..remote_file_entry(Location::local(&pb), &name)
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
    for (p, n, ok) in [
        ("*.rs", "main.rs", true),
        ("*.rs", "main.txt", false),
        ("?", "", false),
        ("report-[0-9]?.csv", "report-1a.csv", true),
        ("report-[!0-9].csv", "report-3.csv", false),
        ("[abc", "[abc", true),
        ("[ü]", "ü", true),
    ] {
        assert_eq!(glob_matches(p, n), ok, "{p:?}/{n:?}");
    }
    let png_f = CompiledFilter::new(PortalFileFilter {
        label: "PNG".into(),
        rules: vec![FilterRule::MimeType("image/png".into())],
    });
    let (png, txt, dir) = (
        file_entry("/tmp/p.png", EntryKind::File),
        file_entry("/tmp/r.txt", EntryKind::File),
        file_entry("/tmp/pics", EntryKind::Directory),
    );
    assert!(chooser_entry_allowed(Some(&png_f), false, None, &png));
    assert!(!chooser_entry_allowed(Some(&png_f), false, None, &txt));
    assert!(chooser_entry_allowed(Some(&png_f), false, None, &dir));
    assert!(!chooser_entry_allowed(None, true, None, &png));
    let usb = PathBuf::from("/media/usb");
    assert!(chooser_entry_allowed(
        None,
        false,
        Some(&usb),
        &file_entry("/media/usb/p.png", EntryKind::File)
    ));
    assert!(!chooser_entry_allowed(None, false, Some(&usb), &png));

    let extra = PortalFileFilter {
        label: "Images".into(),
        rules: vec![FilterRule::MimeType("image/*".into())],
    };
    assert_eq!(
        normalize_portal_filters(&[pat_filter("Text", "*.txt")], Some(&extra)).1,
        Some(1)
    );
    let mut c = build_choices(&[PortalChoice {
        id: "ro".into(),
        label: "RO".into(),
        pairs: vec![],
        initial_selection: "true".into(),
    }]);
    c[0].choose_index(99);
    assert_eq!(c[0].value(), ("ro".into(), "true".into()));
}

fn spawn_chooser(
    ui: UiThread,
    mode: &str,
    extra: &str,
    req: ChooserRequest,
    limit: Option<PathBuf>,
) -> (Offscreen, Chosen) {
    let cfg = strata_core::storage::config_directory().join("settings.toml");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(
        cfg,
        format!("mode = \"theme\"\ntheme = \"azure-glow\"\nbrowser_mode = \"{mode}\"\n{extra}"),
    )
    .unwrap();
    let initial = req.initial_directory.clone();
    let chosen: Chosen = Rc::default();
    let slot = chosen.clone();
    let cb: Box<dyn FnOnce(Result<SelectedResult, PortalError>)> =
        Box::new(move |r| *slot.borrow_mut() = Some(r));
    let app = App::new_chooser(
        &ui,
        startup::load_settings(),
        (req, ChooserFileSource::new(limit), None, cb),
    );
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

fn wait_revealed(h: &mut Offscreen, folder: &Path, focused: &str) {
    let target = Location::local(folder);
    assert!(h.run_until(PATIENCE, |h| {
        !h.app().palette.state().is_open()
            && h.app().browser().active_location() == Some(target.clone())
            && h.app()
                .browser()
                .focused_entry()
                .is_some_and(|e| e.display_name == focused)
    }));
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

fn focus_entry_in_view(h: &mut Offscreen, path: &Path) {
    let loc = Location::local(path);
    h.runtime().update(move |a: &mut App, tx: &mut Tx| {
        let id = crate::shell::id_of(a, &loc);
        (crate::shell::shown_view(a).unwrap().rows.select_only)(a, (0, id), tx);
        crate::shell::publish(a);
        tx.focus(crate::shell::view_focus(a).unwrap().to_owned(), true);
    });
    idle(h);
}

fn focus_name_field(h: &mut Offscreen) {
    h.runtime().update(|a: &mut App, tx: &mut Tx| {
        if let Some(c) = a.chooser.active.as_mut() {
            c.name.focused = true;
        }
        tx.focus(NAME_KEY, true);
    });
    idle(h);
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
    h.runtime().update(move |a: &mut App, _| {
        let c = a.chooser.active.as_mut().unwrap();
        c.name.replace_text(owned);
        if edited {
            c.filename_edited = true;
        }
    });
    idle(h);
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
fn global_search_duplicate_labels_outside_wheel_and_archive_enter() {
    in_own_process(
        &format!("{MODULE}::global_search_duplicate_labels_outside_wheel_and_archive_enter"),
        &[],
        || {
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
                ("bundle.zip", EMPTY_ZIP),
                ("helper.skill", EMPTY_ZIP),
            ] {
                std::fs::write(folder.path().join(f), b).unwrap();
            }

            // 1. SaveFile Ctrl+K enters folder preserving save name; Enter hint says "select".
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
                let enter = h
                    .app()
                    .palette
                    .state()
                    .mode()
                    .unwrap()
                    .hints
                    .iter()
                    .find(|x| x.icon == Some(IconName::Enter))
                    .cloned();
                assert_eq!(enter, Some(Hint::icon(IconName::Enter, tr("select"))));
                key(&mut h, Key::Enter);
                assert!(h.run_until(PATIENCE, |h| !h.app().palette.state().is_open()
                    && h.app().browser().active_location() == Some(Location::local(&dest))));
                assert!(chosen.borrow().is_none() && active(&h).name.text == "new-report.md");
                assert_eq!(
                    accept_uris(&mut h, &chosen),
                    [local_uri(&dest.join("new-report.md")).unwrap()]
                );
            }

            // 2. Open with filter: dropdown blocks Ctrl+K, filtered Enter reveals without submitting.
            {
                let req = chooser_request(
                    folder.path().to_path_buf(),
                    ChooserKind::Open {
                        directory: false,
                        multiple: false,
                    },
                    vec![pat_filter("Text", "*.txt")],
                );
                let (mut h, chosen) =
                    spawn_chooser(ui, "list", "search_open_files_directly = true\n", req, None);
                h.app_mut().chooser.active.as_mut().unwrap().filter_open = true;
                press(&mut h, Key::Text("k".into()), ctrl());
                assert!(!h.app().palette.state().is_open());
                h.app_mut().chooser.active.as_mut().unwrap().filter_open = false;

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
                wait_revealed(&mut h, &reports, "quarterly.txt");
                assert!(chosen.borrow().is_none());
                assert_eq!(accept_uris(&mut h, &chosen), [local_uri(&txt).unwrap()]);
            }

            // 3. Duplicate-label filters & choices resolve by index and report in SelectedResult.
            {
                let jpg_f = pat_filter("Images", "*.jpg");
                let mut req = chooser_request(
                    folder.path().to_path_buf(),
                    ChooserKind::Open {
                        directory: false,
                        multiple: false,
                    },
                    vec![pat_filter("Images", "*.png"), jpg_f.clone()],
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
                let (mut h, chosen) = spawn_chooser(ui, "list", "", req, None);
                pick_filter(&mut h, "option1");
                assert!(h.run_until(PATIENCE, |h| {
                    let n = crate::test_support::view::drawn(h);
                    n.iter().any(|x| x == "photo.jpg") && !n.iter().any(|x| x == "photo.png")
                }));
                click_node_by_key(&mut h, "chooser-choice-0-fmt-trigger");
                click_node_by_key(&mut h, "option1");
                set_name(&mut h, "photo.jpg", true);
                assert_eq!(
                    accept_uris(&mut h, &chosen),
                    [local_uri(&folder.path().join("photo.jpg")).unwrap()]
                );
                let res = chosen.borrow();
                let res = res.as_ref().unwrap().as_ref().unwrap();
                assert_eq!(
                    (res.current_filter.as_ref(), res.choices.as_slice()),
                    (Some(&jpg_f), &[("fmt".into(), "b".into())][..])
                );
            }

            // 4. Columns chooser: Ctrl+\ ignored, Space previews archive, Enter accepts .zip & auto-previewed .skill.
            {
                let (mut h, chosen) = spawn_chooser(
                    ui,
                    "columns",
                    "single_click_previews = false\n",
                    open_req(folder.path(), false, false),
                    None,
                );
                assert!(!crate::shell::preferences(h.app()).arrow_navigation_scoped);
                press(&mut h, Key::Text("\\".into()), ctrl());
                assert!(!crate::shell::preferences(h.app()).arrow_navigation_scoped);
                let cfg = strata_core::storage::config_directory().join("settings.toml");
                assert!(
                    !std::fs::read_to_string(cfg)
                        .unwrap_or_default()
                        .contains("arrow_navigation_scoped = true")
                );
                let arc = folder.path().join("bundle.zip");
                focus_entry_in_view(&mut h, &arc);
                key(&mut h, Key::Text(" ".into()));
                assert_eq!(
                    crate::preview::current_entry(h.app()).map(|e| e.display_name.as_str()),
                    Some("bundle.zip")
                );
                key(&mut h, Key::Escape);
                assert!(crate::preview::current_entry(h.app()).is_none());
                key(&mut h, Key::Enter);
                assert_eq!(finish_uris(&mut h, &chosen), [local_uri(&arc).unwrap()]);
                assert!(!crate::preview::owns_focus(h.app()));
            }
            {
                let (mut h, chosen) = spawn_chooser(
                    ui,
                    "columns",
                    "single_click_previews = true\n",
                    open_req(folder.path(), false, false),
                    None,
                );
                let skill = folder.path().join("helper.skill");
                focus_entry_in_view(&mut h, &skill);
                key(&mut h, Key::Enter);
                assert_eq!(finish_uris(&mut h, &chosen), [local_uri(&skill).unwrap()]);
                assert!(!crate::preview::owns_focus(h.app()));
            }

            // 5. Open filter modal dismisses & forwards outside wheel to listing.
            let many = tempfile::tempdir().unwrap();
            for i in 0..80 {
                std::fs::write(many.path().join(format!("item-{i:03}.txt")), "x").unwrap();
            }
            let req = chooser_request(
                many.path().to_path_buf(),
                ChooserKind::Open {
                    directory: false,
                    multiple: false,
                },
                vec![pat_filter("All", "*"), pat_filter("Txt", "*.txt")],
            );
            let (mut h, _) = spawn_chooser(ui, "list", "", req, None);
            click_node_by_key(&mut h, "chooser-filter-trigger");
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
                !active(&h).filter_open
                    && h.app().list.single.pane.collection().scroll_offset() > 0.0
            );
        },
    );
}

#[test]
fn escape_order_image_job_cancellation_and_structural_aliases() {
    use strata_desktop::keys::{
        Binding, Key as DK, Map,
        bindings::{DOWN, ENTER, ESCAPE},
    };

    struct Job {
        cancel: Arc<AtomicBool>,
        rel: mpsc::Sender<()>,
        saw: Arc<AtomicBool>,
        ran: Arc<AtomicBool>,
    }

    in_own_process(
        &format!("{MODULE}::escape_order_image_job_cancellation_and_structural_aliases"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let folder = fixture();
            for f in ["note.txt", "converted.png", "alpha.png", "beta.png"] {
                std::fs::write(folder.path().join(f), f).unwrap();
            }
            let txt_f = pat_filter("Text", "*.txt");
            let png_all = vec![pat_filter("PNG", "*.png"), pat_filter("All", "*")];

            // 1. Default & 10xer Escape ordering (dropdown -> preview/Name -> download -> cancel).
            for tenxer in [false, true] {
                let req = chooser_request(
                    folder.path().to_path_buf(),
                    ChooserKind::Open {
                        directory: false,
                        multiple: false,
                    },
                    vec![txt_f.clone()],
                );
                let extra = if tenxer {
                    "tenxer_mode = true\n"
                } else {
                    "single_click_previews = false\n"
                };
                let (mut h, chosen) = spawn_chooser(ui, "list", extra, req, None);
                if !tenxer {
                    focus_name_field(&mut h);
                    h.app_mut().chooser.active.as_mut().unwrap().filter_open = true;
                    key(&mut h, Key::Escape);
                    assert!(!active(&h).filter_open);
                    focus_entry_in_view(&mut h, &folder.path().join("note.txt"));
                    key(&mut h, Key::Text(" ".into()));
                    focus_name_field(&mut h);
                    key(&mut h, Key::Escape);
                    assert!(crate::preview::current_entry(h.app()).is_none());
                }
                let (url, stop) = stall_http_server();
                let cancel = start_url_download_from_name(&mut h, &url);
                if tenxer {
                    h.app_mut().chooser.active.as_mut().unwrap().filter_open = true;
                    key(&mut h, Key::Escape);
                    assert!(!active(&h).filter_open);
                    key(&mut h, Key::Escape);
                    let vf = crate::shell::view_focus(h.app());
                    assert_eq!(h.runtime().presented_focus_key(), vf);
                    assert!(active(&h).download_in_progress());
                }
                key(&mut h, Key::Escape);
                assert!(cancel.load(Ordering::SeqCst));
                drop(stop);
                if !tenxer {
                    focus_name_field(&mut h);
                }
                key(&mut h, Key::Escape);
                assert!(matches!(
                    chosen.borrow().as_ref(),
                    Some(Err(PortalError::Cancelled(_)))
                ));
            }

            // 2. Image job cancellation on edit/filter switch vs preservation on URL download & no-op.
            {
                let req = chooser_request(
                    folder.path().to_path_buf(),
                    ChooserKind::Open {
                        directory: false,
                        multiple: false,
                    },
                    png_all.clone(),
                );
                let (mut h, chosen) = spawn_chooser(ui, "list", "", req, None);
                let out = folder.path().join("converted.png");
                let start = |h: &mut Offscreen| {
                    let (rel, rx) = mpsc::channel();
                    let (saw, ran) = (
                        Arc::new(AtomicBool::new(false)),
                        Arc::new(AtomicBool::new(false)),
                    );
                    let (s, r, o) = (saw.clone(), ran.clone(), out.clone());
                    h.runtime().update(move |a, _| {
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
                    idle(h);
                    Job {
                        cancel: active(h).download_cancel.clone().unwrap(),
                        rel,
                        saw,
                        ran,
                    }
                };
                let check_cancel = |h: &mut Offscreen, j: Job| {
                    assert!(j.cancel.load(Ordering::SeqCst) && !active(h).download_in_progress());
                    assert_eq!(active(h).error.as_deref(), Some(CHANGED));
                    j.rel.send(()).unwrap();
                    assert!(h.run_until(PATIENCE, |_| j.saw.load(Ordering::SeqCst)));
                    idle(h);
                    assert!(!j.ran.load(Ordering::SeqCst));
                };

                focus_name_field(&mut h);
                set_name(&mut h, "https://x/p.jpg", true);
                let j1 = start(&mut h);
                key(&mut h, Key::Backspace);
                check_cancel(&mut h, j1);

                let j2 = start(&mut h);
                pick_filter(&mut h, "option1");
                check_cancel(&mut h, j2);

                let (url, stop) = stall_http_server();
                let dl = start_url_download_from_name(&mut h, &url);
                key(&mut h, Key::Backspace);
                pick_filter(&mut h, "option0");
                assert!(!dl.load(Ordering::SeqCst));
                h.runtime().update(|a, _| {
                    a.chooser.active.as_mut().unwrap().cancel_download();
                });
                idle(&mut h);
                drop(stop);

                let j3 = start(&mut h);
                pick_filter(&mut h, "option0");
                h.runtime().update(|a, _| super::state::name_changed(a));
                idle(&mut h);
                assert!(!j3.cancel.load(Ordering::SeqCst));
                j3.rel.send(()).unwrap();
                assert_eq!(finish_uris(&mut h, &chosen), [local_uri(&out).unwrap()]);
                assert!(j3.ran.load(Ordering::SeqCst) && !j3.saw.load(Ordering::SeqCst));
            }

            // 3. Structural aliases in chooser Name field and filter dropdown.
            {
                let req = chooser_request(
                    folder.path().to_path_buf(),
                    ChooserKind::SaveFile {
                        current_name: Some("r.png".into()),
                    },
                    png_all,
                );
                let (mut h, chosen) = spawn_chooser(ui, "list", "", req, None);
                h.runtime().update(|a, _| {
                    crate::shell::saved(a).change(|s| {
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
                        ] {
                            s.keymap.set_bindings(Map::Default, cmd, bs);
                        }
                    });
                });
                idle(&mut h);
                focus_name_field(&mut h);
                set_name(&mut h, "", false);
                type_text(&mut h, "oj");
                assert!(active(&h).name.text == "oj" && chosen.borrow().is_none());

                h.runtime().update(|a, tx| {
                    a.chooser.active.as_mut().unwrap().name.focused = false;
                    tx.focus(crate::shell::view_focus(a).unwrap().to_owned(), true);
                });
                idle(&mut h);
                key(&mut h, Key::Home);
                let cur = |h: &Offscreen| h.app().browser().focused_entry().map(|e| e.display_name);
                let first = cur(&h);
                press(&mut h, Key::Command('j'), ctrl());
                assert_ne!(cur(&h), first);

                click_node_by_key(&mut h, "chooser-filter-trigger");
                assert!(active(&h).filter_open);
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
        },
    );
}
