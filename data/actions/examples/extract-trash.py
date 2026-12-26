# SPDX-License-Identifier: MIT

from pathlib import Path
import shutil
import subprocess
import tarfile
import zipfile

from strata_actions import context, require_tool

SUFFIXES = (".tar.gz", ".tar.bz2", ".tar.xz", ".tgz", ".tbz2", ".txz", ".tar", ".zip")


def new_folder(source):
    """Create a folder named after the archive; existing names are never reused."""
    name = source.name
    for suffix in SUFFIXES:
        if name.lower().endswith(suffix) and len(name) > len(suffix):
            name = name[: -len(suffix)]
            break
    for attempt in range(1, 1000):
        folder = source.parent / (name if attempt == 1 else f"{name} ({attempt})")
        try:
            folder.mkdir()
            return folder
        except FileExistsError:
            continue
    raise FileExistsError(f"No free folder name for {source}")


def extract(source, folder):
    if zipfile.is_zipfile(source):
        # zipfile drops absolute and ".." members and never creates symlinks.
        with zipfile.ZipFile(source) as archive:
            archive.extractall(folder)
    elif tarfile.is_tarfile(source):
        if not hasattr(tarfile, "data_filter"):
            raise RuntimeError("Safe tar extraction needs Python 3.12 or a patched 3.8+")
        with tarfile.open(source) as archive:
            archive.extractall(folder, filter="data")
    else:
        raise ValueError(f"Not a zip or tar archive: {source}")


ctx = context()
gio = require_tool("gio")
for index, path in enumerate(ctx.paths, start=1):
    source = Path(path)
    if not source.is_file() or source.is_symlink():
        raise ValueError(f"Not a regular file: {source}")
    folder = new_folder(source)
    try:
        extract(source, folder)
    except BaseException:
        # Only this run created the folder, so a failed extract leaves no trace.
        shutil.rmtree(folder, ignore_errors=True)
        raise
    ctx.output(str(folder))
    ctx.log(f"Extracted {source} to {folder}")
    # The archive is only trashed after a complete extract, never deleted outright.
    subprocess.run([gio, "trash", "--", str(source)], check=True)
    ctx.log(f"Moved {source} to Trash")
    ctx.progress(index, ctx.count, "Extracting archives")
