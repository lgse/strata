// SPDX-License-Identifier: MIT

use std::path::Path;

use strata_core::model::Location;

use super::{MOST, index_of, model};

#[test]
fn history_model_names_abbreviates_home_and_caps_entries() {
    let home = Path::new("/home/ada");
    let rows = |back: &[Location]| -> Vec<(String, Option<String>, Option<usize>)> {
        let menu = model("BACK TO", back, home);
        assert_eq!(menu.header, ["BACK TO"]);
        menu.sections
            .iter()
            .flat_map(|s| &s.items)
            .map(|i| (i.label.clone(), i.description.clone(), index_of(&i.action)))
            .collect()
    };

    let back = [
        Location::local("/home/ada/Documents"),
        Location::local("/home/ada"),
        Location::local("/home/ada2"),
        Location::local("/srv/media"),
    ];
    assert_eq!(
        rows(&back),
        [
            ("Documents".into(), Some("~/Documents".into()), Some(0)),
            ("~".into(), Some("~".into()), Some(1)),
            ("ada2".into(), Some("/home/ada2".into()), Some(2)),
            ("media".into(), Some("/srv/media".into()), Some(3)),
        ]
    );

    let many: Vec<_> = (0..MOST + 5)
        .map(|n| Location::local(format!("/srv/{n}")))
        .collect();
    let listed = rows(&many);
    assert_eq!(listed.len(), MOST);
    assert_eq!(listed.last().map(|r| r.0.as_str()), Some("49"));
}
