// SPDX-License-Identifier: MIT

use super::*;
use crate::shape::LookParams;

fn look(text_size: u16, frame: u8, content: u8) -> Look {
    Look::fallback(false).with_params(&LookParams {
        text_size,
        frame_density: frame,
        content_density: content,
        ..LookParams::default()
    })
}

#[test]
fn densities_beyond_their_end_load_and_step_as_the_end() {
    let (end, beyond) = (look(13, FRAME.max, CONTENT.max), look(13, 200, 200));
    assert_eq!(end.frame, beyond.frame);
    assert_eq!(end.content, beyond.content);
    assert_eq!(end.row, beyond.row);
    for scale in [FRAME, CONTENT] {
        assert_eq!(scale.stepped(scale.max, 1), scale.max);
        assert_eq!(scale.stepped(0, -1), 0);
        assert_eq!(
            scale.stepped(200, -1),
            scale.max - 1,
            "clamps before stepping"
        );
    }
}
