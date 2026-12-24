// SPDX-License-Identifier: MIT

use strata_kit::look::{Look, LookParams};

use super::Thumbs;
use crate::slots::Inbox;

fn look_at(text_size: u16) -> Look {
    Look::fallback(false).with_params(&LookParams {
        text_size,
        ..Default::default()
    })
}

#[test]
fn thumbnail_step_grows_with_text_size_and_zoom() {
    let thumbs = Thumbs::new(Inbox::new().later());
    let default_look = look_at(13);
    let large_look = look_at(48);
    assert!(thumbs.step(&large_look, None) > thumbs.step(&default_look, None));

    thumbs.set_scale(2.0);
    assert!(thumbs.step(&large_look, None) > thumbs.step(&default_look, None));
    assert!(thumbs.step(&default_look, Some(64.0)) > thumbs.step(&default_look, None));
}
