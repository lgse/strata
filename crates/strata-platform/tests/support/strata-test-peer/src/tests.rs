// SPDX-License-Identifier: MIT

use serde_json::json;

use crate::protocol::{
    Action, Command, Event, Message, Offer, Payload, Request, Selection, Via, chord_keys, fnv1a64,
    pattern,
};

#[test]
fn protocol_wire_encoding_payloads_hashes_and_chords() {
    let req = Request {
        id: 4,
        command: Command::DragOnPress {
            offers: vec![Offer::text("text/uri-list", "file:///tmp/a\r\n")],
            actions: vec![Action::Copy],
        },
    };
    let wire = serde_json::to_string(&req).unwrap();
    assert_eq!(serde_json::from_str::<Request>(&wire).unwrap(), req);

    let raw = r#"{"id":3,"cmd":"selection-read","selection":"primary","via":"data-control","mime":"text/plain"}"#;
    assert!(matches!(
        serde_json::from_str::<Request>(raw).unwrap().command,
        Command::SelectionRead {
            selection: Selection::Primary,
            via: Via::DataControl,
            ..
        }
    ));
    let reply: Message = serde_json::from_value(json!({"id": 7, "ok": true})).unwrap();
    let focus: Message =
        serde_json::from_value(json!({"event": "focus", "focused": true})).unwrap();
    assert!(matches!(reply, Message::Reply(r) if r.id == 7 && r.ok));
    assert_eq!(focus, Message::Event(Event::Focus { focused: true }));

    let p = pattern(1000, 1);
    assert!(p.len() == 1000 && p == pattern(1000, 1) && p != pattern(1000, 2));
    assert_eq!(pattern(13, 5), pattern(16, 5)[..13]);
    assert_eq!(fnv1a64(b"foobar"), "85944171f73967e8");
    assert_eq!(Payload::Text("hé".into()).bytes().unwrap(), "hé".as_bytes());
    assert_eq!(
        Payload::Pattern { len: 9, seed: 3 }.bytes().unwrap(),
        pattern(9, 3)
    );
    assert_eq!(
        chord_keys("ctrl+Shift+a").unwrap(),
        ["Control_L", "Shift_L", "a"]
    );
    assert_eq!(chord_keys("ctrl+alt").unwrap(), ["Control_L", "Alt_L"]);
    assert!(chord_keys("hyper+a").is_err() && chord_keys("ctrl+").is_err());
}
