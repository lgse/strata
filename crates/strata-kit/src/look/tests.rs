// SPDX-License-Identifier: MIT

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};

use super::*;

#[test]
fn ladder_thumbnails_hashing_and_tooltip_width_fallback() {
    let l = Ladder::new(vec![32.0, 48.0, 64.0, 96.0], 64.0).unwrap();
    for (from, step, want) in [
        (64.0, 1, 96.0),
        (64.0, -1, 48.0),
        (96.0, 1, 96.0),
        (32.0, -3, 32.0),
        (50.0, 1, 64.0),
        (50.0, -1, 48.0),
        (50.0, 0, 50.0),
    ] {
        assert_eq!(l.step(from, step), want);
    }
    for (steps, def) in [
        (vec![], 0.0),
        (vec![32.0, 32.0], 32.0),
        (vec![64.0, 32.0], 32.0),
        (vec![32.0, 64.0], 48.0),
        (vec![32.0, f32::NAN], 32.0),
        (vec![-8.0, 32.0], 32.0),
    ] {
        assert!(Ladder::new(steps, def).is_none());
    }

    let t = ThumbnailSteps::new(vec![128.0, 256.0]).unwrap();
    assert_eq!(
        (
            t.for_size(32.0),
            t.for_size(128.0),
            t.for_size(129.0),
            t.for_size(1024.0)
        ),
        (0, 0, 1, 1)
    );
    assert!(
        ThumbnailSteps::new(vec![]).is_none() && ThumbnailSteps::new(vec![0.0, 128.0]).is_none()
    );

    let look = Look::fallback(true);
    let largest = *look.thumbnails.sizes().last().unwrap();
    for pt in look
        .row_icons
        .steps()
        .iter()
        .chain(look.tiles.steps())
        .copied()
    {
        for scale in [1.0, 1.5, 2.0] {
            let px = pt * scale;
            let class = look.thumbnails.sizes()[look.thumbnails.for_size(px)];
            assert!(if px <= largest {
                class >= px && class <= 2.0 * px
            } else {
                class == largest
            });
        }
    }
    assert!(std::ptr::eq(
        look.icon_named(look.icon(IconName::Folder).name).unwrap(),
        look.icon(IconName::Folder)
    ));
    assert!(look.icon_named("no-such-icon").is_none());

    let hash = |x: &Look| {
        BuildHasherDefault::<DefaultHasher>::default().hash_one((
            (
                x.space,
                x.frame,
                x.content,
                x.row,
                x.icon_size,
                x.glow,
                x.ty,
            ),
            (&x.tiles, &x.thumbnails, x.syntax_extra, x.fill),
        ))
    };
    let a = Look::fallback(false);
    assert_eq!(hash(&a), hash(&Look::fallback(false)));
    for m in [
        (|l: &mut Look| l.space.xs += 1.0) as fn(&mut Look),
        |l| l.row.list += 1.0,
        |l| l.glow.opacity /= 2.0,
        |l| l.fill.highlight = l.kit.c.danger.fg,
    ] {
        let mut b = a.clone();
        m(&mut b);
        assert_ne!(hash(&a), hash(&b));
    }
    let (mut z, mut nz) = (a.space, a.space);
    (z.xxs, nz.xxs) = (0.0, -0.0);
    assert_eq!(
        BuildHasherDefault::<DefaultHasher>::default().hash_one(z),
        BuildHasherDefault::<DefaultHasher>::default().hash_one(nz)
    );

    for bad in [0.0, -50.0, f32::NAN] {
        assert_eq!(look.help_look_in(bad), look.help_look());
    }
}
