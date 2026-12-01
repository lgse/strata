// SPDX-License-Identifier: MIT

use strata_components::collection::pointer::{ClickCount, ClickModes};
use strata_desktop::settings::Preferences;

use super::{columns, icons, list, one_click_files};

#[test]
fn stored_click_counts_honor_each_views_defaults_when_out_of_range() {
    let (one, two) = (ClickCount::One, ClickCount::Two);
    let defaults = Preferences::default();
    assert_eq!(
        (columns(&defaults), icons(&defaults), list(&defaults)),
        (
            ClickModes::new(two, one),
            ClickModes::new(two, two),
            ClickModes::new(two, two)
        )
    );
    assert!(!one_click_files(columns(&defaults)));

    let mut prefs = Preferences {
        columns_file_clicks: 9,
        columns_folder_clicks: 0,
        icons_file_clicks: 1,
        icons_folder_clicks: 7,
        list_file_clicks: 0,
        list_folder_clicks: 1,
        ..defaults
    };
    assert_eq!(
        (columns(&prefs), icons(&prefs), list(&prefs)),
        (
            ClickModes::new(two, one),
            ClickModes::new(one, two),
            ClickModes::new(two, one)
        )
    );
    assert!(one_click_files(icons(&prefs)));
    prefs.columns_folder_clicks = 2;
    assert_eq!(columns(&prefs), ClickModes::new(two, two));
}
