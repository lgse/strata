// SPDX-License-Identifier: MIT

use strata_components::contract::EntryId;

use super::*;

#[test]
fn file_formats_actions_and_drag_end_sentinel() {
    let uris = vec!["file:///a/b%20c.txt".into(), "file:///d".into()];
    assert_eq!(
        encode_uri_list(&uris),
        b"file:///a/b%20c.txt\r\nfile:///d\r\n"
    );
    assert_eq!(
        encode_gnome_copied_files(&uris),
        b"copy\nfile:///a/b%20c.txt\nfile:///d"
    );
    let p = DragPayload::new(vec![EntryId::new(1)], vec!["file:///a".into()]);
    let item = drag_item(&p, None);
    assert_eq!(
        item.mimes().collect::<Vec<_>>(),
        [URI_LIST, GNOME_COPIED_FILES, KDE_CUT_SELECTION]
    );
    assert_eq!(item.allowed(), Actions::COPY | Actions::MOVE);
    assert_eq!(
        drag_item(&p.actions(DropActions::COPY), None).allowed(),
        Actions::COPY
    );
    assert_eq!(
        actions_of_p1(Actions::ASK | Actions::COPY),
        DropActions::COPY
    );

    struct S(u32);
    let w = Wiring::<S>::new(strata_platform::dnd::Dnd::new());
    let _ = w.sentinel(rune::el(), "root", &[URI_LIST], |s: &mut S, _| s.0 += 1);
    let (mut s, mut tx) = (S(0), Tx::default());
    note_hover(&w.hovered, Hover::Accepting(DragAction::Copy));
    assert!(!w.tick(&mut s, &mut tx));
    note_hover(&w.hovered, Hover::Left);
    note_hover(&w.hovered, Hover::Rejecting);
    assert!(!w.tick(&mut s, &mut tx));
    note_hover(&w.hovered, Hover::Left);
    assert!(w.tick(&mut s, &mut tx) && s.0 == 1 && !w.tick(&mut s, &mut tx));
}
