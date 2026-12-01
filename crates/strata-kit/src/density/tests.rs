// SPDX-License-Identifier: MIT

use super::*;
use crate::shape::LookParams;

#[test]
fn densities_beyond_their_end_load_and_step_as_the_end() {
    let at = |f, c| {
        Look::fallback(false).with_params(&LookParams {
            text_size: 13,
            frame_density: f,
            content_density: c,
            ..LookParams::default()
        })
    };
    let (end, beyond) = (at(FRAME.max, CONTENT.max), at(200, 200));
    assert_eq!(
        (end.frame, end.content, end.row),
        (beyond.frame, beyond.content, beyond.row)
    );
    for scale in [FRAME, CONTENT] {
        assert_eq!(
            (
                scale.stepped(scale.max, 1),
                scale.stepped(0, -1),
                scale.stepped(200, -1)
            ),
            (scale.max, 0, scale.max - 1)
        );
    }
}
