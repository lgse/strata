// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx};
use strata_core::{
    model::{Location, MetadataValue},
    util::{DateDisplay, DateFormat, modified_date_for_seconds},
};

use super::{
    disable_auto_preview, focus_view, listed, press, select, space, wait_for_code_preview,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    preview, shell,
    test_support::{PATIENCE, hosted, view},
};

const MODULE: &str = "preview::tests::relative_date";

fn preview_modified_text(host: &Offscreen) -> Option<String> {
    let tree = host.tree();
    view::all(&tree, &|node| node["key"] == "preview-detail-1")
        .into_iter()
        .find_map(|node| node["name"].as_str().map(str::to_owned))
}

fn set_date_format(host: &mut Offscreen, format: DateFormat) {
    host.runtime().update(move |app: &mut App, tx: &mut Tx| {
        shell::saved(app).change(|settings| settings.date_format = format.as_str().to_owned());
        shell::sync_live_preferences(app, tx);
    });
    while host.turn() {}
}

fn set_suspended_virtual(host: &mut Offscreen, suspended: bool) {
    let size = if suspended {
        (360.0, 900.0)
    } else {
        (1440.0, 900.0)
    };
    host.runtime().set_viewport(size, 1.0);
    for _ in 0..4 {
        let _ = host.step_virtual(0.0);
        if host.app().preview.drawer.is_suspended() == suspended {
            break;
        }
    }
    assert_eq!(
        host.app().preview.drawer.is_suspended(),
        suspended,
        "drawer should reach suspended={suspended} via layout"
    );
}

#[test]
fn open_preview_header_refreshes_relative_date_every_30s_and_disarms_when_inactive() {
    hosted(
        MODULE,
        "open_preview_header_refreshes_relative_date_every_30s_and_disarms_when_inactive",
        |mut host| {
            let folder = listed(&mut host);
            disable_auto_preview(&mut host);
            let todo = Location::local(folder.path().join("todo.txt"));

            // Closed preview does not arm the preview header relative-date ticker.
            assert!(
                !host.app().preview.dates.is_armed(),
                "closed preview must not arm its relative-date ticker"
            );

            select(&mut host, &todo);
            focus_view(&mut host);
            space(&mut host);
            wait_for_code_preview(&mut host);
            assert!(
                host.run_until(PATIENCE, |h| preview_modified_text(h).is_some()),
                "preview header modified detail mounts"
            );
            let _ = host.step_virtual(0.0);
            assert!(
                host.app().preview.dates.is_armed(),
                "open preview in Relative mode must arm the 30 s ticker"
            );
            let initial_epoch = host.app().preview.dates.epoch();
            let initial_text = preview_modified_text(&host).expect("initial modified detail");

            // Backdate the cached header entry by 2 minutes without changing selection
            // or calling refresh_header, simulating elapsed time while the panel stays open.
            let now_unix = glib::DateTime::now_local().expect("local clock").to_unix();
            let two_minutes_ago = now_unix - 125;
            host.runtime().update(move |app: &mut App, _: &mut Tx| {
                if let Some((entry, _)) = &mut app.preview.header_source {
                    entry.modified_unix_seconds = MetadataValue::Known(two_minutes_ago);
                }
            });
            let expected_2m = modified_date_for_seconds(two_minutes_ago, DateDisplay::Preferred);
            assert_ne!(initial_text, expected_2m);

            // Halfway through the 30 s period: ticker has not fired yet.
            let _ = host.step_virtual(15.0);
            assert_eq!(host.app().preview.dates.epoch(), initial_epoch);
            assert_eq!(
                preview_modified_text(&host).as_deref(),
                Some(initial_text.as_str())
            );

            // Crossing the 30 s boundary refreshes the open Preview header automatically.
            let _ = host.step_virtual(15.1);
            assert_eq!(host.app().preview.dates.epoch(), initial_epoch + 1);
            assert_eq!(
                preview_modified_text(&host).as_deref(),
                Some(expected_2m.as_str()),
                "open preview header must refresh its relative timestamp after 30 s"
            );

            // Another 30 s with no text change keeps the header untouched (no redundant mutation).
            let _ = host.step_virtual(30.1);
            assert_eq!(host.app().preview.dates.epoch(), initial_epoch + 2);
            assert!(
                !preview::refresh_header(host.app_mut()),
                "refresh_header must report false when formatted header is unchanged"
            );

            // Switching away from Relative immediately reformats and disarms the ticker,
            // leaving no recurring idle wakeups once any prior one-shot deadline passes.
            set_date_format(&mut host, DateFormat::Iso8601);
            let _ = host.step_virtual(0.0);
            assert!(
                !host.app().preview.dates.is_armed(),
                "ISO date format must disarm the preview relative-date ticker"
            );
            let expected_iso = modified_date_for_seconds(two_minutes_ago, DateDisplay::Preferred);
            assert_eq!(
                preview_modified_text(&host).as_deref(),
                Some(expected_iso.as_str())
            );
            let iso_epoch = host.app().preview.dates.epoch();
            let _ = host.step_virtual(35.0);
            assert_eq!(host.app().preview.dates.epoch(), iso_epoch);
            assert_eq!(
                host.runtime_ref().wake_deadline(),
                None,
                "ISO date format must leave no recurring idle relative-date wakeups"
            );

            // Switching back to Relative re-arms the ticker.
            set_date_format(&mut host, DateFormat::Relative);
            let _ = host.step_virtual(0.0);
            assert!(host.app().preview.dates.is_armed());
            assert_eq!(
                preview_modified_text(&host).as_deref(),
                Some(expected_2m.as_str())
            );

            // Suspending the drawer via narrow viewport disarms the ticker; widening refreshes
            // stale text and re-arms immediately.
            let five_minutes_ago = now_unix - 305;
            set_suspended_virtual(&mut host, true);
            host.runtime().update(move |app: &mut App, _: &mut Tx| {
                if let Some((entry, _)) = &mut app.preview.header_source {
                    entry.modified_unix_seconds = MetadataValue::Known(five_minutes_ago);
                }
            });
            let _ = host.step_virtual(0.0);
            assert!(
                !host.app().preview.dates.is_armed(),
                "suspended preview drawer must disarm the relative-date ticker"
            );
            let suspended_epoch = host.app().preview.dates.epoch();
            let _ = host.step_virtual(35.0);
            assert_eq!(host.app().preview.dates.epoch(), suspended_epoch);

            set_suspended_virtual(&mut host, false);
            let _ = host.step_virtual(0.0);
            let expected_5m = modified_date_for_seconds(five_minutes_ago, DateDisplay::Preferred);
            assert!(host.app().preview.dates.is_armed());
            assert_eq!(
                preview_modified_text(&host).as_deref(),
                Some(expected_5m.as_str()),
                "resuming a suspended preview drawer refreshes its relative header immediately"
            );

            // Closing preview disarms the ticker and stops advancing epochs.
            press(&mut host, Key::Escape, Mods::default());
            let _ = host.step_virtual(0.0);
            assert!(!host.app().preview.drawer.is_open());
            assert!(!host.app().preview.dates.is_armed());
            let closed_epoch = host.app().preview.dates.epoch();
            let _ = host.step_virtual(35.0);
            assert_eq!(host.app().preview.dates.epoch(), closed_epoch);
        },
    );
}
