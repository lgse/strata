// SPDX-License-Identifier: MIT

use std::{any::TypeId, cell::Cell, rc::Rc};

use rune::{El, Env, Runtime, el};
use strata_core::model::{Location, ViewPreferences};
use strata_desktop::settings::Preferences;
use strata_fs::{
    adapters::LocalFileSource,
    app::{Browser, BrowserEvent},
};

use super::{
    Entry, Frame, Ids, Inbox, Listener, Place, Registry, Setup, Sidebar, Slot, Worn,
    registry::Fault,
};
use crate::{
    commands::{Action, Call, Outcome},
    test_support::idle_view,
};

type Log = Vec<String>;

trait Made: 'static {
    const NAME: &'static str;
}

macro_rules! made {
    ($($p:ident = $n:literal,)*) => { $(struct $p; impl Made for $p { const NAME: &'static str = $n; })* };
}

made! { Columns = "columns", Icons = "icons", Rail = "sidebar", Editor = "editor", Menu = "menu", }

fn listen<P: Made>(_: &Setup<'_>) -> Option<Listener<Log>> {
    Some(Box::new(|e, _, heard| {
        if let BrowserEvent::HiddenToggled { show_hidden } = e {
            let s = *show_hidden;
            heard.then(move |log: &mut Log, _| {
                log.push(format!("{} {s}", P::NAME));
                true
            });
        }
    }))
}

fn nothing(_: &Log, _: &mut Frame<'_, Log>) -> Option<El> {
    None
}

fn part<P: Made>(place: Place<Log>) -> Entry<Log> {
    Entry {
        name: P::NAME,
        kind: TypeId::of::<P>,
        place,
        listen: listen::<P>,
        publish: |_| {},
        caught_up: |_| {},
        customized: |_| {},
        poll: |_, _, _| false,
        switched: |_, _| {},
        tab_hidden: |_, _| {},
        tab_shown: |_, _| {},
        commands: &[],
        keyboard: |_| None,
    }
}

fn view<P: Made>() -> Entry<Log> {
    part::<P>(Place::View(idle_view(P::NAME, nothing, |m| m == P::NAME)))
}

fn overlay<P: Made>() -> Entry<Log> {
    part::<P>(Place::Overlays(nothing))
}

const OPEN: &[Action<Log>] = &[Action::new("open", |_, _: &Call<'_>, _| Outcome::Declined)];

#[test]
fn registry_validation_and_view_selection() {
    let with = |e: Entry<Log>, commands| Entry { commands, ..e };
    let rail = || {
        Place::Sidebar(Sidebar {
            build: nothing,
            focus: |_| Some("rail".into()),
            held_back: |_| 0.0,
        })
    };
    for (entries, own, expected) in [
        (
            vec![with(view::<Columns>(), OPEN), with(view::<Icons>(), OPEN)],
            &[][..],
            Ok(()),
        ),
        (
            vec![
                with(overlay::<Editor>(), OPEN),
                with(overlay::<Menu>(), OPEN),
            ],
            &[],
            Err(Fault::CommandTwice("open", "editor", "menu")),
        ),
        (
            vec![with(overlay::<Menu>(), OPEN)],
            OPEN,
            Err(Fault::CommandTwice("open", "menu", "window")),
        ),
        (
            vec![view::<Columns>(), view::<Columns>()],
            &[],
            Err(Fault::NamedTwice("columns")),
        ),
        (
            vec![
                view::<Columns>(),
                Entry {
                    name: "strip",
                    ..view::<Columns>()
                },
            ],
            &[],
            Err(Fault::SamePart("columns", "strip")),
        ),
        (
            vec![part::<Rail>(rail()), part::<Menu>(rail())],
            &[],
            Err(Fault::Crowded(Slot::Sidebar, "sidebar", "menu")),
        ),
    ] {
        assert_eq!(Registry::check(entries.leak(), own), expected);
    }
    assert_eq!(
        Registry::check(crate::PARTS, crate::commands::own()),
        Ok(())
    );

    let entries: &'static [_] = vec![
        overlay::<Editor>(),
        view::<Columns>(),
        view::<Icons>(),
        overlay::<Menu>(),
    ]
    .leak();
    for (mode, active) in [
        ("columns", ["editor", "columns", "menu"]),
        ("icons", ["editor", "icons", "menu"]),
        ("list", ["editor", "columns", "menu"]),
    ] {
        let reg = Registry::new(entries, mode);
        assert_eq!(reg.active().map(|p| p.name).collect::<Vec<_>>(), active);
        assert_eq!(reg.shown().map(|v| v.focus), Some(active[1]));
    }
    assert!(
        Registry::new(vec![overlay::<Menu>()].leak(), "columns")
            .shown()
            .is_none()
    );
}

#[test]
fn inbox_ordering_view_switching_outcomes_and_weak_handle() {
    let entries: &'static [_] = vec![
        overlay::<Editor>(),
        view::<Icons>(),
        view::<Columns>(),
        overlay::<Menu>(),
    ]
    .leak();
    let mut reg = Registry::new(entries, "columns");
    let (settings, ids, inbox, worn) = (
        Preferences::default(),
        Ids::default(),
        Inbox::new(),
        Worn::empty(),
    );
    let (shown, dummy) = (reg.shown_now(), Inbox::new().later());
    let setup = Setup {
        settings: &settings,
        ids: &ids,
        worn: &worn,
        later: &dummy,
        shown: &shown,
    };
    let browser = Browser::with_preferences(Rc::new(LocalFileSource), ViewPreferences::default());
    inbox.observe(&browser, reg.listeners(&setup));

    browser.toggle_hidden();
    inbox.later().then(|log: &mut Log, _| {
        log.push("svc".into());
        false
    });
    assert!(!reg.show("list") && reg.show("icons"));
    shown.follow(reg);
    browser.toggle_hidden();

    let mut rt = Runtime::new(Log::new(), |_, _| el(), (64.0, 64.0), Env::new(true, 1.0));
    let mut views = Vec::new();
    rt.update(|log, tx| {
        while let Some(q) = inbox.pop() {
            views.push((q.update)(log, tx));
        }
    });
    assert_eq!(
        rt.state,
        [
            "editor true",
            "columns true",
            "menu true",
            "svc",
            "editor false",
            "icons false",
            "menu false"
        ]
    );
    assert_eq!(views, [true, true, true, false, true, true, true]);

    let inbox2 = Inbox::<Log>::new();
    inbox2.observe(&browser, vec![Box::new(|_, _, h| h.then(|_, _| false))]);
    browser.toggle_hidden();
    browser.create_exact_entry(Location::local("/"), "a/b".into(), false);
    assert_eq!(
        std::iter::from_fn(|| inbox2.pop())
            .map(|q| q.source)
            .collect::<Vec<_>>(),
        [super::Source::Event { rows: 0 }, super::Source::Outcome]
    );

    let solo = Inbox::<Log>::new();
    let weak = solo.later().downgrade();
    assert!(!weak.is_pending());
    weak.upgrade().unwrap().then(|_: &mut Log, _| false);
    assert!(weak.is_pending() && solo.pop().is_some() && !weak.is_pending());
    drop(solo);
    assert!(!weak.is_live() && !weak.is_pending());
}

#[test]
fn yield_paint_only_triggers_for_staged_publications_and_clears_on_load_finished() {
    crate::test_support::in_own_process(
        "slots::tests::yield_paint_only_triggers_for_staged_publications_and_clears_on_load_finished",
        &[],
        test_yield_paint,
    );
}

fn test_yield_paint() {
    let make = |n: usize| {
        let d = tempfile::tempdir().unwrap();
        for i in 0..n {
            std::fs::write(d.path().join(format!("f{i:04}.txt")), "").unwrap();
        }
        d
    };
    let (small, large) = (make(5), make(600));
    let browser = Browser::with_preferences(Rc::new(LocalFileSource), ViewPreferences::default());
    browser.set_publication_chunks(256, 256);
    let inbox = Inbox::<Log>::new();
    inbox.observe(&browser, Vec::new());
    let (loaded, replaced) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None::<usize>)));
    let (l, r) = (loaded.clone(), replaced.clone());
    browser.observe(move |e| match e {
        BrowserEvent::EntriesReplaced { count, .. } => r.set(Some(*count)),
        BrowserEvent::LoadFinished { .. } => l.set(true),
        _ => {}
    });
    let ctx = glib::MainContext::default();
    let load = |path: &std::path::Path, staged: bool| {
        loaded.set(false);
        replaced.set(None);
        browser.navigate_location(Location::local(path), false);
        let mut yields = 0;
        let deadline = std::time::Instant::now() + crate::test_support::PATIENCE;
        while !loaded.get() {
            assert!(std::time::Instant::now() < deadline);
            let _ = ctx.iteration(true);
            if !staged || (replaced.get().is_some() && !loaded.get()) {
                yields += usize::from(inbox.take_yield_paint());
            }
        }
        (replaced.get(), yields)
    };
    assert_eq!(load(small.path(), false), (Some(5), 0));
    let (count, yields) = load(large.path(), true);
    assert!(count.is_some_and(|c| c < 600));
    assert!(
        yields >= 2,
        "yield after the first paint and the first tail"
    );
    assert!(!inbox.take_yield_paint());
}
