---
name: kani-proofs
description: >
  Run Strata's Kani/CBMC symbolic formal verification proofs (gated under
  `#[cfg(kani)]`) when changing formally verified filesystem operations or
  adding new proof harnesses.
---

# Running Kani proofs

Strata uses Kani (CBMC) for bounded symbolic verification of safety-critical
filesystem protocols. Proof modules are gated behind `#[cfg(kani)]` so normal
workspace builds and tests require no extra toolchain.

## Prerequisites

Check whether Kani is installed:

```bash
cargo kani --version
```

If missing, install and run one-time setup (downloads Kani's pinned nightly
toolchain and CBMC into `~/.kani/`):

```bash
cargo install --locked kani-verifier
cargo kani setup
```

## Running proofs

Run all harnesses for `strata-fs` in parallel (~3–4 min wall time):

```bash
cargo kani -p strata-fs --lib -j --output-format terse
```

Run a single harness while iterating:

```bash
cargo kani -p strata-fs --lib --harness <harness_name> --output-format terse
```

Compile-check proof harnesses without running CBMC:

```bash
cargo kani -p strata-fs --lib --only-codegen
```

## Shared model

- **`local_operations::kani_model`**
  (`crates/strata-fs/src/adapters/local_operations/kani_model.rs` and
  `kani_model/{profile,state,fs}.rs`): reusable flat scalar-slot symbolic
  filesystem model implementing `PlacementFs` and `AsideFs` with mount-quirk
  profiles, adversary fault injection, and pluggable `StepObserver` invariant
  hooks.

## Current verified modules

- **`placement::place`** (`crates/strata-fs/src/adapters/local_operations/placement.rs`,
  `placement/rungs.rs`, `placement/mount.rs`, `placement/ops.rs`):
  - Proofs: `crates/strata-fs/src/adapters/local_operations/placement/kani_proofs/place.rs`
    (module hub in `placement/kani_proofs.rs`)
  - Harnesses (`placement::kani_proofs::place::*`):
    `kani_verify_symlink_placement`,
    `kani_verify_hardlinked_source_placement`, `kani_verify_file_placement`,
    `kani_verify_directory_placement`,
    `kani_verify_preexisting_target_preserved`,
    `kani_verify_directory_into_itself`.

## Interpreting results

- Every harness must finish with `VERIFICATION:- SUCCESSFUL` and `0` failed
  checks (including unwinding assertions).
- On failure, rerun the failing harness without `--output-format terse` (or with
  `--concrete-playback=print`) to inspect the failing check and counterexample.
- When adding a new crate with `#[cfg(kani)]`, emit
  `println!("cargo::rustc-check-cfg=cfg(kani)");` in its `build.rs` so normal
  Clippy runs do not warn on `unexpected_cfgs`.
