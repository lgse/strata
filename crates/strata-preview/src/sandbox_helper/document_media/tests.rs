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
        // As long as the input limit allows, and within the output limit.
        (&r"\frac{a+b}{c+d}+".repeat(250), true),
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
        // Nested past RaTeX's depth limit.
        &format!("{}x{}", "{".repeat(40), "}".repeat(40)),
        // Each macro doubles the one before: a million tokens from 200 bytes.
        &format!(
            r"\def\a{{xx}}{}\t",
            ('a'..'t')
                .map(|c| format!(r"\def\{}{{\{c}\{c}}}", char::from(c as u8 + 1)))
                .collect::<String>()
        ),
        // Within the input limit, past the output limit.
        &"x".repeat(4000),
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

#[test]
fn svg_font_hints_use_decoded_attribute_and_style_values() {
    for quote in ["'", "&#39;", "&#x27;", "&apos;", "&#34;"] {
        let source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
            <style>text {{ font-family: {quote}Brand Sans{quote}, sans-serif; }}</style>
            <text font-family="Title, {quote}Alt Title{quote}">a</text>
            <text style="font-family:{quote}Mono{quote}; fill:black">b</text>
        </svg>"#
        );
        let xml = roxmltree::Document::parse(&source).expect("valid SVG font declarations");
        assert_eq!(
            svg_font_families(&xml),
            ["Brand Sans", "sans-serif", "Title", "Alt Title", "Mono"],
            "{quote}"
        );
    }
}

#[test]
fn svg_mixed_script_text_and_numeric_references_render_identically() {
    let render = |text: &str| {
        let source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="40"><text x="4" y="24">{text}</text></svg>"#
        );
        svg(&source, 800).expect("render mixed scripts").png
    };
    let mixed = render("Łódź 東京");
    assert!(mixed == render("&#321;ódź &#26481;&#x4eac;"));
    // The test host may not have a CJK font.
    assert!(mixed != render("東京"));
    assert!(svg("<svg><text>&#xZZ;</text></svg>", 800).is_err());
}

#[test]
fn equations_lose_numbers_labels_and_colour_and_shaped_scripts_stay_source() {
    let dir = tempfile::tempdir().expect("dir");
    let tex = dir.path().join("e.tex");
    let render = |src: &str| {
        fs::write(&tex, src).expect("w");
        math(&tex, true)
    };

    for (written, drawn_as) in [
        (
            r"\begin{equation}a=b\label{eq:1}\end{equation}",
            r"\begin{equation*}a=b\end{equation*}",
        ),
        (
            r"\begin{align}a&=b\label{one}\\c&=d\end{align}",
            r"\begin{align*}a&=b\\c&=d\end{align*}",
        ),
        (
            r"\begin{gather}a\\b\end{gather}",
            r"\begin{gather*}a\\b\end{gather*}",
        ),
        (r"\textcolor{red}{x}+\color{yellow}y", "x+y"),
        (r"x \mbox{ if } y", r"x \text{ if } y"),
    ] {
        assert!(
            render(written).expect(written) == render(drawn_as).expect(drawn_as),
            "{written}"
        );
    }
    // A number the author wrote is kept.
    assert!(
        render(r"\begin{equation}a=b\tag{7}\end{equation}").expect("tag")
            != render(r"\begin{equation}a=b\end{equation}").expect("plain")
    );

    let boxed = render(r"\fcolorbox{red}{yellow}{x+y}").expect("box");
    let boxed = resvg::tiny_skia::Pixmap::decode_png(&boxed).expect("png");
    let inked = |p: &&resvg::tiny_skia::PremultipliedColorU8| p.alpha() > 0;
    assert!(
        boxed
            .pixels()
            .iter()
            .filter(inked)
            .all(|p| p.red() == 0 && p.green() == 0 && p.blue() == 0),
        "a coloured box keeps its text and frame in one colour"
    );
    assert!(
        boxed.pixels().iter().filter(inked).count() * 2 < boxed.pixels().len(),
        "the fill is left out"
    );

    for shaped in [
        "\\text{\u{645}\u{631}\u{62d}\u{628}\u{627}}",
        "\\text{\u{e2a}\u{e27}\u{e31}\u{e2a}\u{e14}\u{e35}}",
        "x=\\text{\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}}",
        "\\text{\u{5e9}\u{5dc}\u{5d5}\u{5dd}}",
    ] {
        assert!(render(shaped).is_err(), "{shaped}");
    }
}
