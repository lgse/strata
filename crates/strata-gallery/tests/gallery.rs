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

    /// Whether every element in motion is a loop or inside one, as a spinner's frames are.
    fn only_loops_move(rt: &Runtime<Gallery>) -> bool {
        let elements = rt.elements();
        let mut in_loop: Vec<bool> = Vec::with_capacity(elements.len());
        for element in &elements {
            let inherited = element
                .parent
                .is_some_and(|parent| in_loop.get(parent).copied().unwrap_or(false));
            in_loop.push(element.loop_phase.is_some() || inherited);
        }
        elements
            .iter()
            .zip(&in_loop)
            .all(|(element, &looping)| looping || !element.moving)
    }

    /// Frames, landing each motion, until only loops move and nothing waits on a report.
    fn settle(rt: &mut Runtime<Gallery>) {
        for _ in 0..30 {
            let animating = rt.frame(1.0 / 60.0);
            let due = rt.wake_deadline().is_some_and(|at| at <= rt.clock);
            if !(animating && !only_loops_move(rt)) && !due && !rt.has_pending_input() {
                break;
            }
            rt.settle_all();
        }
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
            rt.update(|g, _| g.page = Some(p.id));
            settle(&mut rt);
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
