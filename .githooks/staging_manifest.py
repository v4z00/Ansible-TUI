"""Seal and verify the tracked Ansible TUI source and its executable modes."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
from tempfile import NamedTemporaryFile

MANIFEST = "SHA256SUMS.json"


def git(*args):
    return subprocess.check_output(["/usr/bin/git", *args])  # noqa: S603 - Fixed Git executable and argument vector.


def tracked_files(ref):
    if ref == ":index":
        records = git("ls-files", "--stage", "-z")
    else:
        commit = git("rev-parse", "--verify", "--end-of-options", ref + "^{commit}").decode().strip()
        records = git("ls-tree", "-r", "-z", commit)
    files = {}
    for entry in filter(None, records.split(b"\0")):
        fields, raw_path = entry.split(b"\t", 1)
        mode, second, third = fields.decode("ascii").split()
        path = raw_path.decode()
        if path in files or mode not in {"100644", "100755"}:
            raise ValueError(f"Unexpected tracked file or mode for {path}")
        if (ref == ":index" and third != "0") or (ref != ":index" and second != "blob"):
            raise ValueError(f"Unmerged or unexpected Git object for {path}")
        files[path] = (mode, second if ref == ":index" else third)
    return files


def manifest(tree):
    return {
        "schema": 1,
        "files": {
            name: {
                "sha256": hashlib.sha256(git("cat-file", "blob", oid)).hexdigest(),
                "mode": "0755" if mode == "100755" else "0644",
            }
            for name, (mode, oid) in sorted(tree.items())
            if name != MANIFEST
        },
    }


def write_index(data):
    path = Path(MANIFEST)
    if path.is_symlink():
        raise ValueError("Unexpected manifest symlink")
    with NamedTemporaryFile(mode="w", encoding="utf-8", dir=".", delete=False) as handle:
        temp = Path(handle.name)
        try:
            json.dump(data, handle, indent=2)
            handle.write("\n")
            handle.close()
            temp.chmod(0o644)
            temp.replace(path)
        finally:
            temp.unlink(missing_ok=True)
    git("add", "--", MANIFEST)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("write", "verify"))
    parser.add_argument("ref", nargs="?")
    args = parser.parse_args()
    if args.action == "write" and args.ref not in {None, ":index"}:
        parser.error("write only accepts the index")
    os.chdir(os.fsdecode(git("rev-parse", "--show-toplevel").rstrip(b"\n")))
    ref = args.ref or (":index" if args.action == "write" else "HEAD")
    try:
        tree = tracked_files(ref)
        data = manifest(tree)
        if args.action == "write":
            write_index(data)
        else:
            mode, oid = tree.get(MANIFEST, (None, None))
            if mode != "100644" or json.loads(git("cat-file", "blob", oid)) != data:
                raise ValueError("SHA-256 manifest does not match the tracked files")
    except (ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{error}\n")
    print(f"Ansible TUI integrity OK ({ref}, {len(data['files'])} files).")


if __name__ == "__main__":
    main()
