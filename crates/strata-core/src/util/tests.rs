// SPDX-License-Identifier: MIT

use super::{
    DateDisplay, DateFormat, modified_date_at, modified_date_for_seconds, set_date_format,
};

fn dt(tz: &glib::TimeZone, y: i32, mo: i32, d: i32, h: i32, mi: i32) -> glib::DateTime {
    glib::DateTime::new(tz, y, mo, d, h, mi, 0.0).expect("ok")
}
fn utc(y: i32, mo: i32, d: i32, h: i32, mi: i32) -> glib::DateTime {
    dt(&glib::TimeZone::utc(), y, mo, d, h, mi)
}

#[test]
fn dates_follow_app_language_without_system_locales() {
    strata_test_support::isolated_test(
        "util::tests::dates_follow_app_language_without_system_locales",
        [("LC_ALL", ""), ("LC_TIME", "C"), ("TZ", "UTC")],
        || true,
        || {
            let (m, now) = (utc(2026, 9, 7, 14, 30), utc(2026, 9, 9, 14, 30));
            for (loc, long, wd) in [
                ("fr", "7 septembre 2026, 14:30", "lundi"),
                ("de", "7. September 2026, 14:30", "Montag"),
                ("hu", "2026. szeptember 7. 14:30", "hétfő"),
                ("tr", "7 Eylül 2026 14:30", "Pazartesi"),
                ("ja", "2026年9月7日 14:30", "月曜日"),
                ("ru", "7 сентября 2026 г., 14:30", "понедельник"),
            ] {
                rust_i18n::set_locale(loc);
                assert_eq!(modified_date_at(&m, &now, DateFormat::Long), long);
                assert_eq!(
                    modified_date_at(&m, &now, DateFormat::System),
                    "09/07/26 14:30:00"
                );
                assert_eq!(modified_date_at(&m, &now, DateFormat::Relative), wd);
                assert_eq!(
                    modified_date_at(&m, &now, DateFormat::Iso8601),
                    "2026-09-07 14:30"
                );
            }
            let tokyo = glib::TimeZone::from_identifier(Some("Asia/Tokyo")).expect("ok");
            assert_eq!(
                modified_date_at(
                    &m,
                    &now.to_timezone(&tokyo).expect("ok"),
                    DateFormat::System
                ),
                "09/07/26 23:30:00"
            );
        },
    );
}

#[test]
fn parsing_boundaries_dst_timezones_and_cached_local_clock() {
    for (raw, exp) in [
        ("relative", DateFormat::Relative),
        (" Iso ", DateFormat::Iso8601),
        ("long", DateFormat::Long),
        ("system", DateFormat::System),
        ("custom", DateFormat::Custom("%Y".into())),
        ("bad", DateFormat::Relative),
    ] {
        assert_eq!(DateFormat::parse(raw, "%Y"), exp);
    }

    let now = utc(2026, 9, 8, 0, 0);
    for (s, exp) in [
        (-61, "2026-09-08 00:01"),
        (-60, "Just now"),
        (59, "Just now"),
        (60, "1m ago"),
        (3600, "1h ago"),
        (86399, "23h ago"),
        (86400, "Monday"),
    ] {
        assert_eq!(
            modified_date_at(
                &now.add_seconds(-f64::from(s)).expect("ok"),
                &now,
                DateFormat::Relative
            ),
            exp
        );
    }
    for (m, exp) in [
        (utc(2026, 9, 2, 23, 59), "Wednesday"),
        (utc(2026, 9, 1, 23, 59), "1w ago"),
        (utc(2026, 8, 9, 23, 59), "4w ago"),
        (utc(2026, 8, 8, 23, 59), "Aug 8, 23:59"),
        (utc(2025, 9, 8, 23, 59), "Sep 8, 2025"),
    ] {
        assert_eq!(modified_date_at(&m, &now, DateFormat::Relative), exp);
    }
    assert_eq!(
        modified_date_at(
            &utc(2026, 12, 31, 12, 0),
            &utc(2027, 1, 1, 12, 0),
            DateFormat::Relative
        ),
        "Thursday"
    );
    assert_eq!(
        modified_date_at(&utc(2026, 9, 7, 23, 59), &now, DateFormat::Iso8601),
        "2026-09-07 23:59"
    );
    assert_eq!(
        modified_date_at(&utc(2026, 9, 8, 0, 30), &now, DateFormat::Long),
        "September 8, 2026, 00:30"
    );

    for (z, m, n, exp) in [
        (
            "America/New_York",
            (2026, 3, 8, 1, 50),
            (2026, 3, 8, 3, 10),
            "20m ago",
        ),
        (
            "America/New_York",
            (2026, 11, 1, 0, 1),
            (2026, 11, 1, 23, 59),
            "24h ago",
        ),
        (
            "America/New_York",
            (2026, 11, 1, 0, 1),
            (2026, 11, 2, 0, 1),
            "Sunday",
        ),
        (
            "Australia/Lord_Howe",
            (2026, 4, 5, 1, 20),
            (2026, 4, 5, 2, 10),
            "1h ago",
        ),
    ] {
        let tz = glib::TimeZone::from_identifier(Some(z)).expect("ok");
        assert_eq!(
            modified_date_at(
                &dt(&tz, m.0, m.1, m.2, m.3, m.4),
                &dt(&tz, n.0, n.1, n.2, n.3, n.4),
                DateFormat::Relative
            ),
            exp
        );
    }
    let ny = glib::TimeZone::from_identifier(Some("America/New_York")).expect("ok");
    assert_eq!(
        modified_date_at(
            &utc(2026, 9, 7, 3, 30),
            &dt(&ny, 2026, 9, 8, 3, 30),
            DateFormat::Iso8601
        ),
        "2026-09-06 23:30"
    );

    assert_eq!(
        modified_date_at(
            &utc(2026, 12, 27, 14, 35),
            &now,
            DateFormat::Custom("%d.%m.%Y %H:%M".into())
        ),
        "27.12.2026 14:35"
    );
    for bad in ["", "abc", "%%", "%Q", "%Y%", "%Y\n", "%Y%n", "%Y\0"] {
        assert!(super::custom_date_example(bad).is_none(), "{bad:?}");
    }
    assert!(super::custom_date_example("%Y %%").is_some_and(|s| s.ends_with(" %")));
    let local_now = glib::DateTime::now_local().expect("ok");
    for fmt in [DateFormat::Relative, DateFormat::Iso8601, DateFormat::Long] {
        set_date_format(fmt.clone());
        for off in [-3600, 300, 3 * 86_400, 400 * 86_400] {
            let secs = local_now.to_unix() - off;
            let m = glib::DateTime::from_unix_local(secs).expect("ok");
            assert_eq!(
                modified_date_for_seconds(secs, DateDisplay::Preferred),
                modified_date_at(&m, &local_now, fmt.clone())
            );
        }
    }
    set_date_format(DateFormat::Relative);
}
