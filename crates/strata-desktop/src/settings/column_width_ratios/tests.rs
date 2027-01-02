// SPDX-License-Identifier: MIT

use super::ColumnWidthRatios;
use crate::settings::{Preferences, parse_preferences, salvage_preferences};

#[test]
fn parses_formats_round_trips_and_salvages_column_width_ratios() {
    assert_eq!(ColumnWidthRatios::default().as_slice(), &[1.0]);
    assert!(ColumnWidthRatios::default().is_default());
    assert_eq!(ColumnWidthRatios::default().format(), "1");

    for (raw, expected, formatted) in [
        ("1", vec![1.0], "1"),
        ("1.5", vec![1.5], "1.5"),
        ("1,2,3", vec![1.0, 2.0, 3.0], "1, 2, 3"),
        (" 0.5 , 1 , 2.25 ", vec![0.5, 1.0, 2.25], "0.5, 1, 2.25"),
    ] {
        let parsed = ColumnWidthRatios::parse(raw).expect(raw);
        assert_eq!(parsed.as_slice(), expected.as_slice(), "{raw}");
        assert_eq!(parsed.format(), formatted, "{raw}");
    }

    for invalid in [
        "", "  ", "0", "-1", "1,,2", "1, ", "abc", "0.1", "11", "NaN",
    ] {
        assert!(ColumnWidthRatios::parse(invalid).is_none(), "{invalid}");
    }
    let too_many = vec!["1"; ColumnWidthRatios::MAX_COUNT + 1].join(", ");
    assert!(ColumnWidthRatios::parse(&too_many).is_none());

    // Default ratio is omitted from serialized TOML.
    let default_toml = toml::to_string(&Preferences::default()).expect("serializes");
    assert!(
        !default_toml.contains("columns_width_ratio"),
        "{default_toml}"
    );

    // Custom ratio round-trips through TOML as a readable string.
    let custom = Preferences {
        columns_width_ratio: ColumnWidthRatios::parse("0.5, 1, 2").expect("parses"),
        ..Preferences::default()
    };
    let text = toml::to_string(&custom).expect("serializes");
    assert!(
        text.contains("columns_width_ratio = \"0.5, 1, 2\""),
        "{text}"
    );
    assert_eq!(
        parse_preferences(&text)
            .expect("parses")
            .columns_width_ratio,
        custom.columns_width_ratio
    );

    // Hand-edited TOML also accepts arrays and standalone numbers.
    for (line, expected) in [
        ("columns_width_ratio = [1, 2, 3]", vec![1.0, 2.0, 3.0]),
        ("columns_width_ratio = [0.5, 1.5]", vec![0.5, 1.5]),
        ("columns_width_ratio = 2", vec![2.0]),
        ("columns_width_ratio = 1.5", vec![1.5]),
    ] {
        let doc = format!("mode = \"theme\"\ntheme = \"tokyo-night\"\n{line}\n");
        let parsed = parse_preferences(&doc).expect(line).columns_width_ratio;
        assert_eq!(parsed.as_slice(), expected.as_slice(), "{line}");
    }

    // Invalid values are salvaged back to default without dropping other keys.
    let table: toml::Table =
        toml::from_str("columns_width_ratio = \"0, -2\"\ncolumns_show_sizes = false\n")
            .expect("parses table");
    let (salvaged, repaired) = salvage_preferences(table);
    assert!(salvaged.columns_width_ratio.is_default());
    assert!(!salvaged.columns_show_sizes);
    assert!(repaired.contains("columns_width_ratio"));
}
