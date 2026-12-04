// SPDX-License-Identifier: MIT

use strata_core::model::Location;

use super::of;

#[test]
fn trail_abbreviates_home_joins_root_maps_folders_and_badges_admin_ancestor() {
    let home = Location::local("/home/ada");
    let labels = |loc: &str| {
        of(&Location::local(loc), &home)
            .0
            .crumbs
            .into_iter()
            .map(|c| (c.label, c.joins_next))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        labels("/home/ada/Documents/drafts"),
        [
            ("~".into(), false),
            ("Documents".into(), false),
            ("drafts".into(), false)
        ]
    );
    assert_eq!(
        labels("/srv/media"),
        [
            ("/".into(), true),
            ("srv".into(), false),
            ("media".into(), false)
        ]
    );

    let shown = Location::local("/home/ada/Documents");
    let (trail, folders) = of(&shown, &home);
    assert_eq!(trail.text, shown.display_path());
    assert_eq!(folders.last(), Some(&shown));
    for crumb in &trail.crumbs {
        let index: usize = crumb.id.parse().expect("index");
        assert_eq!(crumb.description, folders[index].display_path());
    }

    let badges = |uri: &str| {
        of(&Location::uri(uri), &home)
            .0
            .crumbs
            .iter()
            .map(|c| c.badge.is_some())
            .collect::<Vec<_>>()
    };
    assert_eq!(badges("admin:///etc"), [true, false]);
    assert_eq!(badges("admin:///"), [false]);
}
