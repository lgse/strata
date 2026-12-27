# Contributing to Strata

Thanks for helping build Strata. The project is early, so discuss large changes in an issue before investing in an implementation.

## Development setup

Install [mise](https://mise.jdx.dev), then install the pinned toolchain (Rust
1.99.1, Python, `cargo-deny`, `typos`, `cargo-watch`):

```bash
mise install
```

Fontconfig, GDK Pixbuf, Cairo, libxkbcommon, a C toolchain, and `pkg-config`
still come from the system package manager. On Arch Linux:

```bash
sudo pacman -S --needed base-devel cairo fontconfig gdk-pixbuf2 glib2 libxkbcommon
```

On NixOS, or anywhere with Nix, `nix develop` gives a shell with the Rust toolchain
of the flake's nixpkgs, `clippy`, `rustfmt`, `rust-analyzer`, `pkg-config`, the
libraries Strata links and loads, and the preview helpers, so `cargo run`,
`cargo fmt --all --check`, and `cargo clippy` work without mise or system
packages. Format Nix files with `nix fmt`.

Run the application:

```bash
mise run dev
```

To rebuild and restart the running application whenever code or bundled assets
change, use the development watcher. On Arch, Debian/Ubuntu, and Fedora, it
installs missing native libraries (prompting for `sudo`) when needed:

```bash
mise run start-dev
```

Project coding-agent skills are split between four committed skills under
`.agents/skills/` (`qa-scenarios`, `qa-drive`, `qa-quality`, `pr-review`,
symlinked from `.claude/skills/`) and third-party skills tracked in
`skills-lock.json`. After cloning, restore third-party skills into the
gitignored portion of `.agents/skills/` (requires Node.js for `npx`):

```bash
npx skills experimental_install
```

Commit `skills-lock.json` when adding or updating third-party skills with
`npx skills add` or `npx skills update`. Do not vendor third-party skill files
under `.agents/`.

## Branching and pull requests

All changes to `main` and `strata-next` go through a pull request. The normal process is:

1. Create or select a GitHub issue and assign it before starting work.
2. Update your local integration branch (`main` or `strata-next`), then create a branch from it.
3. Name the branch `<type>/<issue-number>-<short-kebab-description>`, such as `feat/6-sandbox-previews` or `fix/42-preview-timeout`.
4. Make focused Conventional Commits and push the branch.
5. Open a pull request that references the issue and wait for CI.
6. The maintainer tests the pull request before it is merged. Do not push directly to `main` or `strata-next`.

Use the Conventional Commit form for commit messages and pull request titles:

```text
<type>(optional-scope): <imperative description>
```

Common types are `feat`, `fix`, `docs`, `refactor`, `test`, `perf`, `build`, `ci`, and `chore`. Examples:

```text
feat(preview): sandbox untrusted image parsing
fix(navigation): preserve selection after reload
```

Use `!` after the type or scope and add a `BREAKING CHANGE:` footer when a change is incompatible. Keep unrelated changes in separate commits.

Commits must be authored by the contributor submitting them. Do not submit
commits authored or co-authored by an AI coding agent. If an agent created
commits, remove them and recreate the changes and commits as your own work under
your own identity before opening or updating the pull request.

## Required checks

Before opening a pull request:

```bash
mise run check
```

Without mise, `./scripts/check.sh` runs the same Cargo checks.

The always-available checks are:

```bash
cargo fmt --all --check
cargo check --workspace --all-targets --all-features --locked
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
mise run test
```

See [`docs/workspace.md`](docs/workspace.md) for the crate layering enforced by `cargo-deny`.

CI additionally runs:

- `cargo-deny` (`--all-features --workspace`) for security advisories, dependency licenses, duplicate versions, and unapproved sources
- `typos` for spelling
- Critical-path QA smoke scenarios (`./scripts/qa.sh --smoke`) and Python script tests (`mise run scripts`)

`mise install` provides `cargo-deny` and `typos`. Without mise, install them with:

```bash
cargo install --locked cargo-deny
cargo install --locked typos-cli
```

## GUI tests

`mise run test` and `./scripts/check.sh` run headless without reaching your desktop display or session bus. Use `mise run test-platform [filter]` to run compositor, D-Bus, and windowed tests in private headless sway sessions. The QA scenarios drive the real application inside the pinned test container and check both the window and the resulting files:

```bash
./scripts/qa.sh                       # every scenario
./scripts/qa.sh --smoke               # critical-path smoke set
./scripts/qa.sh copy-leaves-source    # one scenario
```

They need Docker or Podman; the container provides the headless display/compositor, D-Bus, and preview helpers. See [testing](docs/testing.md) for how runs are set up, scheduled, and verified, and the
[scenario reference](.agents/skills/qa-scenarios/reference.md) for every step,
target, and predicate a scenario can use.

## Performance fixtures

Generate and profile deterministic large directories with:

```bash
./scripts/generate-fixture.sh target/fixtures
cargo build --release
STRATA_BINARY=target/release/strata ./scripts/profile-fixture.sh target/fixtures/100000
```

See [the performance baseline](docs/performance-baseline.md) for recorded results and measurement guidance.

## Engineering expectations

- Keep filesystem, search, preview, and operation work off the UI thread.
- Make asynchronous work cancellable or reject stale results.
- Preserve native paths; do not assume filenames are valid UTF-8.
- Put product state and behavior outside widgets where practical.
- Add an abstraction only for real variation, isolation, or testability.
- Add focused tests for state transitions and filesystem edge cases.
- Avoid `unwrap`, `todo!`, `unimplemented!`, and debug macros in committed code.
- Follow the [unsafe code policy](docs/unsafe-code.md); never use `#[allow(unsafe_code)]`.
- Preserve licensing and attribution for every new asset and dependency.

See the [architecture principles](docs/architecture.md) before making structural changes.
Track planned work in GitHub issues rather than committed task checklists.

For interface changes, see the [UI style guide](docs/ui-style-guide.md) for
illustrated examples of layout, focus and feedback in Strata’s file views and dialogs.

For user-visible PRs, upload sanitized before/after screenshots or a short video
to the Visual evidence section, through GitHub's description editor or with
`gh pr create`/`gh pr edit --attach <file>`. Keep review captures and reports out
of Git; use local scratch or ignored `target/` paths while preparing them.
`./scripts/qa-drive.sh screenshot` captures the app without a display.
Maintained README media and visual-regression test baselines remain versioned.

## Asset policy

Only package assets Strata uses. Bundled icons use `strata-` names to avoid collisions, while their upstream origin is recorded in [third-party notices](THIRD_PARTY_LICENSES.md). Do not add generated placeholders or assets of unclear provenance.
