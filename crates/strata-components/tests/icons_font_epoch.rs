// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Runtime, col};
use strata_components::collection::element::{Collection, CollectionState};
use strata_components::contract::{EntryId, EntryKind, ListEntry, ListSource};
use strata_components::icons_grid::{IconsGrid, IconsGridState, IconsParts};
use strata_kit::look::Look;

struct Host {
    src: ListSource,
    coll: CollectionState,
    grid: IconsGridState,
    look: Look,
}

fn view(s: &Host, _: &mut Cx<Host>) -> El {
    let grid = IconsGrid::new(
        "grid",
        |_: &Host| {
            Collection::new(
                "grid",
                |s: &Host| (&s.src, &s.coll),
                |s: &mut Host| (&s.src, &mut s.coll),
                |s: &Host| &s.look,
                |_| 1,
            )
        },
        |s: &Host| IconsParts {
            source: &s.src,
            collection: &s.coll,
            grid: &s.grid,
            size: 64.0,
            listing: 1,
            look: &s.look,
            thumbs: None,
        },
        |s: &mut Host| &mut s.grid,
    );
    col().size(600.0, 400.0).child(grid.build(s))
}

#[test]
fn a_tile_cuts_its_name_again_when_the_fonts_move() {
    let host = Host {
        src: ListSource::new(vec![ListEntry::new(
            EntryId::new(1),
            "a-long-name-whose-cut-depends-on-the-font-it-is-measured-in.tar.gz",
            EntryKind::File,
            "",
        )]),
        coll: CollectionState::new(),
        grid: IconsGridState::new(),
        look: Look::fallback(false),
    };
    let text = rune::text::TextSystem::new(&[], ("Inter", "Inter"));
    let mut rt = Runtime::with_text(host, view, (600.0, 400.0), Env::new(false, 1.0), text);
    rt.add_font(strata_kit::fonts::JETBRAINS_MONO);
    let label = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("label") && e.path.contains("row-1"))
            .and_then(|e| e.text)
            .unwrap()
    };
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    let before = label(&rt);
    assert!(before.contains('…'));
    let epoch = rune::text::font_epoch();
    rt.update(|_, tx| tx.set_font_families(strata_kit::fonts::FAMILY, strata_kit::fonts::FAMILY));
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    assert!(rune::text::font_epoch() != epoch && label(&rt) != before);
}
