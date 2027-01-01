# Theme data

`catalog.toml` is the canonical in-repo source for Strata's bundled theme catalogue.
Each theme has nine interface colours and five syntax colours. `strata-kit` compiles it
in (`src/theme/catalog.rs`) and maps each theme onto a `Look` (`src/theme/map.rs`).

A `[[themes]]` entry can set `tokens.layout = "floating"` for individual cards
or `tokens.layout = "framed"` for a single inset file pane. Keep shared defaults in [the card slots](../src/slots/card.rs)
so dark and light variants and new themes inherit fixes together. Use the
[same token names](../../../docs/themes.md#tokens) for individual adjustments.

## Licences and credits

Both are MIT, and both notices must ship with any copy of this data, including a binary
that embeds it:

- **Strata**: Copyright (c) 2026 LGSE Ltd. Its catalogue, original themes and
  readability adjustments. Full text: [`LICENSE-Strata.txt`](LICENSE-Strata.txt).
- **Tinted Theming schemes** ([tinted-theming/schemes](https://github.com/tinted-theming/schemes)
  at `fdca32a0d14ec80ad83a78a9ccb85592ca6cb9e1`): Copyright (c) 2022 Tinted Theming and the
  scheme authors named in the upstream files. The Base16 palettes derive from them. Full
  text: [`LICENSE-Tinted-Theming.txt`](LICENSE-Tinted-Theming.txt).

## Updating themes

Edit `catalog.toml` directly (and update the upstream revision above and
`THIRD_PARTY_LICENSES.md` if refreshing Base16 palettes from Tinted Theming). Then run
`mise run test -p strata-kit --lib theme::` to check that every palette parses, meets
Strata's contrast floors and works with all three layouts.

The repository's `typos.toml` accepts the one theme name the spell checker would correct.
