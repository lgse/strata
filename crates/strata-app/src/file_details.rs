// SPDX-License-Identifier: MIT
//! Details read from inside a file, shown under its preview and in Properties.

use std::path::PathBuf;

use rune::{El, Tx, col, row, text};
use strata_components::dialog::keep_words_whole;
use strata_core::{i18n::tr, model::FileEntry};
use strata_kit::{look::Look, typography};
use strata_preview::sandbox::{
    self, Cancellation, MediaPreviewBackend, ParseOperation,
    executable_metadata::ExecutableMetadata, raw_metadata::RawMetadata,
};

use crate::{App, executable_details, raw_details, slots::Later};

/// Untranslated headings with their localized values.
pub(crate) type Rows = Vec<(&'static str, String)>;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FileDetails {
    /// Every field stays listed, as `N/A` until it is known.
    Raw(Box<RawMetadata>),
    /// Lists nothing until the file proves to be an executable.
    Executable(Option<Box<ExecutableMetadata>>),
}

impl FileDetails {
    /// What to show for `entry` until its details are read; `None` when it has none.
    pub(crate) fn pending(entry: &FileEntry) -> Option<Self> {
        if raw_details::supports(entry) {
            Some(Self::Raw(Box::default()))
        } else if executable_details::supports(entry) {
            Some(Self::Executable(None))
        } else {
            None
        }
    }

    pub(crate) fn rows(&self) -> Rows {
        match self {
            Self::Raw(metadata) => raw_details::rows(metadata),
            Self::Executable(metadata) => metadata
                .as_deref()
                .map(executable_details::rows)
                .unwrap_or_default(),
        }
    }

    fn operation(&self) -> ParseOperation {
        match self {
            Self::Raw(_) => ParseOperation::RawMetadata,
            Self::Executable(_) => ParseOperation::ExecutableMetadata,
        }
    }

    fn parse(&self, output: &[u8]) -> Result<Self, String> {
        match self {
            Self::Raw(_) => RawMetadata::from_json(output).map(|raw| Self::Raw(Box::new(raw))),
            Self::Executable(_) => ExecutableMetadata::from_json(output)
                .map(|metadata| Self::Executable(Some(Box::new(metadata)))),
        }
    }
}

pub(crate) struct DetailsLoad {
    cancel: Cancellation,
    task: Option<glib::JoinHandle<()>>,
}

impl DetailsLoad {
    pub(crate) fn cancel(&mut self) {
        self.cancel.cancel();
        if let Some(handle) = self.task.take() {
            handle.abort();
        }
    }
}

impl Drop for DetailsLoad {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Reads the details `pending` stands for. A file that yields none keeps showing `pending`.
pub(crate) fn spawn(
    pending: FileDetails,
    path: Option<PathBuf>,
    later: Later<App>,
    apply: impl FnOnce(&mut App, FileDetails) -> bool + 'static,
) -> DetailsLoad {
    let cancel = Cancellation::default();
    let Some(path) = path else {
        return DetailsLoad { cancel, task: None };
    };
    let task_cancel = cancel.clone();
    let task = glib::MainContext::default().spawn_local(async move {
        let worker_cancel = task_cancel.clone();
        let result = gio::spawn_blocking(move || {
            sandbox::parse(
                &path,
                pending.operation(),
                0,
                MediaPreviewBackend::Software,
                &worker_cancel,
            )
            .and_then(|output| pending.parse(&output.data))
        })
        .await;
        if task_cancel.is_cancelled() {
            return;
        }
        if let Ok(Ok(details)) = result {
            later.then(move |app: &mut App, _: &mut Tx| apply(app, details));
        }
    });
    DetailsLoad {
        cancel,
        task: Some(task),
    }
}

pub(crate) fn section_el(look: &Look, key: &str, rows: &Rows, label_width: f32) -> El {
    let kit = &look.kit;
    let heading_offset =
        ((typography::line_of(kit.ty.ui) - typography::line_of(look.ty.heading)) * 0.5).max(0.0);
    let mut section = col().key(key.to_owned()).w_full().gap(look.space.xs);
    for (name, value) in rows {
        let heading = tr(name);
        let line = row()
            .w_full()
            .gap(look.space.md)
            .items_start()
            .child(
                text(heading.clone())
                    .label(heading.clone())
                    .font(look.ty.heading)
                    .color(kit.c.text_muted)
                    .w(label_width)
                    .mt(heading_offset),
            )
            .child(
                text(keep_words_whole(value))
                    .label(value.clone())
                    .description(heading)
                    .font(kit.ty.ui)
                    .color(kit.c.text_base)
                    .selectable(true)
                    .selection_color(kit.selection())
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap(),
            );
        section = section.child(line);
    }
    section
}
