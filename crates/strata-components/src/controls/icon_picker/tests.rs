// SPDX-License-Identifier: MIT

mod perf;

use std::borrow::Cow;
use std::rc::Rc;

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::Look;

use super::matching::{Hit, Query, fold, keyword_range, name_ranges, words};
use super::*;
use crate::contract::{EntryId, EntrySource};

fn two_categories() -> Rc<PickerSource> {
    let cats = vec![
        PickerCategory::new("a", "A", Choice::emoji("🅰\u{fe0f}")),
        PickerCategory::new("b", "B", Choice::emoji("🅱\u{fe0f}")),
    ];
    let items = vec![
        PickerItem::new(Choice::emoji("🚀"), "rocket", 1).keywords(["space"]),
        PickerItem::new(Choice::emoji("😀"), "grinning face", 0).keywords(["happy"]),
        PickerItem::new(Choice::emoji("😀"), "a second grinning face", 0),
        PickerItem::new(Choice::emoji("🪐"), "ringed planet", 1).keywords(["space"]),
        PickerItem::new(Choice::emoji("x"), "out of range", 7),
    ];
    Rc::new(PickerSource::new(cats, items))
}

#[test]
fn icon_picker_matching_catalog_state_presentation_and_down_open() {
    let hit = |q: &str, name: &str, kws: &[&'static str]| {
        let kv: Vec<Cow<'static, str>> = kws.iter().map(|&w| Cow::Borrowed(w)).collect();
        Query::new(q).hit(&words(name, &kv))
    };

    assert!(matches!(
        hit("face grin", "grinning face", &[]),
        Some(Hit::Name(_))
    ));
    assert!(hit("rinning", "grinning face", &[]).is_none());
    assert_eq!(
        hit("happy", "grinning face", &["cheerful", "happy"]),
        Some(Hit::Keyword(1, 5))
    );
    assert!(hit("grin happy", "grinning face", &["happy"]).is_none());
    assert!(
        hit("CAFE", "Café", &[]).is_some() && hit("cote", "flag: Côte d’Ivoire", &[]).is_some()
    );
    assert!(fold("ÀÉÎõü") == "aeiou" && Query::new(" :- ").is_empty());

    let name = "flag: Côte d’Ivoire";
    let w = words(name, &[]);
    let h = Query::new("cot iv").hit(&w).unwrap();
    let slices: Vec<_> = name_ranges(name, &w, &h)
        .into_iter()
        .map(|r| &name[r])
        .collect();
    assert_eq!(slices, ["Côt", "Iv"]);
    assert_eq!(&"Côte"[keyword_range("Côte", 3)], "Côt");

    // Recents cap/dedup & Lucide catalog stems.
    let mut recent = Vec::new();
    for i in 0..30 {
        remember(&mut recent, Choice::emoji(format!("e{i}")));
    }
    remember(&mut recent, Choice::emoji("e20"));
    assert_eq!(recent.len(), RECENT_MAX);
    assert_eq!(recent[0], Choice::emoji("e20"));
    assert_eq!(
        recent
            .iter()
            .filter(|c| **c == Choice::emoji("e20"))
            .count(),
        1
    );

    let s = two_categories();
    assert_eq!(s.items().len(), 3);
    assert!(s.find(&Choice::emoji("x")).is_none());
    let cat = PickerSource::catalog(&strata_kit::icons::lucide::SET);
    assert_eq!(cat.items().len(), strata_kit::icons::lucide::SET.all.len());
    let open = &cat.items()[cat.find(&Choice::icon("strata-folder-open")).unwrap()];
    assert_eq!((open.name.as_ref(), open.category), ("folder open", 0));

    // Search, recents tab lifecycle, cursor placement, and cell ID bounds.
    let mut st = IconPickerState::new(two_categories());
    st.set_current(Some(&Choice::emoji("🪐")));
    assert_eq!(st.cursor_choice(), Some(&Choice::emoji("😀")));
    st.select_page(Page::Category(1));
    assert_eq!(st.cursor_choice(), Some(&Choice::emoji("🪐")));
    st.set_query("space");
    assert_eq!((st.page(), st.results()), (Page::Results, Some(2)));
    st.set_query("nothing at all");
    assert_eq!((st.results(), st.cursor_choice()), (Some(0), None));
    st.set_query("");
    assert_eq!(st.page(), Page::Category(1));

    st.set_recent(&[
        Choice::emoji("🪐"),
        Choice::emoji("not offered"),
        Choice::emoji("🚀"),
    ]);
    assert!(st.tabs()[0] == Page::Recent && st.recent_choices().count() == 2);
    st.open();
    assert_eq!(st.page(), Page::Recent);
    st.set_recent(&[]);
    assert_eq!(st.page(), Page::Category(0));

    let mut st = IconPickerState::new(two_categories()).id_base(100);
    let len = st.source().items().len() as u64;
    let mut ids = Vec::new();
    for p in st.tabs() {
        st.select_page(p);
        ids.extend((0..st.shown.len()).map(|i| st.shown.id_at(i).get()));
    }
    ids.sort_unstable();
    assert_eq!(ids, (100..100 + len).collect::<Vec<_>>());
    assert!(st.shown.item_of(EntryId::new(99)).is_none());

    for (choice, want) in [
        (Choice::emoji("♈"), "♈"),
        (Choice::emoji("❤"), "❤\u{fe0f}"),
        (Choice::emoji("🏳\u{fe0f}\u{200d}🌈"), "🏳\u{fe0f}\u{200d}🌈"),
        (Choice::icon("strata-pin"), "strata-pin"),
    ] {
        assert_eq!(drawn_text(&choice).as_ref(), want);
    }

    // Mounted: plain Down opens popover; Ctrl+Down does not.
    struct Host {
        picker: IconPickerState,
        look: Look,
    }
    fn picker() -> IconPicker<Host> {
        IconPicker::new(
            "ip",
            |h: &Host| &h.picker,
            |h: &mut Host| &mut h.picker,
            |h: &Host| &h.look,
        )
    }
    fn view(h: &Host, _: &mut Cx<Host>) -> El {
        let mut layer = Vec::new();
        let btn = picker().button(h, &h.look, "Choose Emoji…", None, &mut layer);
        rune_kit::root(col().padding(40.0).child(btn), layer)
    }
    let mut rt = Runtime::new(
        Host {
            picker: IconPickerState::new(two_categories()),
            look: Look::fallback(false),
        },
        view,
        (600.0, 560.0),
        Env::new(false, 1.0),
    );
    rt.poll = Some(|h, _, tx| picker().poll(h, tx));
    let settle = |rt: &mut Runtime<Host>| {
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
    };
    rt.frame(0.0);
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("ip-button", true));
    settle(&mut rt);
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    settle(&mut rt);
    assert!(!rt.state.picker.is_open());
    rt.key(KeyEvent {
        key: Key::Down,
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert!(rt.state.picker.is_open());
}
