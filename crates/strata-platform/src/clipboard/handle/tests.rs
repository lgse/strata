// SPDX-License-Identifier: MIT

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rune::Tx;

use super::{Clipboard, Pending, run};
use crate::clipboard::Content;
use crate::clipboard::api::{Change, CopyId, Data, Error, Limits, Lost, ReadError, Selection};
use crate::clipboard::hub::{Job, Out, Poster, Sink};

const C: Selection = Selection::Clipboard;

#[derive(Default)]
struct S {
    heard: Vec<Change>,
    read: Vec<Result<Data, ReadError>>,
}

fn lost(copy: u64) -> Change {
    Change::Lost {
        selection: C,
        copy: CopyId(copy),
        why: Lost::Taken,
    }
}

fn off(mime: &str) -> Change {
    Change::Offered {
        selection: C,
        mimes: vec![mime.into()],
    }
}

fn pump(id: u64, s: &mut S) -> bool {
    run::<S>(id, Job::Pump, s, &mut Tx::default())
}

#[test]
fn change_queue_reads_detach_and_failed_attach_lifecycle() {
    let me: Rc<RefCell<Option<Clipboard<S>>>> = Rc::default();
    let inner = me.clone();
    let clip = Clipboard::<S>::new().on_change(move |s, c, _| {
        s.heard.push(c.clone());
        if let Some(clip) = inner.borrow().as_ref()
            && matches!(
                c,
                Change::Lost {
                    copy: CopyId(1),
                    ..
                }
            )
        {
            clip.0.queue(lost(2));
        }
    });
    *me.borrow_mut() = Some(clip.clone());

    for ch in [
        lost(1),
        off("text/uri-list"),
        off("text/plain"),
        off("image/png"),
    ] {
        clip.0.queue(ch);
    }
    let mut s = S::default();
    assert!(pump(clip.0.id, &mut s) && !pump(clip.0.id, &mut s));
    assert_eq!(s.heard, [lost(1), off("image/png"), lost(2)]);

    let bad = clip.read(C, &["text/plain"], Limits::default(), |_, _, _| panic!());
    assert_eq!(bad, Err(Error::NotAttached));
    assert!(clip.0.reads.borrow().is_empty());
    for name in ["SAVE_TARGETS", "TARGETS", "DELETE"] {
        let c = Content::new().text("a").with(name, "x");
        assert!(c.mimes().all(|m| m != name) && matches!(clip.copy(C, c), Err(Error::Refused(_))));
    }
    assert_eq!(
        clip.copy(C, Content::new().with("PIXMAP", "x")),
        Err(Error::NotAttached)
    );

    let push = |id| {
        let cb = Pending::Data(Box::new(|s: &mut S, r, _| s.read.push(r)));
        clip.0.reads.borrow_mut().insert(id, cb);
    };
    push(7);
    let data = Data {
        mime: "text/plain".into(),
        bytes: b"hi".to_vec(),
    };
    let ans = || Job::Read {
        id: 7,
        result: Ok(Out::Data(data.clone())),
    };
    assert!(run::<S>(clip.0.id, ans(), &mut s, &mut Tx::default()));
    assert!(!run::<S>(clip.0.id, ans(), &mut s, &mut Tx::default()));
    assert_eq!(s.read, [Ok(data)]);

    s.heard.clear();
    clip.0.queue(off("text/plain"));
    push(1);
    clip.detach();
    assert!(!pump(clip.0.id, &mut s));
    assert!(s.heard.is_empty() && clip.0.reads.borrow().is_empty());
    let id = clip.0.id;
    *me.borrow_mut() = None;
    drop(clip);
    assert!(!pump(id, &mut s));

    let spec = rune::AppSpec::new("clip-fail", (80.0, 60.0), S::default, |_, _| rune::el());
    let app = rune::App::new(spec);
    let (h, w) = (
        app.handle(),
        rune::open_window(rune::WindowSpec::from_app("c", app)),
    );
    let fresh = Clipboard::<S>::new();
    assert!(fresh.attach(&w, &h).is_err() && fresh.0.window_key.borrow().is_none());
    let p: Poster = Arc::new(|_: Job| {});
    *fresh.0.window_key.borrow_mut() = Some("kept".into());
    *fresh.0.poster.borrow_mut() = Some(p.clone());
    fresh.0.pump_pending.store(true, Ordering::SeqCst);
    assert!(fresh.attach(&w, &h).is_err());
    assert_eq!(fresh.0.window_key.borrow().as_deref(), Some("kept"));
    assert!(
        fresh
            .0
            .poster
            .borrow()
            .as_ref()
            .is_some_and(|q| Arc::ptr_eq(q, &p))
    );
    assert!(fresh.0.pump_pending.load(Ordering::SeqCst));
}
