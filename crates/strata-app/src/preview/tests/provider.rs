// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    io::Cursor,
    path::{Path, PathBuf},
    rc::Rc,
};

use rune::Tx;
use strata_core::model::{FileEntry, Location};
use strata_fs::services::{
    LoadHandle, ModelPreviewStage, PdfTextIndex, Preview, PreviewContent, PreviewEvent,
    PreviewProvider, PreviewRequest,
};

use crate::{App, host::offscreen::Offscreen, test_support::PATIENCE};

struct Asked {
    request: PreviewRequest,
    emit: Rc<dyn Fn(PreviewEvent)>,
    answered: Rc<Cell<bool>>,
    dropped_unanswered: Rc<Cell<bool>>,
}

struct AskedPdfText {
    emit: Rc<dyn Fn(Result<PdfTextIndex, String>)>,
    answered: Rc<Cell<bool>>,
    dropped_unanswered: Rc<Cell<bool>>,
}

#[derive(Default)]
struct RecordedInner {
    requests: Vec<Asked>,
    supports_pdf_text: bool,
    pdf_texts: Vec<AskedPdfText>,
    evicted: Vec<PathBuf>,
    clears: usize,
}

#[derive(Clone, Default)]
pub(super) struct Recorded(Rc<RefCell<RecordedInner>>);

fn make_flags() -> (Rc<Cell<bool>>, Rc<Cell<bool>>, LoadHandle) {
    let (answered, dropped) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let (a, d) = (answered.clone(), dropped.clone());
    (answered, dropped, LoadHandle::new(move || d.set(!a.get())))
}

impl PreviewProvider for Recorded {
    fn load(&self, request: PreviewRequest, emit: Rc<dyn Fn(PreviewEvent)>) -> LoadHandle {
        let (answered, dropped_unanswered, handle) = make_flags();
        self.0.borrow_mut().requests.push(Asked {
            request,
            emit,
            answered,
            dropped_unanswered,
        });
        handle
    }

    fn extract_pdf_text(
        &self,
        _entry: &FileEntry,
        emit: Rc<dyn Fn(Result<PdfTextIndex, String>)>,
    ) -> Option<LoadHandle> {
        let mut inner = self.0.borrow_mut();
        if !inner.supports_pdf_text {
            return None;
        }
        let (answered, dropped_unanswered, handle) = make_flags();
        inner.pdf_texts.push(AskedPdfText {
            emit,
            answered,
            dropped_unanswered,
        });
        Some(handle)
    }

    fn evict(&self, path: &Path) {
        self.0.borrow_mut().evicted.push(path.to_path_buf());
    }

    fn clear_cache(&self) {
        self.0.borrow_mut().clears += 1;
    }
}

impl Recorded {
    pub(super) fn evicted(&self) -> Vec<PathBuf> {
        self.0.borrow().evicted.clone()
    }
    pub(super) fn clears(&self) -> usize {
        self.0.borrow().clears
    }
    pub(super) fn enable_pdf_text(&self) {
        self.0.borrow_mut().supports_pdf_text = true;
    }
    pub(super) fn pdf_text_count(&self) -> usize {
        self.0.borrow().pdf_texts.len()
    }
    pub(super) fn count(&self) -> usize {
        self.0.borrow().requests.len()
    }
    pub(super) fn request(&self, i: usize) -> PreviewRequest {
        self.0.borrow().requests[i].request.clone()
    }
    pub(super) fn dropped_unanswered(&self, i: usize) -> bool {
        self.0.borrow().requests[i].dropped_unanswered.get()
    }
    pub(super) fn pdf_text_dropped_unanswered(&self, i: usize) -> bool {
        self.0.borrow().pdf_texts[i].dropped_unanswered.get()
    }

    pub(super) fn wait_for_pdf_text(&self, h: &mut Offscreen, i: usize) {
        assert!(
            h.run_until(PATIENCE, |_| self.pdf_text_count() > i),
            "pdf text {i}"
        );
    }

    pub(super) fn answer_pdf_text(&self, i: usize, result: Result<PdfTextIndex, String>) {
        let emit = {
            let inner = self.0.borrow();
            inner.pdf_texts[i].answered.set(true);
            inner.pdf_texts[i].emit.clone()
        };
        emit(result);
    }

    pub(super) fn answer(&self, i: usize, content: PreviewContent) {
        self.answer_as(i, "application/octet-stream", content);
    }

    pub(super) fn answer_as(&self, i: usize, ct: &str, content: PreviewContent) {
        self.finish(i, |r| {
            PreviewEvent::Ready(Preview {
                request_id: r.id,
                entry: r.entry.clone(),
                content_type: ct.to_owned(),
                content,
            })
        });
    }

    pub(super) fn fail(&self, i: usize, msg: &str) {
        self.finish(i, |r| PreviewEvent::Failed {
            request_id: r.id,
            entry: r.entry.clone(),
            message: msg.to_owned(),
        });
    }

    pub(super) fn progress(&self, i: usize, stage: ModelPreviewStage) {
        let inner = self.0.borrow();
        let request_id = inner.requests[i].request.id;
        (inner.requests[i].emit)(PreviewEvent::Progress { request_id, stage });
    }

    fn finish(&self, i: usize, ev: impl FnOnce(&PreviewRequest) -> PreviewEvent) {
        let inner = self.0.borrow();
        let asked = &inner.requests[i];
        asked.answered.set(true);
        (asked.emit)(ev(&asked.request));
    }

    pub(super) fn wait_for(&self, h: &mut Offscreen, i: usize) {
        assert!(h.run_until(PATIENCE, |_| self.count() > i), "request {i}");
    }
}

pub(super) fn install(h: &mut Offscreen, p: &Recorded) {
    let p = p.clone();
    h.runtime()
        .update(move |a: &mut App, _| a.preview.loader.set_provider(Rc::new(p)));
    while h.turn() {}
}

pub(super) fn png(w: u32, hh: u32) -> Vec<u8> {
    png_rgba(w, hh, [255, 255, 255, 255])
}

pub(super) fn png_rgba(w: u32, hh: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(w, hh, image::Rgba(rgba)))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

pub(super) fn switch_theme(h: &mut Offscreen, theme_id: &'static str) {
    h.runtime().update(move |a: &mut App, tx: &mut Tx| {
        crate::shell::saved(a).change(|p| {
            p.mode = "manual".to_owned();
            p.theme = theme_id.to_owned();
        });
        crate::shell::follow_look_tx(a, tx);
    });
    while h.turn() {}
}

pub(super) fn set_drawer_suspended(h: &mut Offscreen, suspended: bool) {
    h.runtime().set_viewport(
        if suspended {
            (360.0, 900.0)
        } else {
            (1440.0, 900.0)
        },
        1.0,
    );
    assert!(
        h.run_until(PATIENCE, |h| h.app().preview.drawer.is_suspended()
            == suspended)
    );
}

pub(super) fn listed_with(h: &mut Offscreen, files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = crate::test_support::fixture();
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    h.app().open(Location::local(dir.path()));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while h.turn() {}
    dir
}
