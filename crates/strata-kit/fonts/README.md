# Bundled font

`JetBrainsMono[wght].ttf` is the canonical in-repo bundled font for Strata's interface and
previews. `strata-kit` compiles it in (`src/fonts.rs`) and exports it as `fonts::FONTS`, for
`AppSpec::fonts`, with the families `fonts::FAMILIES`, for `AppSpec::families`.

## Upstream source

| | |
| --- | --- |
| Upstream | [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) 2.304, the variable face with a `wght` axis from 100 to 800 |
| Family name | `JetBrains Mono` |
| Changes | None. Byte for byte, under the upstream file name. |
| SHA-256 | `662a196d58f1183bf2d77428b6d5283fe3f45161ab021bea4036bc98e5cac016` (303,144 bytes) |

`LICENSE-JetBrains-Mono-OFL-1.1.txt` SHA-256: `30f0c136e3c88e422d0791acd97238870f9054a9729bc34cf2ff0d4ed8cac4ad`.

## Licence and credits

- **JetBrains Mono**: SIL Open Font License 1.1, Copyright 2020 The JetBrains Mono Project
  Authors (JetBrains s.r.o.). The font is distributed unmodified. The licence must ship with
  any copy of the font, including a binary that embeds strata-kit. Full text:
  [`LICENSE-JetBrains-Mono-OFL-1.1.txt`](LICENSE-JetBrains-Mono-OFL-1.1.txt).

The crate's own licence stays MIT; the font keeps its own.

## Updating the font

Replace `JetBrainsMono[wght].ttf` and `LICENSE-JetBrains-Mono-OFL-1.1.txt` directly from an
upstream JetBrains Mono release, and update the version, hashes above, and
`THIRD_PARTY_LICENSES.md`. Then run `mise run test fonts::` and inspect rendered text in
`mise run gallery`.
