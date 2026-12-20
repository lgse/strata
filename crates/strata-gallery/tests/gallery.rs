// SPDX-License-Identifier: MIT

mod gallery {
    use rune::rune_json::Value;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};
    use strata_components::contract::EntrySource;
    use strata_gallery::{Gallery, scenes};

    fn press(rt: &mut Runtime<Gallery>, key: Key) {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }

    /// Boxed: a test thread's stack cannot hold several gallery runtimes at once.
    fn opened() -> Box<Runtime<Gallery>> {
        let mut rt = Box::new(strata_gallery::runtime(
            Gallery::default(),
            Env::new(false, 1.0),
        ));
        rt.frame(0.0);
        rt
    }

    fn from_index(id: &'static str) -> Box<Runtime<Gallery>> {
        let mut rt = opened();
        rt.update(|g, _| g.page = Some(id));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn node<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
        if tree["key"] == key {
            return Some(tree);
        }
        tree["children"]
            .as_array()?
            .iter()
            .find_map(|c| node(c, key))
    }

    #[test]
    fn keyboard_opens_and_escapes_pages_and_listings_populate() {
        let mut rt = opened();
        press(&mut rt, Key::Tab);
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.page, Some(scenes::PAGES[0].id));

        for p in scenes::PAGES {
            let mut rt = from_index(p.id);
            for _ in 0..2 {
                if rt.state.page.is_some() {
                    press(&mut rt, Key::Escape);
                }
            }
            assert_eq!(rt.state.page, None, "{} kept Escape", p.id);
        }
        assert!(node(&from_index("c2").accessibility_json(), "row-1000001").is_some());
        assert_eq!(from_index("c3").state.c3.listing.len(), 40);
        assert_eq!(from_index("c4").state.c4.listing.len(), 12);
    }
}
