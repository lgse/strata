// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::Tx;
use strata_components::preview_drawer::PreviewTarget;
use strata_core::model::FileEntry;

use super::{
    ContentFocus, archive, arm_focus_handoff, load, pdf,
    viewer::{self, Viewer},
};
use crate::App;

pub(crate) fn pending_target_for_test(app: &App) -> Option<PreviewTarget> {
    app.preview.pending_target
}

pub(crate) fn reload_keeping_view_for_test(app: &mut App, entry: FileEntry) {
    load::reload_keeping_view(app, entry);
}

pub(crate) fn set_provider_for_test(
    app: &mut App,
    provider: Rc<dyn strata_fs::services::PreviewProvider>,
) {
    app.preview.loader.set_provider(provider);
}

pub(crate) fn current_entry_for_test(app: &App) -> Option<FileEntry> {
    app.preview.current.clone()
}

pub(crate) fn find_query_for_test(app: &App) -> &str {
    app.preview.drawer.find_query()
}

pub(crate) fn is_find_focused_for_test(app: &App) -> bool {
    app.preview.drawer.is_find_focused()
}

pub(crate) fn show_image_for_test(app: &mut App, png: Vec<u8>, tx: &mut Tx) {
    let (_, _, entry) = app.browser.focused_item().expect("selected image");
    app.preview.current = Some(entry.clone());
    app.preview.current_depth = Some(0);
    app.preview.enabled = true;
    app.preview.drawer.open(&app.look, tx);
    load::render_ready(
        app,
        strata_fs::services::Preview {
            request_id: strata_fs::services::PreviewRequestId(1),
            entry,
            content_type: "image/png".to_owned(),
            content: strata_fs::services::PreviewContent::Rasterized {
                png,
                source_size: None,
            },
        },
        tx,
    );
}

pub(crate) fn show_archive_tree_for_test(
    app: &mut App,
    tree: strata_fs::services::ArchivePreviewTree,
    tx: &mut Tx,
) {
    let (_, _, entry) = app.browser.focused_item().expect("selected archive");
    // The real sandboxed load of the selected file must not land on the injected tree.
    app.preview.loader.cancel();
    app.preview.current = Some(entry.clone());
    app.preview.current_depth = Some(0);
    app.preview.enabled = true;
    app.preview.drawer.open(&app.look, tx);
    app.preview.loader.focus_archive_request = Some(strata_fs::services::PreviewRequestId(2));
    load::render_ready(
        app,
        strata_fs::services::Preview {
            request_id: strata_fs::services::PreviewRequestId(2),
            entry,
            content_type: "application/zip".to_owned(),
            content: strata_fs::services::PreviewContent::Archive { tree },
        },
        tx,
    );
}

pub(crate) fn archive_cursor_name_for_test(app: &App) -> Option<String> {
    use strata_components::contract::EntrySource;
    let Viewer::Archive(state) = &app.preview.viewer else {
        return None;
    };
    let listing = state.listing();
    let idx = state.coll.selection.cursor_index(listing)?;
    Some(listing.entry(idx).name.to_owned())
}

pub(crate) fn show_archive_for_test(app: &mut App, tx: &mut Tx) {
    use strata_fs::services::{ArchiveDirectory, ArchiveNode, ArchivePreviewTree};
    show_archive_tree_for_test(
        app,
        ArchivePreviewTree {
            root: ArchiveDirectory {
                name: String::new(),
                children: vec![ArchiveNode::File {
                    name: "inside.txt".to_owned(),
                    size: 2,
                }],
            },
            file_count: 1,
        },
        tx,
    );
}

pub(crate) fn show_archive_prompt_for_test(app: &mut App, tx: &mut Tx) {
    let mut prompt = strata_components::viewers::archive::PromptState::default();
    prompt.focus();
    app.preview.viewer = Viewer::ArchivePrompt(Box::new(prompt));
    tx.focus_when_shown(archive::PROMPT_FIELD_KEY, true);
    arm_focus_handoff(app, tx);
}

pub(crate) fn archive_prompt_text_for_test(app: &App) -> Option<&str> {
    match &app.preview.viewer {
        Viewer::ArchivePrompt(prompt) => Some(&prompt.edit.text),
        _ => None,
    }
}

pub(crate) fn show_pdf_for_test(app: &mut App, png: &[u8]) {
    let entry = app.preview.current.clone().expect("a previewed file");
    app.preview.viewer = pdf::viewer(entry, (png, 0, 5), None);
}

pub(crate) fn pdf_page_input_key_for_test(app: &App) -> Option<String> {
    match &app.preview.viewer {
        Viewer::Pdf(pdf) => Some(pdf.state.page_input_key()),
        _ => None,
    }
}

pub(crate) fn show_message_for_test(app: &mut App, can_open: bool, tx: &mut Tx) {
    app.preview.viewer = Viewer::Message {
        title: "No visual preview".to_owned(),
        detail: None,
        can_open,
    };
    if !can_open {
        app.preview.content_focus = ContentFocus::Pending;
        tx.focus_when_shown(viewer::MESSAGE_KEY, true);
    } else {
        tx.focus_when_shown(viewer::OPEN_EXTERNAL_KEY, true);
    }
    arm_focus_handoff(app, tx);
}

pub(crate) fn show_message_body_for_test(app: &mut App, can_open: bool, tx: &mut Tx) {
    app.preview.viewer = Viewer::Message {
        title: "Preview unavailable".to_owned(),
        detail: Some("Open to view".to_owned()),
        can_open,
    };
    app.preview.content_focus = ContentFocus::Pending;
    tx.focus_when_shown(viewer::MESSAGE_KEY, true);
    arm_focus_handoff(app, tx);
}
