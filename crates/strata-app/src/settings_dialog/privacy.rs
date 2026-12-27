// SPDX-License-Identifier: MIT

use rune::{El, Tx};
use strata_core::i18n::tr;
use strata_fs::adapters::{private_volumes, thumbnail_cache};

use super::controls::{
    PageCtx, RowSpec, form_button, form_surface, group_card, option_row, pref_switch,
};
use crate::{App, buttons, shell};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Removal {
    #[default]
    Idle,
    Running,
    Done,
}

impl Removal {
    /// A finished removal is offered again: other volumes may have been unlocked since.
    pub(super) fn on_open(&mut self) {
        if *self == Self::Done {
            *self = Self::Idle;
        }
    }
}

pub(super) fn section(ctx: PageCtx<'_>) -> Option<El> {
    let app = ctx.app;
    let removal = app.settings_dialog.thumbnail_removal;
    let label = if removal == Removal::Done {
        tr("Done")
    } else {
        tr("Remove")
    };
    let remove = form_button(label)
        .disabled(removal != Removal::Idle || private_volumes::roots().is_empty())
        .on_press(remove_thumbnails)
        .build(&app.look.kit)
        .label(tr(
            "Remove encrypted volumes' thumbnails from the system disk",
        ));
    group_card(
        &app.look,
        vec![
            pref_switch(
                ctx,
                RowSpec::new(
                    "encrypted-volume-data",
                    "Keep encrypted volumes' data on the volume",
                    "Thumbnails, folder history and folder settings for files on a separately encrypted volume are saved in a private folder on that volume, not on the system disk. Locking the volume locks them too.",
                ),
                shell::preferences(app).encrypted_volume_data_on_volume,
                |settings, on| settings.encrypted_volume_data_on_volume = on,
            ),
            option_row(
                ctx,
                RowSpec::new(
                    "encrypted-volume-thumbnails",
                    "Thumbnails on the system disk",
                    "Remove the thumbnails already saved on the system disk for files on the encrypted volumes that are unlocked now.",
                ),
                buttons::on_return(
                    "settings-encrypted-volume-thumbnails-remove",
                    form_surface(&app.look, remove),
                ),
            ),
        ],
    )
}

fn remove_thumbnails(app: &mut App, _: &mut Tx) {
    app.settings_dialog.thumbnail_removal = Removal::Running;
    let later = app.settings_dialog.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let _ = gio::spawn_blocking(thumbnail_cache::remove_private_volume_thumbnails).await;
        later.then(|app: &mut App, _: &mut Tx| {
            app.settings_dialog.thumbnail_removal = Removal::Done;
            true
        });
        crate::host::queues::wake_pending();
    });
}
