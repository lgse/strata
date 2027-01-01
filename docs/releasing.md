# Releasing

Strata publishes signed, attested Linux binaries through the **Release** GitHub Actions workflow (`.github/workflows/release.yml`). This is the maintainer runbook for cutting a release, plus the tag grammar the self-updater depends on.

## Signing setup

Before publishing, configure the `release-signing` environment, its default-branch
restriction and required reviewer, and its `UPDATE_SIGNING_KEY` secret as described
in [Signed in-app updates](signed-updates.md). The public key must be embedded in
`data/update-keys.json`. Signing is mandatory: a missing key stops publication
before the tag is pushed. The runbook also covers dual-signature key rotation,
secure key backups, and the transition from existing unsigned releases.

## Tag grammar

Exactly these forms are valid release tags. The self-updater rejects anything else outright, since this is the only contract it parses:

| Form | Example | Meaning |
| --- | --- | --- |
| `v?MAJOR.MINOR.PATCH` | `v0.5.0` | A final, stable release. |
| `v?MAJOR.MINOR.PATCH-alpha.N` | `v0.5.0-alpha.1` | An alpha build. |
| `v?MAJOR.MINOR.PATCH-beta.N` | `v0.5.0-beta.1` | A beta build. |
| `v?MAJOR.MINOR.PATCH-rc.N` | `v0.5.0-rc.1` | A release candidate. |
| `v?MAJOR.MINOR.PATCH-nightly.YYYYMMDD[.N]` | `v0.5.0-nightly.20260901` | A nightly build dated `YYYYMMDD`, with an optional same-day disambiguator. |

`N` is always a positive integer and is compared numerically. The leading `v` is optional in the parser but always present in published tags. At an equal core version, builds order as `nightly < alpha < beta < rc < stable`.

The in-app **Preview** channel receives alpha, beta, RC, and stable releases. The **Nightly** channel additionally receives nightly builds. All prerelease kinds, including nightlies, are published manually through the Release workflow.

## Publishing a stable release

Run the **Release** workflow from GitHub's Actions tab on the default branch, choose a `bump` (`patch`, `minor`, or `major`), and leave `mode` at its default, `stable`. Once both Linux targets build:

- the `prepare` job refuses to proceed if a release candidate tag exists for the target core version whose commit is not yet reachable from the release source -- promote or discard that RC first, so a stable release can never silently supersede an untested one;
- after maintainer approval, the isolated `sign` job signs the manifest using tools from the workflow revision, binding both archive digests to the tag and original build source commit;
- after the separate release approval, the `release` job commits the new version into `Cargo.toml` and `Cargo.lock`, tags the commit `vX.Y.Z`, and pushes both to the default branch; and
- it publishes x86-64 and ARM64 archives, matching debug-symbol files, checksums, the signed manifest, and build-provenance attestations as an ordinary (non-prerelease) GitHub release -- the endpoint a Stable install polls.

Both targets build on Blacksmith 8 vCPU runners, because the final link needs about 19 GB of memory on x86-64 and 24 GB on ARM64. Signing and publishing run on GitHub-hosted runners.

After the release is published, the `nix` job builds the tagged commit with Nix for both systems and pushes it to the [binary cache](packaging.md#stable-branch-and-binary-cache), and the `nix-stable` job then fast-forwards the `stable` branch to the tag. Nix users who follow that branch, and the update notice in their installs, see the release from that point. A failure in either job leaves the published release untouched; rerun the failed job once the cause is fixed.

## Cutting and promoting prereleases

Run the same workflow manually with `mode` set to `alpha`, `beta`, `rc`, or `nightly`. For a prerelease, the optional `source` input accepts a pull-request number, branch, tag, or commit; leaving it blank uses the current default-branch tip. The workflow:

- resolves and records the exact source commit before building;
- computes the next core version from `bump`;
- gives alpha, beta, and RC builds the next numeric ordinal for their stage;
- gives nightlies a UTC-dated suffix, adding `.N` for repeated same-day runs;
- never touches `Cargo.toml` or `Cargo.lock`, and never pushes a version commit -- it tags the source commit directly;
- injects the exact tag and build kind at compile time; and
- requires the same signing and publication approvals as stable releases, then publishes a signed GitHub prerelease, keeping `/releases/latest` pointed at the last stable release.

RC and nightly publication are intentionally manual. To promote a validated RC line to stable, run the workflow again with `mode: stable` and the same `bump` level. The resulting stable tag supersedes the prerelease line; the guard blocks promotion when an RC commit is not reachable from the stable source.

## Release notes

GitHub generates release notes from the PRs merged since the previous release and groups them by label using [`.github/release.yml`](../.github/release.yml). The **Pull request policy** workflow labels each PR from its Conventional Commit title and relabels it when the title changes:

| Title type | Label | Release-notes section |
| --- | --- | --- |
| any type with `!` | `breaking` | Breaking changes |
| `feat` | `feature` | New features |
| `fix` | `fix` | Fixes and improvements |
| `perf` | `performance` | Performance |
| `docs` | `documentation` | Documentation |
| `refactor`, `test`, `build`, `ci`, `chore` | `refactor`, `testing`, `build`, `ci`, `chore` | Maintenance |
| `fix(deps)`, `chore(deps)` | `deps` | Maintenance |

PRs labelled `dependencies` or `skip-changelog` are left out. To move a PR to a different section, edit its title before the release is published.

## Debugging a release build

Each release includes a `strata-VERSION-TARGET.debug` file matching its stripped binary. Download the debug file for the installed version and architecture, place it beside the `strata` binary, then run `coredumpctl debug strata`; GDB follows the binary's embedded debug link to load Rust function names and source lines.

## Version calculation

The version arithmetic described above is implemented in [`scripts/release_version.py`](../scripts/release_version.py), extracted out of the workflow (it was previously an inline heredoc) so it can be unit tested. Run its tests with:

```bash
python3 scripts/test_release_version.py
```

or the way CI runs every script test in the repo:

```bash
python3 -m unittest discover -s scripts -p 'test_*.py'
```

Cases covered:

| Case | Input | Result |
| --- | --- | --- |
| Stable patch bump | `0.5.0`, `patch`, `stable`, no tags | `0.5.1` |
| Stable minor bump | `0.5.7`, `minor`, `stable`, no tags | `0.6.0` |
| Stable major bump | `0.5.7`, `major`, `stable`, no tags | `1.0.0` |
| Stable tag collision | `0.5.0`, `patch`, `stable`, tags include `v0.5.1` | rejected |
| First alpha for a core | `0.5.0`, `patch`, `alpha`, no tags | `0.5.1-alpha.1` |
| First beta for a core | `0.5.0`, `patch`, `beta`, no tags | `0.5.1-beta.1` |
| First RC for a core with no existing RC tags | `0.5.0`, `patch`, `rc`, no tags | `0.5.1-rc.1` |
| RC after an existing RC | `0.5.0`, `patch`, `rc`, tags include `v0.5.1-rc.1` | `0.5.1-rc.2` |
| RC ordinal is numeric, not lexicographic | `0.5.0`, `patch`, `rc`, tags include `v0.5.1-rc.1` .. `v0.5.1-rc.10` | `0.5.1-rc.11` |
| RC tag collision (defense in depth) | computed tag already present | rejected |
| First nightly for a date | `0.7.0`, `minor`, `nightly`, date `20260904` | `0.8.0-nightly.20260904` |
| Repeated same-day nightly | tags end at `v0.8.0-nightly.20260904.2` | `0.8.0-nightly.20260904.3` |
| Invalid nightly calendar date | date `20260230` | rejected |
| Unrelated tags ignored | tags for other cores or build kinds mixed in | ignored |

## Known limitation

This repository has no full workflow execution harness. Version calculation and manifest signing have unit tests, including OpenSSL/Rust signature interoperability and checks on the signing job's source isolation. Those tests do not replace a real approved GitHub Actions release run for verifying environment secrets, artifact transfer, tagging, and publication.
