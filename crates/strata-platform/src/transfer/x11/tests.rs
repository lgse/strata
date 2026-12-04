// SPDX-License-Identifier: MIT

use std::sync::mpsc;
use std::time::Duration;

use super::*;

#[test]
fn stopped_actor_refuses_reads_with_shutdown_and_reply_fires_once() {
    let read = |selection, tx: mpsc::Sender<Result<Vec<u8>, ReadError>>| Cmd::Read {
        selection,
        owner: 1,
        mime: "text/plain".into(),
        limits: ReadLimits::default(),
        done: Reply::new(Box::new(move |r| {
            let _ = tx.send(r);
        })),
    };

    let (cmds, rx) = mpsc::channel();
    let (tx, answers) = mpsc::channel();
    for sel in [Selection::Clipboard, Selection::Primary] {
        cmds.send(read(sel, tx.clone())).unwrap();
    }
    refuse_all(&rx);
    drop(rx);
    assert!(cmds.send(read(Selection::Clipboard, tx.clone())).is_err());
    for _ in 0..3 {
        assert_eq!(
            answers.recv_timeout(Duration::from_secs(5)),
            Ok(Err(ReadError::Shutdown))
        );
    }

    let reply = Reply::new(Box::new(move |r| {
        let _ = tx.send(r);
    }));
    reply.send(Ok(b"data".to_vec()));
    assert_eq!(
        answers.recv_timeout(Duration::from_secs(5)),
        Ok(Ok(b"data".to_vec()))
    );
    assert!(answers.recv_timeout(Duration::from_millis(50)).is_err());
}
