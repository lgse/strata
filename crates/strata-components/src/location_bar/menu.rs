// SPDX-License-Identifier: MIT

use rune::{El, Tx, el};
use rune_kit::{Menu, MenuItem};
use strata_kit::icons::IconName;

use super::build::Ctx;
use super::data::{CRUMB_CHARS, elide_middle};
use super::intent::{LocationIntent, Via};

pub(super) fn view<S: 'static>(cx: &Ctx<'_, S>, layer: &mut Vec<El>) -> El {
    let Some((x, y)) = cx.state.menu() else {
        return el();
    };
    let access = cx.access;
    let mut menu = Menu::new(format!("{}-menu", cx.key))
        .trigger(el().size(0.0, 0.0))
        .open(true)
        .at(x, y)
        .modal_wheel_outside(true)
        .modal_secondary_repost(true)
        .on_close(move |s: &mut S| access(s).close_menu());
    if cx.open_in_new
        && !cx.labels.new_tab.is_empty()
        && let Some(index) = cx.state.menu_crumb()
        && let Some(crumb) = cx.trail.crumbs.get(index)
    {
        let id = crumb.id.clone();
        for (label, icon, intent) in [
            (
                &cx.labels.new_tab,
                IconName::Plus,
                LocationIntent::OpenInNewTab { id: id.clone() },
            ),
            (
                &cx.labels.new_window,
                IconName::AppWindow,
                LocationIntent::OpenInNewWindow { id },
            ),
        ] {
            let emit = cx.emit.clone();
            menu = menu.item(
                MenuItem::new(label.clone())
                    .icon(cx.look.icon(icon))
                    .on_select_tx(move |s: &mut S, tx: &mut Tx| {
                        access(s).close_menu();
                        emit(s, intent.clone(), tx);
                    }),
            );
        }
        menu = menu.separator();
    }
    for (i, crumb) in cx.trail.crumbs.iter().rev().enumerate() {
        let (id, emit) = (crumb.id.clone(), cx.emit.clone());
        menu = menu.item(
            MenuItem::new(elide_middle(&crumb.label, CRUMB_CHARS).into_owned())
                .icon(cx.look.icon(crumb.icon))
                .checked(i == 0)
                .on_select_tx(move |s: &mut S, tx: &mut Tx| {
                    access(s).close_menu();
                    let id = id.clone();
                    emit(s, LocationIntent::Open { id, via: Via::Menu }, tx);
                }),
        );
    }
    let before = layer.len();
    let trigger = menu.build(&cx.look.kit, layer).absolute(0.0, 0.0);
    if let Some(surface) = layer.get_mut(before..).and_then(|added| added.last_mut()) {
        let taken = std::mem::replace(surface, el());
        *surface = crate::key_preview::attach_modal_key_preview(taken);
    }
    trigger
}
