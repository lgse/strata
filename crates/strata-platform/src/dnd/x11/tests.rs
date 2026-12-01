// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn button_mapping_ask_descriptions_and_icon_crop() {
    assert!(is_primary(&[1, 2, 3], 1) && !is_primary(&[1, 2, 3], 3));
    assert!(is_primary(&[3, 2, 1], 3) && !is_primary(&[3, 2, 1], 1));
    assert!(is_primary(&[], 1));
    assert_eq!(
        descriptions(Actions::COPY | Actions::MOVE | Actions::ASK),
        b"Copy\0Move\0Ask\0"
    );

    let image = DragImage::new(vec![255u8; 70_000 * 2 * 4], 70_000, 2).unwrap();
    let (iw, ih, px) = icon_pixels(&image);
    assert_eq!(
        (iw, ih, px.len()),
        (ICON_MAX as u16, 2, ICON_MAX as usize * 2 * 4)
    );
}
