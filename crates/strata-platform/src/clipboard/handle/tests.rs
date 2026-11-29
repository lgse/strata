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

#[derive(Default)]
struct S {
    heard: Vec<Change>,
    read: Vec<Result<Data, ReadError>>,
}

fn lost(copy: u64) -> Change {
    Change::Lost {
        selection: Selection::Clipboard,
        copy: CopyId(copy),
        why: Lost::Taken,
    }
}

#[test]
fn queued_changes_reach_on_change_in_order_once_each() {
    let clip = Clipboard::<S>::new().on_change(|s, c, _| s.heard.push(c.clone()));
    clip.0.queue(lost(1));
    clip.0.queue(Change::Emptied {
        selection: Selection::Clipboard,
    });
    let mut s = S::default();
    assert!(run::<S>(clip.0.id, Job::Pump, &mut s, &mut Tx::default()));
    assert_eq!(
        s.heard,
        [
            lost(1),
            Change::Emptied {
                selection: Selection::Clipboard
            }
        ]
    );
    assert!(!run::<S>(clip.0.id, Job::Pump, &mut s, &mut Tx::default()));
    assert_eq!(s.heard.len(), 2);
}

#[test]
fn a_change_heard_inside_on_change_waits_for_the_next_job() {
    let me: Rc<RefCell<Option<Clipboard<S>>>> = Rc::default();
    let inner = me.clone();
    let clip = Clipboard::<S>::new().on_change(move |s, c, _| {
        s.heard.push(c.clone());
        if let Some(clip) = inner.borrow().as_ref()
            && s.heard.len() == 1
        {
            clip.0.queue(lost(2));
        }
    });
    *me.borrow_mut() = Some(clip.clone());
    clip.0.queue(lost(1));
    let mut s = S::default();
    run::<S>(clip.0.id, Job::Pump, &mut s, &mut Tx::default());
    assert_eq!(
        s.heard,
        [lost(1), lost(2)],
        "drained in the same job, after the first"
    );
}

#[test]
fn a_reads_answer_runs_its_callback_once() {
    let clip = Clipboard::<S>::new();
    clip.0.reads.borrow_mut().insert(
        7,
        Pending::Data(Box::new(|s: &mut S, r, _: &mut Tx| s.read.push(r))),
    );
    let data = Data {
        mime: "text/plain".into(),
        bytes: b"hi".to_vec(),
    };
    let mut s = S::default();
    let answer = |d: &Data| Job::Read {
        id: 7,
        result: Ok(Out::Data(d.clone())),
    };
    assert!(run::<S>(
        clip.0.id,
        answer(&data),
        &mut s,
        &mut Tx::default()
    ));
    assert!(!run::<S>(
        clip.0.id,
        answer(&data),
        &mut s,
        &mut Tx::default()
    ));
    assert_eq!(s.read, [Ok(data)]);
}

#[test]
fn a_read_before_attach_is_refused_and_its_callback_never_runs() {
    let clip = Clipboard::<S>::new();
    let r = clip.read(
        Selection::Clipboard,
        &["text/plain"],
        Limits::default(),
        |_, _, _| panic!("never runs"),
    );
    assert_eq!(r, Err(Error::NotAttached));
    assert!(clip.0.reads.borrow().is_empty());
}

#[test]
fn a_dropped_handle_hears_nothing() {
    let clip = Clipboard::<S>::new();
    let id = clip.0.id;
    drop(clip);
    let mut s = S::default();
    assert!(!run::<S>(id, Job::Pump, &mut s, &mut Tx::default()));
}

#[test]
fn a_copy_offering_a_target_that_names_a_request_is_refused() {
    let clip = Clipboard::<S>::new();
    for name in ["SAVE_TARGETS", "TARGETS", "DELETE"] {
        let c = Content::new().text("a").with(name, "x");
        assert!(c.mimes().all(|m| m != name), "{name} isn't offered");
        assert!(
            matches!(clip.copy(Selection::Clipboard, c), Err(Error::Refused(_))),
            "{name}"
        );
    }
    assert_eq!(
        clip.copy(Selection::Clipboard, Content::new().with("PIXMAP", "x")),
        Err(Error::NotAttached),
        "PIXMAP is data"
    );
}

#[test]
fn rapid_offers_queued_before_pump_coalesce_to_the_latest_offer() {
    let clip = Clipboard::<S>::new().on_change(|s, c, _| s.heard.push(c.clone()));
    clip.0.queue(Change::Offered {
        selection: Selection::Clipboard,
        mimes: vec!["text/uri-list".into()],
    });
    clip.0.queue(Change::Offered {
        selection: Selection::Clipboard,
        mimes: vec!["text/plain".into()],
    });
    clip.0.queue(Change::Offered {
        selection: Selection::Clipboard,
        mimes: vec!["image/png".into()],
    });
    let mut s = S::default();
    assert!(run::<S>(clip.0.id, Job::Pump, &mut s, &mut Tx::default()));
    assert_eq!(
        s.heard,
        [Change::Offered {
            selection: Selection::Clipboard,
            mimes: vec!["image/png".into()],
        }]
    );
}

#[test]
fn detach_clears_queued_changes_and_pending_reads() {
    let clip = Clipboard::<S>::new().on_change(|s, c, _| s.heard.push(c.clone()));
    clip.0.queue(Change::Offered {
        selection: Selection::Clipboard,
        mimes: vec!["text/plain".into()],
    });
    clip.0.reads.borrow_mut().insert(
        1,
        Pending::Data(Box::new(|s: &mut S, r, _: &mut Tx| s.read.push(r))),
    );
    clip.detach();
    let mut s = S::default();
    assert!(!run::<S>(clip.0.id, Job::Pump, &mut s, &mut Tx::default()));
    assert!(s.heard.is_empty());
    assert!(clip.0.reads.borrow().is_empty());
}

#[test]
fn failed_attach_leaves_clipboard_handle_fields_untouched() {
    let app = rune::App::new(rune::AppSpec::new(
        "clip-attach-fail",
        (80.0, 60.0),
        S::default,
        |_, _| rune::el(),
    ));
    let app_handle = app.handle();
    let window = rune::open_window(rune::WindowSpec::from_app("clip-closed", app));
    let clip = Clipboard::<S>::new();

    assert!(clip.attach(&window, &app_handle).is_err());
    assert!(clip.0.window_key.borrow().is_none());
    assert!(clip.0.poster.borrow().is_none());
    assert_eq!(
        clip.read(
            Selection::Clipboard,
            &["text/plain"],
            Limits::default(),
            |_, _, _| {}
        ),
        Err(Error::NotAttached)
    );

    let existing_poster: Poster = Arc::new(|_: Job| {});
    *clip.0.window_key.borrow_mut() = Some("clip-existing".into());
    *clip.0.poster.borrow_mut() = Some(existing_poster.clone());
    clip.0.pump_pending.store(true, Ordering::SeqCst);

    assert!(clip.attach(&window, &app_handle).is_err());
    assert_eq!(clip.0.window_key.borrow().as_deref(), Some("clip-existing"));
    assert!(
        clip.0
            .poster
            .borrow()
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(p, &existing_poster))
    );
    assert!(clip.0.pump_pending.load(Ordering::SeqCst));
}
