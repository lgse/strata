# Third-party notices

Strata includes or derives assets from the following projects.

## MathJax

- Projects: <https://github.com/mathjax/MathJax-src>, <https://github.com/mathjax/MathJax-fonts>
- Version: MathJax and MathJax TeX SVG font data 4.1.3
- Copyright: 2017–2026 The MathJax Consortium
- License: Apache License 2.0
- Included asset: `data/math-renderer.js` (bundled/minified base and AMS renderer with TeX SVG glyph data)
- Full license: [`data/licenses/MathJax-Apache-2.0.txt`](data/licenses/MathJax-Apache-2.0.txt)

The bundle adds Strata's bounded offline rendering entry point. Build inputs and
regeneration instructions are in [`packaging/math-renderer/`](packaging/math-renderer/README.md).

## JetBrains Mono

- Project: <https://github.com/JetBrains/JetBrainsMono>
- Version: 2.304
- Copyright: JetBrains s.r.o.
- License: SIL Open Font License 1.1
- Included asset: `crates/strata-kit/fonts/JetBrainsMono[wght].ttf`
- Full license: [`data/licenses/JetBrainsMono-OFL-1.1.txt`](data/licenses/JetBrainsMono-OFL-1.1.txt)

The font is distributed unmodified and compiled directly into `strata-kit`.

## Lucide

- Project: <https://github.com/lucide-icons/lucide>
- Version: 1.35.0
- Copyright: Lucide Contributors and Feather Icons contributors
- License: ISC
- Included assets: curated and namespaced SVG icons under `crates/strata-kit/icons/lucide/`
- Full license: [`data/licenses/Lucide-ISC.txt`](data/licenses/Lucide-ISC.txt)

The SVGs retain Lucide geometry. Strata compiles these SVGs into `strata-kit` (normalizing legacy symbolic tint placeholders back to `currentColor` during the build) and renders them directly with Rune, tinting them with the active theme's semantic tokens. The `-symbolic` chevron-down, plus, and minus assets outline Lucide's 2px round strokes as filled paths.

## Catppuccin VSCode Icons

- Project: <https://github.com/catppuccin/vscode-icons>
- Revision: `b6915da9f6889b683a110aa747de96c2820a537d` (v1.26.0)
- Copyright: 2023 Catppuccin, 2023 thang-nm
- License: MIT
- Included assets: file-type icons under `crates/strata-kit/icons/catppuccin/strata-ctp-*.svg`, copied from the upstream `icons/css-variables/` set, and the filename and extension associations in `crates/strata-app/src/entry_icon/catppuccin.rs`
- Full license: [`data/licenses/Catppuccin-VSCode-Icons-MIT.txt`](data/licenses/Catppuccin-VSCode-Icons-MIT.txt)

The SVG geometry is unchanged. Each `var(--vscode-ctp-*)` color is resolved at render time to the Catppuccin Mocha or Latte palette depending on the active theme's background, and strokes are scaled with the same weight factor as the Lucide icons.

## Tinted Theming schemes

- Project: <https://github.com/tinted-theming/schemes>
- Revision: `fdca32a0d14ec80ad83a78a9ccb85592ca6cb9e1`
- Copyright: Tinted Theming and the scheme authors identified by the upstream files
- License: MIT
- Derived asset: `crates/strata-kit/themes/catalog.toml`
- Full license: [`data/licenses/Tinted-Theming-MIT.txt`](data/licenses/Tinted-Theming-MIT.txt)

The bundled catalog contains curated Base16 palettes derived from this project, with a few foreground values adjusted for readability (noted in the catalog), alongside Strata's original themes. The Base16 mapping to Strata's semantic UI tokens is documented in the catalog.

- JetBrains Mono 2.304, unmodified: `crates/strata-kit/fonts/`, with
  [`LICENSE-JetBrains-Mono-OFL-1.1.txt`](crates/strata-kit/fonts/LICENSE-JetBrains-Mono-OFL-1.1.txt).
- Lucide 1.35.0: the icons under `crates/strata-kit/icons/lucide/`, and twelve more
  under `crates/strata-kit/icons/lucide-extra/`, taken from the same Lucide tag and
  renamed `strata-kit-<name>.svg`. The two chevrons under
  `crates/strata-kit/icons/own/` are Lucide chevrons turned half a turn. Licence:
  [`LICENSE-Lucide-ISC.txt`](crates/strata-kit/icons/LICENSE-Lucide-ISC.txt).
- Catppuccin VSCode Icons at `b6915da9f6889b683a110aa747de96c2820a537d`:
  `crates/strata-kit/icons/catppuccin/`, with
  [`LICENSE-Catppuccin-VSCode-Icons-MIT.txt`](crates/strata-kit/icons/LICENSE-Catppuccin-VSCode-Icons-MIT.txt).
- The theme catalog derived from Tinted Theming schemes: `crates/strata-kit/themes/catalog.toml`,
  with [`LICENSE-Tinted-Theming.txt`](crates/strata-kit/themes/LICENSE-Tinted-Theming.txt).

`crates/strata-kit/icons/README.md`, `fonts/README.md` and `themes/README.md` record each
copy's source revision and what the build changes.

## Unicode emoji data

- Projects: <https://www.unicode.org/Public/18.0.0/emoji/>, <https://github.com/unicode-org/cldr>
- Version: Unicode emoji 18.0 and CLDR release-49
- Copyright: 1991–2026 Unicode, Inc.
- License: Unicode License V3
- Derived asset: `crates/strata-components/src/controls/icon_picker/emoji/emoji.tsv`, the emoji, their names and their English keywords, written by `generate.py` beside it
- Full license: [`LICENSE-Unicode.txt`](crates/strata-components/src/controls/icon_picker/emoji/LICENSE-Unicode.txt)

The icon picker in `strata-components` reads this data.

## UnRAR

- Project: <https://www.rarlab.com/rar_add.htm>
- Bundled source: UnRAR 7.01 (2024-05-12), statically linked by `unrar_sys` 0.5.8 only with the default-enabled `rar` Cargo feature in the `strata` binary
- Copyright: Alexander Roshal
- License: custom UnRAR license; **not** MIT or Apache-2.0
- Full license: [`data/licenses/UnRAR.txt`](data/licenses/UnRAR.txt), also shipped as `UnRAR.txt` in release archives

UnRAR permits RAR extraction but prohibits using its source to develop a
RAR-compatible archiver or recreate the proprietary RAR compression algorithm.
The wrapper crates' permissive metadata does not cover this native implementation.
The pinned crate archive has SHA-256
`8b77675b883cfbe6bf41e6b7a5cd6008e0a83ba497de3d96e41a064bbeead765`.
Strata does not modify its vendored source. Builds using `--no-default-features`
without `--features rar` exclude both wrapper crates and this native implementation.
The source distribution retains this notice for builds that enable RAR support.

## Rune

- Project: <https://github.com/anomalyco/rune>
- Revision: `8e7693e72a687b49be1b656619df70789d31025a` (`rune`, `rune-kit`, `rune-fx` 0.0.1 and internal workspace crates)
- Copyright: 2026 Anomaly
- License: MIT

Strata's UI stack links `rune`, `rune-kit`, and `rune-fx` from this pinned git revision.
`rune` also embeds PNG cursor images derived from Chromium's Windows cursor resources
(<https://chromium.googlesource.com/chromium/src>, `ui/resources/cursors/*.cur`),
including the 11 middle-click autoscroll pan cursors compiled on Linux
(`crates/rune-el/src/input/cursor/*.png`). Because binary release archives and packages
ship this document rather than Rune's repository files, Chromium's BSD-3-Clause notice
is reproduced in full below:

```text
Copyright 2015 The Chromium Authors

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * Neither the name of Google LLC nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### SVG strokes (`rune-svg`)

Rune's SVG path stroker derives from Skia and `tiny-skia-path`. Rune includes
this notice in `crates/rune-svg/LICENSE-BSD-3-CLAUSE`:

```text
Copyright (c) 2006 The Android Open Source Project. All rights reserved.
Copyright (c) 2008 The Android Open Source Project. All rights reserved.
Copyright (c) 2011 Google Inc. All rights reserved.
Copyright (c) 2014 Google Inc. All rights reserved.
Copyright (c) 2020 Yevhenii Reizner. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

  * Redistributions of source code must retain the above copyright
    notice, this list of conditions and the following disclaimer.

  * Redistributions in binary form must reproduce the above copyright
    notice, this list of conditions and the following disclaimer in
    the documentation and/or other materials provided with the
    distribution.

  * Neither the name of the copyright holder nor the names of its
    contributors may be used to endorse or promote products derived
    from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### `@pierre/highlights` (via `rune-highlights`)

- Package: `@pierre/highlights` 0.7.0 (`dist/highlights.wasm`)
- Copyright: 2025 Pierre Computer Company
- License: Apache License, Version 2.0 (`rune-highlights` crate code is MIT; package
  metadata declares `MIT AND Apache-2.0`; standard Apache-2.0 license text is also
  in [`data/licenses/MathJax-Apache-2.0.txt`](data/licenses/MathJax-Apache-2.0.txt)
  and at <https://www.apache.org/licenses/LICENSE-2.0>)
- Vendored asset in Rune: `crates/rune-highlights/vendor/highlights.wasm` (SHA-256
  `522209e3b15305ec34483a671a7b6771f3597460aff473048b64dd7377f0c4d4`), accompanied by
  the Apache License 2.0 text and `Copyright 2025 Pierre Computer Company` notice in
  Rune's `crates/rune-highlights/vendor/LICENSE.md`

`rune-kit` enables its `syntax` feature by default, pulling in `rune-highlights`
0.0.1. Rune translates the lexers offline with `codegen/translate.rs`. Native
builds compile the generated Rust source without a WebAssembly runtime.

## Darkline `reader-core` and hayro

- Project: <https://github.com/anomalyco/darkline>
- Revision: `6ebcd4d61fcd14b96979e51a8920f998697636fe` (`reader-core` 0.1.0 and its vendored `hayro-*` and `zune-jpeg` crates)
- Copyright: 2026 Anomaly (Darkline); The Hayro Authors (hayro, <https://github.com/LaurenzV/hayro>)
- License: MIT OR Apache-2.0

Strata's sandboxed PDF preview renders and extracts text with `reader-core`, built on hayro. Two
data sets hayro compiles into the binary carry their own notices below. Its bundled ICC color
profiles are CC0 1.0 and need none.

### Standard 14 fonts (Foxit, via PDFium)

hayro embeds the Foxit Type 1 fonts that PDFium ships as substitutes for the PDF standard 14
fonts. Original code copyright 2014 Foxit Software Inc.

```text
Copyright 2014 PDFium Authors. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

   * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
   * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
   * Neither the name of Google Inc. nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### Adobe CMap resources

hayro embeds Adobe's CMap resources (compressed as `cmaps.brotli`) to read CJK text.

Source: <https://github.com/adobe-type-tools/cmap-resources>

```text
Copyright 1990-2023 Adobe. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

Redistributions of source code must retain the above copyright notice,
this list of conditions and the following disclaimer.

Redistributions in binary form must reproduce the above copyright
notice, this list of conditions and the following disclaimer in the
documentation and/or other materials provided with the distribution.

Neither the name of Adobe nor the names of its contributors may be
used to endorse or promote products derived from this software without
specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Syntax definitions (`two-face` and `bat`)

- Project: <https://codeberg.org/CosmicHarper/two-face>
- Version: `0.5.2+bat-0.26.1` (crate SHA-256
  `915be7adc2ff6f4338acbf71f3eda0a146f46003b992a1669c674308610efdac`)
- Copyright: 2023–2025 The `two-face` developers
- License: MIT OR Apache-2.0
- Upstream curation: curated by the `bat` project (<https://github.com/sharkdp/bat>,
  0.26.1; Copyright 2018–2021 bat-developers, MIT OR Apache-2.0), extending
  `syntect`'s bundled Sublime Text syntax definitions
  (<https://github.com/trishume/syntect>, 5.3.0, MIT) with additional Sublime Text
  and TextMate grammars

`crates/strata-components` calls `two_face::syntax::extra_newlines()` (with the
`syntect-onig` feature) to embed `generated/syntaxes-onig-newlines.bin` for
source-code and fenced-code preview highlighting. Strata supplies its own theme
mapping in `crates/strata-kit/src/theme/syntax.rs` and does not embed `two-face`'s
bundled themes. Individual syntax definitions retain their upstream licenses; the
full per-syntax attribution list for this version is published at
<https://codeberg.org/CosmicHarper/two-face/src/tag/v0.5.2+bat-0.26.1/generated/acknowledgements_full.md>
and is also accessible programmatically through `two_face::acknowledgement::listing()`.

### Luau syntax definition (`luau-goodies`)

- Project: <https://github.com/vivainio/luau-goodies>
- Revision: `134815413568f5149a1828d4ea0dd2e9053ac6a3`
- Copyright: 2026 vivainio (derived from `sublimehq/Packages` Lua syntax)
- Licenses: MIT (`luau-goodies`) and permissive `sublimehq/Packages` license
- Included asset: `crates/strata-components/src/code_view/highlight/syntaxes/Luau.sublime-syntax`
- Full licenses: [`data/licenses/Luau-Goodies-MIT.txt`](data/licenses/Luau-Goodies-MIT.txt) and [`data/licenses/Luau-Goodies-SublimeHQ-Packages.txt`](data/licenses/Luau-Goodies-SublimeHQ-Packages.txt)

The syntax definition is distributed unmodified and loaded alongside `two-face`'s bundled definitions in `strata-components`.

## Rust dependencies

Rust dependency licenses are declared in each package's metadata and are validated in CI with `cargo-deny`. To review the current dependency graph locally, run:

```bash
cargo deny check licenses
```

### arrayref

The bundled icon renderer uses `arrayref` 0.3.9 through `resvg` / `tiny-skia`.
Its BSD-2-Clause license requires the following notice in binary distributions.
This document is included in release archives and installed license materials.

Source: <https://github.com/droundy/arrayref>

```text
Copyright (c) 2015 David Roundy <roundyd@physics.oregonstate.edu>
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the
   distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
HOLDER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### kamadak-exif

RAW photo metadata uses `kamadak-exif` 0.6.2 under the BSD-2-Clause license.

Source: <https://github.com/kamadak/exif-rs>

```text
Copyright (c) 2016-2023 KAMADA Ken'ichi.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:
1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
ARE DISCLAIMED.  IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
SUCH DAMAGE.
```

### mutate_once

`kamadak-exif` depends on `mutate_once` 0.1.2 under the BSD-2-Clause license.

Source: <https://github.com/kamadak/mutate_once-rs>

```text
Copyright (c) 2019 KAMADA Ken'ichi.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:
1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
ARE DISCLAIMED.  IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
SUCH DAMAGE.
```

### zstd-sys

Zstandard compression uses `zstd-sys` 2.2.0, which compiles the bundled zstd library.
Its legacy-format decoders are under the BSD-2-Clause license.

Source: <https://github.com/gyscos/zstd-rs>

```text
Copyright (C) 2013-2016, Yann Collet.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

    * Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
    * Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```
