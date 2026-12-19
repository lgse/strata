// SPDX-License-Identifier: MIT

use std::{cell::RefCell, sync::Arc};

use rune::{Mods, PointerEvent, Tx};
use strata_components::contract::dnd::{
    DragPayload, DropAction, DropActions, DropData, DropHover, DropItem, DropOffer, DropZone,
    Dropped, ReadFailure, URI_LIST, parse_uri_list,
};
use strata_platform::{
    dnd::{
        Actions, DragAction, DragIcon, DragItem, DropData as P1Data, DropOffer as P1Offer,
        DropPoint, DropTarget, Hover,
    },
    transfer::ReadError,
};

use super::content::{self, Got, Reads};
use crate::{App, shell};

/// GNOME's file-list type (`copy\nfile:///...`).
pub(crate) const GNOME_COPIED_FILES: &str = "x-special/gnome-copied-files";
/// KDE's cut flag beside `text/uri-list`: `0` for a copy.
pub(crate) const KDE_CUT_SELECTION: &str = "application/x-kde-cutselection";

pub(crate) fn allowed_actions(can_move: bool) -> DropActions {
    if can_move {
        DropActions::COPY | DropActions::MOVE
    } else {
        DropActions::COPY
    }
}

pub(crate) fn encode_uri_list(uris: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for uri in uris {
        out.extend_from_slice(uri.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out
}

pub(crate) fn encode_gnome_copied_files(uris: &[String]) -> Vec<u8> {
    let mut out = b"copy".to_vec();
    for uri in uris {
        out.push(b'\n');
        out.extend_from_slice(uri.as_bytes());
    }
    out
}

pub(super) fn checked_bytes(payload: &DragPayload, encode: fn(&[String]) -> Vec<u8>) -> Vec<u8> {
    let data = DropData::new(Vec::new()).local(payload.clone());
    let Some(super::DropSources {
        expected: Some(expected),
        ..
    }) = super::dropped_sources(&data)
    else {
        return Vec::new();
    };
    if !strata_fs::adapters::probes::exportable(&expected) {
        return Vec::new();
    }
    encode(&payload.uris)
}

fn representations(payload: &DragPayload) -> DragItem {
    if payload
        .context::<strata_fs::services::ExpectedSources>()
        .is_some()
    {
        let (a, b) = (payload.clone(), payload.clone());
        return DragItem::new()
            .fresh(URI_LIST, move || checked_bytes(&a, encode_uri_list))
            .fresh(GNOME_COPIED_FILES, move || {
                checked_bytes(&b, encode_gnome_copied_files)
            });
    }
    let uris: Arc<[String]> = payload.uris.clone().into();
    let (a, b) = (uris.clone(), uris);
    DragItem::new()
        .lazy(URI_LIST, move || encode_uri_list(&a))
        .lazy(GNOME_COPIED_FILES, move || encode_gnome_copied_files(&b))
}

pub(crate) fn drag_item(payload: &DragPayload, icon: Option<DragIcon>) -> DragItem {
    let mut item = representations(payload)
        .data(KDE_CUT_SELECTION, b"0".to_vec())
        .actions(actions_to_p1(payload.actions))
        .local(payload.clone());
    if let Some(icon) = icon {
        item = item.icon(icon);
    }
    item
}

const ACTIONS: [(DropActions, Actions, DragAction); 3] = [
    (DropActions::COPY, Actions::COPY, DragAction::Copy),
    (DropActions::MOVE, Actions::MOVE, DragAction::Move),
    (DropActions::LINK, Actions::LINK, DragAction::Link),
];

pub(crate) fn actions_to_p1(actions: DropActions) -> Actions {
    ACTIONS
        .into_iter()
        .filter(|(w1, ..)| actions.contains(*w1))
        .fold(Actions::NONE, |out, (_, p1, _)| out | p1)
}

pub(crate) fn actions_of_p1(actions: Actions) -> DropActions {
    ACTIONS
        .into_iter()
        .filter(|(.., one)| actions.has(*one))
        .fold(DropActions::NONE, |out, (w1, ..)| out | w1)
}

pub(crate) fn action_to_p1(action: DropAction) -> DragAction {
    match action {
        DropAction::Copy | DropAction::Ask => DragAction::Copy,
        DropAction::Move => DragAction::Move,
        DropAction::Link => DragAction::Link,
    }
}

pub(crate) fn hover_of_p1(hover: Hover) -> DropHover {
    match hover {
        Hover::Left => DropHover::Left,
        Hover::Accepting(_) => DropHover::Accepting,
        Hover::Rejecting => DropHover::Rejecting,
    }
}

thread_local! {
    static RUNNING_PAYLOAD: RefCell<Option<DragPayload>> = const { RefCell::new(None) };
}

pub(crate) fn set_running(payload: Option<DragPayload>) {
    RUNNING_PAYLOAD.with(|slot| *slot.borrow_mut() = payload);
}

pub(crate) fn running() -> Option<DragPayload> {
    RUNNING_PAYLOAD.with(|slot| slot.borrow().clone())
}

pub(crate) fn offer_of_p1(offer: &P1Offer) -> DropOffer {
    let mimes: Vec<std::borrow::Cow<'static, str>> =
        offer.mimes.iter().map(|m| m.clone().into()).collect();
    let local = running().filter(|_| offer.local);
    // An in-app drag keeps its source's action offer even if Wayland narrowed the drop offer.
    let actions = local
        .as_ref()
        .map_or_else(|| actions_of_p1(offer.actions), |payload| payload.actions);
    let mut w1 = DropOffer::new(mimes, actions)
        .local(offer.local)
        .serial(offer.serial);
    let uris = match local {
        Some(payload) => Some(payload.uris),
        None => offer.peeked(URI_LIST).map(parse_uri_list),
    };
    if let Some(uris) = uris {
        w1 = w1.uris(uris);
    }
    w1
}

pub(crate) fn point_of_p1(point: DropPoint) -> PointerEvent {
    let mut event = PointerEvent::default();
    event.x = point.x;
    event.y = point.y;
    event.window_x = point.window_x;
    event.window_y = point.window_y;
    event
}

pub(crate) fn dropped_of_p1(data: &P1Data, held_mods: Mods) -> Dropped {
    let mut offer = offer_of_p1(&data.offer);
    // Keep the platform's drop actions distinct from `body.local.actions` for drop classification logs.
    offer.actions = actions_of_p1(data.offer.actions);
    let items: Vec<DropItem> = data
        .items
        .iter()
        .map(|(mime, bytes)| DropItem::new(mime.clone(), bytes.clone()))
        .collect();
    let mut body = DropData::new(items).failed(failures_of_p1(&data.failed));
    if let Some(payload) = data.local::<DragPayload>() {
        offer = offer.uris(payload.uris.clone());
        body = body.local(payload.clone());
    } else if offer.uris.is_none() {
        let uris = body.uris();
        if !uris.is_empty() {
            offer = offer.uris(uris);
        }
    }
    Dropped::new(offer, body, data.offer.mods.unwrap_or(held_mods))
        .point(data.point.map(point_of_p1))
}

pub(crate) fn failure_of_p1(error: &ReadError) -> ReadFailure {
    match error {
        ReadError::TooLarge => ReadFailure::TooLarge,
        ReadError::TimedOut => ReadFailure::TimedOut,
        other => ReadFailure::Failed(other.to_string()),
    }
}

fn failures_of_p1(failed: &[(String, ReadError)]) -> Vec<(String, ReadFailure)> {
    failed
        .iter()
        .map(|(mime, error)| (mime.clone(), failure_of_p1(error)))
        .collect()
}

struct Reading<'a> {
    data: &'a P1Data,
}

impl Reads for Reading<'_> {
    fn offered(&self) -> Vec<&str> {
        let types = self.data.offer.mimes.iter().map(String::as_str);
        types
            .filter(|mime| content::content_zone_takes(mime))
            .collect()
    }

    fn got(&self, mime: &str) -> Got<'_> {
        if let Some((_, bytes)) = self.data.items.iter().find(|(m, _)| m == mime) {
            return Got::Bytes(bytes);
        }
        match self.data.failed.iter().find(|(m, _)| m == mime) {
            Some((_, error)) => Got::Failed(failure_of_p1(error)),
            None => Got::Unread,
        }
    }

    fn local(&self) -> bool {
        self.data.offer.local
    }
}

pub(crate) fn target_of(zone: DropZone<App>) -> DropTarget<App> {
    let dropped_zone = zone.clone();
    let target = DropTarget::new(move |app: &mut App, data: P1Data, tx: &mut Tx| {
        let held = shell::held_modifiers(app);
        dropped_zone.deliver(app, dropped_of_p1(&data, held), tx);
    })
    .mime_types(zone.preferred_mime_types());
    let mut target = if content::zone_takes(&zone) {
        debug_assert!(
            content::lists_the_policy(&zone),
            "a content zone lists the file list and `CONTENT_TYPES`, and nothing else: {:?}",
            zone.preferred_mime_types()
        );
        target.read_next(|data| content::next_read(&Reading { data }))
    } else {
        target.read_all()
    };
    if zone.accepts_local() {
        target = target.local::<DragPayload>();
    }
    if zone.hears_hover() {
        if zone.reads(URI_LIST) {
            target = target.peek(&[URI_LIST]);
        }
        let hover_zone = zone.clone();
        target = target.on_hover(move |app: &mut App, hover, offer: &P1Offer, tx: &mut Tx| {
            hover_zone.hover(app, hover_of_p1(hover), &offer_of_p1(offer), tx);
        });
    }
    if zone.follows_moves() {
        let move_zone = zone.clone();
        target = target.on_move(move |app: &mut App, point, tx: &mut Tx| {
            move_zone.moved(app, point_of_p1(point), tx);
        });
    }
    if zone.rejects() {
        let reject_zone = zone.clone();
        target = target.on_reject(move |app: &mut App, offer: &P1Offer, tx: &mut Tx| {
            reject_zone.reject(app, offer_of_p1(offer), tx);
        });
    }
    target.action(move |app: &App, offer: &P1Offer, mods: Option<Mods>| {
        let mods = mods.unwrap_or_else(|| shell::held_modifiers(app));
        zone.choose(app, &offer_of_p1(offer), mods)
            .map(action_to_p1)
    })
}
