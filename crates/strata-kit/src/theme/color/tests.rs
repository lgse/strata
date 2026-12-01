// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn color_parsing_contrast_readability_and_badge_ink() {
    for (input, want) in [
        ("#7a7a2af7f", "#7aa2f7"),
        ("#7a7aa2a2f7f78080", "#7aa2f780"),
        ("#f008", "#ff000088"),
        (" RED ", "#ff0000"),
        ("rgb(100%, 0%, 0%)", "#ff0000"),
        ("rgba(255, 0, 0, 0.5)", "#ff000080"),
        ("hsl(360deg 100% 50%)", "#ff0000"),
        ("hsl(120, 100%, 25%)", "#008000"),
        ("transparent", "#00000000"),
        ("rebeccapurple", "#663399"),
    ] {
        assert_eq!(Rgba8::parse(input).unwrap().hex(), want, "{input}");
    }
    for bad in [
        "",
        "#zz",
        "#12345",
        "rgb(1,2)",
        "hsl(1,2,3)",
        "#7aa2f7 x",
        "lightgoldenrod",
    ] {
        assert_eq!(Rgba8::parse(bad), None, "{bad}");
    }

    let hex = |s| Rgba8::parse(s).unwrap();
    let (bg, surf, text) = (hex("#16161e"), hex("#1f2335"), hex("#c0caf5"));
    assert_eq!(
        readable(
            readable(hex("#737aa2"), &[bg], text, 4.5),
            &[surf],
            text,
            3.0
        )
        .hex(),
        "#767da6"
    );
    assert_eq!(readable(text, &[bg], Rgba8::WHITE, 4.5), text);
    assert_eq!(
        readable(hex("#777777"), &[hex("#777777")], Rgba8::WHITE, 21.0),
        Rgba8::WHITE
    );
    assert!(
        (contrast(Rgba8::BLACK, Rgba8::WHITE) - 21.0).abs() < 1e-9
            && (contrast(Rgba8::WHITE, Rgba8::WHITE) - 1.0).abs() < 1e-9
    );

    let (dark, light) = (Rgba8::rgb(0x17, 0x20, 0x33), Rgba8::rgb(0xf8, 0xfa, 0xfc));
    for (fill, want) in [
        ("#e64553", light),
        ("#df8e1d", dark),
        ("#969696", light),
        ("#979696", dark),
    ] {
        let p = hex(fill);
        assert_eq!(
            (Rgba8::from_color(p.color()), p.contrasting_ink()),
            (p, want),
            "{fill}"
        );
    }
}
