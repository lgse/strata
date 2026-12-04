// SPDX-License-Identifier: MIT

use std::os::unix::net::UnixStream;

use wayland_backend::client::Backend;

use super::*;

fn nowhere() -> (Backend, Home) {
    let (ours, _theirs) = UnixStream::pair().unwrap();
    let backend = Backend::connect(ours).unwrap();
    let home = Home {
        backend: backend.downgrade(),
        ui: Some(std::thread::current().id()),
    };
    (backend, home)
}

#[test]
fn state_disconnect_and_modifier_tracking() {
    let mk = |shift, ctrl, alt, logo| Mods {
        shift,
        ctrl,
        cmd: ctrl,
        alt,
        logo,
    };
    for (bits, want) in [
        (1 << 0, mk(true, false, false, false)),
        (1 << 2, mk(false, true, false, false)),
        (1 << 3, mk(false, false, true, false)),
        (1 << 6, mk(false, false, false, true)),
        (
            (1 << 0) | (1 << 2) | (1 << 3) | (1 << 6),
            mk(true, true, true, true),
        ),
        ((1 << 1) | (1 << 4) | (1 << 5) | (1 << 7), Mods::default()),
    ] {
        assert_eq!(mods_from_xkb(bits), want, "bits {bits:#x}");
    }

    let (_b, home) = nowhere();
    let mut st = State::new(Kind::Shared, home.clone(), Arc::default());
    let (ctrl, shift) = (mods_from_xkb(1 << 2), mods_from_xkb(1 << 0));
    let mimes = vec!["text/uri-list".into()];

    // Outside a drag, mods are recorded without emitting DragModifiers.
    st.on_modifiers(ctrl);
    assert_eq!((st.mods, st.events.is_empty()), (Some(ctrl), true));

    // While hovering, distinct transitions emit DragModifiers once each.
    let closed = DragOffer::closed(mimes.clone(), home.clone());
    st.drag = Some(Drag {
        offer: closed.clone(),
        window: Some("main".into()),
    });
    st.dropped.push(closed);
    let offer = WlSelection::new(None, mimes, home);
    st.selections
        .insert((Selection::Clipboard, Route::DataDevice), Current { offer });
    st.on_modifiers(ctrl);
    assert!(st.events.is_empty());
    st.on_modifiers(shift);
    st.on_modifiers(Mods::default());
    let emitted: Vec<Mods> = st
        .events
        .iter()
        .filter_map(|e| match e {
            Event::DragModifiers { mods } => Some(*mods),
            _ => None,
        })
        .collect();
    assert_eq!(
        (emitted, st.mods),
        (vec![shift, Mods::default()], Some(Mods::default()))
    );

    st.forget_all();
    assert!(
        st.drag.is_none() && st.dropped.is_empty() && st.selections.is_empty() && st.mods.is_none()
    );
}

#[cfg(feature = "foreign-parent")]
#[test]
fn round_trip_failure_classification_treats_libwayland_error_as_dead() {
    use std::io::{Error as IoError, ErrorKind};
    use wayland_backend::client::WaylandError;
    use wayland_client::DispatchError;

    let io = |k: ErrorKind| DispatchError::Backend(WaylandError::Io(IoError::from(k)));
    assert_eq!(classify(&io(ErrorKind::WouldBlock), None), Failure::Busy);
    assert!(matches!(
        classify(&io(ErrorKind::InvalidData), None),
        Failure::Other(_)
    ));
    let dead = classify(&io(ErrorKind::WouldBlock), Some("Broken pipe".into()));
    assert_eq!(dead, Failure::Dead("Broken pipe".into()));
}
