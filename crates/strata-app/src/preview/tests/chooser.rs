// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use strata_components::{media_player::MediaCommand, preview_drawer::DrawerIntent};
use strata_core::model::{FileEntry, Location};
use strata_fs::app::BrowserEvent;
use strata_preview::sandbox::PDF_PASSWORD_PROTECTED;

use super::*;
use crate::{
    App,
    chooser::source::ChooserFileSource,
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest, PortalError, SelectedResult},
    preview::{
        media::{self, START_DECODER},
        on_intent, open_current, pdf,
    },
    startup::{self, UiThread},
    test_support::{fixture, in_own_process},
};

type Chosen = Rc<RefCell<Option<Result<SelectedResult, PortalError>>>>;

fn observe_opens(h: &Offscreen) -> Rc<RefCell<Vec<Location>>> {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = opened.clone();
    h.app().browser().observe(move |ev| {
        if let BrowserEvent::OpenRequested { location } = ev {
            seen.borrow_mut().push(location.clone());
        }
    });
    opened
}
fn chooser_host(dir: &Path) -> (Offscreen, Chosen) {
    let ui = UiThread::claim().unwrap();
    let chosen: Chosen = Rc::new(RefCell::new(None));
    let slot = chosen.clone();
    let req = ChooserRequest {
        token: "preview-chooser-test".into(),
        title: "Choose".into(),
        accept_label: "Open".into(),
        modal: true,
        parent: None,
        parent_size_hint: None,
        initial_directory: dir.to_path_buf(),
        kind: ChooserKind::Open {
            multiple: false,
            directory: false,
        },
        filters: Vec::new(),
        current_filter: None,
        choices: Vec::new(),
    };
    let app = App::new_chooser(
        &ui,
        startup::load_settings(),
        (
            req,
            ChooserFileSource::new(None),
            None,
            Box::new(move |r| *slot.borrow_mut() = Some(r)),
        ),
    );
    let mut h = Offscreen::from_app(ui, app, (1200.0, 800.0));
    h.app().open(Location::local(dir));
    wait_until(&mut h, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    });
    (h, chosen)
}
fn mount_locked_pdf(h: &mut Offscreen) {
    h.runtime().update(|a, _| {
        let e: FileEntry = a.preview.current.clone().unwrap();
        let mut v = pdf::viewer(e, (&png(80, 110), 0, 1), None);
        if let Viewer::Pdf(p) = &mut v {
            p.state.locked();
        }
        a.preview.viewer = v;
    });
    while h.turn() {}
}

#[test]
fn chooser_preview_hides_open_controls_and_guards_external_open() {
    in_own_process(
        &format!("{MODULE}::chooser::chooser_preview_hides_open_controls_and_guards_external_open"),
        &[],
        || {
            let dir = fixture();
            let (mut h, chosen) = chooser_host(dir.path());
            disable_auto_preview(&mut h);
            let opened = observe_opens(&h);
            let (todo, readme) = (
                Location::local(dir.path().join("todo.txt")),
                Location::local(dir.path().join("readme.md")),
            );

            select(&mut h, &todo);
            focus_view(&mut h);
            space(&mut h);
            wait_for_code_preview(&mut h);
            assert!(
                has_element_key(&h, "preview-close")
                    && !has_element_key(&h, "preview-open")
                    && !tree_has_name(&h.tree(), "Open in default application")
            );
            h.runtime().update(|a, tx| {
                on_intent(a, DrawerIntent::Open, tx);
                open_current(a);
            });
            while h.turn() {}
            assert!(opened.borrow().is_empty() && chosen.borrow().is_none());

            // Locked PDF & Media HandOff never expose Open or trigger OpenRequested in chooser.
            let p = Recorded::default();
            install(&mut h, &p);
            select(&mut h, &readme);
            p.wait_for(&mut h, 0);
            p.fail(0, PDF_PASSWORD_PROTECTED);
            wait_until(&mut h, |h| {
                matches!(
                    h.app().preview.viewer,
                    Viewer::Message {
                        can_open: false,
                        ..
                    }
                )
            });
            assert!(
                !has_element_key(&h, "preview-open")
                    && !has_element_key(&h, "preview-open-external")
            );

            mount_locked_pdf(&mut h);
            assert!(
                has_element_key(&h, "preview-pdf-unavailable")
                    && !has_element_key(&h, "preview-pdf-open")
            );

            START_DECODER.set(Some(video_10s));
            let mp = Recorded::default();
            install(&mut h, &mp);
            select(&mut h, &todo);
            mp.wait_for(&mut h, 0);
            mp.answer_as(
                0,
                "video/mp4",
                sandboxed(dir.path().join("todo.txt"), false),
            );
            wait_until(&mut h, |h| {
                matches!(h.app().preview.viewer, Viewer::Media(_))
            });
            h.runtime().update(|a, tx| {
                let _ = media::command(a, MediaCommand::HandOff, tx);
            });
            while h.turn() {}
            START_DECODER.set(None);
            assert!(opened.borrow().is_empty() && chosen.borrow().is_none());
        },
    );
}

hosted_test!(
    normal_browser_preview_keeps_open_controls_and_opens_file,
    |h| {
        let (data, config) = (
            PathBuf::from(std::env::var_os("XDG_DATA_HOME").unwrap()),
            PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap()),
        );
        std::fs::create_dir_all(data.join("applications")).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(data.join("applications/strata-test-noop.desktop"), "[Desktop Entry]\nType=Application\nName=Noop\nExec=/bin/true %U\nMimeType=text/plain;text/markdown;\n").unwrap();
        std::fs::write(config.join("mimeapps.list"), "[Default Applications]\ntext/plain=strata-test-noop.desktop;\ntext/markdown=strata-test-noop.desktop;\n").unwrap();

        let dir = listed(&mut h);
        disable_auto_preview(&mut h);
        let opened = observe_opens(&h);
        let (todo, readme) = (
            Location::local(dir.path().join("todo.txt")),
            Location::local(dir.path().join("readme.md")),
        );

        select(&mut h, &todo);
        focus_view(&mut h);
        space(&mut h);
        wait_for_code_preview(&mut h);
        click_key(&mut h, "preview-open");
        assert_eq!(opened.borrow().as_slice(), std::slice::from_ref(&todo));

        let p = Recorded::default();
        install(&mut h, &p);
        select(&mut h, &readme);
        p.wait_for(&mut h, 0);
        p.fail(0, PDF_PASSWORD_PROTECTED);
        wait_until(&mut h, |h| {
            matches!(
                h.app().preview.viewer,
                Viewer::Message { can_open: true, .. }
            )
        });
        click_key(&mut h, "preview-open-external");
        assert_eq!(opened.borrow().as_slice(), &[todo, readme]);

        mount_locked_pdf(&mut h);
        assert!(has_element_key(&h, "preview-pdf-open"));
    }
);
