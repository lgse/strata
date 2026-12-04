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
fn row_icon_and_thumbnail_step_scale_with_text_size() {
    let thumbs = Thumbs::new(Inbox::new().later());
    let sizes = [8, 13, 14, 24, 48];
    let points: Vec<f32> = sizes
        .iter()
        .map(|&ts| {
            let look = look_at(ts);
            let pts = Thumbs::icon_points(&look);
            assert_eq!(pts, strata_kit::slots::list::icon_size(&look));
            assert!(pts <= look.row.list);
            pts
        })
        .collect();
    assert!(points.windows(2).all(|w| w[0] < w[1]));

    let default_look = look_at(13);
    let large_look = look_at(48);
    assert!(thumbs.step(&large_look) > thumbs.step(&default_look));

    thumbs.set_scale(2.0);
    assert!(thumbs.step(&large_look) > thumbs.step(&default_look));

    let mut tight = look_at(48);
    tight.row.list = 32.0;
    assert_eq!(Thumbs::icon_points(&tight), 32.0);
}
