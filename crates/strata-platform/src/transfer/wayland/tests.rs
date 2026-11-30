// SPDX-License-Identifier: MIT

use std::os::unix::net::UnixStream;

use wayland_backend::client::Backend;

use super::*;

/// A connection with no server behind it, as in the offer tests.
fn nowhere() -> (Backend, Home) {
    let (ours, _theirs) = UnixStream::pair().expect("socket pair");
    let backend = Backend::connect(ours).expect("libwayland-client");
    let home = Home {
        backend: backend.downgrade(),
        ui: Some(std::thread::current().id()),
    };
    (backend, home)
}

#[test]
fn a_dead_connection_forgets_drags_and_dropped_offers() {
    let (_backend, home) = nowhere();
    let mut st = State::new(Kind::Shared, home.clone(), Arc::default());
    let mimes = vec!["text/plain".to_owned()];
    st.drag = Some(Drag {
        offer: DragOffer::closed(mimes.clone(), home.clone()),
        window: Some("main".into()),
    });
    st.dropped
        .push(DragOffer::closed(mimes.clone(), home.clone()));
    st.selections.insert(
        (Selection::Clipboard, Route::DataDevice),
        Current {
            offer: WlSelection::new(None, mimes, home),
        },
    );
    st.forget_all();
    assert!(st.drag.is_none(), "the drag over the window is forgotten");
    assert!(st.dropped.is_empty(), "dropped offers are forgotten");
    assert!(st.selections.is_empty());
    assert!(
        st.mods.is_none(),
        "held modifiers are forgotten on disconnect"
    );
}

#[test]
fn mods_from_xkb_maps_real_modifier_bits_and_ignores_locks() {
    let ctrl = mods_from_xkb(XKB_MOD_CTRL);
    assert_eq!(
        ctrl,
        Mods {
            ctrl: true,
            cmd: true,
            ..Mods::default()
        }
    );
    let combo = mods_from_xkb(XKB_MOD_SHIFT | XKB_MOD_CTRL | XKB_MOD_ALT | XKB_MOD_LOGO);
    assert_eq!(
        combo,
        Mods {
            shift: true,
            ctrl: true,
            cmd: true,
            alt: true,
            logo: true,
        }
    );
    // CapsLock (bit 1) and NumLock (bit 4) must not set Ctrl/Shift/Alt/Logo.
    assert_eq!(mods_from_xkb((1 << 1) | (1 << 4)), Mods::default());
}

#[test]
fn on_modifiers_tracks_live_mods_and_emits_drag_modifiers_only_while_hovering() {
    let (_backend, home) = nowhere();
    let mut st = State::new(Kind::Shared, home.clone(), Arc::default());
    let ctrl = mods_from_xkb(XKB_MOD_CTRL);
    let shift = mods_from_xkb(XKB_MOD_SHIFT);

    // Outside an active drag, modifiers are tracked without emitting DragModifiers.
    st.on_modifiers(ctrl);
    assert_eq!(st.mods, Some(ctrl));
    assert!(st.events.is_empty());

    // While a drag hovers over a window, each transition emits DragModifiers once.
    st.drag = Some(Drag {
        offer: DragOffer::closed(vec!["text/uri-list".to_owned()], home),
        window: Some("main".into()),
    });
    st.on_modifiers(ctrl);
    assert!(
        st.events.is_empty(),
        "unchanged modifiers must not emit duplicate events"
    );
    st.on_modifiers(shift);
    st.on_modifiers(Mods::default());

    let got: Vec<Mods> = st
        .events
        .iter()
        .filter_map(|ev| match ev {
            Event::DragModifiers { mods } => Some(*mods),
            _ => None,
        })
        .collect();
    assert_eq!(got, vec![shift, Mods::default()]);
    assert_eq!(st.mods, Some(Mods::default()));
}

#[cfg(feature = "foreign-parent")]
#[test]
fn only_libwaylands_own_error_counts_a_round_trip_failure_as_death() {
    use std::io::{Error as IoError, ErrorKind};

    use wayland_backend::client::WaylandError;
    use wayland_client::DispatchError;

    let io = |k: ErrorKind| DispatchError::Backend(WaylandError::Io(IoError::from(k)));
    assert_eq!(classify(&io(ErrorKind::WouldBlock), None), Failure::Busy);
    assert!(matches!(
        classify(&io(ErrorKind::InvalidData), None),
        Failure::Other(_)
    ));
    assert_eq!(
        classify(&io(ErrorKind::WouldBlock), Some("Broken pipe".into())),
        Failure::Dead("Broken pipe".into()),
        "with libwayland's error set, nothing is transient"
    );
}
