#!/usr/bin/env python3
"""Install the per-user Centaur workflow CLI."""

import argparse
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SOURCE = Path(__file__).resolve().parent
HOME = Path.home()
BIN = HOME / ".local/bin"
SHARE = HOME / ".local/share/centaur-workflows"
LAUNCHER = BIN / "centaur"
NATIVE = BIN / "centaur-session-cli"


def program(name):
    path = shutil.which(name)
    if not path:
        sys.exit("Install " + name + " first.")
    return path


def build_client():
    build = subprocess.run(
        [
            program("cargo"),
            "build",
            "--locked",
            "-p",
            "centaur-session-cli",
            "--message-format=json-render-diagnostics",
        ],
        cwd=SOURCE.parents[1],
        check=True,
        text=True,
        stdout=subprocess.PIPE,
    )
    for line in build.stdout.splitlines():
        item = json.loads(line)
        if (
            item.get("executable")
            and item.get("target", {}).get("name") == "centaur-session-cli"
        ):
            return Path(item["executable"])
    sys.exit("Cargo produced no session CLI.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("origin", help="HTTPS origin of the staff workflow application")
    args = parser.parse_args()
    if not re.fullmatch(r"https://[a-z0-9.-]+", args.origin):
        parser.error("Expected a bare HTTPS origin without path, query or credentials.")
    os.umask(0o077)
    cloudflared = Path(program("cloudflared")).parent
    if (NATIVE.exists() or NATIVE.is_symlink()) and (
        not NATIVE.is_symlink() or NATIVE.readlink() != SHARE / "centaur"
    ):
        sys.exit("An unrelated ~/.local/bin/centaur-session-cli already exists.")
    if LAUNCHER.is_symlink():
        sys.exit("Refusing to overwrite a linked ~/.local/bin/centaur.")
    if LAUNCHER.exists() and "centaur-workflows/centaur" not in LAUNCHER.read_text(
        errors="replace"
    ):
        sys.exit("An unrelated ~/.local/bin/centaur already exists.")
    for directory in (BIN, SHARE, HOME / ".config/centaur"):
        directory.mkdir(parents=True, exist_ok=True)
    binary = build_client()
    with tempfile.TemporaryDirectory(dir=SHARE) as temp:
        staged = Path(temp) / "centaur"
        shutil.copyfile(binary, staged)
        staged.chmod(0o700)
        subprocess.run(
            [staged, "hands", "--help"], check=True, stdout=subprocess.DEVNULL
        )
        staged.replace(SHARE / "centaur")
    if not NATIVE.is_symlink():
        NATIVE.symlink_to(SHARE / "centaur")
    (HOME / ".config/centaur/workflow-origin").write_text(args.origin + "\n")
    # AppKit launches with a minimal PATH. Keep the local authentication helper discoverable.
    LAUNCHER.write_text(
        "#!/bin/sh\nexport PATH="
        + shlex.quote(str(cloudflared))
        + ':"$PATH"\n'
        + 'if [ "$#" -eq 0 ]; then set -- hands --tui; fi\nexec '
        + shlex.quote(str(SHARE / "centaur"))
        + ' "$@"\n'
    )
    LAUNCHER.chmod(0o700)
    subprocess.run([LAUNCHER, "--help"], check=True, stdout=subprocess.DEVNULL)
    print("Installed", LAUNCHER)


if __name__ == "__main__":
    main()
