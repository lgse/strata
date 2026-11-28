// SPDX-License-Identifier: MIT

use super::*;

fn ladder() -> Ladder {
    Ladder::new(vec![32.0, 48.0, 64.0, 96.0], 64.0).expect("valid")
}

#[test]
fn a_step_moves_along_the_ladder_and_stops_at_its_ends() {
    let l = ladder();
    assert_eq!(l.step(64.0, 1), 96.0);
    assert_eq!(l.step(64.0, -1), 48.0);
    assert_eq!(l.step(48.0, 2), 96.0);
    assert_eq!(l.step(96.0, 1), 96.0);
    assert_eq!(l.step(32.0, -3), 32.0);
}

#[test]
fn a_step_from_between_steps_lands_on_the_next_one_in_its_direction() {
    let l = ladder();
    assert_eq!(l.step(50.0, 1), 64.0);
    assert_eq!(l.step(50.0, -1), 48.0);
    assert_eq!(l.step(20.0, 1), 32.0);
    assert_eq!(l.step(300.0, -1), 96.0);
    assert_eq!(l.step(50.0, 0), 50.0);
}

#[test]
fn a_ladder_must_increase_and_hold_its_default() {
    assert!(Ladder::new(vec![], 0.0).is_none());
    assert!(Ladder::new(vec![32.0, 32.0], 32.0).is_none());
    assert!(Ladder::new(vec![64.0, 32.0], 32.0).is_none());
    assert!(Ladder::new(vec![32.0, 64.0], 48.0).is_none());
    assert!(Ladder::new(vec![32.0, f32::NAN], 32.0).is_none());
    assert!(Ladder::new(vec![0.0, 32.0], 32.0).is_none());
    assert!(Ladder::new(vec![-8.0, 32.0], 32.0).is_none());
}

#[test]
fn a_tile_takes_the_smallest_thumbnail_class_that_covers_it() {
    let t = ThumbnailSteps::new(vec![128.0, 256.0]).expect("valid");
    assert_eq!(t.for_size(32.0), 0);
    assert_eq!(t.for_size(128.0), 0);
    assert_eq!(t.for_size(129.0), 1);
    assert_eq!(t.for_size(1024.0), 1);
    assert!(ThumbnailSteps::new(vec![]).is_none());
    assert!(ThumbnailSteps::new(vec![0.0, 128.0]).is_none());
}

#[test]
fn strata_thumbnails_are_never_held_at_more_than_twice_their_drawn_size() {
    let look = Look::fallback(true);
    let classes = &look.thumbnails;
    let largest = *classes.sizes().last().expect("a class");
    let sizes = std::iter::once(16.0).chain(look.tiles.steps().iter().copied());
    for points in sizes {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let px = points * scale;
            let class = classes.sizes()[classes.for_size(px)];
            if px <= largest {
                assert!(
                    class >= px && class <= 2.0 * px,
                    "{points} pt at {scale}: {class}"
                );
            } else {
                assert_eq!(class, largest, "{points} pt at {scale}");
            }
        }
    }
}

#[test]
fn an_icon_key_finds_the_catalog_icon_of_that_name() {
    let look = Look::fallback(false);
    let folder = look.icon(IconName::Folder);
    let found = look.icon_named(folder.name).expect("in the catalog");
    assert!(std::ptr::eq(found, folder));
    assert!(look.icon_named("no-such-icon").is_none());
}

fn hash(x: &impl std::hash::Hash) -> u64 {
    use std::hash::BuildHasher;
    std::hash::BuildHasherDefault::<std::hash::DefaultHasher>::default().hash_one(x)
}

/// A change to one token struct.
type Change = fn(&mut Look);

/// A memo keyed on the token structs reruns when a token changes, and only then.
#[test]
fn token_structs_hash_as_memo_versions() {
    let a = Look::fallback(false);
    let key = |l: &Look| {
        hash(&(
            (
                l.space,
                l.frame,
                l.content,
                l.row,
                l.icon_size,
                l.glow,
                l.ty,
            ),
            (&l.tiles, &l.thumbnails, l.syntax_extra, l.fill),
        ))
    };
    assert_eq!(key(&a), key(&Look::fallback(false)));

    let changes: [(&str, Change); 11] = [
        ("space", |l| l.space.xs += 1.0),
        ("frame", |l| l.frame.inset += 1.0),
        ("content", |l| l.content.pad += 1.0),
        ("row", |l| l.row.list += 1.0),
        ("icon_size", |l| l.icon_size.md += 1.0),
        ("glow", |l| l.glow.opacity /= 2.0),
        ("ty", |l| l.ty.title.size += 1.0),
        ("tiles", |l| {
            l.tiles = Ladder::new(vec![32.0, 64.0], 64.0).expect("valid")
        }),
        ("thumbnails", |l| {
            l.thumbnails = ThumbnailSteps::new(vec![256.0]).expect("valid")
        }),
        ("syntax_extra", |l| {
            l.syntax_extra.preprocessor = l.kit.c.danger.fg
        }),
        ("fill", |l| l.fill.highlight = l.kit.c.danger.fg),
    ];
    for (name, change) in changes {
        let mut b = a.clone();
        change(&mut b);
        assert_ne!(key(&a), key(&b), "a changed {name} hashes differently");
    }

    let (mut zero, mut negative) = (a.space, a.space);
    zero.xxs = 0.0;
    negative.xxs = -0.0;
    assert_eq!(hash(&zero), hash(&negative), "-0.0 hashes as 0.0");
}
