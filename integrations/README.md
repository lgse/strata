# Bundled integrations

Strata bundles no integrations at the moment. KDE Connect and LocalSend, which came
with Strata up to 1.5.0, are in [lgse/strata-extras](https://github.com/lgse/strata-extras).

Integrations are [external file providers](../docs/file-providers.md) that stay off
until a user installs them from **Settings → Integrations**. Each subdirectory here
is one that ships with Strata. Strata embeds the
directory at build time, so adding an integration needs no packaging change; the
Settings page copies it into `~/.config/strata/providers/<id>/` on install and
removes it on request.

Providers run with the user's permissions, outside any sandbox. Review every
contribution as you would a program the user is asked to run.

Integrations that do not need to ship with Strata belong in
[lgse/strata-extras](https://github.com/lgse/strata-extras), which uses the same
layout. Users install them from the
[community list](../docs/plugins/README.md#community-plugins).

## Layout

```text
integrations/
  kdeconnect/
    catalog.toml       required: the catalog entry
    provider.py        the program Strata starts; named by `entry`
    locales/           translations of the catalog entry, one <language>.json each
    messages.json      the provider's own translations, if any
    logo.png           optional artwork declared under [icons]
    README.md          documentation; not installed
    tests/             the provider's tests; not installed
```

Every regular file in the directory and in `locales/` except `README.md` is
installed, so keep fixtures and tests under `tests/`. A symbolic link among them is refused.
Directories starting with `.` or `_` are ignored. Strata writes `provider.json`
and `catalog-install.json` itself; do not ship them.

## catalog.toml

```toml
schema_version = 1
id = "kdeconnect"                 # the directory name, a slug
version = "1.0.0"                 # optional; MAJOR.MINOR.PATCH, see below
protocol = 1                      # optional; the provider protocol it speaks, 1 by default
min_strata = "1.6.0"              # optional; the oldest Strata release it works with
name = "KDE Connect"              # at most 64 bytes
description = "Send files to paired phones and computers from the Send to… menu."
category = "devices"              # cloud | devices | version-control | other
maintainer = "github-username"    # answers issues; not shown in Strata
runtime = "python3"               # interpreter basename, resolved on install
entry = "provider.py"             # started as [runtime, entry]
icon = "logo"                     # optional; drawn beside the menu heading

[icons]
logo = "logo.png"                 # PNG, at most 256×256 and 64 KiB

[[requirements]]
command = "kdeconnect-cli"        # looked up in trusted system directories
packages = { pacman = "kdeconnect", apt = "kdeconnect", dnf = "kde-connect", zypper = "kdeconnect-kde" }

[[requirements]]
module = "gi"                     # top-level; asked of the interpreter, never imported
packages = { pacman = "python-gobject", apt = "python3-gi", dnf = "python3-gobject", zypper = "python3-gobject" }

[[requirements]]
command = "localsend"
alternatives = ["localsend_app"]  # up to four other names for the same program
```

A command is found when one of its names sits in a trusted system directory
(`/usr/bin`, `/bin` and the NixOS profile directories). Its real path must lie
under one of those directories or a Nix or Guix store, or be owned by root, with
every directory above it, none writable by group or others, as with programs
that packages install under `/opt` or `/usr/lib` and link into `/usr/bin`. A
provider that runs the command should resolve it the same way; the
[LocalSend provider](https://github.com/lgse/strata-extras/blob/main/integrations/localsend/provider.py)
shows how.

`name` and `description` are written in English here and translated in the
entry's own `locales/<language>.json`, a flat map from the English text to the
translation:

```json
{
  "Send files to paired phones and computers from the Send to… menu.": "Dateien über das Menü „Senden an…“ an gekoppelte Telefone und Computer senden."
}
```

Name each file by language tag, as in `de.json` or `pt-BR.json`. A file is at
most 64 KiB and an entry has at most 64 of them; one that is not such a map is
an error. A translated name is plain text of at most 256 bytes and a translated
description of at most 1600. A name that stays the same in every language can
be left out. Bundled entries translate their
description into every language Strata has (see
[Internationalization](../docs/internationalization.md)); elsewhere a missing
language shows the English. Messages the provider itself returns stay with the
provider; follow the system locale as the protocol documentation describes.

The Settings page shows each requirement with the install command for the
detected distribution, which the user can copy or run in a terminal, so list
the packages for all four managers when they exist. The runtime is checked automatically; declare it only to attach
packages.

Strata records a content hash of the installed files. When the bundled files
change in a release, installed copies show **Update available**; the user
chooses when to update, and local edits are detected before anything is
replaced. The hash decides that, not `version`, which is there for people to read
and for catalogs outside this repository to compare.

### Compatibility

`version` and `min_strata` are `MAJOR.MINOR.PATCH`, optionally followed by
`-alpha.N`, `-beta.N` or `-rc.N`. Name the prerelease in `min_strata` when the
entry already works with it: `1.6.0-beta.1` is older than `1.6.0`. A nightly
cannot be named, and is older than every alpha, beta and release candidate of
its version. A build from source that was not given `STRATA_RELEASE_TAG` has no
release version and satisfies any `min_strata`.

Strata lists an entry that needs a newer `protocol` or `min_strata` but does not
install it, and offers no update to it when an older copy is installed.
Unknown top-level keys are an error in an entry this Strata supports and are
ignored in one it does not. Strata 1.5 and older reject all three keys, so an
entry that must also load there from `STRATA_INTEGRATION_CATALOG` has to leave
them out.

## Policy

- **Maintainer.** Every entry names a GitHub user who answers issues about it.
  When an integration breaks and nobody fixes it within a release cycle, it is
  marked unmaintained in its description and removed in the following release.
- **Working on Linux.** An entry needs a working local client, daemon or API
  on Linux before it is listed. Candidates without one belong in an issue.
- **Protocol first.** Use the documented provider protocol only. Do not inspect
  file contents to draw menus or badges, and keep selected paths out of logs.
- **Tests.** Keep unit tests under `tests/`, runnable with the interpreter the
  entry names from the integration directory (`python3 -m unittest discover -s
  tests`), or for every entry with `python3 scripts/integration_tests.py`. List
  Ubuntu packages the tests need in `tests/apt-packages.txt`. They run in the
  `Integrations` workflow when files under `integrations/` change. The
  Rust suite checks that every bundled entry parses and stays within the
  manifest bounds; `./scripts/test-headless.py integrations` covers the
  Settings page.
- **No network at review time.** Reviewers run the provider against a mock or
  local service, such as one on a private D-Bus daemon.

## Developing an entry

Point Strata at a checkout instead of the bundled catalog while iterating:

```bash
STRATA_INTEGRATION_CATALOG=integrations cargo run
```

Settings → Integrations then lists the directory's entries. Install from there
and exercise the provider through the context menu; **Refresh** reloads the
running providers after you edit the installed copy.

`strata --check-integration` validates entries with the same rules, without
opening a window, and prints `DIRECTORY: ok` or the problem. It exits non-zero
when any entry fails; `--json` prints `[{"path", "ok", "problems"}]` for CI:

```bash
strata --check-integration integrations/*/
```
