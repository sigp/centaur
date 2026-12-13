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
from urllib.parse import urlsplit

SOURCE = Path(__file__).resolve().parent
HOME = Path.home()
BIN = HOME / ".local/bin"
SHARE = HOME / ".local/share/centaur-workflows"
LAUNCHER = BIN / "centaur"
NATIVE = BIN / "centaur-session-cli"

GATEWAY_NAME_RE = re.compile(r"[a-z0-9][a-z0-9-]{0,31}")
HOST_RE = re.compile(r"[a-z0-9.-]+")
PATH_SEGMENT_RE = re.compile(r"[A-Za-z0-9._-]+")


def validate_gateway_name(name):
    if not GATEWAY_NAME_RE.fullmatch(name):
        raise ValueError("Expected a gateway name matching [a-z0-9][a-z0-9-]{0,31}.")
    return name


def validate_gateway_url(url, *, allow_path_prefix=False):
    if not url or any(ch.isspace() or ord(ch) < 0x20 or ord(ch) == 0x7F for ch in url):
        raise ValueError(
            "Expected an HTTPS URL without whitespace or control characters."
        )
    if any(ch in url for ch in ("\\", "?", "#")):
        raise ValueError("Expected an HTTPS URL without query, fragment, or backslash.")
    if not url.startswith("https://"):
        raise ValueError("Expected an https:// URL.")
    rest = url[len("https://") :]
    slash = rest.find("/")
    raw_authority, raw_path = (rest, "") if slash == -1 else (rest[:slash], rest[slash:])
    if not raw_authority or "@" in raw_authority:
        raise ValueError("Expected an HTTPS URL without credentials.")
    parsed = urlsplit(url)
    if (
        parsed.scheme != "https"
        or parsed.username is not None
        or parsed.password is not None
        or parsed.query
        or parsed.fragment
        or not parsed.hostname
    ):
        raise ValueError("Expected a valid HTTPS URL without credentials or query.")
    if not HOST_RE.fullmatch(parsed.hostname):
        raise ValueError("Expected an HTTPS origin with a lowercase ASCII hostname.")
    try:
        port = parsed.port
    except ValueError as exc:
        raise ValueError("Invalid port in HTTPS URL.") from exc
    if port is not None and not (1 <= port <= 65535):
        raise ValueError("Invalid port in HTTPS URL.")
    if not allow_path_prefix:
        if raw_path:
            raise ValueError(
                "Expected a bare HTTPS origin without path, query or credentials."
            )
        return url
    if raw_path in ("", "/"):
        return url[:-1] if raw_path == "/" else url
    trimmed = raw_path[:-1] if raw_path.endswith("/") else raw_path
    if not trimmed.startswith("/") or len(trimmed) <= 1:
        raise ValueError("Invalid gateway path prefix.")
    for segment in trimmed[1:].split("/"):
        if (
            not segment
            or segment in (".", "..")
            or not PATH_SEGMENT_RE.fullmatch(segment)
        ):
            raise ValueError("Invalid gateway path prefix segment.")
    return f"https://{raw_authority}{trimmed}"


def write_gateway_config(config_root, url, gateway=None):
    config_root = Path(config_root)
    config_root.mkdir(parents=True, exist_ok=True)
    if gateway is None:
        validated = validate_gateway_url(url, allow_path_prefix=False)
        target = config_root / "workflow-origin"
    else:
        name = validate_gateway_name(gateway)
        validated = validate_gateway_url(url, allow_path_prefix=True)
        origins_dir = config_root / "workflow-origins"
        origins_dir.mkdir(parents=True, exist_ok=True)
        origins_dir.chmod(0o700)
        target = origins_dir / name
    target.write_text(validated + "\n")
    target.chmod(0o600)
    return target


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
    parser.add_argument(
        "--gateway",
        help="Save as a named workflow gateway under ~/.config/centaur/workflow-origins/<name>",
    )
    parser.add_argument(
        "origin",
        help="HTTPS origin (or HTTPS origin + path prefix with --gateway) of the workflow gateway",
    )
    args = parser.parse_args()
    try:
        if args.gateway is not None:
            validate_gateway_name(args.gateway)
        validate_gateway_url(args.origin, allow_path_prefix=args.gateway is not None)
    except ValueError as exc:
        parser.error(str(exc))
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
    write_gateway_config(HOME / ".config/centaur", args.origin, args.gateway)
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
