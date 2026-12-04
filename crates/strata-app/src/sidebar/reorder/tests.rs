// SPDX-License-Identifier: MIT

use strata_components::sidebar::Landing;
use strata_core::model::Location;

use super::{move_pin_in, place_target, reorder_pinned_places, reorder_places};

fn pins(names: &[&str]) -> Vec<(Location, String)> {
    names
        .iter()
        .map(|&n| {
            (
                if n == "home" {
                    Location::local("/home/user")
                } else {
                    Location::uri(format!("sftp://host/{n}"))
                },
                n.to_owned(),
            )
        })
        .collect()
}
fn names(places: &[(Location, String)]) -> Vec<&str> {
    places.iter().map(|(_, n)| n.as_str()).collect()
}

#[test]
fn reorder_places_and_pins() {
    let shown = ["home", "trash", "desktop"];
    let row = |index, after| Landing::Row { index, after };
    for (from, landing, expected, moved) in [
        (
            0,
            row(1, true),
            ["trash", "home", "network", "desktop"],
            true,
        ),
        (
            2,
            row(0, false),
            ["desktop", "home", "trash", "network"],
            true,
        ),
        (
            1,
            Landing::Gap(0),
            ["trash", "home", "network", "desktop"],
            true,
        ),
        (
            1,
            Landing::Gap(3),
            ["home", "network", "desktop", "trash"],
            true,
        ),
        (
            1,
            row(1, false),
            ["home", "trash", "network", "desktop"],
            false,
        ),
        (
            1,
            Landing::Gap(2),
            ["home", "trash", "network", "desktop"],
            false,
        ),
    ] {
        let mut order = vec!["home", "trash", "network", "desktop"];
        let (target, after) = place_target(landing);
        assert_eq!(
            reorder_places(&mut order, shown[from], shown[target], after),
            moved
        );
        assert_eq!(order, expected);
    }

    let shown: Vec<Location> = pins(&["a", "b"]).into_iter().map(|(l, _)| l).collect();
    for (from, landing, expected, moved) in [
        (0, row(1, true), ["home", "b", "a"], true),
        (1, Landing::Gap(0), ["b", "a", "home"], true),
        (1, Landing::Gap(1), ["a", "home", "b"], false),
    ] {
        let mut places = pins(&["a", "home", "b"]);
        assert_eq!(
            move_pin_in(&mut places, &shown[from], landing, &shown),
            moved
        );
        assert_eq!(names(&places), expected);
    }

    for (src, dst, after, expected, moved) in [
        (2, 0, true, ["one", "three", "two"], true),
        (2, 0, false, ["three", "one", "two"], true),
        (0, 1, false, ["one", "two", "three"], false),
    ] {
        let mut places = pins(&["one", "two", "three"]);
        assert_eq!(reorder_pinned_places(&mut places, src, dst, after), moved);
        assert_eq!(names(&places), expected);
    }
}
