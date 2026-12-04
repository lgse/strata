// SPDX-License-Identifier: MIT

use strata_core::{
    model::{Location, MetadataValue},
    util::{DateDisplay, DateFormat, modified_date_for_seconds},
};

use super::*;
use crate::{host::offscreen::Offscreen, preview, shell, test_support::view};

fn modified_text(h: &Offscreen) -> Option<String> {
    view::all(&h.tree(), &|n| n["key"] == "preview-detail-1")
        .into_iter()
        .find_map(|n| n["name"].as_str().map(str::to_owned))
}
fn set_date_format(h: &mut Offscreen, fmt: DateFormat) {
    h.runtime().update(move |a, tx| {
        shell::saved(a).change(|s| s.date_format = fmt.as_str().to_owned());
        shell::sync_live_preferences(a, tx);
    });
    while h.turn() {}
}
fn backdate(h: &mut Offscreen, ts: i64) {
    h.runtime().update(move |a, _| {
        if let Some((e, _)) = &mut a.preview.header_source {
            e.modified_unix_seconds = MetadataValue::Known(ts);
        }
    });
}

hosted_test!(
    open_preview_header_refreshes_relative_date_every_30s_and_disarms_when_inactive,
    |h| {
        let dir = listed(&mut h);
        disable_auto_preview(&mut h);
        assert!(!h.app().preview.dates.is_armed());

        select(&mut h, &Location::local(dir.path().join("todo.txt")));
        focus_view(&mut h);
        space(&mut h);
        wait_for_code_preview(&mut h);
        wait_until(&mut h, |h| modified_text(h).is_some());
        let _ = h.step_virtual(0.0);
        assert!(h.app().preview.dates.is_armed());
        let (e0, t0) = (h.app().preview.dates.epoch(), modified_text(&h).unwrap());

        let now = glib::DateTime::now_local().unwrap().to_unix();
        let two_min = now - 125;
        backdate(&mut h, two_min);
        let exp_2m = modified_date_for_seconds(two_min, DateDisplay::Preferred);
        assert_ne!(t0, exp_2m);

        // 15s does not fire; 30s refreshes; unchanged next 30s does not mutate.
        let _ = h.step_virtual(15.0);
        assert_eq!(
            (h.app().preview.dates.epoch(), modified_text(&h).as_deref()),
            (e0, Some(t0.as_str()))
        );
        let _ = h.step_virtual(15.1);
        assert_eq!(
            (h.app().preview.dates.epoch(), modified_text(&h).as_deref()),
            (e0 + 1, Some(exp_2m.as_str()))
        );
        let _ = h.step_virtual(30.1);
        assert!(h.app().preview.dates.epoch() == e0 + 2 && !preview::refresh_header(h.app_mut()));

        // ISO reformats & disarms with zero wakeups; Relative re-arms.
        set_date_format(&mut h, DateFormat::Iso8601);
        let _ = h.step_virtual(0.0);
        let iso_e = h.app().preview.dates.epoch();
        let _ = h.step_virtual(35.0);
        assert!(
            !h.app().preview.dates.is_armed()
                && h.app().preview.dates.epoch() == iso_e
                && h.runtime_ref().wake_deadline().is_none()
                && modified_text(&h).as_deref()
                    == Some(modified_date_for_seconds(two_min, DateDisplay::Preferred).as_str())
        );

        set_date_format(&mut h, DateFormat::Relative);
        let _ = h.step_virtual(0.0);
        assert!(
            h.app().preview.dates.is_armed()
                && modified_text(&h).as_deref() == Some(exp_2m.as_str())
        );

        // Suspend disarms; widening refreshes stale timestamp & re-arms; Escape disarms.
        let five_min = now - 305;
        set_drawer_suspended(&mut h, true);
        backdate(&mut h, five_min);
        let _ = h.step_virtual(0.0);
        let se = h.app().preview.dates.epoch();
        let _ = h.step_virtual(35.0);
        assert!(!h.app().preview.dates.is_armed() && h.app().preview.dates.epoch() == se);

        set_drawer_suspended(&mut h, false);
        let _ = h.step_virtual(0.0);
        let exp_5m = modified_date_for_seconds(five_min, DateDisplay::Preferred);
        assert!(
            h.app().preview.dates.is_armed()
                && modified_text(&h).as_deref() == Some(exp_5m.as_str())
        );

        esc(&mut h);
        let _ = h.step_virtual(0.0);
        let ce = h.app().preview.dates.epoch();
        let _ = h.step_virtual(35.0);
        assert!(
            !h.app().preview.drawer.is_open()
                && !h.app().preview.dates.is_armed()
                && h.app().preview.dates.epoch() == ce
        );
    }
);
