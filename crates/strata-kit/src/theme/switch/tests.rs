// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Runtime, el};

use super::switch;
use crate::look::Look;
use crate::theme::bundled_theme;

fn view(look: &Look, _: &mut Cx<Look>) -> El {
    el().key("card")
        .size(40.0, 40.0)
        .shadow(0.0, 8.0, look.kit.c.bg_accent)
}

#[test]
fn with_animations_off_a_switch_lands_at_once() {
    let run = |animations: bool| {
        let from = bundled_theme("nord").unwrap().look();
        let mut to = bundled_theme("gruvbox-dark-hard").unwrap().look();
        to.animations = animations;
        let target = to.kit.c.bg_accent;
        let mut rt = Runtime::new(from, view, (100.0, 100.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        rt.update(move |look, tx| switch(look, to, tx));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        (
            rt.presented_pose("card").unwrap().shadows()[0].color,
            target,
        )
    };
    let (on, target) = run(true);
    assert_ne!(on, target);
    let (off, target) = run(false);
    assert_eq!(off, target);
}
