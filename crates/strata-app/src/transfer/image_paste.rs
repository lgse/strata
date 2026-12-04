// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use rune::Tx;
use strata_core::{i18n::tr, model::Location};
use strata_fs::services::{io_error_message, save_new_file};

use super::{OnEmpty, reveal};
use crate::{
    App, clipboard,
    dnd::png_of,
    error_dialog::{self, Error},
    shell,
    slots::TabKey,
};

pub(super) struct ImagePasteRequest {
    pub(super) origin_tab: TabKey,
    pub(super) destination: Location,
    pub(super) on_empty: Option<OnEmpty>,
}

struct PasteContext {
    origin_tab: TabKey,
    destination: Location,
    navigation: u64,
    on_empty: Option<OnEmpty>,
}

/// Saves a clipboard raster image as a PNG under `destination`, or invokes `on_empty`.
pub(super) fn paste_image_into(app: &mut App, request: ImagePasteRequest, tx: &mut Tx) {
    let ImagePasteRequest {
        origin_tab,
        destination,
        on_empty,
    } = request;
    if shell::tabs::tab_browser(app, origin_tab).is_none() {
        return;
    }
    let Some(directory) = destination.native_path().map(PathBuf::from) else {
        if let Some(on_empty) = on_empty {
            on_empty(app, tx);
        }
        return;
    };
    clipboard::read_image(
        app,
        move |app, bytes, tx| {
            let Some(navigation) = shell::tabs::tab_browser(app, origin_tab)
                .map(|browser| browser.navigation_generation())
            else {
                return;
            };
            let Some(bytes) = bytes else {
                if let Some(on_empty) = on_empty {
                    on_empty(app, tx);
                }
                return;
            };
            let context = PasteContext {
                origin_tab,
                destination,
                navigation,
                on_empty,
            };
            save_pasted_image(app, context, directory, bytes);
            shell::settle(app, tx);
        },
        tx,
    );
}

fn save_pasted_image(app: &App, context: PasteContext, directory: PathBuf, bytes: Vec<u8>) {
    let stem = tr("pasted_image.name");
    let later = shell::window_later(app);
    glib::MainContext::default().spawn_local(async move {
        let saved = gio::spawn_blocking(move || encode_and_save(&directory, &stem, &bytes))
            .await
            .unwrap_or_else(|_| Err(std::io::Error::other("the save was interrupted")));
        later.then(move |app, tx| finish_image_paste(app, context, saved, tx));
    });
}

fn encode_and_save(directory: &Path, stem: &str, bytes: &[u8]) -> std::io::Result<Option<PathBuf>> {
    let Some(png) = png_of(bytes) else {
        return Ok(None);
    };
    save_new_file(directory, stem, "png", &png).map(Some)
}

fn finish_image_paste(
    app: &mut App,
    context: PasteContext,
    saved: std::io::Result<Option<PathBuf>>,
    tx: &mut Tx,
) -> bool {
    match saved {
        Ok(Some(path)) => {
            let same_place = context.origin_tab == shell::tabs::shown_tab(app)
                && app.browser.navigation_generation() == context.navigation
                && app.browser.open_depth(&context.destination).is_some();
            if same_place {
                shell::publish(app);
                reveal::apply(app, context.destination, vec![Location::local(path)], tx);
                shell::settle(app, tx);
            }
            same_place
        }
        Ok(None) => {
            tracing::warn!("clipboard image could not be decoded as a supported raster format");
            if shell::tabs::tab_browser(app, context.origin_tab).is_some()
                && let Some(on_empty) = context.on_empty
            {
                on_empty(app, tx);
            }
            false
        }
        Err(error) => {
            tracing::warn!(%error, "unable to write pasted image");
            error_dialog::show(
                app,
                Error::new(tr("Unable to transfer"), io_error_message(&error)),
            );
            true
        }
    }
}
