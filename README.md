<div align="center">

<img src="docs/assets/logos/strata-tokyo-night.svg" alt="Strata logo" width="160">

# Strata

**Navigate every layer.** A fast, keyboard-first file manager for modern Linux desktops.

[![CI](https://github.com/lgse/strata/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/lgse/strata/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/lgse/strata?display_name=tag&sort=semver)](https://github.com/lgse/strata/releases/latest)
[![License: MIT](https://img.shields.io/github/license/lgse/strata)](LICENSE)
[![Linux](https://img.shields.io/badge/platform-Linux-FCC624?logo=linux&logoColor=black)](#technical-specifications)

<picture>
  <source media="(prefers-reduced-motion: no-preference)" srcset="docs/assets/strata-demo.gif">
  <img src="docs/assets/strata-columns.png" alt="Strata showing Columns, Icons, and List views, search, a context menu, file properties, and settings" width="1280">
</picture>

<sub>The animation respects reduced-motion preferences. View the [static preview](docs/assets/strata-columns.png).</sub>

</div>

Strata combines spatial Miller-column navigation with familiar Icons and List views, instant fuzzy filename search, rich previews, and native Linux desktop integration. Built on [Rune](https://github.com/anomalyco/rune) — a GPU-accelerated Rust UI toolkit — it is designed for Omarchy and Wayland desktops and also runs on X11.

## Contents

- [Features](#features)
- [Installation](#installation)
  - [Fedora](#fedora)
  - [Flatpak](#flatpak)
  - [Nix and NixOS](#nix-and-nixos)
  - [Interactive installation](#interactive-installation)
  - [Uninstalling](#uninstalling)
  - [AI-assisted installation](#ai-assisted-installation)
  - [Manual installation](#manual-installation)
- [Usage and desktop integration](#usage-and-desktop-integration)
  - [Desktop entry](#desktop-entry)
  - [Make Strata the Omarchy file manager](#make-strata-the-omarchy-file-manager)
  - [Unlock encrypted volumes on Omarchy](#unlock-encrypted-volumes-on-omarchy)
  - [Network shares](#network-shares)
- [Custom actions and script authoring](#custom-actions-and-script-authoring)
- [Plugins and plugin development](#plugins-and-plugin-development)
- [Theming](#theming)
  - [Follow Omarchy Quattro](#follow-omarchy-quattro)
  - [Bundled themes](#bundled-themes)
  - [Custom themes](#custom-themes)
- [Release channels](#release-channels)
- [Under the hood](#under-the-hood)
- [Technical specifications](#technical-specifications)
- [Development and documentation](#development-and-documentation)
- [Contributors](#contributors)
- [License](#license)

## Features

- **Three browser modes:** navigable Columns, an Icons grid, and a sortable List table.
- **Keyboard-first control:** directional-key movement, navigation history, location entry, pane filtering, fuzzy search, file operations, and quick previews. An optional footer and F1 shortcut reference help you learn each mode; the footer also shows clipboard status. See [keyboard navigation and paste destinations](docs/keyboard-navigation.md). Optional [10xer mode](docs/10xer-mode.md) hides window and pane chrome, uses Yazi-style keys, and greets you with a GPU plasma/electricity splash. Change, add, or remove shortcuts, separately for each mode, in **Settings → Keyboard**; see [Keymap](docs/keymap.md).
- **Fast recursive search:** press <kbd>Ctrl</kbd>+<kbd>K</kbd> to find files and directories by name or path while the tree is still being indexed. Global search covers Home, the mounted local drives listed under **Devices** in the sidebar, and mounted NFS, CIFS/SMB, sshfs, and rclone shares, regardless of the current local folder; local system mounts that Devices hides, such as a btrfs subvolume for a package cache, and other FUSE mounts are not searched. Files listed in `.ignore`, or in a Git repository's `.gitignore`, are [left out](docs/preferences.md#ignore-files-in-search). The dialog warns when results are incomplete; raise or remove the indexing time and entry limits under **Settings → General → Search & filtering** for slow or network mounts. Folder-scoped filtering/search remains separate. When the current folder is on a GVfs network share (SMB, SFTP, FTP, WebDAV, AFP, or NFS), the search covers that folder's tree instead of Home and the drives; from any other folder, GVfs shares are not searched.
- **Rich previews and thumbnails:** native rendered Markdown (including interactive tables) and static HTML, plus bounded previews for text, source code (highlighted by Rune's built-in lexers), images, animated GIF and WebP playback, camera RAW, PDF (with full-document search backed by single-pass sandboxed text indexing), the icon inside Windows programs, audio, and video, with native parser-backed formats isolated from the application. Audio opens in a now-playing view with album artwork and a live waveform/spectrum; video gets technical badges, a keyframe storyboard while scrubbing, ambient glow around the frame, silent autoplay that eases its sound in, and <kbd>Enter</kbd> hands the position to your default player. File Properties shows available media resolution, duration, bitrate, codecs, HDR, subtitle and chapter counts, and audio/video rates. RAW previews and Properties also show dimensions, camera, lens, focal length, shutter speed, ISO, and GPS coordinates, with `N/A` for unavailable values. Windows programs and libraries list their product, version, company, architecture, and build date.
- **Drives kept together in Devices:** each drive's volumes stay next to each other in the system's drive order, with fixed disks before removable ones, a divider between drives, and network shares last. A filesystem that `/etc/fstab` mounts for the system (no `user` or `users` option) has no Unmount button on its row, since unmounting it takes administrator rights; Unmount stays in its context menu and in Properties.
- **Sidebar sections of your own:** right-click a sidebar heading or the sidebar's empty space and choose **New Section…** to group pinned folders under a name such as Work. Move a pin from its menu's **Move to Section** or drag it among another section's pins, or drop a folder under the section's heading; rename, reorder, fold, or remove a section from its heading. The pins stay in the shared bookmarks file, so other file managers still list them.
- **Shared storage properties:** volumes and mounted storage entries in Devices use the same Properties dialog for name, device, filesystem, mount status, and available capacity/usage. **Set label…** saves a display label only in Strata; it never changes the filesystem label, mounts/unmounts a drive, or alters system configuration. Labels update the sidebar and Properties live and can be cleared to restore the normal device name. Formatting remains restricted to eligible removable drives; release actions follow the device's reported capabilities. A USB disk plugged in after login that can power off offers **Safely Remove**, which unmounts all of its volumes and turns it off.
- **Responsive filesystem work:** cancellable directory loading, bounded streaming, incremental monitoring, stable selection, and virtualized large directories.
- **Everyday file operations:** create folders, rename, cut, copy, paste, paste a copied item as a symlink, trash, permanent delete, sorting, hidden files, pins, and history. [Drop images, selected text, and web links](docs/content-drops.md) from a browser into a folder to save them as files; a dropped link is saved as a link file and never fetched.
- **Remote locations:** browse GIO/GVfs locations such as authenticated SMB shares and SFTP servers from the location field, with explicit host-key decisions.
- **Administrator access:** open a local folder you can't read, such as a root-owned backup folder, after the system's polkit password prompt. See [Administrator access](docs/administrator-access.md).
- **Adaptive appearance:** compact or airy density, bundled and custom themes, [floating and framed layouts](docs/themes.md#layout-presets), live Omarchy Quattro theme following, and live variable surface transparency with frosted glass (Wayland `ext_background_effect_v1` / KWin compositor blur and GPU backdrop blur).
- **Updates in the app:** automatic update checks (on by default; turn them off in **Settings → Updates**), release notes, verified downloads, and in-place installation for release binaries.
- **Custom actions:** add your own scripts to the file and folder context menus, with a manager in **Settings → Actions** and background progress in the Jobs dashboard. See [Custom actions](docs/custom-actions.md).
- **Sandboxed Luau plugins:** extend Strata with `.luau` plugins for custom file previews (simple metadata/image cards or interactive panels with 2D canvas charts and `Ctrl+F` search), directory & item annotations (such as bundled Git status badges and sortable columns), and dynamic sidebar sections (such as Tailscale devices to open over SFTP, from the [community list](docs/plugins/README.md#community-plugins)), managed live in **Settings → Plugins**. See [Plugins and plugin development](docs/plugins/README.md).
- **Integrations:** opt-in providers from the [community list](docs/plugins/README.md#community-plugins), such as KDE Connect and LocalSend, installed, updated and removed from **Settings → Integrations**; they plug services and devices into the context menu and the **Send to…** menu. See [External file providers](docs/file-providers.md).
- **System file chooser:** opt in through **Settings → General → Desktop integration → System file manager**, the installer, or `strata --install-portal`; see [portal setup](docs/portal-file-chooser.md).
- **Encrypted-volume unlock:** opt in through the installer, **Settings → General → Desktop integration** on Omarchy, or `strata --install-udiskie-unlock`; restore with `strata --uninstall-udiskie-unlock` (Settings **Restore default** on Omarchy only).

## Installation

Arch Linux and Omarchy are the primary supported environments. Current binaries require **glibc 2.39 or newer** and the runtime libraries listed below.

### Fedora

Fedora on `x86_64` or `aarch64` can install Strata from COPR, which builds it from source. Updates arrive with ordinary system updates:

```bash
sudo dnf copr enable @lgse/strata
sudo dnf install strata
```

For alpha, beta, and release-candidate builds as well as stable releases, enable `@lgse/strata-preview` instead. Enable only one of the two.

The COPR package cannot open RAR archives, because COPR accepts only software under licenses Fedora allows, and it has no in-app updater. Codec-dependent previews use whichever FFmpeg is installed: Fedora's `ffmpeg-free`, or `ffmpeg` from RPM Fusion for more formats.

### Flatpak

[FlatPark](https://flatpark.org/apps/io.github.lgse.Strata) packages the official stable release for `x86_64` and is an approved way to install Strata:

```bash
flatpak remote-add --if-not-exists flatpark https://dl.flatpark.org/flatpark.flatpakrepo
flatpak install flatpark io.github.lgse.Strata
```

Updates arrive with `flatpak update`. The package can reach your home folder, `/media`, `/run/media`, and `/mnt`; the app page explains how to allow more. The system file chooser, encrypted-volume unlock, "Open file location", and plugins that run commands need a different installation.

> Image, PDF, video, audio, and archive previews inside a Flatpak arrive with the first release after 1.5.1.

### Nix and NixOS

Run or install Strata with Nix on `x86_64-linux` or `aarch64-linux`:

```bash
nix run github:lgse/strata/stable
nix profile add github:lgse/strata/stable
```

The flake has three kinds of reference:

| Reference | Follows |
| --- | --- |
| `github:lgse/strata/stable` | The latest stable release. The branch moves once that release's build is in the binary cache. |
| `github:lgse/strata/v1.5.1` | One release, until you change the tag. |
| `github:lgse/strata` | `main`: every merged change, released or not. |

> The `stable` branch and the modules below arrive with the first release after 1.5.1.
> Until then, use `github:lgse/strata`.

For NixOS or Home Manager, add a flake input and pass `inputs` through
`specialArgs` (NixOS) or `extraSpecialArgs` (Home Manager):

```nix
inputs.strata.url = "github:lgse/strata/stable";
```

On NixOS, import the module and choose the integrations:

```nix
{ inputs, ... }:
{
  imports = [ inputs.strata.nixosModules.default ];

  programs.strata = {
    enable = true;
    fileChooserPortal.enable = true;
    fileManagerService.enable = true;
    defaultFileManager = true;
  };
}
```

With Home Manager, the module is `inputs.strata.homeManagerModules.default` and
takes the same options, plus `udiskieUnlock.enable`:

```nix
{ inputs, ... }:
{
  imports = [ inputs.strata.homeManagerModules.default ];

  programs.strata = {
    enable = true;
    fileChooserPortal.enable = true;
    defaultFileManager = true;
    udiskieUnlock.enable = true;
  };
}
```

| Option | Default | Effect |
| --- | --- | --- |
| `enable` | `false` | Installs Strata. On NixOS it also turns on `services.gvfs` for network shares and `services.udisks2` for disks, unless you set them yourself. |
| `features.online` | `true` | Compiles in-app update checks, online Extras downloads, and HTTP URL downloads in the file chooser. Disabling this drops `ureq` and `aws-lc`. |
| `features.previews` | `true` | Compiles rich document/media previews (PDF, Office, spreadsheets, LaTeX, Mermaid, SVG, 3D models, routes, Rune audio output via `rune/media`, and external ffmpeg/ImageMagick/libraw helpers). Basic text, code, and raster image previews stay available when off. |
| `features.plugins` | `true` | Compiles the embedded Luau plugin runtime (`mlua`) and bundled plugins. |
| `features.rar` / `rarSupport` | `false` | Builds with the non-free UnRAR library. Your nixpkgs must allow unfree software, and Strata compiles locally. |
| `features.x11` | `true` | Compiles X11 backend support (`rune/x11` and `strata-platform/x11`). Disabling this drops `rune-x11`, `x11rb`, and X11 client libraries for Wayland-only builds. |
| `features.kdeBlur` | `true` | Compiles KDE Plasma backdrop blur support (`rune/kde-blur`). |
| `features.cpuBoot` | `true` | Compiles Rune's CPU fallback renderer (`rune/cpu-boot`) for environments without a usable GPU. |
| `build.lto` | `null` | Overrides `CARGO_PROFILE_RELEASE_LTO` (`false`/`"off"`, `"thin"`, or `true`/`"fat"`). `null` keeps `Cargo.toml`'s release setting (`lto = true`). Setting `false` or `"thin"` builds locally and speeds up compilation. |
| `build.codegenUnits` | `null` | Overrides `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` (positive integer such as `16` or `256`). `null` keeps `Cargo.toml`'s release setting (`codegen-units = 1`). |
| `build.optLevel` | `null` | Overrides `CARGO_PROFILE_RELEASE_OPT_LEVEL` (`0`–`3`, `"s"`, `"z"`). `null` keeps Cargo's release default (`3`). |
| `build.debug` | `null` | Overrides `CARGO_PROFILE_RELEASE_DEBUG` (`bool`, `0`–`2`, or Cargo debug level string). `null` keeps Cargo's release default. |
| `build.useMold` | `true` | Links Strata with `mold` via `stdenvAdapters.useMoldLinker` for faster linking with no runtime behavior change. |
| `package` | the flake's package | Base package to install. Defaults to `packages.<system>.default` (or `strata-minimal` when `online`, `previews`, `plugins`, and `rar` are all `false` and platform/build options stay at defaults), or builds locally via `crane` for custom feature or build-profile combinations. |
| `finalPackage` *(read-only)* | wrapped `package` | Final package after wrapping `package` with default `STRATA_CONFIG` / `STRATA_THEMES_DIR` paths when `settings` or `themes` are set. |
| `settings` | `{ }` | Declarative `settings.toml` attribute set, generated in the Nix store and passed via `STRATA_CONFIG` (no Home Manager required). |
| `themes` | `{ }` | Declarative custom themes (`<name>.toml` attrsets or file paths/derivations), installed into a Nix store directory and passed via `STRATA_THEMES_DIR` (replaces `~/.config/strata/themes`). |
| `fileChooserPortal.enable` | `false` | Makes Strata the file chooser of portal-aware applications. |
| `fileChooserPortal.fallbackBackends` | `[ "*" ]` | The portal backends listed after `strata`; `*` accepts any installed one. |
| `fileManagerService.enable` | `false` | Makes Strata answer "Open file location" as `org.freedesktop.FileManager1`. Leave it off when the desktop's own file manager should keep that name. |
| `defaultFileManager` | `false` | Makes Strata the default application for folders. With Home Manager this turns on `xdg.mimeApps`, which then owns `mimeapps.list`. |
| `udiskieUnlock.enable` (Home Manager) | `false` | Sends encrypted disks that udiskie finds to Strata's unlock prompt, and turns on `services.udiskie` unless you set it yourself. |

The options exist because the Nix package builds with `STRATA_INTEGRATIONS=package`:
Settings → General describes these integrations as provided by the package, and
`--install-portal`, `--uninstall-portal`, `--dismiss-portal-prompt`,
`--install-udiskie-unlock`, and `--uninstall-udiskie-unlock` refuse. Those runtime
installers would record the store path of one build, which the next update or
garbage collection invalidates; the modules follow the package through updates,
rollbacks, and garbage collection.

Without the modules, add the package yourself. It exposes the same integration
files as `fileChooserPortal` and `fileManagerService` for `xdg.portal.extraPortals`
and `services.dbus.packages`:

```nix
inputs.strata.packages.${pkgs.stdenv.hostPlatform.system}.default
```

#### Binary cache

Compiling Strata takes about half an hour. The cache at `strata.cachix.org` holds
the builds of `stable` and of each release from the first one after 1.5.1, for both
systems, so Nix downloads them instead. Most `main` commits are not in the cache, so
following `github:lgse/strata` usually compiles on your machine.

On NixOS, name the cache in your configuration. The flake cannot do it for a
configuration that takes it as an input:

```nix
nix.settings = {
  substituters = [ "https://strata.cachix.org" ];
  trusted-public-keys = [ "strata.cachix.org-1:XQpDy5O4pFmh+obrlLbSOyYdUetActO5nHEb6RjitJk=" ];
};
```

Elsewhere, `nix run` and `nix profile add` ask whether to use the cache the flake
names. Nix honors the answer only for a
[trusted user](https://nix.dev/manual/nix/latest/command-ref/conf-file#conf-trusted-users);
otherwise add the two values to `/etc/nix/nix.conf` as `extra-substituters` and
`extra-trusted-public-keys`.

The cache holds both `strata` and `strata-minimal` built against the flake's own
nixpkgs. `rarSupport`, custom `features` or `build` overrides, `follows`, and the
overlay give a different build, which compiles on your machine (using `crane` so
dependency artifacts stay cached when `Cargo.lock` has not changed).

#### Updating

Strata cannot update a Nix install, so **Settings → Updates** only reports a new
release and shows its notes. It does so once the `stable` branch holds that
release. Then update the input and rebuild, or upgrade the profile:

```bash
nix flake update strata
nix profile upgrade strata
```

#### Your own nixpkgs

By default the flake builds against the nixpkgs revision it locks. The alternatives
below compile Strata on your machine:

- `inputs.strata.inputs.nixpkgs.follows = "nixpkgs";` builds against your nixpkgs,
  which must track `nixos-unstable`: Strata needs the Rust version in
  [`Cargo.toml`](Cargo.toml) (`rust-version`), and evaluation stops with a message
  when your nixpkgs has an older one.
- `inputs.strata.overlays.default` adds `pkgs.strata`, built against the nixpkgs
  the overlay is applied to. Pass it to the module with
  `programs.strata.package = pkgs.strata;`.

### Interactive installation

The interactive installer detects the Linux architecture, glibc version, Arch
Linux, and Omarchy 3 or 4. The recommended installation gives you the full
experience: Strata with every integration your system supports, which means the
application launcher, folder handling and "Open file location", the system file
chooser, SMB and image/RAW support on Arch, the file-manager shortcuts on Omarchy
3 or 4 (a backup of the previous bindings is kept), and encrypted-volume unlock
when `udiskie` is installed. Choose **Customize installation** to deselect any of
them. Only options supported by your system are offered:

```bash
curl -fsSL https://raw.githubusercontent.com/lgse/strata/main/install.sh | bash
```

Use the arrow keys and Enter to choose a setup; Space toggles custom options.
Small or basic terminals use numbered choices instead. The original block-art logo
uses its Tokyo Night pale-blue, blue, and violet brand colors; other colors follow
your terminal palette. `NO_COLOR=1` disables colors. A continuous dithered progress
bar shows actual transfer percentages, with a spinner when the total is unknown.
Selected packages share one package-manager transaction, with its normal
confirmation. Pass `--verbose` for detailed download and verification output;
failures always show diagnostics.
Integration results always remain visible, including service-restart notices.
Detailed logs are retained for failures, warnings, and integration notices; package
operations are logged without recording terminal password input.

The installer shows every privileged package operation before asking to run it.
Before extracting anything, it downloads the release's
[signed update manifest](docs/signed-updates.md), verifies its Ed25519 signature
with `openssl` against the release key pinned in the script (the same key the
in-app updater trusts), and checks the archive's size and SHA-256 against the
signed values. It needs no GitHub CLI or account, and it stops instead of falling
back to a checksum when a release is unsigned or verification fails. The binary
is installed per-user at `~/.local/bin/strata`.

If another program also uses `strata`, check `ls -l ~/.local/bin/strata` before
reinstalling. Both scripts stop at a symlink (even a broken one) or an executable
they don't recognize as the file manager. Move the conflicting file or link to
an unused name first. A shell alias alone won't protect the file on disk.

For example, [Strata Terminal](https://github.com/Niko1221/Strata) supports
`STRATA_BIN_DIR`. Set it **each time you run the Terminal installer** to keep
its launcher separate. Save the Terminal project's installer as
`strata-terminal-install.sh`, then run:

```bash
STRATA_BIN_DIR="$HOME/.local/strata-ai/bin" sh ./strata-terminal-install.sh
```

Launch Terminal with `~/.local/strata-ai/bin/strata`. If Terminal already
replaced the file manager, verify that `~/.local/bin/strata` is Terminal's
symlink, rename it to an unused name such as `~/.local/bin/strata-ai`, then
reinstall the file manager.

Every release also publishes `install.sh` and `install.sh.sha256` as attested
release assets. To run the installer that shipped with the latest release instead
of the copy on `main`:

```bash
curl -fsSLO https://github.com/lgse/strata/releases/latest/download/install.sh
curl -fsSLO https://github.com/lgse/strata/releases/latest/download/install.sh.sha256
sha256sum --check install.sh.sha256 && bash install.sh
```

With GitHub CLI, `gh attestation verify install.sh --repo lgse/strata` confirms
the script was built by the release workflow.

For an unattended Arch or Omarchy installation, pass `--non-interactive`. This
installs the dependencies, the binary, and every integration the system supports
without prompting. Decline individual integrations with `--without-*` flags:

```bash
curl -fsSL https://raw.githubusercontent.com/lgse/strata/main/install.sh \
  | bash -s -- --non-interactive \
      --without-smb \
      --without-file-chooser
```

Each `--with-*` or `--without-*` flag implies `--non-interactive`. A `--with-*`
flag requires its integration and fails before installing anything when the
system or the release cannot provide it, whereas a default is skipped with a
warning. `--with-omarchy-keybinds` is accepted only on Omarchy 3 or 4, and
`--with-udiskie-unlock` only when `udiskie` is already on `PATH` on an Arch-based
system. Folder association implies the desktop entry and "Open file location", so
`--without-desktop-entry` and `--without-file-manager` also drop it. File chooser
replacement is separate from folder handling: `--without-file-chooser` keeps your
current chooser and dismisses the one-time in-app offer.
The installer never installs the `udiskie` package. Restore encrypted-volume
unlock on Arch with `strata --uninstall-udiskie-unlock`, not Settings.

Non-interactive package installation requires passwordless sudo or cached credentials. Run `./install.sh --help` for the full option list.

Phone backends are not installed by the script. For optional iPhone/iPad or Android
access, follow [Connecting phones](#connecting-phones) after installation.

### Uninstalling

`uninstall.sh` removes what `install.sh` installed: the binary, its bundled plugins,
launcher entry, icon, FileManager1 service, Omarchy file-manager shortcuts, and the
portal and udiskie integrations it enabled. It asks before changing anything, and keeps
your settings and files unless you pass `--purge`. Use `--dry-run --purge` to
preview the exact file list. Purging removes known file-manager settings, state
and cache files, not entire `strata` directories. It leaves custom themes,
actions, providers, your own plugins, symlinked settings and unrelated files in place.
Use `--yes` to skip the confirmation. Installs owned by a package
manager (COPR, AUR, Nix) are refused with a hint to remove them there.

```bash
curl -fsSL https://raw.githubusercontent.com/lgse/strata/main/uninstall.sh | bash
```

### AI-assisted installation

Use this option to have a coding agent install and verify the latest release archive.

Give this prompt to a coding agent with terminal access:

```text
Install the latest stable Strata release from https://github.com/lgse/strata safely.

Before changing anything:
1. Confirm this is a glibc-based Linux system with a graphical Wayland or X11 environment.
2. Detect whether the machine is x86_64 or aarch64 and select only the matching
   *-unknown-linux-gnu archive from the canonical lgse/strata GitHub release.
3. Show me the runtime packages you need and ask before using sudo or changing
   my default file-manager association.

Then:
- Install the required Fontconfig, GDK Pixbuf, Bubblewrap, FFmpeg,
  and desktop-integration (GVfs) runtime dependencies using the system package
  manager. Add gvfs-smb only if I want SMB support.
- Ask whether I want phone access. On Arch/Omarchy, add gvfs-afc and usbmuxd for
  iPhone/iPad app documents, gvfs-gphoto2 for camera/PTP photo access, or gvfs-mtp
  for Android file transfers, only if requested. Other distributions need their
  equivalent GVfs backends.
- Download the archive, strata-update-manifest.json, and
  strata-update-manifest.signatures.json from the latest GitHub release.
- Verify the manifest's Ed25519 signature with `openssl pkeyutl -verify -rawin`
  against a public key from data/update-keys.json in the repository, over the
  bytes `strata-update-manifest-v1`, one NUL byte, and the exact manifest file.
  Then check the archive's size and SHA-256 against the signed entry for this
  architecture. Stop if any check fails; never install an unsigned or mismatched
  archive, and do not fall back to the .sha256 file.
- Extract it and install `strata` to ~/.local/bin/strata without overwriting an
  unrelated file. Ensure ~/.local/bin is on PATH.
- Replace ~/.local/share/strata/plugins with the archive's plugins directory.
  Strata reads its bundled plugins from ../share/strata/plugins beside its
  binary, so both must come from the same release.
- Ask whether I want a per-user desktop entry and inode/directory association;
  if yes, install the archive's io.github.lgse.Strata.desktop and io.github.lgse.Strata.svg
  under ~/.local/share, pointing Exec at the installed binary, then refresh the
  desktop database and icon cache.
- Separately ask whether Strata should handle "Open file location" requests. If
  yes, verify no other per-user service provides org.freedesktop.FileManager1,
  then install the archive's io.github.lgse.Strata.FileManager1.service under
  ~/.local/share/dbus-1/services with Exec pointing at the installed binary.
- Ask before editing udiskie config to use Strata for encrypted-volume unlock.
  Do not install the udiskie package. Do not send Arch users to Settings for
  this row; restore on Arch with `strata --uninstall-udiskie-unlock`.
- Launch `strata`, report its installed version/source release, and verify the
  desktop association if one was requested. Do not weaken the preview sandbox.
```

### Manual installation

Install the release archive directly if you prefer to perform each step yourself.

#### 1. Check the architecture and install dependencies

```bash
case "$(uname -m)" in
  x86_64)  target=x86_64-unknown-linux-gnu ;;
  aarch64) target=aarch64-unknown-linux-gnu ;;
  *) echo "Strata has no prebuilt release for $(uname -m)" >&2; exit 1 ;;
esac
printf 'Use the %s release archive.\n' "$target"
getconf GNU_LIBC_VERSION   # must report glibc 2.39 or newer
```

On Arch Linux or Omarchy:

```bash
sudo pacman -S --needed bubblewrap ffmpeg ffmpegthumbnailer fontconfig \
  gdk-pixbuf2 glib2 gvfs libpulse libxkbcommon \
  vulkan-icd-loader wayland
# On an X11 session:
sudo pacman -S --needed libx11 libxcursor libxi libxkbcommon-x11
# Optional network device discovery, SMB, AppImage icon, and broader camera RAW support:
sudo pacman -S --needed gvfs-dnssd gvfs-smb imagemagick libraw dcraw squashfs-tools
```

On Fedora (prefer the [COPR package](#fedora), which installs these itself):

```bash
sudo dnf install bubblewrap ffmpeg-free ffmpegthumbnailer fontconfig \
  gdk-pixbuf2 glib2 gvfs libwayland-client libxkbcommon \
  pulseaudio-libs vulkan-loader
# On an X11 session:
sudo dnf install libX11 libXcursor libXi libxkbcommon-x11
# Optional SMB, AppImage icon, and broader camera RAW support:
sudo dnf install gvfs-smb ImageMagick LibRaw dcraw squashfs-tools
```

Strata requires glibc **2.39 or newer**. It renders on the GPU through a Vulkan driver when one is installed and on the CPU otherwise, and plays preview sound through PulseAudio (or PipeWire's PulseAudio service) or ALSA. No GTK4, GtkSourceView, or GStreamer runtime dependencies are needed. Other glibc-based distributions may work when they provide equivalent runtime libraries, but their package names and binary compatibility vary. Systems with glibc older than 2.39 must [build Strata from source](#building-from-source-on-older-glibc-systems).

Device discovery requires the GVfs UDisks2 volume monitor (`gvfs` on Arch and
Fedora; `gvfs-daemons` on Debian/Ubuntu). Without that backend, removable drives
may be absent from Devices. SMB support remains optional. Phones need additional
backends; see [Connecting phones](#connecting-phones). Opening a folder as
administrator needs GVfs's admin backend (`gvfs` on Arch and Fedora;
`gvfs-backends` on Debian/Ubuntu).

If previews, thumbnails, network locations, or drives don't work after installation,
open **Settings → Diagnostics** and select **Run**. It tests each of these features,
names any missing package with an install command for your distribution that
you can copy or run in your terminal, and
**Copy report** copies the results for a bug report.

#### 2. Download and verify

From the [latest release](https://github.com/lgse/strata/releases/latest), download the `.tar.gz` matching `$target` together with `strata-update-manifest.json` and `strata-update-manifest.signatures.json` over HTTPS. The manifest is signed with the Ed25519 release key from [`data/update-keys.json`](data/update-keys.json), the same key the in-app updater trusts. Verify the signature, then compare the archive with its signed entry:

```bash
cd ~/Downloads
archive="strata-<version>-${target}.tar.gz"
key=$(curl -fsSL https://raw.githubusercontent.com/lgse/strata/main/data/update-keys.json | grep -o '[0-9a-f]\{64\}' | head -1)
printf '302a300506032b6570032100%s' "$key" | tr a-f A-F | basenc --base16 -d > release-key.der
{ printf 'strata-update-manifest-v1\0'; cat strata-update-manifest.json; } > signed-message
grep -o '"signature":"[0-9a-f]*"' strata-update-manifest.signatures.json | head -1 | cut -d'"' -f4 | tr a-f A-F | basenc --base16 -d > signature
openssl pkeyutl -verify -rawin -pubin -keyform DER -inkey release-key.der -sigfile signature -in signed-message
grep -o "{\"name\":\"$archive\"[^}]*}" strata-update-manifest.json
stat -c %s "$archive" && sha256sum "$archive"
```

The signature must verify, and the printed size and SHA-256 must equal the signed
`size` and `sha256`. During a key rotation the signatures file lists one entry per
key; pick the one whose `key_id` is the SHA-256 of your key's raw bytes. The
`.sha256` files and GitHub build-provenance attestations are still published for
packagers, and `gh attestation verify "$archive" --repo lgse/strata` remains an
optional extra check, but neither replaces the signed manifest.

Every verification you run must succeed. Before installing manually, check
that `~/.local/bin/strata` is absent or is your existing file manager. The
`install` command below will replace any other program at that path.

```bash
tar -xzf "$archive"
install -Dm755 "${archive%.tar.gz}/strata" "$HOME/.local/bin/strata"
rm -rf "$HOME/.local/share/strata/plugins"
mkdir -p "$HOME/.local/share/strata"
cp -R "${archive%.tar.gz}/plugins" "$HOME/.local/share/strata/plugins"
command -v strata
strata
```

Strata reads its bundled plugins from `../share/strata/plugins` relative to its binary, whatever `XDG_DATA_HOME` is, so the archive's `plugins` directory replaces the installed one together with the binary. If `command -v` fails, add `$HOME/.local/bin` to your shell's `PATH`. Every archive contains `SOURCE_COMMIT`, identifying the exact source revision used by GitHub Actions.

#### Debug a release crash

Download the matching `strata-<version>-<target>.debug` asset from the same release and place it beside the installed `strata` binary, keeping its filename unchanged. Then run `coredumpctl debug strata`; GDB will load its Rust function names and source lines.

#### 3. Update or uninstall

In-app updates verify [signed release manifests](docs/signed-updates.md) inside Strata, without `gh`, a GitHub account, or a token. Releases published before signed manifests were introduced require manual installation; the updater never falls back to checksum-only verification.

For a manual installation, use **Settings → Updates** for verified in-app updates, or repeat the download, verification, and installation steps for a newer release. An in-app update replaces the bundled plugins beside the binary with those of the new release. It also refreshes an already installed desktop entry and application icon from the new archive, keeping any MIME types you added to the entry's `MimeType` line; it never creates desktop metadata that was not installed before. If the user opted into Strata's system file chooser, the update stops any running Strata portal backend so subsequent dialogs activate the newly installed build on demand without restarting the portal frontend. Package-managed installations are updated only by their system package manager.

For a per-user installation, prefer the [uninstaller](#uninstalling). To remove
it manually, first verify that `~/.local/bin/strata` is still the file manager.
Run `~/.local/bin/strata --uninstall-udiskie-unlock` if you opted into
encrypted-volume unlock, then:

```bash
rm -f ~/.local/bin/strata \
  ~/.local/share/applications/io.github.lgse.Strata.desktop \
  ~/.local/share/dbus-1/services/io.github.lgse.Strata.FileManager1.service \
  ~/.local/share/icons/hicolor/scalable/apps/io.github.lgse.Strata.svg
rm -rf ~/.local/share/strata/plugins
update-desktop-database ~/.local/share/applications 2>/dev/null || true
gtk-update-icon-cache -qtf ~/.local/share/icons/hicolor 2>/dev/null || true
```

User preferences and custom themes remain under the XDG configuration directories so an uninstall does not destroy personal settings.

## Usage and desktop integration

Launch Strata with an optional local directory:

```bash
strata                      # home directory
strata ~/Documents          # a specific directory
strata ~/Downloads/file.zip # show a file selected in its folder
strata --unlock-volume DEVICE  # unlock an encrypted volume
strata --install-udiskie-unlock   # install Strata as the udiskie unlock handler
strata --uninstall-udiskie-unlock # restore the previous udiskie configuration
strata --version            # print the installed version
```

A file argument, including an archive, opens its containing folder with the file
selected. It does not start extraction by itself; press <kbd>Enter</kbd> or
double-click the selected archive in Strata to extract it.

In the default map, useful shortcuts include <kbd>Ctrl</kbd>+<kbd>K</kbd> for recursive search, <kbd>Ctrl</kbd>+<kbd>L</kbd> for a path or URI, <kbd>Ctrl</kbd>+<kbd>F</kbd> to filter the current pane, <kbd>Ctrl</kbd>+<kbd>Z</kbd> to undo or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd> to redo the latest reversible file operation, <kbd>Space</kbd> for preview, <kbd>F2</kbd> to rename, and <kbd>Alt</kbd>+arrow keys for history and parent navigation.

Toggle [10xer mode](docs/10xer-mode.md) with <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> for Yazi-style navigation and footer prompts; press it again to return to the default map. In 10xer mode, <kbd>l</kbd>/<kbd>→</kbd> enters preview, <kbd>h</kbd> returns to the listing without closing it, and <kbd>i</kbd> toggles it.

In narrow or highly scaled windows, the file view takes priority: the preview shrinks, then hides when there is not enough room for both. Widening the window restores the preview and its session width automatically. Hidden previews pause playback and defer loading new selections; unchanged previews return without reloading the file.

**Copy path** copies a plain path for pasting into a file dialog or another app.
For example, `My Documents/report (1).pdf` keeps its spaces and parentheses.
Strata does not quote it for a shell. <kbd>Ctrl</kbd>+<kbd>L</kbd> accepts that
plain path and also a path copied from a terminal: quoted, backslash-escaped, or
as a `file://` URI.

### Desktop entry

Every release archive ships `io.github.lgse.Strata.desktop` and the Strata application icon `io.github.lgse.Strata.svg`. Install both to give Strata a per-user launcher with its own icon in launchers, docks, task switchers, and window overviews, and optionally make Strata the default directory handler:

```bash
cd ~/Downloads/"${archive%.tar.gz}"
install -Dm644 io.github.lgse.Strata.svg \
  ~/.local/share/icons/hicolor/scalable/apps/io.github.lgse.Strata.svg
install -d ~/.local/share/applications
sed "s|^Exec=strata |Exec=$HOME/.local/bin/strata |" io.github.lgse.Strata.desktop \
  > ~/.local/share/applications/io.github.lgse.Strata.desktop
update-desktop-database ~/.local/share/applications
gtk-update-icon-cache -qtf ~/.local/share/icons/hicolor 2>/dev/null || true
xdg-mime default io.github.lgse.Strata.desktop inode/directory
xdg-mime query default inode/directory
```

The final command should print `io.github.lgse.Strata.desktop`. The desktop entry's filename matches the `io.github.lgse.Strata` application ID that Strata's windows report, so desktop shells match a running window to this entry and draw its `Icon` value. Log out and back in if a shell caches launcher icons.

The entry also advertises the archive types Strata extracts: ZIP, 7z, RAR, TAR, gzip, bzip2, xz and zstd, including their compressed TAR variants. Your desktop may pick Strata for an archive type that has no default application yet. To make Strata open those archives from other applications in any case, set it as their default:

```bash
for mime in application/zip application/x-7z-compressed application/vnd.rar \
  application/x-tar application/x-compressed-tar application/gzip \
  application/x-bzip2-compressed-tar application/x-bzip2 application/x-bzip1-compressed-tar \
  application/x-xz-compressed-tar application/x-xz application/x-zstd-compressed-tar application/zstd; do
  xdg-mime default io.github.lgse.Strata.desktop "$mime"
done
```

In-app updates refresh the desktop entry and keep any MIME types you added to its `MimeType` line.

When building from source, `mise run install-local` installs the binary, bundled plugins, icon, and desktop entry in the same locations, and `mise run uninstall-local` removes them.

### "Open file location" from other applications

Browsers and GTK/GNOME applications reveal a file by calling the `org.freedesktop.FileManager1` D-Bus interface instead of consulting the `inode/directory` association. The interactive installer offers this separately; for unattended installation, pass `--with-file-manager`. Folder association enables it automatically.

For a source installation, enable Strata as the per-user activatable provider explicitly:

```bash
mise run install-file-manager
```

For an AUR or COPR package, copy its inactive service template into your per-user service directory:

```bash
install -Dm644 /usr/share/strata/io.github.lgse.Strata.FileManager1.service \
  ~/.local/share/dbus-1/services/io.github.lgse.Strata.FileManager1.service
```

For a release archive installation, install the included service manually instead:

```bash
cd ~/Downloads/"${archive%.tar.gz}"
install -d ~/.local/share/dbus-1/services
sed "s|^Exec=/usr/bin/strata |Exec=$HOME/.local/bin/strata |" \
  io.github.lgse.Strata.FileManager1.service \
  > ~/.local/share/dbus-1/services/io.github.lgse.Strata.FileManager1.service
```

A per-user provider takes precedence over system providers shipped by other file managers. Before enabling Strata manually, remove any other per-user service whose `Name` is `org.freedesktop.FileManager1`; two providers for the same name in one service directory are chosen arbitrarily. If another file manager already owns the bus name, exit it before testing. Use `mise run uninstall-file-manager` for a source installation, or remove the per-user service file, to disable Strata again.

Strata then answers `ShowFolders`, `ShowItems`, and `ShowItemProperties`, opening the directory that holds the named items with those items selected:

```bash
busctl --user call org.freedesktop.FileManager1 /org/freedesktop/FileManager1 \
  org.freedesktop.FileManager1 ShowItems ass 1 "file://$HOME/Downloads" ""
```

### Make Strata the Omarchy file manager

The XDG association above handles folders opened by applications. On current Lua-based Omarchy releases, also override the stock Nautilus shortcuts in `~/.config/hypr/bindings.lua` so Omarchy launches Strata directly.

First inspect the active bindings and back up your user configuration:

```bash
omarchy menu keybindings --print | grep -i "file manager"
cp ~/.config/hypr/bindings.lua ~/.config/hypr/bindings.lua.bak.$(date +%s)
```

Append these overrides to `~/.config/hypr/bindings.lua`:

```lua
-- Use Strata instead of Nautilus for Omarchy's file-manager shortcuts.
hl.unbind("SUPER + SHIFT + F")
hl.unbind("SUPER + ALT + SHIFT + F")
o.bind("SUPER + SHIFT + F", "File manager", { launch = "strata" })
o.bind("SUPER + ALT + SHIFT + F", "File manager (cwd)",
  "uwsm-app -- strata \"$(omarchy-cmd-terminal-cwd)\"")
```

The stock shortcut is <kbd>Super</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd>, not <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd>. To support the Ctrl chord too, first confirm that it is not assigned to another action, then optionally append:

```lua
o.bind("CTRL + SHIFT + F", "File manager", { launch = "strata" })
```

Apply and validate the configuration:

```bash
hyprctl reload
hyprctl configerrors
omarchy menu keybindings --print | grep -i "file manager"
```

`hyprctl configerrors` should produce no errors. These user overrides survive Omarchy updates; do not edit files under `/usr/share/omarchy/`.

### Unlock encrypted volumes on Omarchy

On Omarchy 3 or 4, the installer asks whether to use Strata for encrypted-volume unlock (default No). **Settings → General → Desktop integration** includes **Unlock encrypted volumes**. Choose **Use Strata** so plugging in an encrypted drive opens Strata's password prompt instead of udiskie's dialog. **Restore default** returns udiskie to its previous configuration. When this version of Strata or a later one made the setup and udiskie's settings have not changed since, it puts back the original file byte for byte, comments and formatting included; otherwise it keeps your later changes and removes only Strata's.

On generic Arch, the installer offers the same step only when `udiskie` is already on `PATH`. Restore there with `strata --uninstall-udiskie-unlock`; Settings for this row stays Omarchy-only.

The same setup is available unattended:

```bash
strata --install-udiskie-unlock
strata --uninstall-udiskie-unlock
```

This edits `~/.config/udiskie/config.yml` and records restore state in `~/.local/share/strata/udiskie-install/state.toml`. It is not a saved Strata preference. The Settings row appears only when Omarchy is detected and `udiskie` is on your `PATH`; the CLI flags are unattended and are not Omarchy-gated. Unattended installer opt-in is `--with-udiskie-unlock`.

### Connecting phones

Strata discovers and mounts phones through GIO/GVfs. The required phone backends
are optional and are not installed by `install.sh`. On Arch Linux or Omarchy,
install only the support you need:

```bash
# iPhone or iPad app documents (AFC):
sudo pacman -S --needed gvfs-afc usbmuxd
# Camera/PTP photo access, including compatible iPhones:
sudo pacman -S --needed gvfs-gphoto2
# Android (MTP):
sudo pacman -S --needed gvfs-mtp
```

Other distributions need equivalent GVfs AFC, gphoto2/PTP, or MTP backends;
package names vary.

- **iPhone/iPad:** unlock the device, connect it with a USB data cable, and accept
  **Trust This Computer** (enter the device passcode if requested). AFC can expose
  an app document-sharing view containing folders named after apps; this is not
  the photo library. For photos, install the gphoto2 backend and look for a
  separate camera/device entry with **DCIM**, if exposed by the phone. Accept any
  photo-access prompt. Photos stored only in iCloud may not be available over USB.
  Access depends on the iOS version and backend support; iOS does not expose
  unrestricted internal storage.
- **Android:** unlock the device, connect it with a USB data cable, and select
  **File transfer / Android Auto** or **MTP** in its USB preferences rather than
  charging-only mode. Accept any file-access prompt. Only storage exposed by the
  phone is available, not protected system files or private app data.

  On KDE Plasma, KDE's own MTP service (from `kio-extras`, used by Dolphin and the
  device notifier) competes with `gvfs-mtp` for the phone. Whichever claims it
  first wins: the other sees the phone with no storage, so Strata shows an empty
  volume, or Dolphin asks you to unlock the phone and tap **Allow**. To give the
  phone to Strata, unplug it, run `pkill -x kiod6` (`kiod5` on Plasma 5), and
  plug it back in unlocked. KDE restarts the service whenever a KDE app needs
  it, so repeat this if you used Dolphin before connecting the phone.
  **Settings → Diagnostics** warns when both are installed.

After installing a backend, fully quit Strata (all windows) and reopen it.
Reconnect the unlocked phone if necessary, then click its entry under **Devices**.
The camera/PTP entry opens a single **Photos** view: files appear progressively
from storage/date folders, prioritizing newer date-folder names, without requiring
you to open each folder. The backend may finish a folder's metadata before
returning its first batch. This is
a virtual listing of JPEG, HEIC/HEIF, MOV, MP4, and recognized camera RAW files,
not a reorganization of the phone. Sidecars such as `.AAE` and other formats are
hidden only from this Photos view; their originals remain untouched and visible
in normal folder browsing. Duplicate filenames remain
separate files with their original locations; use **Copy path** or **Properties**
to distinguish their sources. Preview, copy, and delete act on those originals.
This is the USB-exposed collection, not iOS's Albums hierarchy. The current
backend does not provide album membership for a reliable Albums/Camera Roll split.

Camera batches yield to interface input and redraws. In List view, file-type
grouping is applied after discovery finishes; the saved grouping setting is
preserved while the live listing stays ungrouped.

Discovery reads metadata, not every photo's contents. It skips symlinks, avoids
revisiting discovered directories, and preserves hidden-file filtering. Photos
keeps loading in batches until the whole exposed library is indexed, you navigate
away or refresh, or the device reports an error. There is no overall scan
deadline or fixed file, folder, or nesting limit. Refresh to rescan after a
phone-side change; not every device supports live change notifications.

Android MTP and iPhone app-document/AFC entries retain normal folder browsing.
For Android, open **Internal storage** (the label varies by device).

Still photos (including HEIC) and MOV/MP4 videos can use the preview pane or
<kbd>Space</kbd> quick preview directly from the phone, without a manual copy.
Strata first downloads a private temporary input for sandboxed decoding: up to
64 MiB in 30 seconds for images or 256 MiB in 60 seconds for videos, with at most
four staged inputs per process. Video playback waits for that download, then
reuses it for seeking and resizing. Closing or changing the preview cancels the
request; temporary files are removed after the player and its workers release
them. Remote PDFs, animated GIFs, audio, and other video formats still need a
local copy for preview. HEIC decoding requires an installed HEIC-capable image
decoder, such as ImageMagick with libheif. Camera/PTP thumbnails use small previews
provided by the camera, with bounded retrieval and sandboxed decoding; if the
camera cannot supply a thumbnail, Strata keeps the file icon instead of downloading
the original. Camera thumbnails are cached only in memory. See
[Remote previews](docs/preview-sandbox.md#remote-still-image-previews)
for cleanup, caching, and sandbox details.

If the phone is missing, check the backend package, try another data cable or USB
port, and confirm the trust/file-transfer setting. On Arch/Omarchy, `lsusb` (from
`usbutils`) can confirm USB detection, but detection alone does not establish file
access. For iPhone/iPad, also check `systemctl status usbmuxd.service` while the
phone is connected. If the newly installed backend still is not discovered after
restarting Strata, log out and back in to refresh the desktop's GVfs services.

#### iPhone appears but photo storage is empty

Some recent iPhones can expose an empty camera/PTP store with libgphoto2 2.5.34,
even when unlocked, trusted, and holding locally stored photos. This is a known
[upstream libgphoto2 issue](https://github.com/gphoto/libgphoto2/issues/1254), not
necessarily an empty photo library or a Strata display problem. The backend
mishandles the folder-parent information returned by these devices.

A read-only test with an iPhone reporting iOS 26.6.1 reproduced the problem:
unmodified libgphoto2 2.5.34 listed **0 folders**, while the same version with
[upstream fix `9f5d4f9`](https://github.com/gphoto/libgphoto2/commit/9f5d4f9ca0a7f58bac7987180a48154ea07c090f)
listed **117 folders**. Both builds were temporary, with their actual library
loading verified; no photos were downloaded or modified. This confirms folder
listing with the fix on that device, not complete transfer or Strata GUI coverage.

Use a distribution libgphoto2 update or backport containing that fix when
available. Merely reinstalling `gvfs-gphoto2` or restarting Strata will not fix an
affected libgphoto2 build. Strata's GVfs camera backend must load the corrected
library; setting library paths only for Strata may not affect the separately
launched GVfs process. This documentation change does **not** bundle or install
the fix. Avoid replacing system libraries manually; any locally built workaround
should be isolated and reversible.

### Network shares

Press <kbd>Ctrl</kbd>+<kbd>L</kbd>, enter an address such as `smb://server/share` or `sftp://user@host:2222/path`, and press <kbd>Enter</kbd>. Strata uses GIO/GVfs and prompts for credentials when required. Remote protocols need their GVfs backend installed; distributions split these up differently, so check yours for the SMB backend (`gvfs-smb` on Arch) and the SFTP backend (part of `gvfs` on Arch, `gvfs-backends` on Debian and Ubuntu).

**Network** in the sidebar lists the servers you are connected to and the ones you connected to most recently, above the devices it finds on your network. **Connect to server…**, in its context menu, lists the recent ones too; see [Connected and recent servers](docs/network-discovery.md#connected-and-recent-servers).

Open folders on network shares, including these, are checked every few seconds while a window shows them, and re-read when another computer changed them; see [Changes made elsewhere](docs/filesystem-compatibility.md#changes-made-elsewhere).

**Network** in the sidebar lists devices that advertise themselves. Finding them needs GVfs's DNS-SD backend (`gvfs-dnssd` on Arch, `gvfs-backends` on Debian and Ubuntu) and a running Avahi service; when nothing is listed, Strata says which one is missing. See [docs/network-discovery.md](docs/network-discovery.md).

SFTP accepts password and SSH-key authentication. Encrypted keys can be unlocked in your SSH agent; if GVfs asks Strata for a key passphrase or host-key decision, Strata presents the request without deciding for you. See [docs/remote-sftp.md](docs/remote-sftp.md), which also documents `scripts/sftp-fixture.sh`, a disposable OpenSSH server for testing.

Plain `ftp://` and `dav://` connections send passwords and files unencrypted, so Strata asks before the first connection to each server in a session. `ftps://` and `davs://` keep full certificate checks, and Strata never accepts an unverified certificate for you. See [docs/remote-ftp-webdav.md](docs/remote-ftp-webdav.md), which also documents `scripts/ftp-webdav-fixture.py`, disposable servers for testing all four.

Copies to and from a server never leave part of a file under its real name, and Replace keeps the original until the new file is in place. See [docs/remote-file-operations.md](docs/remote-file-operations.md) for what is offered on each kind of server, and for `scripts/smb-fixture.sh` and `scripts/test-remote.py`, which test all of them.

## Custom actions and script authoring

Use **Settings → Actions → New action…** to create an action, or ask a coding
agent to create the files below. **Script → Library** supplies editable Python
and Bash recipes, sets their runtime, file filters, and **Whole selection / Per
item** mode, and never saves or executes them merely by selecting them.

For Python and Bash, the Script tab reports whether the interpreter can be found.
Python uses the script's shebang, or `python3` when there is none. Availability is checked
automatically when the dialog opens; reopen it after installing a runtime.
Bash and Command do not need Python. This checks
executable availability, **not** script syntax, safety, or dependencies such as
ImageMagick, FFmpeg, or ExifTool.

### Files and manifest

Actions are ordinary, user-owned folders under
`${XDG_CONFIG_HOME:-$HOME/.config}/strata/actions/`:

```text
strata/actions/log-selection/
├── action.toml
└── main.py
```

The folder name and manifest `id` must match. Use a new lowercase kebab-case id;
do not overwrite an existing action. Create directories with mode `0700` and
manifest/script files with mode `0600`. Entry points are regular files with plain
filenames, not symlinks or paths. Scripts need no executable bit: Strata invokes
the interpreter. Command actions have only a manifest. Import/export transfers
the manifest and declared entrypoint, not arbitrary helper files.

Example `action.toml`:

```toml
schema_version = 1
id = "log-selection"
name = "Log selected paths"
description = "Print the selection without modifying files"
icon = "terminal"
enabled = false
menu = "submenu"

[when]
kinds = ["file"]
min_items = 1

[run]
runtime = "python"
entrypoint = "main.py"
mode = "whole-selection"
on_error = "continue"
working_directory = "parent"
confirm = true
```

Keep generated actions disabled until the user reviews them. After hand-writing
files, restart Strata to reload them, then review/enable the action in Settings.
All selected entries must match the filters. Scripts are trusted local programs
with the user's permissions—**not sandboxed**.

### Python context

Put this in `main.py`; the helper is supplied by Strata at invocation time, with
no pip installation or copied helper module:

```python
#!/usr/bin/env python3
from pathlib import Path
from strata_actions import context

ctx = context()
for index, path in enumerate(ctx.paths, start=1):
    ctx.log(f"{index}: {Path(path).name}")
    ctx.progress(index, ctx.count, "Logging selected files")
```

- `ctx.paths`: absolute paths for this invocation; `ctx.paths_bytes()` preserves
  native filename bytes. `ctx.count` is their count, **not** the total per-item job
  size; `ctx.single` is the sole path or `None`.
- `ctx.position` / `ctx.total`: 1-based job position and job size in **Per item**
  mode, otherwise `None`. Whole-selection scripts enumerate `ctx.paths` themselves.
- `ctx.parent`: invoking folder. `ctx.directory`: stored action folder.
  `ctx.run_directory`: private temporary scratch, removed after the invocation.
- `ctx.log()`, `ctx.progress(processed, total=None, message=None)`, and
  `ctx.output(absolute_path)` report to Jobs. `output()` only reports a location;
  the script must create it. Import `require_tool(name)` from `strata_actions` to
  explain missing dependencies.

See the complete maintained [`context()` reference](data/actions/context-api.txt)
for identity, metadata, mode/source, and tool lookup. The **Batch rename** and
**Lowercase file names** recipes additionally pass a per-file naming context to
`new_name(context)`; its `filename` and 1-based `index` are recipe-specific, and
`context.batch` exposes the general Strata context.

### Bash and commands

For a Bash script, replace the manifest's `[run]` section with
`runtime = "bash"`, `entrypoint = "run.sh"`, and `mode = "whole-selection"`.
Example `run.sh`:

```bash
#!/usr/bin/env bash
set -euo pipefail
while IFS= read -r -d '' path; do
    printf 'Selected: %q\n' "$path"
done < "$STRATA_ACTION_PATHS"
```

`STRATA_ACTION_PATHS` is the **name of a file containing NUL-delimited paths**,
not a whitespace-separated list. Always quote paths; never use `for path in
$(cat ...)` or `eval`. `STRATA_ACTION_COUNT` is invocation-local;
`STRATA_ACTION_POSITION` is the 1-based per-item position. The invoking folder is
stored byte-exactly in the file named by `STRATA_ACTION_PARENT`. See the
[environment and progress protocol](docs/custom-actions.md#how-an-invocation-runs)
for context JSON, scratch paths, and progress reporting without Python.

For an installed executable, replace `[run]` with this—no script file:

```toml
[run]
runtime = "command"
program = "sha256sum"
args = ["--", "{paths}"]
mode = "whole-selection"
```

Programs receive direct argv, not shell source: pipes, redirection, `$VARIABLE`,
and globbing are not expanded. `{paths}` supplies separate arguments in whole
selection mode; `{path}` is for per-item mode; `{parent}` is the invoking folder.
Tokens must occupy an entire argument. Use Bash if shell syntax is needed.

**Choose the mode deliberately:** whole selection runs once with all paths;
per item runs once for each path, with Continue/Stop controlling subsequent
failures. Rename/lowercase/count-lines recipes use whole selection; conversions,
checksums, and EXIF stripping use per item. Library selections apply these modes
automatically, including when replacing a recipe from the other mode.

**Agent handoff checklist:** choose a fresh id, write the matching manifest and
entrypoint, declare required tools, preserve originals/refuse overwrites, and
keep the action disabled for review. Test on disposable copies through Strata's
context menu, then inspect Jobs output. Exit `0` means success; nonzero means
failure. Cancelling stops remaining work but does not undo filesystem changes.
The [full custom-actions guide](docs/custom-actions.md) documents validation,
matching rules, storage, examples, and limitations.

## Plugins and plugin development

Strata supports sandboxed [Luau](https://luau.org/) (`.luau`) plugins for **file previews**, **directory & item annotations**, and **sidebar sections**. Every plugin runs in an isolated background Luau VM with strict memory (32 MiB), CPU/wall-clock, and capability limits, and any external CLI tools run jailed inside `bwrap`.

Bundled first-party plugins are all off until you turn them on: **Git Status**, and preview plugins for **Fonts**, **X.509 certificates**, **Hex Inspector**, and **SQLite databases** — all configurable live in **Settings → Plugins**.

User plugins live in `~/.config/strata/plugins/<plugin-id>/` and hot-reload automatically whenever you save `manifest.toml` or any `.luau` file:

- **[Plugins overview & bundled catalog](docs/plugins/README.md)** — discovery paths, Settings management, editor tooling (`types/strata.d.luau`), and how plugins compare to custom actions.
- **[Plugin walkthrough](docs/plugins/walkthrough.md)** — step-by-step tutorial building a working `.luau` plugin from scratch (Tier 1 preview → live settings → Tier 2 interactive panel with `Ctrl+F` search and 2D canvas → annotations, sidebar, and sandboxed CLI recipes).
- **[Luau plugin reference guide](docs/plugins/reference.md)** — complete specification for `manifest.toml`, lifecycle hooks, `ui.*` & `ui.draw.*`, semantic color tokens, `strata.*` host APIs, and sandbox limits.

## Theming

Open **Settings → Appearance** from the gear menu or with <kbd>Ctrl</kbd>+<kbd>,</kbd>. Theme changes apply immediately across the interface.

Use **Search settings** to filter options across pages and navigate to the closest match, including keywords such as “font size.” In compact windows, the magnifying-glass button opens the search field. Clear the query or press <kbd>Esc</kbd> in the field to restore all settings.

![Strata Appearance settings showing theme following options, the current theme, and the searchable theme library](docs/assets/strata-themes.png)

### Follow system light/dark mode

Turn on **Follow system light/dark mode** under **Settings → Appearance** to have Strata switch between the light and dark versions of your chosen Strata theme when your desktop switches between light and dark mode. Only the light/dark preference is followed; Strata keeps its own theme palettes and does not adopt the desktop's widget theme, icons, or accent color. Choose either version of a paired theme in the library to change the theme family without turning the switch off. Themes without a light/dark partner keep the same palette in both modes.

Strata reads the desktop light/dark preference from `org.freedesktop.portal.Settings` (`org.freedesktop.appearance`, `color-scheme`). The portal uses `1` for dark, `2` for light, and `0` for no preference. This supports KDE and Flatpak. When the portal reports no preference or is unavailable, Strata follows GNOME's `org.gnome.desktop.interface` `color-scheme` key; `prefer-dark` selects dark and `default`, `prefer-light`, and unexpected values select light. When the switch is on, Strata waits up to 500 ms for the first portal result before applying its initial palette. It uses the GSettings result (or light) only after a portal failure, no preference, or timeout; after a timeout it updates when the portal reply arrives. The switch is hidden and a saved system selection is repaired only after neither source is available. **Follow system light/dark mode** and **Follow Omarchy** are exclusive; enabling either one turns the other off.

### Follow Omarchy Quattro

On **Omarchy Quattro**, turn on **Follow Omarchy** under **Settings → Appearance**. Strata maps the active Omarchy palette to its semantic colors, monitors the current theme, and updates live whenever Omarchy's theme changes.

This integration supports Omarchy Quattro only. The switch is hidden when Strata cannot find a valid Quattro current-theme state; legacy Omarchy theme layouts are not supported.

### Bundled themes

Choose a theme from the searchable, light/dark-filterable library under **Settings → Appearance**, including Tokyo Night (the default), Azure Glow, Catppuccin, Everforest, Rosé Pine, Gruvbox, Nord, Dracula, Solarized, Noctalia, and Omarchy Light. Selecting a bundled theme turns off Omarchy following and keeps that theme active across restarts. While **Follow system light/dark mode** is on, the selection instead changes the theme family Strata switches within.

### Custom themes

Select **Add a theme**, enter a name, and choose the semantic colors for the background, surfaces, text, accent, danger, muted and highlighted elements, borders, and dimmed text. Strata previews edits live and saves completed themes under **Your themes**.

Custom themes are stored as shareable TOML files in `~/.config/strata/themes/`. A selected theme is re-read when its file changes on disk, so a generator that rewrites it in place (for example a [matugen](https://github.com/InioX/matugen) template following the wallpaper) updates open windows without a restart. See [Themes](docs/themes.md) for the schema, file location, live updates, and Omarchy color mapping.

Corner roundness, density, text size, element glow, and surface transparency are configurable live under **Settings → Appearance**; see [Token overrides](docs/themes.md#token-overrides) for the status of `strata-kit`'s `overrides.toml` token-override support.

## Release channels

Strata defaults to the **Stable** channel: only final tagged releases are ever offered, and a Stable install never receives, sees, or is notified about a prerelease.

Strata checks for updates automatically by default: each time it starts, once its first window opens, and again when a window or **Settings → Updates** opens if no check has completed in the last 24 hours. Turning **Check for updates automatically** back on, or changing the channel, also runs a check. The check asks the update source for your installation: GitHub for release binaries and source builds, the AUR for AUR packages, the Omarchy package repository for Omarchy packages, or the local pacman sync database for other pacman packages. When a newer version is found, Strata also fetches that release's details from GitHub. Turning the switch off stops the automatic checks, discards the result of a check still running, hides any update notice already shown, and locks the channel. **Check now** still checks on demand, and the Updates page's release-notes card asks GitHub for the current version's notes when they are not already cached. Strata never downloads or installs an update of itself without your confirmation. If you installed [community plugins or integrations](docs/plugins/README.md#community-plugins), the same checks look for updates of those.

To try upcoming changes early, choose a channel in **Settings → Updates** (the channel is locked while automatic checks are off). **Preview** receives curated alpha, beta, and release-candidate builds but excludes nightlies. **Nightly** receives every recognised prerelease, including daily development builds. The update dialog and release notes always identify the exact build kind.

When a prerelease installation selects **Stable**, the Updates card immediately offers the newest stable release as the channel target—even when that requires a semantic downgrade—and labels the action **Return to stable**. Preview and Nightly selections use the same card for ordinary forward updates, so channel changes never create a separate competing rollback card.

To roll back or switch to a particular build, open **Install a specific release** in **Settings → Updates**. It lists the releases your channel offers, newest first, whether older or newer than the installed one: Stable lists stable releases, Preview adds alpha, beta, and release-candidate builds, and Nightly lists everything. Strata asks GitHub for the list only when the menu opens, and lists only releases with a signed update manifest for your architecture. Choosing one opens the same verified install dialog as an update. Package-managed installations do not show the list, since their package manager decides the version.

See [Releasing](docs/releasing.md) for the tag grammar these channels rely on and, for maintainers, how a release candidate is cut and promoted.

## Under the hood

### Why search stays fast

Strata walks and indexes the selected directory tree on a background thread, never on the UI thread. Results appear progressively during that walk. Names and relative paths are normalized once as index entries are created, and each query maintains only the best **100** fuzzy-ranked matches instead of sending an unbounded result set to the interface.

Each walk stops at the saved time and entry limits (10 s and 200,000 entries by default, each adjustable up to no limit) and reports partial results. Rapid keystrokes are coalesced to the newest query. During indexing, result publication is throttled to 50 ms intervals; the UI consumes those bounded updates on its own timed loop, keeping rendering aligned with responsive frame-sized work. Exact and contiguous matches, word/path boundaries, and names rank ahead of loose path subsequences.

The deliberate tradeoff: this is fast **filename and path** search, not file-content or metadata search.

### How previews contain untrusted parsers

Files shown while browsing are untrusted. Image, camera RAW, PDF, thumbnail, and media parsing therefore runs out of process through **Bubblewrap**, not inside the main Strata process. Each short-lived helper receives namespace isolation, a minimal read-only runtime, exactly one canonicalized input file, private output and temporary directories, no network, and no capabilities. Memory, CPU/wall time, input, file, and parent-side output limits bound the work.

Only media helpers may receive allowlisted GPU render devices, and only for accelerated decoding; image, PDF, and thumbnail helpers receive no device mounts. Images are normalized to bounded PNG images. Media arrives incrementally as validated raw RGBA frames and fixed-format PCM: Rune uploads video frames directly to the GPU and `rune::AudioOutput` streams raw audio via runtime-loaded PulseAudio/PipeWire or ALSA (with a silent clock fallback), without opening the original file or decoding a compressed clip in the UI process. Four media sessions per process, bounded queues, and paused-worker cleanup limit concurrent work. Cancellation or timeout kills the process group and Bubblewrap PID namespace, tearing down descendants. In a Flatpak, which cannot run Bubblewrap, Flatpak's own portal starts an equivalent sandbox. Missing isolation, crashes, malformed output, timeouts, and permission failures all fail closed to a normal icon or **Preview unavailable**—Strata never silently retries an untrusted native parser without the sandbox.

Plain-text and source previews are different: they stay in process because they do not invoke a native format parser, and reads are capped at 1 MiB. See [Preview sandbox](docs/preview-sandbox.md) for provider ordering, exact mounts, formats, and resource budgets. For settings that further reduce exposure, such as software-only video decoding, see [Hardened configuration](docs/hardened-configuration.md).

## Technical specifications

| Area | Details |
| --- | --- |
| Platform | 64-bit Linux with glibc 2.39+; designed for Omarchy and Wayland, with X11 support. |
| Release architectures | `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu` |
| UI and runtime | Rust 2024, [Rune](https://github.com/anomalyco/rune) (Vulkan rendering with CPU fallback and `rune::AudioOutput` Linux PCM audio), GIO/GLib, Rune's built-in syntax highlighting (`rune-highlights`), Darkline `reader-core` (sandboxed PDF rendering & text indexing), GDK Pixbuf (sandboxed image decoding), and Fontconfig |
| Filesystems | Native Linux paths (including non-UTF-8 names) and GIO/GVfs locations; remote protocol availability depends on installed GVfs backends |
| Preview boundary | Bubblewrap, or Flatpak's portal inside a Flatpak, is mandatory for native parser-backed previews; helpers have no network and fail closed. Plain text is read in process with a 1 MiB cap. |
| Optional preview tools | `ffmpegthumbnailer`/`ffmpeg` for video; ImageMagick, classic `dcraw`, and LibRaw `simple_dcraw` expand camera RAW support; `squashfs-tools` (`unsquashfs`) extracts icons embedded in AppImages |
| Hardware acceleration | Vulkan UI rendering with CPU fallback; media-only VA-API or Vulkan decoding with software fallback; GPU and codec support depend on host drivers |
| Scale targets | Virtualized browser models and bounded asynchronous updates are tested with deterministic directories up to 100,000 entries |
| Packaging | Dynamically linked release archive with a signed update manifest, SHA-256 digest, GitHub build-provenance attestation, and `SOURCE_COMMIT` |

## Development and documentation

Build requirements are the Rust toolchain pinned in `mise.toml`, a C toolchain, `pkg-config`, Fontconfig, Cairo, libxkbcommon, and GDK Pixbuf (for sandboxed image decoding). [mise](https://mise.jdx.dev) pins the Rust and script tooling locally (`mise install`). On Arch:

```bash
sudo pacman -S --needed base-devel bubblewrap cairo ffmpeg ffmpegthumbnailer fontconfig \
  gdk-pixbuf2 glib2 gvfs libxkbcommon
cargo build               # build the debug `strata` binary
cargo run                 # launch Strata
mise run install-local    # build an optimized release and install it for your user
mise run start-dev        # rebuild and restart as files change
mise run dev              # build and launch the main app once
mise run chooser-dev      # build and open an isolated Save chooser with choices
mise run check            # format, compile, Clippy, tests, and policy checks
```

`start-dev`, `dev`, and `chooser-dev` make unoptimized debug builds for development, which
scroll and load noticeably slower. Use `install-local` for everyday use. A debug build reports
its version with a `+debug` suffix in `strata --version` and in Settings → About.

### Building from source on older glibc systems

The release binaries are built on Ubuntu 24.04, so they need glibc **2.39 or newer**. A
source build uses the glibc of the system it is built on instead. For example, on
Ubuntu 22.04 or Pop!_OS 22.04, which ship glibc 2.35:

```bash
sudo apt update
sudo apt install build-essential curl git pkg-config libcairo2-dev \
  libfontconfig1-dev libgdk-pixbuf-2.0-dev libglib2.0-dev libxkbcommon-dev \
  bubblewrap ffmpeg ffmpegthumbnailer gvfs-backends libxkbcommon-x11-0
curl https://mise.run | sh               # installs mise in ~/.local/bin
export PATH="$HOME/.local/bin:$PATH"
git clone https://github.com/lgse/strata.git
cd strata
mise install                             # the Rust toolchain pinned in mise.toml
mise run install-local
strata --version
```

`install-local` puts `strata` in `~/.local/bin` and its bundled plugins, icon, and desktop
entry under `~/.local/share`. To update, run `git pull --ff-only` and
`mise run install-local` again in the checkout: the in-app updater only installs the
release binaries, which these systems cannot run.

The preview sandbox needs bubblewrap 0.7.0 or newer. Ubuntu 22.04 packages 0.6.1, so image,
PDF, and media previews and thumbnails show **Preview unavailable** there until
`/usr/bin/bwrap` is a newer version.

### Builds without RAR support (and minimal builds)

The default `rar` Cargo feature embeds RARLAB's non-free UnRAR implementation.
Official releases and AUR builds retain RAR extraction and CBR cover previews.
Packagers who cannot distribute UnRAR can exclude it while keeping online features,
rich previews, and plugins with:

```bash
cargo build --locked --release --no-default-features --features free
```

This build does not compile or link `unrar` or `unrar_sys`. RAR files are not
offered for extraction, and CBR cover previews report that RAR support is disabled.
ZIP, 7z, TAR, CBZ, and EPUB support is unchanged. Use `--features rar` to opt back
in; `--all-features` also enables UnRAR. To omit online networking (`ureq`), rich
document/media preview parsers (including `rune/media` audio output), and the Luau
plugin runtime (`mlua`) while keeping portable display/renderer backends (`x11`,
`kde-blur`, `cpu-boot`), build with `--no-default-features --features platform-all`.
For a bare Wayland-only build, pass `--no-default-features` alone (or any subset of
`online`, `previews`, `plugins`, `rar`, `x11`, `kde-blur`, `cpu-boot`). The source
lockfile and license notices still describe the optional dependencies; they do not
mean they are linked into a feature-disabled binary. See
[third-party notices](THIRD_PARTY_LICENSES.md#unrar).

### Builds without the in-app updater

Distributions that ship Strata updates through their own packages build with
`STRATA_UPDATER=disabled`, which removes update checks, installs, and the
Updates settings page. See [distribution packaging](docs/packaging.md#building-without-the-in-app-updater).

### Builds with package-provided integrations

Store-based packages such as Nix build with `STRATA_INTEGRATIONS=package`, which
turns off the runtime installers for the file chooser portal, the FileManager1
service, the Omarchy shortcuts, and the udiskie unlock hook so the package can
ship those files itself. See [distribution packaging](docs/packaging.md#building-with-package-provided-integrations).

Start with [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request. Deeper references:

- [UI style guide](docs/ui-style-guide.md)
- [Keyboard navigation](docs/keyboard-navigation.md)
- [Keymap](docs/keymap.md)
- [Preview panel and column layout](docs/preview-panel-layout.md)
- [10xer mode](docs/10xer-mode.md)
- [Architecture principles](docs/architecture.md)
- [Filesystem compatibility](docs/filesystem-compatibility.md)
- [Administrator access](docs/administrator-access.md)
- [Preview sandbox](docs/preview-sandbox.md)
- [Hardened configuration](docs/hardened-configuration.md)
- [Performance baseline](docs/performance-baseline.md)
- [Custom actions](docs/custom-actions.md)
- [Plugins and plugin development](docs/plugins/README.md) ([Walkthrough](docs/plugins/walkthrough.md) · [Reference guide](docs/plugins/reference.md))
- [External file providers and bundled integrations](docs/file-providers.md)
- [Themes and Omarchy integration](docs/themes.md)
- [Unsafe code policy](docs/unsafe-code.md)
- [Releasing](docs/releasing.md)

## Contributors

<a href="https://github.com/lgse/strata/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=lgse/strata" alt="Avatars of Strata contributors linked to the contributors graph">
</a>

This image is generated from GitHub contribution data so new contributors appear without a manual README update. Thank you to everyone who reports issues, improves the documentation, tests releases, and contributes code.

## License

Strata is free software licensed under the **[MIT License](LICENSE)**. Bundled fonts, icons, and other third-party components retain their own notices in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).
