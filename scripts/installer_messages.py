#!/usr/bin/env python3
"""Embed the shared rust-i18n installer catalogs in the standalone Bash scripts."""

import argparse
import json
import pathlib
import shlex

ROOT = pathlib.Path(__file__).resolve().parents[1]

# The standalone scripts share common messages but not each other's prompts.
TARGETS = (
    ("install.sh", "installer.", "INSTALLER_MESSAGES",
     "# installer-translations:start", "# installer-translations:end"),
    ("uninstall.sh", "uninstaller.", "UNINSTALLER_MESSAGES",
     "# uninstaller-translations:start", "# uninstaller-translations:end"),
)


def render(catalog: dict, prefix: str, array: str, start: str, end: str) -> str:
    messages = {
        key.split(".", 1)[1]: value
        for key, value in catalog.items()
        if key.startswith((prefix, "common."))
    }
    locales = list(next(iter(messages.values())))
    lines = [
        start,
        "# Generated from data/locales/installer.json by scripts/installer_messages.py.",
        f"declare -A {array}=()",
        'case "$(installer_locale)" in',
    ]
    for locale in locales:
        lines.append(f"  {locale}) {array}=(")
        for key, translations in messages.items():
            if set(translations) != set(locales):
                raise ValueError(f"Inconsistent locales for {key}")
            lines.append(f"    [{key}]={shlex.quote(translations[locale])}")
        lines.append("  ) ;;")
    lines.extend(["esac", end])
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="Update the scripts instead of checking them")
    args = parser.parse_args()
    catalog = json.loads((ROOT / "data/locales/installer.json").read_text(encoding="utf-8"))
    stale = []
    for name, prefix, array, start, end in TARGETS:
        path = ROOT / name
        source = path.read_text(encoding="utf-8")
        before, remainder = source.split(start, 1)
        _, after = remainder.split(end, 1)
        updated = before + render(catalog, prefix, array, start, end) + after
        if args.write:
            path.write_text(updated, encoding="utf-8")
        elif source != updated:
            stale.append(name)
    if stale:
        parser.exit(1, "Embedded translations are stale; run python3 scripts/installer_messages.py --write\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
