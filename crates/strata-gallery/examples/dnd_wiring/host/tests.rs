// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use rune::{Env, Runtime};
use strata_components::collection::element::DropOver;
use strata_components::contract::dnd::DropHover;
use strata_components::sidebar::{DropSite, ItemId};

use super::*;

fn mount(name: &str) -> Runtime<Win> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/x2-host")
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    for d in ["Documents/Reports", "Music", "pinned", "usb"] {
        std::fs::create_dir_all(root.join(d)).expect("ok");
    }
    std::fs::write(root.join("notes.txt"), "n").expect("ok");
    let mut rt = Runtime::new(
        Win::new(
            "main".into(),
            root.canonicalize().expect("ok"),
            false,
            Wiring::new(strata_platform::dnd::Dnd::new()),
        ),
        view,
        (1100.0, 700.0),
        Env::new(false, 1.0),
    );
    rt.poll = Some(poll);
    rt.frame(0.0);
    rt
}

fn rest(rt: &mut Runtime<Win>, until: f64) {
    for _ in 0..200 {
        let Some(d) = rt.wake_deadline() else { break };
        if d > until {
            break;
        }
        rt.frame((d - rt.state.clock).max(0.001));
    }
}

#[test]
fn column_drag_retention_springs_and_trash_guard() {
    let mut rt = mount("all");
    let root = rt.state.root.clone();
    let (docs, music) = (root.join("Documents"), root.join("Music"));
    let cols = |rt: &Runtime<Win>| {
        rt.state
            .cols(TabId(1))
            .0
            .0
            .iter()
            .map(|x| x.folder.clone())
            .collect::<Vec<_>>()
    };
    rt.update(|w, tx| w.navigate(TabId(1), &docs, tx));
    rt.frame(1.0 / 60.0);
    let (reports, music_id) = (
        rt.state.ids.of(&docs.join("Reports")),
        rt.state.ids.of(&music),
    );
    rt.state.out = Some(Out {
        tab: TabId(1),
        ids: vec![reports],
    });
    rt.update(|w, tx| {
        let look = w.look.clone();
        w.open_in_columns(TabId(1), music_id, &look, tx);
        w.navigate(TabId(1), &music, tx);
        w.columns_intent(TabId(1), ColumnsIntent::CloseFrom(1), tx);
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(cols(&rt), [root.clone(), docs.clone()]);
    rt.update(|w, tx| w.navigate(TabId(1), &docs.join("Reports"), tx));
    rt.frame(1.0 / 60.0);
    assert_eq!(
        cols(&rt),
        [root.clone(), docs.clone(), docs.join("Reports")]
    );
    rt.state.out = None;
    rt.update(|w, tx| w.navigate(TabId(1), &music, tx));
    rt.frame(1.0 / 60.0);
    assert_eq!(cols(&rt), [root.clone(), music.clone()]);

    // Row & sidebar springs fire after 750 ms and cancel on leave.
    rt.update(|w, tx| w.select_tab(TabId(2), "test", tx));
    while rt.state.clock < 0.5 {
        rt.frame(1.0 / 60.0);
    }
    let (docs_id, music_id) = (rt.state.ids.of(&docs), rt.state.ids.of(&music));
    rt.state
        .flat_mut(TabId(2))
        .coll
        .set_drop_over(Some(DropOver::Row(music_id)));
    rt.frame(0.5);
    rt.state.flat_mut(TabId(2)).coll.set_drop_over(None);
    rest(&mut rt, 2.5);
    assert_eq!(rt.state.folder_of(TabId(2)), root);
    rt.state
        .flat_mut(TabId(2))
        .coll
        .set_drop_over(Some(DropOver::Row(docs_id)));
    rt.frame(0.01);
    let t = rt.state.clock;
    rest(&mut rt, t + 0.5);
    assert_eq!(rt.state.folder_of(TabId(2)), root);
    rest(&mut rt, t + 1.0);
    assert_eq!(rt.state.folder_of(TabId(2)), docs);
    rt.state.sidebar.set_drop_hover(
        DropSite::Item(ItemId::Place(super::path_id(&music))),
        DropHover::Accepting,
    );
    rt.frame(0.01);
    let t = rt.state.clock;
    rest(&mut rt, t + 1.0);
    assert_eq!(rt.state.folder_of(rt.state.active), music);

    let both = DropActions::COPY | DropActions::MOVE;
    let check = |mime: &'static str, acts, uri: Option<&str>, want| {
        let mut o = DropOffer::new(vec![mime.into()], acts);
        if let Some(u) = uri {
            o = o.uris(vec![u.to_owned()]);
        }
        assert_eq!(trash_action(&o), want);
    };
    check(URI_LIST, both, Some("file:///a"), Some(DropAction::Move));
    check(URI_LIST, both, None, Some(DropAction::Move));
    check(URI_LIST, both, Some("https://example.org/page"), None);
    check("text/plain", both, None, None);
    check(URI_LIST, DropActions::COPY, None, None);
}
