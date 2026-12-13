import hashlib
import io
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest

import centaur_artifacts as sdk


class Artifacts(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()

    def test_directory_round_trip_and_integrity(self):
        source = self.root / "input"
        source.mkdir()
        (source / "file").write_bytes(b"payload")
        (source / "cache").write_bytes(b"ignored")
        (source / "link").symlink_to("file")
        with sdk.upload_source(source, frozenset({"cache"})) as (body, size):
            payload = body.read()
        output = self.root / "output"
        digest = hashlib.sha256(payload).hexdigest()
        for corrupt in (payload[:-1], b"!" + payload[1:]):
            with self.assertRaises(sdk.ArtifactError):
                sdk.restore(
                    io.BytesIO(corrupt),
                    output,
                    "a",
                    directory=True,
                    size=size,
                    digest=digest,
                )
            self.assertFalse(output.exists())
        sdk.restore(
            io.BytesIO(payload), output, "a", directory=True, size=size, digest=digest
        )
        self.assertEqual([p.name for p in output.iterdir()], ["file"])
        self.assertEqual((output / "file").read_bytes(), b"payload")

    def test_no_link_traversal_or_special_entries(self):
        target = self.root / "out"
        target.mkdir()
        (target / "link").symlink_to(self.root)
        for name, kind in (
            ("../x", tarfile.REGTYPE),
            ("/x", tarfile.REGTYPE),
            ("link/x", tarfile.REGTYPE),
            ("y", tarfile.SYMTYPE),
            ("y", tarfile.LNKTYPE),
            ("y", tarfile.FIFOTYPE),
        ):
            body = io.BytesIO()
            with tarfile.open(fileobj=body, mode="w") as archive:
                item = tarfile.TarInfo(name)
                item.type = kind
                item.linkname = "other"
                archive.addfile(item)
            with self.assertRaises(sdk.ArtifactError):
                sdk.extract_tar(body.getvalue(), target)
        self.assertFalse((self.root / "x").exists())

    def test_separate_index_and_patch_limit(self):
        def git(*args):
            return (
                subprocess.check_output(["git", *args], cwd=self.root).decode().strip()
            )

        git("init", "--quiet")
        git(
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "base",
        )
        base = git("rev-parse", "HEAD")
        (self.root / "file").write_text("staged")
        git("add", "file")
        (self.root / "file").write_text("unstaged")
        (self.root / "new").write_text("untracked")
        with sdk.workspace_patch(self.root, base) as (kind, tree, patch):
            self.assertEqual(kind, "patch")
            self.assertIn("unstaged", patch.read_text())
            self.assertIn("untracked", patch.read_text())
        self.assertEqual(git("show", ":file"), "staged")
        with sdk.workspace_patch(self.root, base, tree) as (kind, _, _):
            self.assertEqual(kind, "unchanged")
        with sdk.workspace_patch(self.root, base, limit=1) as (kind, _, path):
            self.assertEqual(kind, "files")
            self.assertIn("new", path.read_text())
