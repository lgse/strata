// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use rune::Tx;
use strata_components::{media_player::MediaCommand, preview_drawer::DrawerIntent};
use strata_core::model::{FileEntry, Location};
use strata_fs::{
    app::BrowserEvent,
    services::{MediaPreviewSize, PreviewContent, SandboxedMedia},
};
use strata_preview::{
    media::Header,
    sandbox::{
        MediaPreviewBackend, PDF_PASSWORD_PROTECTED,
        media::{Session, fixtures},
    },
};

use super::{
    MODULE, Viewer, disable_auto_preview, focus_view, listed,
    provider::{Recorded, install, png},
    select, space, tree_has_name, wait_for_code_preview,
};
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
    test_support::{PATIENCE, fixture, hosted, in_own_process},
};

type Chosen = Rc<RefCell<Option<Result<SelectedResult, PortalError>>>>;

fn has_element(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn click(host: &mut Offscreen, key: &str) {
    let el = host
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("element {key:?}"));
    let [x, y, w, h] = el.visible;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    host.runtime().pointer_move(cx, cy);
    host.runtime().pointer_down(cx, cy);
    host.turn();
    host.runtime().pointer_up(cx, cy);
    while host.turn() {}
}

fn observe_opens(host: &Offscreen) -> Rc<RefCell<Vec<Location>>> {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let seen = opened.clone();
    host.app().browser().observe(move |event| {
        if let BrowserEvent::OpenRequested { location } = event {
            seen.borrow_mut().push(location.clone());
        }
    });
    opened
}

fn chooser_host(initial_directory: &Path) -> (Offscreen, Chosen) {
    let settings = startup::load_settings();
    let ui = UiThread::claim().expect("UI thread");
    let chosen: Chosen = Rc::new(RefCell::new(None));
    let slot = chosen.clone();
    let request = ChooserRequest {
        token: "preview-chooser-test".into(),
        title: "Choose".into(),
        accept_label: "Open".into(),
        modal: true,
        parent: None,
        parent_size_hint: None,
        initial_directory: initial_directory.to_path_buf(),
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
        settings,
        (
            request,
            ChooserFileSource::new(None),
            None,
            Box::new(move |res| *slot.borrow_mut() = Some(res)),
        ),
    );
    let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
    host.app().open(Location::local(initial_directory));
    let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, counted), "chooser folder listing");
    while host.turn() {}
    (host, chosen)
}

fn register_noop_handlers() {
    let data = PathBuf::from(std::env::var_os("XDG_DATA_HOME").expect("XDG_DATA_HOME"));
    let config = PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").expect("XDG_CONFIG_HOME"));
    let apps = data.join("applications");
    std::fs::create_dir_all(&apps).expect("applications dir");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::write(
        apps.join("strata-test-noop.desktop"),
        "[Desktop Entry]\nType=Application\nName=Noop\nExec=/bin/true %U\nMimeType=text/plain;text/markdown;\n",
    )
    .expect("desktop file");
    std::fs::write(
        config.join("mimeapps.list"),
        "[Default Applications]\ntext/plain=strata-test-noop.desktop;\ntext/markdown=strata-test-noop.desktop;\n",
    )
    .expect("mimeapps.list");
}

fn sample_video(_: SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 5_000_000,
        start_tick,
        raw_video: false,
    })
}

fn mount_locked_pdf_viewer(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, _: &mut Tx| {
        let entry: FileEntry = app.preview.current.clone().expect("current preview entry");
        let mut viewer = pdf::viewer(entry, (&png(80, 110), 0, 1), None);
        if let Viewer::Pdf(pdf_viewer) = &mut viewer {
            pdf_viewer.state.locked();
        }
        app.preview.viewer = viewer;
    });
    while host.turn() {}
}

#[test]
fn chooser_preview_hides_open_controls_and_guards_external_open() {
    let name = "chooser::chooser_preview_hides_open_controls_and_guards_external_open";
    in_own_process(&format!("{MODULE}::{name}"), &[], || {
        let folder = fixture();
        let (mut host, chosen) = chooser_host(folder.path());
        disable_auto_preview(&mut host);
        let opened = observe_opens(&host);

        let todo = Location::local(folder.path().join("todo.txt"));
        select(&mut host, &todo);
        focus_view(&mut host);
        space(&mut host);
        wait_for_code_preview(&mut host);

        assert!(
            has_element(&host, "preview-close"),
            "chooser preview drawer header is mounted"
        );
        assert!(
            !has_element(&host, "preview-open"),
            "chooser preview hides the header Open button"
        );
        assert!(
            !tree_has_name(&host.tree(), "Open in default application"),
            "chooser preview header exposes no Open button to accessibility"
        );

        host.runtime().update(|app: &mut App, tx: &mut Tx| {
            on_intent(app, DrawerIntent::Open, tx);
            open_current(app);
        });
        while host.turn() {}
        assert!(
            opened.borrow().is_empty(),
            "chooser guards open_current and DrawerIntent::Open"
        );
        assert!(
            chosen.borrow().is_none(),
            "guarded open intents must not accept the chooser"
        );

        let provider = Recorded::default();
        install(&mut host, &provider);
        let readme = Location::local(folder.path().join("readme.md"));
        select(&mut host, &readme);
        provider.wait_for(&mut host, 0);
        provider.fail(0, PDF_PASSWORD_PROTECTED);
        assert!(
            host.run_until(PATIENCE, |h| {
                matches!(
                    h.app().preview.viewer,
                    Viewer::Message {
                        can_open: false,
                        ..
                    }
                )
            }),
            "password-protected PDF sets can_open to false in chooser mode"
        );
        while host.turn() {}
        assert!(tree_has_name(&host.tree(), "Preview unavailable"));
        assert!(!has_element(&host, "preview-open"));
        assert!(
            !has_element(&host, "preview-open-external"),
            "password-protected PDF hides Open button in chooser mode"
        );

        // Even if a Message viewer somehow carried can_open: true, chooser mode still hides Open.
        host.runtime().update(|app: &mut App, _: &mut Tx| {
            app.preview.viewer = Viewer::Message {
                title: "Preview unavailable".into(),
                detail: Some(PDF_PASSWORD_PROTECTED.into()),
                can_open: true,
            };
        });
        while host.turn() {}
        assert!(
            !has_element(&host, "preview-open-external"),
            "message viewer hides Open button defensively in chooser mode"
        );

        // PdfView's own locked card also omits its Open button in chooser mode.
        mount_locked_pdf_viewer(&mut host);
        assert!(has_element(&host, "preview-pdf-unavailable"));
        assert!(
            !has_element(&host, "preview-pdf-open"),
            "PdfView locked card omits Open button in chooser mode"
        );

        // Media HandOff in chooser mode never triggers open_location or accepts the chooser.
        START_DECODER.set(Some(sample_video));
        let media_provider = Recorded::default();
        install(&mut host, &media_provider);
        select(&mut host, &todo);
        media_provider.wait_for(&mut host, 0);
        media_provider.answer_as(
            0,
            "video/mp4",
            PreviewContent::SandboxedMedia {
                media: SandboxedMedia {
                    path: folder.path().join("todo.txt"),
                    size: MediaPreviewSize::new(320, 180),
                    backend: MediaPreviewBackend::Software,
                    input_owner: None,
                    audio_only: false,
                },
            },
        );
        assert!(
            host.run_until(PATIENCE, |h| matches!(
                h.app().preview.viewer,
                Viewer::Media(_)
            )),
            "video preview loads"
        );
        while host.turn() {}
        host.runtime().update(|app: &mut App, tx: &mut Tx| {
            let _ = media::command(app, MediaCommand::HandOff, tx);
        });
        while host.turn() {}
        START_DECODER.set(None);
        assert!(
            opened.borrow().is_empty(),
            "media HandOff must not emit OpenRequested in chooser mode"
        );
        assert!(
            chosen.borrow().is_none(),
            "media HandOff must not accept the chooser"
        );
    });
}

#[test]
fn normal_browser_preview_keeps_open_controls_and_opens_file() {
    hosted(
        MODULE,
        "chooser::normal_browser_preview_keeps_open_controls_and_opens_file",
        |mut host| {
            register_noop_handlers();
            let folder = listed(&mut host);
            disable_auto_preview(&mut host);
            let opened = observe_opens(&host);

            let todo = Location::local(folder.path().join("todo.txt"));
            select(&mut host, &todo);
            focus_view(&mut host);
            space(&mut host);
            wait_for_code_preview(&mut host);

            assert!(
                has_element(&host, "preview-open"),
                "normal browser preview shows the header Open button"
            );
            click(&mut host, "preview-open");
            assert_eq!(
                opened.borrow().as_slice(),
                std::slice::from_ref(&todo),
                "clicking header Open emits OpenRequested for the previewed file"
            );

            let provider = Recorded::default();
            install(&mut host, &provider);
            let readme = Location::local(folder.path().join("readme.md"));
            select(&mut host, &readme);
            provider.wait_for(&mut host, 0);
            provider.fail(0, PDF_PASSWORD_PROTECTED);
            assert!(
                host.run_until(PATIENCE, |h| {
                    matches!(
                        h.app().preview.viewer,
                        Viewer::Message { can_open: true, .. }
                    )
                }),
                "password-protected PDF offers Open in normal browser mode"
            );
            while host.turn() {}
            assert!(has_element(&host, "preview-open"));
            assert!(
                has_element(&host, "preview-open-external"),
                "password-protected PDF shows Open button in normal browser mode"
            );
            click(&mut host, "preview-open-external");
            assert_eq!(
                opened.borrow().as_slice(),
                &[todo, readme],
                "clicking password-protected PDF Open emits OpenRequested"
            );

            mount_locked_pdf_viewer(&mut host);
            assert!(
                has_element(&host, "preview-pdf-open"),
                "PdfView locked card keeps Open button in normal browser mode"
            );
        },
    );
}
