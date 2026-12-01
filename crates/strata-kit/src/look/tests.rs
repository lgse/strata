// SPDX-License-Identifier: MIT

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};

use super::*;

#[test]
fn ladder_thumbnails_hashing_and_tooltip_viewport_clamp() {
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
    for pt in std::iter::once(16.0).chain(look.tiles.steps().iter().copied()) {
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

    use rune::{Cx, El, Env, Runtime, col, el};
    struct Host {
        look: Look,
        tip: String,
        w: f32,
    }
    fn view(s: &Host, cx: &mut Cx<Host>) -> El {
        cx.help_look(s.look.help_look_in(s.w));
        col()
            .size(s.w, 300.0)
            .child(el().key("t").size(80.0, 28.0).help(s.tip.clone()))
    }
    let tip = "word ".repeat(60);
    let measure = |w: f32| {
        let mut rt = Runtime::new(
            Host {
                look: look.clone(),
                tip: tip.clone(),
                w,
            },
            view,
            (w, 300.0),
            Env::new(true, 1.0),
        );
        rt.frame(0.0);
        rt.pointer_move(40.0, 14.0);
        rt.frame(1.0 / 60.0);
        rt.frame(rt.help_delay + 0.1);
        rt.help_tooltip().unwrap().1
    };
    let (wide, narrow) = (measure(1200.0), measure(400.0));
    assert!(wide[2] <= HELP_MAX_WIDTH + 2.0 * HELP_PAD_X + 1.0);
    assert!(
        narrow[0] >= HELP_MARGIN
            && narrow[0] + narrow[2] <= 400.0 - HELP_MARGIN + 0.5
            && narrow[2] < wide[2]
    );
    for bad in [0.0, -50.0, f32::NAN] {
        assert_eq!(look.help_look_in(bad), look.help_look());
    }
}
