// SPDX-License-Identifier: MIT

use std::collections::BTreeSet;

use rune::Color;

use super::*;

fn another(token: &Token, cur: Value) -> Value {
    let (c1, c2) = (
        Color {
            r: 0.25,
            g: 0.5,
            b: 0.75,
            a: 1.0,
        },
        Color {
            r: 0.75,
            g: 0.5,
            b: 0.25,
            a: 1.0,
        },
    );
    match cur {
        Value::Color(c) => Value::Color(if c == c1 { c2 } else { c1 }),
        Value::Length(x) => Value::Length(x + 3.0),
        Value::Insets(sides) => Value::Insets(sides.map(|side| side + 3.0)),
        Value::Number(x) => {
            let (min, max) = token.range().unwrap();
            Value::Number(if x + 1.0 <= max { x + 1.0 } else { min })
        }
        Value::Flag(b) => Value::Flag(!b),
    }
}

fn is_slot(name: &str) -> bool {
    slots::TOKENS
        .iter()
        .any(|(_, ts)| ts.iter().any(|t| t.name() == name))
}

/// An unset slot token follows the kit, an unset rail token the full sidebar, and an unset
/// tab card fill the strip fill.
fn follows(token: &str, written: &str) -> bool {
    (written == "radius.scale" && token.starts_with("radius."))
        || (is_slot(token) && !is_slot(written))
        || (token.starts_with("sidebar.rail.") && written.starts_with("sidebar."))
        || (token == "tabs.card.fill" && written == "tabs.strip.fill")
}

#[test]
fn registry_tokens_round_trip_isolate_writes_and_validate_names_and_values() {
    let fresh = Look::fallback(false);
    let mut seen = BTreeSet::new();
    for token in all() {
        let name = token.name();
        assert!(seen.insert(name), "duplicate {name}");
        let segs: Vec<_> = name.split('.').collect();
        assert!(
            segs.len() >= 2
                && segs.iter().all(|s| !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')),
            "{name}"
        );

        let mut look = Look::fallback(false);
        let was = get(&look, name).unwrap();
        let next = another(token, was);
        set(&mut look, name, next).unwrap();
        assert!(
            was.kind() == token.kind() && get(&look, name) == Ok(next),
            "{name}"
        );
        assert!(
            all().all(|t| t.name() == name
                || t.get(&look) == t.get(&fresh)
                || follows(t.name(), name)),
            "{name}"
        );
    }

    let mut look = Look::fallback(false);
    for bad in ["color.nope", "color", "", "Color.bg_base"] {
        assert_eq!(get(&look, bad), Err(TokenError::Unknown(bad.into())));
        assert_eq!(
            set(&mut look, bad, Value::Length(1.0)),
            Err(TokenError::Unknown(bad.into()))
        );
    }
    let before = get(&look, "row.list");
    for val in [
        Value::Number(30.0),
        Value::Length(-1.0),
        Value::Length(f32::NAN),
        Value::Length(f32::INFINITY),
    ] {
        assert!(set(&mut look, "row.list", val).is_err());
    }
    assert_eq!(get(&look, "row.list"), before);
    assert_eq!(
        set(&mut look, "type.ui.weight", Value::Number(1200.0)),
        Err(TokenError::Range {
            name: "type.ui.weight",
            min: 1.0,
            max: 1000.0
        })
    );
    assert_eq!(
        set(&mut look, "glow.on", Value::Number(1.0)),
        Err(TokenError::Kind {
            name: "glow.on",
            expected: Kind::Flag,
            got: Kind::Number
        })
    );
}
