#!/usr/bin/env python3
"""Install the per-user CLI and optional macOS Rex integration."""

import argparse
import json
import os
import plistlib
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
APP = HOME / "Applications/Centaur Hand.app"
BUNDLE_ID = "org.centaur.workflow-hand"
REGISTER = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
HOOK = 'dofile(os.getenv("HOME") .. "/.local/share/centaur-workflows/rex.lua")'


def program(name):
    path = shutil.which(name)
    if not path:
        sys.exit("Install " + name + " first.")
    return path


def install_rex():
    rex = BIN / "rex"
    if sys.platform != "darwin" or not rex.is_file():
        sys.exit("Install the macOS Rex CLI at ~/.local/bin/rex first.")
    if APP.exists():
        info = plistlib.loads((APP / "Contents/Info.plist").read_bytes())
        if info.get("CFBundleIdentifier") != BUNDLE_ID:
            sys.exit("Another application already uses the Centaur Hand name.")
    config = Path(
        os.environ.get("REX_CONFIG", HOME / ".config/rex/init.lua")
    ).expanduser()
    if config.is_symlink():
        config = config.resolve()
    config.parent.mkdir(parents=True, exist_ok=True)
    original = config.read_bytes() if config.exists() else b""
    shutil.copyfile(SOURCE / "rex.lua", SHARE / "rex.lua")
    APP.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=APP.parent) as tmp:
        bundle = Path(tmp) / APP.name
        contents = bundle / "Contents"
        executable = contents / "MacOS/CentaurHand"
        executable.parent.mkdir(parents=True)
        subprocess.run(
            [
                program("swiftc"),
                "-swift-version",
                "6",
                "-O",
                SOURCE / "CentaurHand.swift",
                "-o",
                executable,
            ],
            check=True,
        )
        link = "centaur-hand://attach/123e4567-e89b-12d3-a456-426614174000/hnd_abcdef123456"
        subprocess.run([executable, "--check-link", link], check=True)
        for invalid in (
            link + "?cmd=x",
            link + "/more",
            link.replace("attach", "open"),
            link.replace("hnd_", "%2F"),
            link.replace("123e", "../"),
        ):
            if (
                subprocess.run(
                    [executable, "--check-link", invalid], check=False
                ).returncode
                != 1
            ):
                sys.exit("Link check failed.")
        (contents / "Info.plist").write_bytes(
            plistlib.dumps(
                {
                    "CFBundleIdentifier": BUNDLE_ID,
                    "CFBundleExecutable": executable.name,
                    "CFBundleName": "Centaur Hand",
                    "CFBundlePackageType": "APPL",
                    "CFBundleVersion": "1",
                    "LSUIElement": True,
                    "CFBundleURLTypes": [
                        {
                            "CFBundleURLName": BUNDLE_ID,
                            "CFBundleURLSchemes": ["centaur-hand"],
                        }
                    ],
                }
            )
        )
        subprocess.run(["codesign", "--force", "--sign", "-", bundle], check=True)
        if APP.exists():
            APP.rename(Path(tmp) / "previous.app")
        bundle.rename(APP)
    subprocess.run([REGISTER, "-f", APP], check=True)
    if HOOK.encode() not in original.splitlines():
        with tempfile.NamedTemporaryFile(suffix=".lua") as candidate:
            candidate.write(original + b"\n" + HOOK.encode() + b"\n")
            candidate.flush()
            subprocess.run(
                [rex, "config", "check", candidate.name],
                stdout=subprocess.DEVNULL,
                check=True,
            )
        if config.exists() and config.read_bytes() != original:
            sys.exit("Rex configuration changed. Rerun the installer.")
        if original:
            with tempfile.NamedTemporaryFile(
                prefix="rex-before-", suffix=".lua", dir=SHARE, delete=False
            ) as backup:
                backup.write(original)
                print("Previous configuration saved at", backup.name)
        with config.open("ab") as out:
            out.write(b"\n" + HOOK.encode() + b"\n")
    subprocess.run([rex, "config", "reload"], check=True)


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
    parser.add_argument("--rex", action="store_true")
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
    if args.rex:
        install_rex()
    print("Installed", LAUNCHER)


if __name__ == "__main__":
    main()
