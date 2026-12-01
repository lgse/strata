// SPDX-License-Identifier: MIT

use serde_json::json;

use super::{
    super::{Change, CompareOp, Names, Predicate, Shape},
    predicate,
};

#[test]
fn shape_names_change_live_and_compare_predicates() {
    let items: Vec<String> = ["010", "011", "012", "013", "014", "015", "016"]
        .map(str::to_owned)
        .to_vec();
    let shape = |middle, plus, sorted, pick| Shape {
        from: None,
        through: None,
        middle,
        plus,
        sorted,
        pick,
    };
    assert_eq!(
        shape(Some(3), &[], false, None).apply(items.clone()),
        Ok(json!(["013", "014", "015"]))
    );
    assert_eq!(
        shape(Some(3), &[], false, Some(-1)).apply(items.clone()),
        Ok(json!("015"))
    );
    let extra = ["todo.txt".into(), "011".into()];
    assert_eq!(
        shape(None, &extra, false, None).apply(vec!["zz".into(), "011".into()]),
        Ok(json!(["011", "todo.txt", "zz"]))
    );
    assert_eq!(
        shape(None, &[], true, Some(0)).apply(vec!["b".into(), "a".into()]),
        Ok(json!("a"))
    );
    assert!(shape(None, &[], false, Some(9)).apply(items).is_err());

    let actual: Vec<String> = ["011.txt", "040.txt", "041.txt"]
        .map(str::to_owned)
        .to_vec();
    for (spec, want) in [
        (json!({ "first": "011.txt" }), true),
        (json!({ "first_above": "010.txt" }), true),
        (json!({ "first_above": "011.txt" }), false),
        (json!({ "any_from": "040.txt" }), true),
        (
            json!({ "toggled": { "names": ["011.txt", "000.txt"], "against": ["000.txt"] } }),
            true,
        ),
        (json!({ "in_order": ["011.txt", "041.txt"] }), true),
        (json!({ "in_order": ["041.txt", "011.txt"] }), false),
        (json!({ "set": ["041.txt", "011.txt", "040.txt"] }), true),
        (
            json!({ "occurrences": { "011.txt": 1, "000.txt": 0 } }),
            true,
        ),
        (json!({ "starts_with": ["011.txt", "040.txt"] }), true),
    ] {
        assert_eq!(
            serde_json::from_value::<Names>(spec)
                .expect("names")
                .matches(&actual),
            want
        );
    }

    assert!(Change::Exactly(0).matches(0) && !Change::Exactly(0).matches(1));
    assert!(
        Change::Bounded {
            min: Some(30),
            max: None
        }
        .matches(30)
            && !Change::Bounded {
                min: Some(30),
                max: None
            }
            .matches(29)
    );
    assert!(
        CompareOp::AtMost.holds(2.0, 2.0)
            && !CompareOp::Less.holds(2.0, 2.0)
            && CompareOp::Unequal.holds(560.0, 412.0)
    );
    assert!(
        predicate(json!({ "focused_widget": { "contains": "Shortcuts" } }))
            .check
            .is_live()
    );

    let cmp = json!({"compare": {"left": {"abs": {"minus": [{"of": {"preview": true}, "get": "x"}, {"of": {"pane": null}, "get": "right"}]}}, "op": "<=", "right": 3}});
    assert_eq!(
        serde_json::to_value(predicate(cmp.clone())).expect("serialize")["compare"]["left"],
        cmp["compare"]["left"]
    );
    assert!(serde_json::from_value::<Predicate>(json!({"compare": {"left": {"count": {"description": "Columns view", "rendered": false}}, "op": "==", "right": {"pref": "text_size", "default": 0}}})).is_ok());
    for bad in [
        json!({"compare": {"left": {"minus": [1]}, "op": "<", "right": 1}}),
        json!({"compare": {"left": 1, "op": "=<", "right": 1}}),
    ] {
        assert!(serde_json::from_value::<Predicate>(bad).is_err());
    }
}
