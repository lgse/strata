// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn mermaid_math_and_svg_render_safely_and_reject_invalid_or_active_inputs() {
    let dir = tempfile::tempdir().expect("dir");
    let mmd = dir.path().join("d.mmd");
    for src in [
        "flowchart LR\n A[Open] --> B{Ok?}\n B -->|Yes| C[Done]",
        "sequenceDiagram\n participant U\n participant S\n U->>S: Open\n S-->>U: Done",
    ] {
        fs::write(&mmd, src).expect("w");
        let png = mermaid(&mmd).expect("mmd");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n") && png.len() > 100);
    }
    fs::write(&mmd, "not a diagram").expect("w");
    assert!(mermaid(&mmd).is_err());

    let tex = dir.path().join("e.tex");
    for (src, disp) in [
        (r"E=mc^2", false),
        (r"\frac{-b\pm\sqrt{b^2-4ac}}{2a}", true),
        (r"\begin{pmatrix}a&b\\c&d\end{pmatrix}", true),
        (r"\sum_{n=1}^{\infty}\frac{1}{n^2}=\frac{\pi^2}{6}", true),
        (r"f(x)=\begin{cases}x&x<0\\0&x\ge0\end{cases}", true),
        (r"\begin{aligned}a&=b\\c&=d\end{aligned}", true),
        // Drawn as plain text: a PNG cannot carry the link.
        (r"\href{https://example.test}{x}", false),
    ] {
        fs::write(&tex, src).expect("w");
        assert!(
            math(&tex, disp)
                .expect("m")
                .starts_with(b"\x89PNG\r\n\x1a\n")
        );
    }
    for bad in [
        r"\unknowncommand{x}",
        r"\frac{1}",
        r"\input{/etc/passwd}",
        r"\require{html}",
        r"\def\x{\x}\x",
        "",
    ] {
        fs::write(&tex, bad).expect("w");
        assert!(math(&tex, true).is_err(), "{bad}");
    }

    for fam in ["sans-serif", "serif", "monospace"] {
        let s = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="40"><text x="4" y="24" font-family="{fam}" font-size="20">Label</text></svg>"#
        );
        let px = resvg::tiny_skia::Pixmap::decode_png(&svg(&s, 800).expect("s").png).expect("p");
        assert!(px.pixels().iter().any(|p| p.alpha() != 0), "{fam}");
    }
    let inert = svg(r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="60"><script>alert(1)</script><image href="file:///a.png" width="80" height="60"/><image href="https://e/t.png" width="80" height="60"/><rect width="30" height="20" fill="#cc0000"/></svg>"##, 800).expect("i");
    let plain = svg(r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="60"><rect width="30" height="20" fill="#cc0000"/></svg>"##, 800).expect("p");
    assert!(inert.png == plain.png && svg("invalid SVG", 800).is_err());

    let lg = svg(r##"<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="800"><rect width="1600" height="800" fill="#cc0000"/></svg>"##, 256).expect("lg");
    let lp = resvg::tiny_skia::Pixmap::decode_png(&lg.png).expect("p");
    assert!((lg.width, lg.height, lp.width(), lp.height()) == (1600, 800, 256, 128));
    let sm = svg(r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#cc0000"/></svg>"##, 256).expect("sm");
    let sp = resvg::tiny_skia::Pixmap::decode_png(&sm.png).expect("p");
    assert_eq!((sp.width(), sp.height()), (40, 20));
    assert_eq!(
        svg_dimensions(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 6"/>"#),
        Some((12, 6))
    );

    let fonts = concat!(
        r##"<svg xmlns="http://www.w3.org/2000/svg"><style>text { font-family: 'Brand Sans', sans-serif; }</style>"##,
        r#"<text font-family="Title, 'Alt Title'">a</text><text style="font-family:Mono; fill:#000">b</text></svg>"#,
    );
    assert_eq!(
        svg_font_families(fonts),
        ["Brand Sans", "sans-serif", "Title", "Alt Title", "Mono"]
    );
    assert!(svg_font_families("<svg/>").is_empty());
    assert!(needs_full_font_scan(r#"<svg><text>&#x1F600;</text></svg>"#));
    assert!(needs_full_font_scan(
        "<svg><text>\u{4e2d}\u{6587}</text></svg>"
    ));
    assert!(!needs_full_font_scan("<svg><text>plain</text></svg>"));

    let broken = dir.path().join("broken.svg");
    fs::write(
        &broken,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect"#,
    )
    .expect("w");
    let re = svg(&crate::sandbox_helper::svg_source(&broken).expect("s"), 256)
        .err()
        .expect("e");
    if let Err(e) = image(&broken, 256) {
        assert_ne!(e, re);
    }
}
