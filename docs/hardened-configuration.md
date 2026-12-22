# Hardened configuration

Strata's defaults already isolate the riskiest work: previews and thumbnails are
parsed inside a [bubblewrap sandbox](preview-sandbox.md) with no network, no
session bus, and resource limits, and in-app updates are
[signature-checked](signed-updates.md). This page lists the further choices
available to users who prefer a smaller attack surface over convenience or
hardware acceleration. None of them are required.

## Installation

- The [installer](../README.md#interactive-installation) (`install.sh`) requires
  `openssl` and authenticates every release through its Ed25519-signed manifest
  (`strata-update-manifest.json` and `strata-update-manifest.signatures.json`)
  against the public keys pinned in `RELEASE_PUBLIC_KEYS` before downloading the
  archive, then verifies the archive's signed size and SHA-256. It never uses
  `.sha256` files or `gh attestation verify` and fails closed if a release lacks
  a valid signed manifest (see [Signed in-app updates](signed-updates.md#installer)).
- For additional provenance verification, you can run `gh attestation verify` on
  `install.sh` before executing it, or on the release archive during a
  [manual installation](../README.md#manual-installation) alongside verifying
  the manifest with `openssl pkeyutl -verify -rawin`.
- Package-managed installations are updated only by the system package manager.

## Updates

| Setting | Location | Hardened value |
|---|---|---|
| **Release channel** | Settings → Updates | **Stable** |
| **Check for updates automatically** | Settings → Updates | On, or off if requests to GitHub that you did not ask for are unwanted |
| **Install plugin updates automatically** | Settings → Plugins | Off |

Preview and Nightly builds receive less testing than Stable releases. Every
channel uses the same signed-manifest verification, and an update is installed
only when you choose to install it. Unsigned, oversized, or mismatched updates
are refused without touching the installed binary; there is no checksum-only
fallback.

Automatic checks only read release metadata from `api.github.com`. Turning them
off does not weaken update verification; it only means you check manually.

Opening Settings → Plugins downloads the list of community plugins from GitHub,
and so does **Browse** under **COMMUNITY** in Settings → Integrations. **Install**
or an update downloads files from the list. With **Check for updates
automatically** off, Settings → Plugins downloads the list only when you press
**Load list**. If you installed something from the list, or have KDE Connect or
LocalSend installed from Strata 1.5.0 or older, automatic checks download the
list too; they send nothing about what is installed. Files are downloaded only
when you press a button, unless **Install plugin updates automatically** is on.
It covers plugin updates that ask for no new permissions, never integrations,
which run
outside the sandbox.

## Previews and thumbnails

The preview sandbox cannot be turned off from Settings. If bubblewrap is missing
or fails, previews are unavailable rather than falling back to unsandboxed
parsing.

| Setting | Location | Hardened value |
|---|---|---|
| **Hardware-accelerated video previews** | Settings → General | Off |
| **Show thumbnails** | Settings → Appearance | Off, for untrusted folders |
| **Single-click file previews** | Settings → General | Off, for untrusted folders |

With hardware acceleration off, media previews decode in software and the
sandbox receives no GPU render nodes, NVIDIA device files, or `/sys` mount.
Hardware decoding exposes the graphics driver to file contents, which is a larger
attack surface than software decoding.

Thumbnails and single-click previews parse files as soon as they are shown or
selected. Turning them off means an untrusted file is parsed only when you
explicitly open its preview. This matters most when browsing downloads, removable
media, or network shares from unknown sources.

Leave the `STRATA_SANDBOX_*` environment variables unset, at build time and at
launch, unless your distribution requires them. They change which runtime tree
and helpers the sandbox binds, so only point them at trusted, read-only system
paths. See [Preview sandbox](preview-sandbox.md#packaging-non-fhs-runtimes).

## Custom actions

[Custom actions](custom-actions.md) are ordinary programs running with your
permissions and are not sandboxed. Only enable or import actions whose scripts
you have read, and run actions that modify files on copies first.

## Remote locations

Strata connects to a remote location only when you open it. Remote image and
video previews are copied to a private, size-limited temporary file and parsed by
the same sandbox as local files. To keep network browsing out of the way, turn
off **Show Network in sidebar** under **Items shown in sidebar** in
Settings → General. Direct URIs remain available through **Ctrl+L**.
