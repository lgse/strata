// SPDX-License-Identifier: MIT

use std::{fs::File, future::Future, io::Read as _, pin::pin, task};

use serde_json::{Value, json};

use super::{super::serve, fake::Fake};

#[test]
fn session_streams_json_lines_handles_failures_and_quits_on_eof() {
    let mut fake = Fake::new();
    let (_, list) = fake.add_pane("home", "Columns", 0.0);
    fake.add_entry(list, "notes", [0.0, 40.0], false);

    let path = std::env::temp_dir().join(format!("strata-qa-{}", std::process::id()));
    let protocol = File::create(&path).expect("reply file");
    let (tx, rx) = futures_channel::mpsc::unbounded();
    for line in [
        json!({ "expect": { "entries": ["notes"] } }),
        json!({ "expect": { "entries": ["other"] }, "message": "the other listing" }),
        json!({ "no_such_step": true }),
        json!({ "query": "state" }),
    ] {
        tx.unbounded_send(line.to_string()).expect("send");
    }
    drop(tx);
    let mut cx = task::Context::from_waker(task::Waker::noop());
    assert!(pin!(serve(&fake, protocol, rx)).poll(&mut cx).is_ready());

    let mut written = String::new();
    File::open(&path)
        .and_then(|mut f| f.read_to_string(&mut written))
        .expect("read");
    let _ = std::fs::remove_file(&path);
    let replies: Vec<Value> = written
        .lines()
        .map(|l| serde_json::from_str(l).expect("json"))
        .collect();

    assert_eq!(replies.len(), 5);
    assert_eq!(replies[0]["result"], json!({ "ready": true }));
    assert_eq!(
        (
            &replies[0]["app"]["directory"],
            &replies[0]["app"]["view_mode"]
        ),
        (&json!("home"), &json!("Columns"))
    );
    assert_eq!(
        (&replies[1]["ok"], &replies[1]["changed"]),
        (&json!(true), &json!([]))
    );
    assert_eq!(
        (
            &replies[2]["ok"],
            &replies[2]["error"],
            &replies[2]["failures"][0]["message"]
        ),
        (&json!(false), &Value::Null, &json!("the other listing"))
    );
    assert!(replies[3]["ok"] == false && replies[3]["error"].is_string());
    assert_eq!(replies[4]["result"], replies[4]["app"]);
    assert_eq!(fake.sent.borrow().last().map(String::as_str), Some("quit"));
}
