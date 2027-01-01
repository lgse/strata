// SPDX-License-Identifier: MIT

use std::{
    collections::HashSet,
    ffi::OsStr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use gio::prelude::*;
use rune::{Key, KeyEvent, Mods};
use strata_components::{
    context_menu::MenuModel,
    contract::{EntryId, Rect},
};
use strata_core::model::Location;
use strata_fs::adapters::{finder_alias_bytes, private_volumes};

use super::{
    launch::{command_line_at, recorded_in_recent_files},
    portal::tests::{MockPortal, MockReply, PrivateBus},
    recent::{MAX_PER_TYPE, State, load_from, parse_state, prune_unknown, record_in, save_to},
};
use crate::{
    App,
    commands::{self, On, Outcome},
    error_dialog,
    host::offscreen::Offscreen,
    menus, shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, fixture, in_own_process, remote::remote_file_entry, send_key},
};

const MODULE: &str = "open_with::tests";

fn types(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}
fn link_mime(dir: &Path) {
    if Path::new("/usr/share/mime").exists() {
        std::os::unix::fs::symlink("/usr/share/mime", dir.join("mime")).unwrap();
    }
}
fn open_fixture(h: &mut Offscreen, root: &Path) {
    h.app().open(Location::local(root));
    assert!(h.run_until(PATIENCE, |h| h.app().columns.listed(0)));
    while h.turn() {}
}
fn menu_run(h: &mut Offscreen, entry: Option<EntryId>, action: &'static str) {
    h.runtime().update(move |app, tx| {
        menus::open(
            app,
            menus::Request {
                depth: 0,
                entry,
                anchor: Rect::new(12.0, 12.0, 0.0, 0.0),
            },
            tx,
        )
    });
    assert!(h.run_until(PATIENCE, |h| if entry.is_some() {
        h.app().open_with.menu_selection.is_some()
    } else {
        h.app().open_with.folder_selection.is_some()
    }));
    h.runtime().update(move |app, tx| {
        app.menu.state.close();
        assert_eq!(
            commands::run(
                app,
                action,
                entry.map_or(On::Column(0), |id| On::Row((0, id))),
                tx
            ),
            Outcome::Ran
        );
    });
    while h.turn() {}
}
fn mkey(h: &mut Offscreen, key: Key, mods: Mods) {
    send_key(h, KeyEvent { key, mods });
    while h.turn() {}
}
fn key(h: &mut Offscreen, k: Key) {
    mkey(h, k, Mods::default());
}
fn type_str(h: &mut Offscreen, s: &str) {
    for ch in s.chars() {
        key(h, Key::Text(ch.to_string()));
    }
}
fn search_text(h: &Offscreen) -> String {
    h.app().open_with.form.as_ref().unwrap().search.text.clone()
}
fn settle(h: &mut Offscreen) {
    let until = std::time::Instant::now() + std::time::Duration::from_millis(80);
    while std::time::Instant::now() < until {
        h.turn();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

struct AdminOrLocalSource;
impl strata_fs::services::FileSource for AdminOrLocalSource {
    fn validate_location(
        &self,
        loc: &Location,
    ) -> Result<(), strata_fs::services::LocationValidationError> {
        if loc.is_administrator() {
            Ok(())
        } else {
            strata_fs::adapters::LocalFileSource.validate_location(loc)
        }
    }
    fn enumerate(
        &self,
        req: strata_fs::services::DirectoryRequest,
        emit: Rc<dyn Fn(strata_fs::services::DirectoryEvent)>,
    ) -> strata_fs::services::LoadHandle {
        use strata_fs::services::{DirectoryEvent, LoadHandle};
        if !req.location.is_administrator() {
            return strata_fs::adapters::LocalFileSource.enumerate(req, emit);
        }
        emit(DirectoryEvent::Batch {
            request_id: req.id,
            entries: vec![remote_file_entry(
                Location::uri("admin:///etc/hosts"),
                "hosts",
            )],
        });
        emit(DirectoryEvent::Finished {
            request_id: req.id,
            truncated: false,
            can_trash: Some(false),
            can_delete: Some(true),
        });
        LoadHandle::new(|| {})
    }
}

#[test]
fn recent_history_and_timed_player_command_lines() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recent-apps.toml");
    let mut st = State::default();
    record_in(&mut st, &types(&["text/plain"]), "alpha.desktop");
    record_in(
        &mut st,
        &types(&["text/plain", "image/png"]),
        "beta.desktop",
    );
    for i in 0..MAX_PER_TYPE + 2 {
        record_in(
            &mut st,
            &types(&["application/pdf"]),
            &format!("pdf-{i}.desktop"),
        );
    }
    let known: HashSet<String> = [
        "alpha.desktop",
        "beta.desktop",
        "pdf-6.desktop",
        "pdf-5.desktop",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    prune_unknown(&mut st, &known);
    save_to(&path, &mut st);
    let r = load_from(&path);
    assert!(
        r.recent_ids(&types(&["text/plain", "image/png"])) == ["beta.desktop", "alpha.desktop"]
            && r.recent_ids(&types(&["application/pdf"])) == ["pdf-6.desktop", "pdf-5.desktop"]
    );

    let mut exh = parse_state(&format!(
        "version = 1\n[types]\n\"text/plain\" = [{{ app = \"b.desktop\", seq = {} }}]\n",
        u64::MAX
    ))
    .unwrap();
    record_in(&mut exh, &types(&["text/plain"]), "g.desktop");
    assert!(
        exh.recent_ids(&types(&["text/plain"])) == ["g.desktop", "b.desktop"]
            && parse_state("not = [valid").is_err()
    );

    for (exec, secs, exp) in [
        ("mpv -- %U", 12.5, Some("mpv --start=12.500 -- %U")),
        ("vlc %f", 3.0, Some("vlc --start-time=3.000 %f")),
        (
            "env LC_ALL=C flatpak run io.mpv.Mpv @@u %U @@",
            7.25,
            Some("env LC_ALL=C flatpak run io.mpv.Mpv --start=7.250 @@u %U @@"),
        ),
        ("gedit %U", 5.0, None),
    ] {
        assert_eq!(command_line_at(exec, secs).as_deref(), exp);
    }

    let volume = tempfile::tempdir().unwrap();
    let _unlocked = private_volumes::declare_for_test(volume.path());
    for (file, recorded) in [
        (gio::File::for_path(dir.path().join("notes.txt")), true),
        (gio::File::for_path(volume.path().join("secret.txt")), false),
        (gio::File::for_uri("sftp://host/srv/report.pdf"), true),
        (gio::File::for_uri("recent:///report.pdf"), false),
    ] {
        assert_eq!(recorded_in_recent_files(&file), recorded, "{}", file.uri());
    }
}

#[test]
fn chooser_lifecycle_icons_typing_defaults_guards_and_footer_refusals() {
    let data_dirs = tempfile::tempdir().unwrap();
    link_mime(data_dirs.path());
    in_own_process(
        &format!("{MODULE}::chooser_lifecycle_icons_typing_defaults_guards_and_footer_refusals"),
        &[("XDG_DATA_DIRS", data_dirs.path().as_os_str())],
        || {
            use strata_desktop::keys::{
                Binding, Key as DK, Map,
                bindings::{ESCAPE, LEFT, OPEN_WITH},
            };
            let (sys_data, ud, cd) = (
                PathBuf::from(std::env::var_os("XDG_DATA_DIRS").unwrap()),
                glib::user_data_dir(),
                glib::user_config_dir(),
            );
            let (apps, direct, t_svg, bin, log) = (
                ud.join("applications"),
                ud.join("direct"),
                sys_data.join("icons/hicolor/scalable/apps"),
                ud.join("record-open"),
                ud.join("opened.log"),
            );
            for d in [&apps, &cd, &direct, &t_svg] {
                std::fs::create_dir_all(d).unwrap();
            }
            std::fs::write(
                &bin,
                format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n", log.display()),
            )
            .unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

            let (d_png, ts) = (direct.join("r.png"), t_svg.join("demo-vec.svg"));
            let mut png_bytes = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(32, 32, image::Rgba([220, 40, 40, 255]))
                .write_to(&mut png_bytes, image::ImageFormat::Png)
                .unwrap();
            std::fs::write(&d_png, png_bytes.into_inner()).unwrap();
            std::fs::write(
                &ts,
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48"><circle cx="24" cy="24" r="20" fill="#eab308"/></svg>"##,
            )
            .unwrap();

            for (id, name, icon) in [
                ("strata-alpha.desktop", "Alpha Viewer", String::new()),
                ("strata-beta.desktop", "Beta Editor", String::new()),
                (
                    "z-fp.desktop",
                    "Z-FP",
                    format!("Icon={}\n", d_png.to_string_lossy()),
                ),
                ("z-ts.desktop", "Z-TS", "Icon=demo-vec\n".into()),
            ] {
                std::fs::write(
                    apps.join(id),
                    format!(
                        "[Desktop Entry]\nType=Application\nName={name}\nExec={} {id} %U\nMimeType=text/plain;text/markdown;\n{icon}",
                        bin.display()
                    ),
                )
                .unwrap();
            }
            std::fs::write(
                cd.join("mimeapps.list"),
                "[Default Applications]\ntext/plain=strata-alpha.desktop;\ntext/markdown=strata-alpha.desktop;\n\
                 [Added Associations]\ntext/plain=strata-alpha.desktop;strata-beta.desktop;z-fp.desktop;z-ts.desktop;\ntext/markdown=strata-alpha.desktop;strata-beta.desktop;\n",
            )
            .unwrap();

            let mut host = Offscreen::with_source(
                Rc::new(AdminOrLocalSource),
                UiThread::claim().unwrap(),
                startup::load_settings(),
            );
            let sched = Arc::new(AtomicBool::new(false));
            host.app_mut()
                .window
                .set_image_cache(Arc::new(rune::ImageCache::new(Arc::new(move || {
                    if !sched.swap(true, Ordering::AcqRel) {
                        let f = Arc::clone(&sched);
                        glib::MainContext::default()
                            .invoke(move || f.store(false, Ordering::Release));
                    }
                }))));

            let folder = fixture();
            let unassoc_p = folder.path().join("unassociated.bin");
            std::fs::write(&unassoc_p, [0_u8, 1, 2, 3]).unwrap();
            std::os::unix::fs::symlink(
                folder.path().join("missing"),
                folder.path().join("broken-link"),
            )
            .unwrap();
            let unassoc = Location::local(&unassoc_p);
            open_fixture(&mut host, folder.path());

            assert!(
                host.app()
                    .browser()
                    .select_entries_by_name_at(0, &["readme.md".into(), "todo.txt".into()])
            );
            while host.turn() {}
            let todo_id =
                shell::id_of(host.app(), &Location::local(folder.path().join("todo.txt")));
            menu_run(&mut host, Some(todo_id), "open");
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(&log).map_or(0, |s| s.lines().count()) == 3
            }));

            host.runtime().update(|app, _| {
                super::open_location_at(app, &Location::uri("trash:///todo.txt"), None)
            });
            while host.turn() {}
            assert!(
                error_dialog::shown_details(host.app()).is_some_and(|(_, _, t, _, d)| t
                    == "Unable to open item"
                    && d.contains("Trash"))
            );
            key(&mut host, Key::Escape);

            let trigger = |h: &mut Offscreen, n: usize| {
                let l = unassoc.clone();
                h.runtime().update(move |app, _| {
                    for _ in 0..n {
                        super::open_location_at(app, &l, None);
                    }
                });
            };
            trigger(&mut host, 2);
            assert!(host.run_until(PATIENCE, |h| h.app().open_with.open));
            settle(&mut host);
            type_str(&mut host, "beta");
            trigger(&mut host, 1);
            settle(&mut host);
            assert_eq!(
                (host.app().open_with.opened, search_text(&host).as_str()),
                (1, "beta")
            );
            key(&mut host, Key::Escape);
            key(&mut host, Key::Escape);

            for block_modal in [false, true] {
                host.runtime().update(move |app, tx| {
                    shell::window_shown(app, block_modal, tx);
                    if block_modal {
                        error_dialog::show(app, error_dialog::Error::new("Busy", "Modal"));
                    }
                });
                while host.turn() {}
                trigger(&mut host, 1);
                settle(&mut host);
                assert!(!host.app().open_with.open);
            }
            key(&mut host, Key::Escape);

            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| {
                    s.tenxer_mode = false;
                    s.show_keybinding_hints = false;
                    s.keymap.set_bindings(
                        Map::Default,
                        ESCAPE,
                        vec![Binding::plain(DK::Escape), Binding::ctrl(DK::bracketleft)],
                    );
                    s.keymap.set_bindings(
                        Map::Default,
                        LEFT,
                        vec![Binding::plain(DK::Left), Binding::ctrl(DK::h)],
                    );
                    s.keymap.default.insert(
                        OPEN_WITH.id().into(),
                        toml::Value::Array(vec![toml::Value::String("<Control><Shift>o".into())]),
                    );
                });
                shell::live_keys(app).follow(shell::preferences(app));
            });
            while host.turn() {}

            let prev = rust_i18n::locale().to_string();
            rust_i18n::set_locale("fr");
            let exp_close = strata_core::i18n::tr("Close dialog");
            menu_run(&mut host, Some(todo_id), "open-with");
            let ck = format!(
                "{}-close",
                super::view::dialog_key(host.app().open_with.form.as_ref().unwrap().generation)
            );
            let cl = host
                .runtime()
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(ck.as_str()))
                .and_then(|e| e.label);
            rust_i18n::set_locale(&prev);
            assert!(exp_close != "Close dialog" && cl.as_deref() == Some(exp_close.as_str()));

            let focus_row0 = |h: &mut Offscreen| {
                let r0 =
                    super::view::row_key(h.app().open_with.form.as_ref().unwrap().generation, 0);
                h.runtime().update(move |app, tx| {
                    if let Some(f) = app.open_with.form.as_mut() {
                        f.search.focused = false;
                    }
                    tx.focus(r0, true);
                });
                while h.turn() {}
            };
            focus_row0(&mut host);
            mkey(
                &mut host,
                Key::Text("h".into()),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            focus_row0(&mut host);
            key(&mut host, Key::Text("a\nb".into()));
            assert_eq!(search_text(&host), "");
            focus_row0(&mut host);
            key(&mut host, Key::Text("日本語".into()));
            assert_eq!(search_text(&host), "日本語");
            mkey(
                &mut host,
                Key::Text("[".into()),
                Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                },
            );
            assert_eq!(search_text(&host), "");

            type_str(&mut host, "no-match");
            assert_eq!(host.app().open_with.form.as_ref().unwrap().selected, None);
            key(&mut host, Key::Escape);
            assert!(host.app().open_with.open && search_text(&host).is_empty());
            let cts = host
                .app()
                .open_with
                .form
                .as_ref()
                .unwrap()
                .content_types
                .clone();
            key(&mut host, Key::Down);
            host.runtime()
                .update(|app, _| super::toggle_always_use(app));
            key(&mut host, Key::Enter);
            assert!(
                !host.app().open_with.open
                    && host.run_until(PATIENCE, |_| std::fs::read_to_string(&log)
                        .is_ok_and(|s| s.contains("strata-beta.desktop")))
                    && !cts.is_empty()
                    && cts
                        .iter()
                        .all(|ct| gio::AppInfo::default_for_type(ct, false)
                            .unwrap()
                            .id()
                            .as_deref()
                            == Some("strata-beta.desktop"))
            );

            // Default-map open-with shortcut flashes refusals in footer and opens valid file.
            let empty = tempfile::tempdir().unwrap();
            let open_sel = |h: &mut Offscreen, loc: Location, sel: Option<&str>| {
                let t = loc.clone();
                h.app().open(loc);
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&t)
                        && h.app()
                            .browser()
                            .column_snapshot(0)
                            .is_some_and(|c| !c.loading)
                }));
                let n = sel.map(str::to_owned);
                h.runtime().update(move |app, tx| {
                    if let Some(n) = n {
                        app.browser.select_entries_by_name_at(0, &[n]);
                    }
                    shell::settle(app, tx);
                    tx.focus(crate::columns::VIEW, true);
                });
                while h.turn() {}
            };
            let flash = |h: &Offscreen| {
                crate::test_support::view::all(&h.tree(), &|n| n["key"] == "footer-flash")
                    .first()
                    .map(|n| crate::test_support::view::text(n, "name"))
            };
            let shortcut = Mods {
                ctrl: true,
                cmd: true,
                shift: true,
                ..Mods::default()
            };
            for (loc, sel, exp) in [
                (Location::local(empty.path()), None, Some("Nothing to open")),
                (
                    Location::local(folder.path()),
                    Some("broken-link"),
                    Some("Broken symbolic links cannot be opened with an application"),
                ),
                (
                    Location::uri("admin:///etc"),
                    Some("hosts"),
                    Some(super::launch::ADMINISTRATOR_OPEN_REFUSAL),
                ),
                (Location::local(folder.path()), Some("todo.txt"), None),
            ] {
                open_sel(&mut host, loc, sel);
                mkey(&mut host, Key::Command('o'), shortcut);
                if let Some(exp) = exp {
                    assert!(
                        host.run_until(PATIENCE, |h| flash(h).as_deref() == Some(exp))
                            && !host.app().open_with.open
                    );
                    host.runtime()
                        .frame(strata_components::filter_bar::FLASH_FOR + 0.1);
                    while host.turn() {}
                    assert_eq!(flash(&host), None);
                } else {
                    assert!(
                        host.run_until(PATIENCE, |h| h.app().open_with.open)
                            && flash(&host).is_none()
                    );
                }
            }

            // HiDPI icon rasterization, store cache persistence, and window image cache poll.
            let img = |h: &Offscreen, id: &str| {
                let spec = h
                    .app()
                    .open_with
                    .form
                    .as_ref()?
                    .entries
                    .iter()
                    .find(|e| e.app.id().as_deref() == Some(id))?
                    .icon
                    .as_ref()?;
                h.app().open_with.icons.cached_image(
                    spec,
                    super::view::APP_ICON,
                    h.runtime_ref().window_scale(),
                )
            };
            assert!(
                host.run_until(PATIENCE, |h| img(h, "z-fp.desktop").is_some()
                    && img(h, "z-ts.desktop").is_some_and(|im| im.size() == Some([22, 22])
                        && h.runtime_ref().images.has_slot(im.pixels(), 0)))
            );
            let fp_id = img(&host, "z-fp.desktop").unwrap().id();
            std::fs::remove_file(&d_png).unwrap();
            type_str(&mut host, "z-");
            key(&mut host, Key::Escape);
            assert_eq!(img(&host, "z-fp.desktop").unwrap().id(), fp_id);
            let vp = host.runtime_ref().window_viewport();
            host.runtime().set_viewport(vp, 2.0);
            assert!(host.run_until(PATIENCE, |h| {
                img(h, "z-ts.desktop").is_some_and(|im| {
                    im.size() == Some([44, 44]) && h.runtime_ref().images.has_slot(im.pixels(), 0)
                })
            }));
        },
    );
}

#[test]
fn a_file_strata_only_claims_as_an_archive_never_opens_in_strata_again() {
    let data_dirs = tempfile::tempdir().unwrap();
    link_mime(data_dirs.path());
    in_own_process(
        &format!("{MODULE}::a_file_strata_only_claims_as_an_archive_never_opens_in_strata_again"),
        &[("XDG_DATA_DIRS", data_dirs.path().as_os_str())],
        || {
            let (apps, config) = (
                glib::user_data_dir().join("applications"),
                glib::user_config_dir(),
            );
            let log = glib::user_data_dir().join("opened.log");
            let bin = glib::user_data_dir().join("record-open");
            for dir in [&apps, &config] {
                std::fs::create_dir_all(dir).unwrap();
            }
            std::fs::write(
                &bin,
                format!(
                    "#!/bin/sh\nprintf '%s\\n' \"$1\" >> \"{}\"\n",
                    log.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            for (id, name) in [
                ("io.github.lgse.Strata", "Strata"),
                ("unpacker", "Unpacker"),
            ] {
                std::fs::write(
                    apps.join(format!("{id}.desktop")),
                    format!(
                        "[Desktop Entry]\nType=Application\nName={name}\nExec={} {id} %U\n",
                        bin.display()
                    ),
                )
                .unwrap();
            }
            std::fs::write(
                config.join("mimeapps.list"),
                "[Added Associations]\napplication/zip=io.github.lgse.Strata.desktop;\n\
                 application/gzip=io.github.lgse.Strata.desktop;unpacker.desktop;\n",
            )
            .unwrap();

            let folder = tempfile::tempdir().unwrap();
            let (book, scan) = (
                folder.path().join("book.epub"),
                folder.path().join("scan.ps.gz"),
            );
            std::fs::write(&book, b"PK\x03\x04").unwrap();
            std::fs::write(&scan, b"\x1f\x8b\x08\x00").unwrap();
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            open_fixture(&mut host, folder.path());
            let open = |host: &mut Offscreen, path: &Path| {
                let location = Location::local(path);
                host.runtime()
                    .update(move |app, _| super::open_location_at(app, &location, None));
            };

            open(&mut host, &scan);
            assert!(host.run_until(PATIENCE, |_| log.exists()));
            open(&mut host, &book);
            assert!(host.run_until(PATIENCE, |h| h.app().open_with.open));
            key(&mut host, Key::Enter);
            assert!(host.run_until(PATIENCE, |_| {
                std::fs::read_to_string(&log).is_ok_and(|opened| opened == "unpacker\nunpacker\n")
            }));
        },
    );
}

#[test]
fn finder_alias_navigates_into_its_folder_or_reports_a_missing_target() {
    in_own_process(
        &format!("{MODULE}::finder_alias_navigates_into_its_folder_or_reports_a_missing_target"),
        &[],
        || {
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            let share = tempfile::tempdir().unwrap();
            let volume = format!(
                "/Volumes/{}",
                share.path().file_name().unwrap().to_string_lossy()
            );
            let target = share.path().join("projects");
            std::fs::create_dir(&target).unwrap();
            let (alias, broken) = (
                share.path().join("projects alias"),
                share.path().join("archive alias"),
            );
            std::fs::write(&alias, finder_alias_bytes(&volume, &["projects"])).unwrap();
            std::fs::write(&broken, finder_alias_bytes(&volume, &["archive"])).unwrap();
            open_fixture(&mut host, share.path());

            host.runtime().update(move |app, _| {
                super::open_location_at(app, &Location::local(alias), None);
            });
            let expected = Location::local(&target);
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&expected)
            }));

            host.runtime().update(move |app, _| {
                super::open_location_at(app, &Location::local(broken), None);
            });
            assert!(host.run_until(PATIENCE, |h| {
                error_dialog::shown_details(h.app()).is_some_and(|(_, _, title, _, detail)| {
                    title == "Unable to open item"
                        && detail == "The target of this alias could not be found"
                })
            }));
        },
    );
}

fn in_alpha_viewer_window(test: &str, run: impl FnOnce(&Path, Offscreen)) {
    let data_dirs = tempfile::tempdir().unwrap();
    link_mime(data_dirs.path());
    in_own_process(
        &format!("{MODULE}::{test}"),
        &[("XDG_DATA_DIRS", data_dirs.path().as_os_str())],
        || {
            let apps = glib::user_data_dir().join("applications");
            let config = glib::user_config_dir();
            std::fs::create_dir_all(&apps).unwrap();
            std::fs::create_dir_all(&config).unwrap();
            std::fs::write(
                apps.join("strata-alpha.desktop"),
                "[Desktop Entry]\nType=Application\nName=Alpha\nExec=/bin/true %U\nMimeType=text/plain;text/markdown;\n",
            )
            .unwrap();
            std::fs::write(
                config.join("mimeapps.list"),
                "[Default Applications]\ntext/plain=strata-alpha.desktop;\ntext/markdown=strata-alpha.desktop;\n",
            )
            .unwrap();
            let folder = fixture();
            std::fs::write(folder.path().join("data.bin"), [0_u8, 1, 2, 3]).unwrap();
            std::os::unix::fs::symlink("missing", folder.path().join("broken-link")).unwrap();
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            open_fixture(&mut host, folder.path());
            run(folder.path(), host);
        },
    );
}

fn open_menu(app: &mut App, entry: Option<EntryId>, tx: &mut rune::Tx) {
    let anchor = Rect::new(12.0, 12.0, 0.0, 0.0);
    let request = menus::Request {
        depth: 0,
        entry,
        anchor,
    };
    menus::open(app, request, tx);
}

/// The menu as it opens, and as it stands once its lookup has finished.
fn menu_before_and_after_lookup(
    h: &mut Offscreen,
    entry: Option<EntryId>,
) -> (MenuModel, MenuModel) {
    let mut opened = None;
    h.runtime().update_if(|app, tx| {
        open_menu(app, entry, tx);
        opened = app.menu.state.model().cloned();
        true
    });
    assert!(h.run_until(PATIENCE, |h| h.app().open_with.menu_lookup.is_none()));
    (opened.unwrap(), h.app().menu.state.model().unwrap().clone())
}

#[test]
fn menu_rows_hold_still_when_the_lookup_finishes() {
    in_alpha_viewer_window(
        "menu_rows_hold_still_when_the_lookup_finishes",
        |folder, mut host| {
            let todo = shell::id_of(host.app(), &Location::local(folder.join("todo.txt")));
            for entry in [Some(todo), None] {
                let (opened, settled) = menu_before_and_after_lookup(&mut host, entry);
                assert_eq!(opened, settled, "{entry:?}");
            }
            for (other, shares_default) in [("readme.md", true), ("data.bin", false)] {
                let names = [other.into(), "todo.txt".into()];
                assert!(host.app().browser().select_entries_by_name_at(0, &names));
                while host.turn() {}
                let (mut opened, settled) = menu_before_and_after_lookup(&mut host, Some(todo));
                let open = opened
                    .sections
                    .iter_mut()
                    .flat_map(|section| &mut section.items)
                    .find(|item| &*item.action == "open")
                    .unwrap();
                assert!(!std::mem::replace(&mut open.enabled, shares_default));
                assert_eq!(opened, settled, "{other}");
            }
        },
    );
}

#[test]
fn open_with_chosen_before_the_lookup_finishes_runs_then() {
    in_alpha_viewer_window(
        "open_with_chosen_before_the_lookup_finishes_runs_then",
        |folder, mut host| {
            let id = |h: &Offscreen, name: &str| {
                shell::id_of(h.app(), &Location::local(folder.join(name)))
            };
            let choose_at_once = |h: &mut Offscreen, entry: Option<EntryId>| {
                h.runtime().update(move |app, tx| {
                    open_menu(app, entry, tx);
                    assert!(app.open_with.menu_lookup.is_some());
                    app.menu.state.close();
                    let on = entry.map_or(On::Column(0), |id| On::Row((0, id)));
                    assert_eq!(commands::run(app, "open-with", on, tx), Outcome::Ran);
                });
            };
            let todo = id(&host, "todo.txt");
            for entry in [Some(todo), None] {
                choose_at_once(&mut host, entry);
                assert!(
                    host.run_until(PATIENCE, |h| h.app().open_with.open),
                    "{entry:?}"
                );
                host.runtime().update(|app, _| super::cancel(app));
                while host.turn() {}
            }
            let broken = id(&host, "broken-link");
            choose_at_once(&mut host, Some(broken));
            assert!(host.run_until(PATIENCE, |h| {
                error_dialog::shown_details(h.app()).is_some_and(|shown| {
                    shown.4 == "Broken symbolic links cannot be opened with an application"
                })
            }));
        },
    );
}

#[test]
fn flatpak_portal_ask_flags_and_batch_outcomes() {
    let full = format!("{MODULE}::flatpak_portal_ask_flags_and_batch_outcomes");
    let bus = (std::env::var("STRATA_ISOLATED_TEST").as_deref() != Ok(full.as_str()))
        .then(PrivateBus::start);
    let addr = bus
        .as_ref()
        .map(|b| b.address().to_owned())
        .or_else(|| std::env::var("DBUS_SESSION_BUS_ADDRESS").ok())
        .unwrap();

    in_own_process(
        &full,
        &[("DBUS_SESSION_BUS_ADDRESS", OsStr::new(&addr))],
        || {
            super::apps::set_uses_portal_for_test(Some(true));
            let portal = MockPortal::start_on(&addr);
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let wait = |h: &mut Offscreen, n: usize| {
                assert!(h.run_until(PATIENCE, |_| portal.calls().len() >= n));
                while h.turn() {}
            };
            let (tp, rp, dp) = (
                std::fs::canonicalize(folder.path().join("todo.txt")).unwrap(),
                std::fs::canonicalize(folder.path().join("readme.md")).unwrap(),
                std::fs::canonicalize(folder.path()).unwrap(),
            );
            let todo_id =
                shell::id_of(host.app(), &Location::local(folder.path().join("todo.txt")));

            menu_run(&mut host, Some(todo_id), "open-with");
            wait(&mut host, 1);
            assert!(
                !host.app().open_with.open
                    && portal.calls()[0].ask == Some(true)
                    && portal.calls()[0].fd_path.as_deref() == Some(tp.as_path())
            );

            portal.clear_calls();
            assert!(
                host.app()
                    .browser()
                    .select_entries_by_name_at(0, &["readme.md".into(), "todo.txt".into()])
            );
            while host.turn() {}
            menu_run(&mut host, Some(todo_id), "open");
            wait(&mut host, 2);
            let calls = portal.calls();
            assert!(
                calls.len() == 2
                    && calls
                        .iter()
                        .all(|c| c.method == "OpenFile" && c.ask == Some(false))
                    && calls
                        .iter()
                        .any(|c| c.fd_path.as_deref() == Some(rp.as_path()))
                    && calls
                        .iter()
                        .any(|c| c.fd_path.as_deref() == Some(tp.as_path()))
            );

            portal.clear_calls();
            menu_run(&mut host, None, "open-with");
            wait(&mut host, 1);
            assert!(
                portal.calls()[0].ask == Some(true)
                    && portal.calls()[0].fd_path.as_deref() == Some(dp.as_path())
            );

            for (reply, expect_err) in
                [(MockReply::cancelled(), false), (MockReply::failed(), true)]
            {
                portal.clear_calls();
                portal.queue_reply(reply);
                let f = vec![
                    gio::File::for_path(folder.path().join("readme.md")),
                    gio::File::for_path(folder.path().join("todo.txt")),
                ];
                host.runtime().update(move |app, _| {
                    super::launch::launch_with_portal(f, true, app.open_with.later.clone())
                });
                if expect_err {
                    assert!(
                        host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app())
                            .is_some_and(|d| d.2 == "Unable to open file"))
                            && portal.calls().len() == 1
                    );
                } else {
                    wait(&mut host, 1);
                    settle(&mut host);
                    assert!(
                        portal.calls().len() == 1
                            && error_dialog::shown_details(host.app()).is_none()
                    );
                }
            }
        },
    );
}
