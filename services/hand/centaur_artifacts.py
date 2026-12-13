"""Credential-free helpers for Python-enabled Hands. No storage or policy configuration."""

from __future__ import annotations

import hashlib
import io
import os
import pathlib
import re
import shutil
import subprocess
import tarfile
import tempfile
from contextlib import contextmanager
from typing import BinaryIO, Iterator

MAX_BYTES = 50 * 1024**3


class ArtifactError(RuntimeError):
    pass


def _install(source: BinaryIO, target: pathlib.Path, mode: int = 0o600) -> None:
    # Replace the directory entry, never truncate an existing symlink or hardlink.
    with tempfile.NamedTemporaryFile(dir=target.parent, delete=False) as out:
        try:
            shutil.copyfileobj(source, out, 1 << 20)
            os.fchmod(out.fileno(), mode)
            out.close()
            os.replace(out.name, target)
        finally:
            pathlib.Path(out.name).unlink(missing_ok=True)


def _safe_member(name: str) -> pathlib.PurePosixPath:
    path = pathlib.PurePosixPath(name)
    if path.is_absolute() or ".." in path.parts or not str(path) or str(path) == ".":
        raise ArtifactError(f"archive contains unsafe path {name!r}")
    return path


def _inside(root: pathlib.Path, path: pathlib.Path) -> bool:
    """Whether `path`, with every link on the way followed, lies within `root`."""
    resolved = os.path.realpath(path)
    return resolved == str(root) or resolved.startswith(str(root) + os.sep)


def extract_tar(
    data: bytes | BinaryIO, destination: pathlib.Path, *, allow_symlinks: bool = False
) -> None:
    """Extract directories and regular files, optionally retaining safe symlinks.

    Hard links and special files are always refused. Code snapshots keep their in-tree
    symlinks; artifact directories are archived without any, so they allow none.
    """
    if destination.is_symlink():
        raise ArtifactError("destination is a symbolic link")
    try:
        archive = tarfile.open(
            fileobj=io.BytesIO(data) if isinstance(data, bytes) else data, mode="r|*"
        )
    except (tarfile.TarError, OSError) as exc:
        raise ArtifactError(f"cannot read code archive: {exc}") from None
    root = pathlib.Path(os.path.realpath(destination))
    expanded = 0
    links: list[pathlib.Path] = []
    with archive:
        for count, member in enumerate(archive, 1):
            expanded += member.size
            if count > 1_000_000 or expanded > MAX_BYTES:
                raise ArtifactError("archive exceeds its expansion limit")
            rel = _safe_member(member.name)
            target = destination.joinpath(*rel.parts)
            if target.is_symlink() or not _inside(root, target.parent):
                raise ArtifactError(f"unsafe archive target {member.name!r}")
            if not allow_symlinks and any(
                parent.is_symlink()
                for parent in target.parents
                if parent != destination and destination in parent.parents
            ):
                raise ArtifactError(
                    f"archive entry leaves the destination: {member.name!r}"
                )
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            if member.issym() and allow_symlinks:
                linkname = member.linkname
                if (
                    not linkname
                    or os.path.isabs(linkname)
                    or not _inside(root, target.parent / linkname)
                ):
                    raise ArtifactError(
                        f"archive link {member.name!r} points outside the code: {linkname!r}"
                    )
                target.parent.mkdir(parents=True, exist_ok=True)
                try:
                    os.symlink(linkname, target)
                except OSError as exc:
                    raise ArtifactError(
                        f"cannot create link {member.name!r}: {exc}"
                    ) from None
                links.append(target)
                continue
            if member.issym() or member.islnk() or not member.isfile():
                raise ArtifactError(
                    f"archive contains unsupported entry {member.name!r}"
                )
            target.parent.mkdir(parents=True, exist_ok=True)
            source = archive.extractfile(member)
            if source is None:
                raise ArtifactError(f"archive entry cannot be read: {member.name!r}")
            with source:
                _install(source, target, member.mode & 0o777)
    # A link may name a path that a later entry turns into a link itself: check every link
    # again once all entries exist.
    for link in links:
        if not _inside(root, link):
            raise ArtifactError(
                f"archive link {link.relative_to(destination).as_posix()!r} points outside the code"
            )


def archive_directory(
    source: pathlib.Path, output: BinaryIO, exclude: frozenset[str] = frozenset()
) -> None:
    """Stream an archive to disk with only directories and regular files, as extract_tar accepts.

    Caches are pruned; symlinks and special files are skipped. Each file is copied first and
    archived from that copy: a second name for a file (AFL++ hardlinks its seeds into its queue)
    is stored as its own contents rather than as a link, and a file a fuzzer is rewriting can't
    disagree with the size already written in its header.
    """
    if source.is_symlink():
        raise ArtifactError("refusing to archive a linked directory")
    total = 0
    with tarfile.open(fileobj=output, mode="w:gz", compresslevel=3) as archive:
        for directory, dirs, files in os.walk(source, followlinks=False):
            root = pathlib.Path(directory)
            dirs[:] = sorted(
                name
                for name in dirs
                if name not in exclude and not (root / name).is_symlink()
            )
            for name in dirs:
                path = root / name
                try:
                    archive.addfile(
                        archive.gettarinfo(
                            path, arcname=path.relative_to(source).as_posix()
                        )
                    )
                except FileNotFoundError:
                    continue  # removed while walking
            for name in sorted(files):
                path = root / name
                if name in exclude or path.is_symlink() or not path.is_file():
                    continue
                with tempfile.SpooledTemporaryFile(max_size=8 << 20) as copy:
                    try:
                        with os.fdopen(
                            os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK),
                            "rb",
                        ) as content:
                            shutil.copyfileobj(content, copy)
                        stat = path.stat()
                    except FileNotFoundError:
                        continue  # removed while walking (a fuzzer's temporary file)
                    info = tarfile.TarInfo(path.relative_to(source).as_posix())
                    info.size = copy.tell()
                    total += info.size
                    if total > MAX_BYTES:
                        raise ArtifactError("directory exceeds its expansion limit")
                    info.mode = stat.st_mode & 0o777
                    info.mtime = int(stat.st_mtime)
                    copy.seek(0)
                    archive.addfile(info, copy)


@contextmanager
def upload_source(
    path: pathlib.Path, exclude: frozenset[str] = frozenset()
) -> Iterator[tuple[BinaryIO, int]]:
    """Offer a seekable body with a known length even for a directory."""
    directory = path.is_dir()
    if path.is_symlink() or not (directory or path.is_file()):
        raise ArtifactError("expected a regular file or directory")
    with tempfile.TemporaryFile() if directory else path.open("rb") as data:
        if directory:
            archive_directory(path, data, exclude)
        size = data.seek(0, os.SEEK_END)
        if not 0 < size <= MAX_BYTES:
            raise ArtifactError("artifact outside the permitted size range")
        data.seek(0)
        yield data, size


def restore(
    response: BinaryIO,
    root: pathlib.Path,
    name: str,
    *,
    directory: bool,
    size: int,
    digest: str,
) -> pathlib.Path:
    """Verify the complete stream before exposing a file or unpacking a directory."""
    if not 0 < size <= MAX_BYTES or not re.fullmatch("[a-f0-9]{64}", digest):
        raise ArtifactError("missing or invalid artifact metadata")
    if pathlib.Path(name).name != name or name in {"", ".", ".."} or root.is_symlink():
        raise ArtifactError("invalid restore destination")
    if any(parent.is_symlink() for parent in root.parents):
        raise ArtifactError("invalid restore destination")
    with tempfile.TemporaryFile() as data:
        sha = hashlib.sha256()
        for chunk in iter(lambda: response.read(1 << 20), b""):
            if data.tell() + len(chunk) > size:
                raise ArtifactError("artifact exceeds expected size")
            sha.update(chunk)
            data.write(chunk)
        if data.tell() != size or sha.hexdigest() != digest:
            raise ArtifactError("artifact size or digest mismatch")
        data.seek(0)
        root.mkdir(parents=True, exist_ok=True)
        if directory:
            extract_tar(data, root)
            return root
        _install(data, root / name)
        return root / name


@contextmanager
def workspace_patch(
    root: pathlib.Path, baseline: str, previous: str = "", limit: int = 32 << 20
) -> Iterator[tuple[str, str, pathlib.Path | None]]:
    """Capture untracked, staged and unstaged files without touching the real index."""
    if not re.fullmatch(r"[a-f0-9]{40}|[a-f0-9]{64}", baseline):
        raise ArtifactError("invalid baseline commit")
    with tempfile.TemporaryDirectory() as work:
        folder = pathlib.Path(work)
        env = dict(os.environ, GIT_INDEX_FILE=str(folder / "index"))

        def git(*args: str, output: BinaryIO | None = None) -> str:
            result = subprocess.run(
                ["git", "-c", "core.hooksPath=/dev/null", *args],
                cwd=root,
                env=env,
                stdout=output or subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                check=True,
            )
            return "" if output else result.stdout.decode().strip()

        git("read-tree", "HEAD")
        git("add", "-A", "--", ".")
        tree = git("write-tree")
        if tree == git("rev-parse", baseline + "^{tree}"):
            yield "clean", tree, None
        elif tree == previous:
            yield "unchanged", tree, None
        else:
            patch = folder / "changes.patch"
            with patch.open("wb") as out:
                git(
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--binary",
                    baseline,
                    tree,
                    "--",
                    output=out,
                )
            size = patch.stat().st_size
            if size > limit:
                names = folder / "files.txt"
                with names.open("wb") as out:
                    out.write(
                        f"Patch exceeds {limit} bytes ({size}). Changed files:\n".encode()
                    )
                    out.flush()
                    git("diff", "--name-status", baseline, tree, "--", output=out)
                yield "files", tree, names
            else:
                yield "patch", tree, patch
