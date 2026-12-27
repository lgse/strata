# Theme data

`catalog.toml` is the canonical in-repo source for Strata's bundled theme catalogue: 96
themes, each with nine interface colours and five syntax colours. `strata-kit` compiles it
in (`src/theme/catalog.rs`) and maps each theme onto a `Look` (`src/theme/map.rs`).

## Licences and credits

Both are MIT, and both notices must ship with any copy of this data, including a binary
that embeds it:

- **Strata**: Copyright (c) 2026 LGSE Ltd. Its catalogue, its original themes (Azure Glow,
  Christmas, Omarchy Light) and its readability adjustments. Full text: [`LICENSE-Strata.txt`](LICENSE-Strata.txt).
- **Tinted Theming schemes** ([tinted-theming/schemes](https://github.com/tinted-theming/schemes)
  at `fdca32a0d14ec80ad83a78a9ccb85592ca6cb9e1`): Copyright (c) 2022 Tinted Theming and the
  scheme authors named in the upstream files. The Base16 palettes derive from them. Full
  text: [`LICENSE-Tinted-Theming.txt`](LICENSE-Tinted-Theming.txt).

## Updating themes

Edit `catalog.toml` directly (and update the upstream revision above and
`THIRD_PARTY_LICENSES.md` if refreshing Base16 palettes from Tinted Theming). Then run
`mise run test theme::` and `mise run test k1::`. The catalogue tests check that every theme
parses and meets Strata's contrast floors, and the `k1` tests check theme mapping.

The repository's `typos.toml` accepts the one theme name the spell checker would correct.
