// SPDX-License-Identifier: MIT

use super::*;

struct S;
fn target() -> DropTarget<S> {
    DropTarget::new(|_: &mut S, _, _| {})
}

#[test]
fn registry_matching_rect_reuse_cap_and_scoping() {
    let mut r = Registry::<S>::default();
    r.put("pane", target());
    let rect = r.put("row-3", target());
    rect.set([1.0, 2.0, 3.0, 4.0]);
    assert_eq!(r.put("row-3", target()).get(), [1.0, 2.0, 3.0, 4.0]);
    assert_eq!(r.len(), 2);
    assert_eq!(r.along("#0/pane/#1/list/row-3/#0/label"), ["row-3", "pane"]);
    assert!(r.along("#0/elsewhere").is_empty());

    let mut s = Registry::<S>::default();
    s.put(&scoped("list-a", "row-3"), target());
    s.put(&scoped("list-b", "row-3"), target());
    s.put("list-b", target());
    assert_eq!(
        s.along("#0/pane/list-b/#0/viewport/rows/row-3/label"),
        [scoped("list-b", "row-3"), "list-b".to_owned()]
    );
    assert_eq!(
        s.along("#0/pane/list-a/#0/viewport/rows/row-3"),
        [scoped("list-a", "row-3")]
    );
    assert!(s.along("#0/elsewhere/row-3").is_empty());

    let mut c = Registry::<S>::default();
    for i in 0..=CAP {
        c.put(&format!("row-{i}"), target());
    }
    assert!(c.len() <= CAP && c.get(&format!("row-{CAP}")).is_some() && c.get("row-0").is_none());
}
