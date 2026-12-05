// SPDX-License-Identifier: MIT

use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::Duration;

use wayland_backend::client::Backend;

use super::*;

fn offered() -> Vec<String> {
    vec!["text/uri-list".into(), "text/plain".into()]
}

fn wlr_choose(target: u32, pref: u32, src: u32, forced: u32) -> u32 {
    let sh = target & src;
    if sh == 0 {
        0
    } else if forced & sh != 0 {
        forced
    } else if pref & sh != 0 {
        pref
    } else {
        1 << sh.trailing_zeros()
    }
}

#[test]
fn drop_state_guards_and_exhaustive_wlroots_equivalence() {
    let (copy, mv, ask, off) = (
        Action::Copy.bits(),
        Action::Move.bits(),
        Action::Ask.bits(),
        offered(),
    );

    let mut s = DropState::new(3);
    s.accept(Some("text/plain"), &off).unwrap();
    assert!(s.finish().is_err());
    s.on_drop();
    s.on_action(copy);
    assert_eq!(s.finish(), Ok(true));
    assert!(s.finish().is_err() && s.accept(Some("text/plain"), &off).is_err());
    assert!(s.set_actions(1, 1).is_err());

    let mut unacc = DropState::new(3);
    unacc.accept(Some("text/plain"), &off).unwrap();
    unacc.accept(None, &off).unwrap();
    unacc.on_drop();
    unacc.on_action(copy);
    assert!(unacc.finish().is_err());

    let mut v1 = DropState::new(1);
    v1.accept(Some("text/plain"), &off).unwrap();
    v1.on_drop();
    assert_eq!(v1.finish(), Ok(false));

    let mut s = DropState::new(3);
    assert!(s.accept(Some("image/png"), &off).is_err());
    assert!(DropState::new(2).set_actions(copy, copy).is_err());
    for (m, p) in [(copy, mv), (copy | mv, copy | mv), (8, 0)] {
        assert!(s.set_actions(m, p).is_err());
    }
    s.on_source_actions(copy | mv | ask);
    s.accept(Some("text/plain"), &off).unwrap();
    s.on_action(ask);
    s.on_drop();
    assert!(s.settled().is_none() && s.finish().is_err());
    s.set_actions(mv, mv).unwrap();
    assert_eq!((s.settled(), s.finish()), (Some(Action::Move), Ok(true)));

    let reqs: Vec<_> = (0..8u32)
        .flat_map(|m| [0, 1, 2, 4].map(|p| (m, p)))
        .collect();
    let (mut bad, mut missed, mut seqs) = (0usize, 0usize, 0usize);
    for src in 0..8u32 {
        for forced in [0u32, 1, 2] {
            for &(m, p) in &reqs {
                for late in [false, true] {
                    let mut st = DropState::new(3);
                    st.on_source_actions(src);
                    st.accept(Some("text/plain"), &off).unwrap();
                    let srv = if st.set_actions(m, p).is_ok() {
                        wlr_choose(m, p, src, forced)
                    } else {
                        0
                    };
                    if srv == 0 {
                        continue;
                    }
                    if !late {
                        st.on_action(srv);
                    }
                    st.on_drop();
                    if late {
                        st.on_action(srv);
                    }
                    for post in std::iter::once(None).chain(reqs.iter().copied().map(Some)) {
                        let (mut s, mut cur) = (st.clone(), srv);
                        if let Some((pm, pp)) = post
                            && s.set_actions(pm, pp).is_ok()
                        {
                            cur = wlr_choose(pm, pp, src, forced);
                        }
                        seqs += 1;
                        let (ok, valid) = (s.finish().is_ok(), cur != 0 && cur != 4);
                        bad += usize::from(ok && !valid);
                        missed += usize::from(!ok && valid);
                    }
                }
            }
        }
    }
    assert!(
        seqs > 10_000 && bad == 0 && missed == 0,
        "{seqs} {bad} {missed}"
    );
}

fn nowhere(ui: Option<std::thread::ThreadId>) -> (Backend, Home) {
    let (ours, _theirs) = UnixStream::pair().unwrap();
    let backend = Backend::connect(ours).unwrap();
    let home = Home {
        backend: backend.downgrade(),
        ui,
    };
    (backend, home)
}

#[test]
fn closed_offers_allow_reentrant_callbacks_and_enforce_ui_thread() {
    let (lim, t) = (ReadLimits::default(), Duration::from_secs(5));
    let mimes = || vec!["text/plain".into()];
    let (_b, home) = nowhere(None);
    let sel = WlSelection::new(None, mimes(), home.clone());
    let (tx, rx) = mpsc::channel();
    let again = sel.clone();
    std::thread::spawn(move || {
        sel.read(
            "text/plain",
            lim,
            Box::new(move |a| {
                again.read(
                    "text/plain",
                    lim,
                    Box::new(move |b| {
                        let _ = tx.send((a, b));
                    }),
                );
            }),
        );
    });
    assert_eq!(
        rx.recv_timeout(t).unwrap(),
        (Err(ReadError::Gone), Err(ReadError::Gone))
    );

    let drag = DragOffer::closed(mimes(), home);
    let (tx, rx) = mpsc::channel();
    let again = drag.clone();
    std::thread::spawn(move || {
        drag.read("text/plain", lim, move |a| {
            let _ = tx.send((a, again.finish().is_err()));
        });
    });
    assert_eq!(rx.recv_timeout(t).unwrap(), (Err(ReadError::Gone), true));

    let other = std::thread::spawn(|| std::thread::current().id())
        .join()
        .unwrap();
    let (_b, home) = nowhere(Some(other));
    let (tx, rx) = mpsc::channel();
    let tx2 = tx.clone();
    WlSelection::new(None, mimes(), home.clone()).read(
        "text/plain",
        lim,
        Box::new(move |r| {
            let _ = tx.send(r);
        }),
    );
    let drag = DragOffer::closed(mimes(), home);
    let err = Err(Error::Refused(OFF_UI));
    assert_eq!(drag.accept(Some("text/plain")), err);
    assert_eq!(drag.set_actions(&[Action::Copy], None), err);
    assert_eq!(drag.finish(), err);
    drag.read("text/plain", lim, move |r| {
        let _ = tx2.send(r);
    });
    for _ in 0..2 {
        assert_eq!(rx.recv_timeout(t), Ok(Err(ReadError::OffUiThread)));
    }
    let (_b, mine) = nowhere(Some(std::thread::current().id()));
    let drag = DragOffer::closed(mimes(), mine);
    assert_eq!(
        drag.accept(Some("text/plain")),
        Err(Error::Refused("the drag is gone"))
    );
}
