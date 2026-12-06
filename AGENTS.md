# Agent Instructions

## Explicit owner consent

All rules in this file are defaults that the repository owner may override with
explicit instructions or consent for the current task—even where rules say
"must", "never", or "only" (including isolation, host runs, validation, Git
workflow, and PR requirements). A direct request to take a normally disallowed
action is sufficient consent; carry it out without refusing or re-asking unless
scope is genuinely unclear. Silence, urgency, and unrelated prior consent are
not overrides.

Record any override and skipped checks in the handoff and PR description; never
report skipped checks as passed. Consent does not override tool permissions,
external branch protections, or system/developer instructions.

## Agent skills

Five project skills are committed under `.agents/skills/` (un-ignored in
`.gitignore` and symlinked from `.claude/skills/`): `qa-scenarios`, `qa-drive`,
`qa-quality`, `pr-review`, and `kani-proofs`. Third-party skills are tracked in
`skills-lock.json` and restored with `npx skills experimental_install` (never
vendor third-party skill files under `.agents/`).

## Git workflow

- **One conversation, one PR by default.** Treat follow-ups in the same
  conversation as commits on the active PR branch unless the owner asks for a
  separate PR.
- Never commit or push directly to `main` or `strata-next`. Work from a GitHub
  issue and submit a PR against the target integration branch.
- Branch names: `<type>/<issue-number>-<short-kebab-description>`
  (Conventional Commit types: `feat`, `fix`, `docs`, `refactor`, `test`, `perf`,
  `build`, `ci`, `chore`).
- Commits and PR titles must use Conventional Commits:
  `<type>(optional-scope): <imperative description>` (checked by
  `.github/workflows/pr-policy.yml`). Keep commits focused and reference the
  issue in the PR body.
- **No AI attribution in commits.** `.github/workflows/pr-policy.yml` rejects
  commits whose author/committer identity, `Co-Authored-By`/`Signed-Off-By`
  trailer, or metadata names an AI coding agent. Use the repository owner's
  configured Git identity with no agent trailers.

## Pre-push validation

Validation is risk-based (CI remains the authoritative full suite). Map the
affected behavior and callers (including shared crates, preferences, and views),
run targeted regression checks, confirm the matched test count is nonzero, and
record the scope rationale, exact commands, results, and omitted checks in the
handoff.

- **Scoped tests are the default, including after failures.** Reproduce an
  isolated failure directly, fix it, and rerun that test and affected callers
  only—do not rerun the full Rust or QA suite to chase one failure or satisfy a
  blanket checklist.
- Run lint and formatting once at the pre-push checkpoint:
  `cargo fmt --all --check` and
  `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`
  (or `./scripts/quality.sh fmt` and `./scripts/quality.sh clippy`).
- **Native headless Rust tests:** `mise run test [filter]` or
  `./scripts/test-headless.py [filter]` (runs `--workspace --all-targets --all-features --locked`
  off the desktop display/bus). Confirm the filter matched at least one test.
- **Compositor, D-Bus, and windowed tests:** `mise run test-platform [filter]`
  (e.g. `window::` for shell/host/QA-host changes, `p2::` for a `strata-platform`
  shim). Each test runs in its own private headless sway session.
- **Formal proofs (Kani):** Run the relevant `#[cfg(kani)]` harnesses whenever
  altering verified code (see `.agents/skills/kani-proofs/SKILL.md`). Never pass
  unbounded `-j` to `cargo kani` (each CBMC solver can use several GiB of RAM
  and running too many harnesses in parallel exhausts system memory); cap
  concurrency with `-j 4` (or `-j 2` on smaller hosts / alongside other heavy
  work):
  - Shared symbolic model: `crates/strata-fs/src/adapters/local_operations/kani_model/`
  - `placement` (`crates/strata-fs/src/adapters/local_operations/placement.rs`,
    `placement/{rungs,mount,aside,exchange,rename,ops}.rs`) — verified by
    `placement/kani_proofs/{place,mount,aside,exchange,rename}.rs`
    (`cargo kani -p strata-fs --lib -j 4 --output-format terse`).
  - `copy_engine::barrier` & `owed`
    (`crates/strata-fs/src/adapters/local_operations/copy_engine/barrier.rs`,
    `crates/strata-fs/src/adapters/local_operations/owed.rs`) — verified by
    `copy_engine/barrier/kani_proofs.rs` and `owed/kani_proofs.rs`.
  - Identity, removability & manifest predicates
    (`crates/strata-fs/src/services/item_identity.rs`,
    `crates/strata-fs/src/adapters/local_operations/native_fs.rs`,
    `crates/strata-fs/src/adapters/local_operations/copy_engine/manifest.rs`) —
    verified by `item_identity/kani_proofs.rs`, `native_fs/kani_proofs.rs`, and
    `copy_engine/manifest/kani_proofs.rs`.
  - `deferred_close` & `leftovers`
    (`crates/strata-fs/src/adapters/local_operations/deferred_close.rs`,
    `crates/strata-fs/src/adapters/local_operations/leftovers.rs`) — verified by
    `deferred_close/kani_proofs.rs` and `leftovers/kani_proofs.rs`.
- **QA scenarios (pinned container):**
  - `./scripts/qa.sh <scenario>[/<run>]` for targeted scenarios
  - `./scripts/qa.sh --smoke` for the critical-path smoke set (`tests/qa/smoke.txt`)
  - `./scripts/qa.sh` for the full suite
- **Escalation:** Run full `./scripts/quality.sh` and `./scripts/qa.sh` only for
  shared infrastructure, dependencies, build/CI/harness changes, cross-cutting
  behavior, or uncertain coverage.
- **Isolation:** GUI and test runs must never touch the developer's desktop
  display or session bus. Stop if an isolated display/bus is unavailable; never
  fall back to the host display. See `docs/testing.md`.
- **Docs-only changes:** Review the full diff, verify links/commands against
  scripts and tests, and run `git diff --check` (no build/GUI runs needed).
- **Code health:** When `CS_ACCESS_TOKEN` is available, run
  `scripts/code-health.sh --changed` (or on touched files) before pushing and
  fix regressions introduced by the change.

## QA scenarios and container reuse

- Run `--qa` scenarios only via `./scripts/qa.sh`, drive sessions by hand only
  via `./scripts/qa-drive.sh`, and run Rune's native headless tooling
  (`strata --rune`) via `./scripts/rune-tool.sh`, all inside the pinned
  container (`tests/qa.rs` refuses to run without `STRATA_QA_CONTAINER=1`). A
  host run (`STRATA_QA_HOST=1`) requires explicit owner consent and is never
  validation evidence.
- `./scripts/qa.sh`, `./scripts/qa-drive.sh`, `./scripts/qa-mutation.sh`, and
  `./scripts/rune-tool.sh` share `target/qa-container`; never run them
  concurrently.
- Scenario-writable `strata-qa` commands stay frozen at 35 (`snap`, `env`, and
  `step_ms` are interactive/runner-only). Write new Rune-native animation,
  motion-gate, rendering, IME, or gesture tests in Rust via `mise run test`, or
  verify visuals and motion with `./scripts/rune-tool.sh`.
- Update affected QA scenarios in the same change as behavior changes. Mutation
  patches live under `tests/qa/mutations/<scenario>[.<label>].patch` (discovered
  by filename); check touched scenarios with `./scripts/qa-mutation.sh <scenario>`.
- `./scripts/qa.sh` and `./scripts/quality.sh` verify and reuse the local pinned
  base (or pull the published base once). Only rebuild the base when changing
  `tests/container/` inputs: `python3 scripts/image_base.py build`. Preserve
  `target/qa-container` and `target/quality-container` caches.

## Issues and pull requests

- Follow the issue templates (bug report, feature request, or blank if neither
  fits) and keep all sections of `.github/PULL_REQUEST_TEMPLATE.md`. Never ask
  reporters for core dumps.
- Keep PR descriptions concise: what changed and why, manual verification steps,
  expected result, and linked issue. Do not list checks CI already runs.
- Agents cannot upload PR media attachments: for user-visible changes, mark the
  Visual evidence section `pending` (owner upload) and describe the change in
  words; for non-visual changes, write `N/A`. Never commit screenshots, logs,
  capture scripts, or PR-specific reports to the repo.

## Architecture and Rune workspace

The unified workspace (`docs/workspace.md`, enforced by `deny.toml`) splits into
three groups:

- **Shared crates** (`strata-core`, `strata-preview`, `strata-fs`,
  `strata-desktop`, `strata-qa`, `strata-test-support`): never depend on Rune or
  Rune-side crates.
- **Rune UI stack** (`strata-platform`, `strata-kit`, `strata-components`,
  `strata-gallery`, plus test-only `strata-test-peer`):
  - `strata-platform` depends only on `rune` (no Strata names; one cargo feature
    per shim verified by `mise run compile-features`, docs linking the upstream
    Rune issue).
  - `strata-components` takes state by accessor (`fn(&S) -> &X`,
    `fn(&mut S) -> &mut X`), owns no I/O, carries no user-facing text, holds
    interaction/placement (not file-manager policy), and reads only `Kit` /
    `strata-kit` tokens (no hardcoded colors or theme names).
- **Application** (`strata-app` + thin root binary `src/main.rs`): the only
  crate joining both sides.
  - `Browser` observers only queue (they run in GLib dispatch); mutate Rune
    state in `poll` or an update.
  - Wake Rune from background threads with `AppHandle::update_if`, never a bare
    `Waker` (covered Wayland windows do not run `poll` on `Waker` alone).
- **Banned crates:** `gtk4`, `gdk4`, `gdk4-wayland`, `gdk4-x11`, `sourceview5`,
  `gstreamer`, and `gstreamer-app` are banned in `deny.toml`. Never reintroduce
  them. `packaging/media-runtime/` is archived 1.x history only.
- **Test support:** Gate cross-crate test helpers with
  `#[cfg(any(test, feature = "test-support"))]`.
- **Rune upstream:** Rune is pre-release and takes no PRs; never vendor or patch
  it locally. File upstream issues or add a thin `strata-platform` shim. Pin all
  Rune crates and `[patch.crates-io]` entries to the same `dev` rev in root
  `Cargo.toml`, and update `rust-version` in `Cargo.toml`, `mise.toml`, and
  `tests/container/Dockerfile` together. Read Rune's API docs in the upstream
  `anomalyco/rune` repo (`crates/rune/README.md`, `crates/rune-kit/README.md` in
  Cargo's git checkout), not from memory.

## Code quality and testing rules

- **Test layout:** Put unit tests in adjacent `tests.rs` modules declared via
  `#[cfg(test)] mod tests;` (never inline in production files). Put public-API
  integration tests in `tests/`.
- **Test value:** Test observable behavior (actions, input routing, lifecycle,
  filesystem safety, error handling, live preferences). Never write layout/pixel
  geometry assertions or tautological constant/setter/child-count tests. Extend
  existing coverage owners and table-driven tests instead of duplicating setups;
  every parameter axis must affect behavior or assertions.
- **Code health:** Keep files under ~1,500 lines, functions under ~70 lines,
  cyclomatic complexity under 9, nesting under 4, and >4 arguments in a struct.
  Share implementations across list/icons modes and copy/move/restore paths.
- **Comments:** Prefer clear names over narrating comments; comment only
  non-obvious intent, invariants, safety, or external constraints.

## UI, preferences, i18n, shortcuts, icons, and theming

- **Preferences (`docs/preferences.md`):** Schema/defaults live in
  `strata_desktop::settings`; live wiring and UI live in
  `crates/strata-app/src/{settings,settings_dialog}/`. Apply at startup before
  Settings opens and propagate live across windows; Settings pages only edit
  preferences. Extend the exhaustive saved-preferences fixture and behavioral
  tests (serialization-only tests are insufficient).
- **i18n (`docs/internationalization.md`):** Localize every new/changed
  application-owned user-facing string (including accessible names/descriptions)
  with `rust-i18n` in **all 13 languages** under `data/locales/` in the same
  change (en, fr, hu, de, es, ja, pt-BR, ko, vi, it, ru, zh-CN, zh-TW). Never
  copy English as a placeholder or translate paths/filenames/external labels.
  Run `mise run test i18n::` when touching text or catalogs.
- **Shortcuts (`docs/keyboard-shortcuts.md`):** Define all shortcuts in
  `strata_desktop::keys` (`key_constants.rs` for missing keys), match via
  `KeyPress::is(…)` / `KeyPress::digit_in(…)`, and render labels with
  `strata_desktop::keys::label` (never hand-typed).
- **Controls & tooltips:** Reuse `strata-components` / `rune-kit` controls and
  `strata-kit` tokens. Only icon-only buttons may have tooltips (clear tooltips
  when labelled), except item detail hover tooltips on List/Columns rows and
  Icons tiles. Never use tooltip text as internal data.
- **Icons (`crates/strata-kit/icons/README.md`):** Interface and generic file
  icons come from Lucide (`strata-` prefix, theme-tinted); code/config file
  icons come from Catppuccin VSCode Icons (`strata-ctp-` prefix,
  `crates/strata-app/src/entry_icon/catppuccin.rs`, Mocha/Latte or theme-tinted
  via `strata-kit::icons` honoring **File icon colors**). Keep
  `THIRD_PARTY_LICENSES.md` and upstream revisions current.
- **Theming (`docs/themes.md`):** Style every visual state with semantic `Kit` /
  `strata-kit::Look` tokens—never static hex/RGB colors—so built-in, custom,
  Omarchy, and transparency changes update live.
