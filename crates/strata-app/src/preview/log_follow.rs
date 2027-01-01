// SPDX-License-Identifier: MIT

//! A previewed log follows what is written to it, in the style of `tail -f`.

use std::{cell::Cell, io::ErrorKind, path::PathBuf, rc::Rc};

use rune::Tx;
use strata_components::{
    code_view::CodeState,
    preview_drawer::{HostedPreview, PreviewTarget},
};
use strata_core::{file_activity::is_refusal, i18n::tr, model::FileEntry};
use strata_fs::services::{LOG_POLL_INTERVAL, LogCursor, LogStep, is_log_name};

use super::{load::TEXT_BYTE_LIMIT, viewer::Viewer};
use crate::{App, slots::Later};

pub(super) struct LogFollow {
    generation: u64,
    task: glib::JoinHandle<()>,
    /// Lines written while the reader was scrolled up, shown once they are back at the end.
    held: String,
    /// The oldest held lines were let go to stay within the limit, so `held` no longer
    /// continues the text shown.
    gap: bool,
    /// Tells the reading task to report quiet polls too, so held lines show without a write.
    holding: Rc<Cell<bool>>,
    opening: Opening,
}

/// Where the first window leaves the reader.
enum Opening {
    AtEnd,
    /// A search result asked for this place before the first window arrived.
    At(PreviewTarget),
    Done,
}

impl Drop for LogFollow {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Follows `entry` when the text preview just built shows a local log.
pub(super) fn start(app: &mut App, entry: &FileEntry) {
    let loader = &mut app.preview.loader;
    loader.log_follow = None;
    if !matches!(app.preview.viewer, Viewer::Code(_)) || !is_log_name(&entry.native_name) {
        return;
    }
    let Some(path) = entry.location.native_path().map(ToOwned::to_owned) else {
        return;
    };
    loader.log_generation = loader.log_generation.wrapping_add(1);
    let generation = loader.log_generation;
    let holding = Rc::new(Cell::new(false));
    let task = spawn(path, loader.later.clone(), generation, holding.clone());
    loader.log_follow = Some(LogFollow {
        generation,
        task,
        held: String::new(),
        gap: false,
        holding,
        opening: Opening::AtEnd,
    });
}

/// Keeps the place a search result jumped to when the first window arrives.
pub(super) fn open_at(app: &mut App, target: PreviewTarget) {
    if let Some(follow) = &mut app.preview.loader.log_follow
        && !matches!(follow.opening, Opening::Done)
    {
        follow.opening = Opening::At(target);
    }
}

fn spawn(
    path: PathBuf,
    later: Later<App>,
    generation: u64,
    holding: Rc<Cell<bool>>,
) -> glib::JoinHandle<()> {
    glib::MainContext::default().spawn_local(async move {
        let opened = gio::spawn_blocking(move || LogCursor::open(&path, TEXT_BYTE_LIMIT)).await;
        let Ok(Ok((mut cursor, window))) = opened else {
            return;
        };
        later.then(move |app: &mut App, tx: &mut Tx| {
            apply(app, generation, LogStep::Restarted(window), tx)
        });
        loop {
            glib::timeout_future(LOG_POLL_INTERVAL).await;
            let Ok((back, step)) = gio::spawn_blocking(move || {
                let step = cursor.poll();
                (cursor, step)
            })
            .await
            else {
                return;
            };
            cursor = back;
            match step {
                Ok(LogStep::Unchanged) if !holding.get() => {}
                Ok(step) => {
                    later.then(move |app: &mut App, tx: &mut Tx| apply(app, generation, step, tx))
                }
                // A rotation can leave no file for a moment, and a file operation can hold it.
                Err(error) if error.kind() == ErrorKind::NotFound || is_refusal(&error) => {}
                Err(error) => {
                    tracing::debug!(%error, "stopped following log");
                    return;
                }
            }
        }
    })
}

fn apply(app: &mut App, generation: u64, step: LogStep, tx: &mut Tx) -> bool {
    let Some(follow) = app
        .preview
        .loader
        .log_follow
        .as_mut()
        .filter(|follow| follow.generation == generation)
    else {
        return false;
    };
    let Viewer::Code(code) = &mut app.preview.viewer else {
        return false;
    };
    match step {
        LogStep::Unchanged => {}
        LogStep::Appended(text) => follow.held.push_str(&text),
        LogStep::Restarted(window) => {
            let opening = std::mem::replace(&mut follow.opening, Opening::Done);
            if let Opening::At(target) = opening {
                if window.clipped {
                    // The target counts lines from the start of the file, which this window
                    // lacks, so keep the text shown until the reader reaches the end.
                    follow.held = window.text;
                    follow.gap = true;
                    follow.holding.set(true);
                    return false;
                }
                code.set_text(window.text);
                code.jump_to(target, tx);
                return true;
            }
            follow.held.clear();
            follow.gap = false;
            follow.holding.set(false);
            show_window(code, window.text, window.clipped, tx);
            return true;
        }
    }
    if follow.held.is_empty() {
        follow.holding.set(false);
        return false;
    }
    let following = code.at_end();
    if !following && code.text().len() + follow.held.len() > TEXT_BYTE_LIMIT {
        // Showing these would cut lines from above the reader's place.
        if follow.held.len() > TEXT_BYTE_LIMIT {
            let excess = follow.held.len() - TEXT_BYTE_LIMIT;
            let start = follow.held[excess..]
                .find('\n')
                .map_or(follow.held.ceil_char_boundary(excess), |i| excess + i + 1);
            follow.held.drain(..start);
            follow.gap = true;
        }
        follow.holding.set(true);
        return false;
    }
    let held = std::mem::take(&mut follow.held);
    follow.holding.set(false);
    if std::mem::take(&mut follow.gap) {
        show_window(code, held, true, tx);
        return true;
    }
    if code.append_text(&held, TEXT_BYTE_LIMIT) {
        code.set_notices(clipped_notices(true));
    }
    if following {
        code.scroll_to_edge(true, tx);
    }
    true
}

fn show_window(code: &mut CodeState, text: String, clipped: bool, tx: &mut Tx) {
    code.set_text(text);
    code.set_notices(clipped_notices(clipped));
    code.scroll_to_edge(true, tx);
}

fn clipped_notices(clipped: bool) -> Vec<String> {
    if clipped {
        vec![tr("Preview limited to the last 1 MB")]
    } else {
        Vec::new()
    }
}
