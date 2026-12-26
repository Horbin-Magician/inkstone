import sys
import tempfile
import unittest
from pathlib import Path

from package import inventory, verify, prepare_dmg
from package import digest, dmg_size_mb
from verify_release import verify_release


class InventoryTests(unittest.TestCase):
    @unittest.skipUnless(sys.platform == "darwin", "fixture requires symlink creation")
    def test_inventory_verifies_symlink_targets_without_following_them(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            stage = root / "stage"
            stage.mkdir()
            outside = root / "outside"
            outside.mkdir()
            (outside / "file").write_bytes(b"external content")
            link = stage / "Applications"
            link.symlink_to(outside, target_is_directory=True)
            broken = stage / "missing"
            broken.symlink_to("not-present")
            inventory(stage, "0.1.0", "test-target")
            verify(stage)
            (outside / "file").write_bytes(b"external changes do not change the link")
            verify(stage)
            link.unlink()
            link.symlink_to(root / "wrong-target", target_is_directory=True)
            with self.assertRaises(ValueError):
                verify(stage)
            link.unlink()
            link.symlink_to(outside, target_is_directory=True)
            broken.unlink()
            with self.assertRaises(ValueError):
                verify(stage)
            broken.symlink_to("not-present")
            extra = stage / "unexpected"
            extra.symlink_to("also-missing")
            with self.assertRaises(ValueError):
                verify(stage)
            extra.unlink()
            first, second = outside / "first", outside / "second"
            first.write_bytes(b"same content")
            second.write_bytes(b"same content")
            file_link = stage / "file-link"
            file_link.symlink_to(first)
            inventory(stage, "0.1.0", "test-target")
            verify(stage)
            file_link.unlink()
            file_link.symlink_to(second)
            with self.assertRaises(ValueError):
                verify(stage)

    @unittest.skipUnless(sys.platform == "darwin", "DMG staging requires macOS symlinks")
    def test_dmg_layout_preserves_payload_and_rebuilds_inventory(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            stage, image = root / "stage", root / "dmg"
            app = stage / "墨砚.app/Contents/MacOS/inkstone"
            app.parent.mkdir(parents=True)
            app.write_bytes(b"app fixture")
            app.with_name("inkstone-mcp").write_bytes(b"stdio fixture")
            (stage / "licenses").mkdir()
            (stage / "licenses/font.txt").write_text("font license")
            (stage / "GUIDE.md").write_text("guide")
            (stage / "MCP.md").write_text("mcp guide")
            (stage / "LICENSE").write_text("license")
            inventory(stage, "0.1.0", "aarch64-apple-darwin")
            prepare_dmg(stage, image)
            self.assertEqual({p.name for p in image.iterdir() if not p.name.startswith(".")},
                             {"墨砚.app", "Applications"})
            self.assertEqual((image / "Applications").readlink(), Path("/Applications"))
            self.assertEqual((image / "墨砚.app/Contents/MacOS/inkstone-mcp").read_bytes(), b"stdio fixture")
            self.assertEqual((image / ".support/MCP.md").read_text(), "mcp guide")
            self.assertEqual((image / ".support/licenses/font.txt").read_text(), "font license")
            self.assertFalse((image / ".support/GUIDE.md").exists())
            verify(stage)
            verify(image, manifest=".resources.json")
            (image / "墨砚.app/Contents/MacOS/inkstone").write_bytes(b"corrupt")
            with self.assertRaises(ValueError):
                verify(image, manifest=".resources.json")

    def test_dmg_capacity_includes_nested_payload_and_filesystem_headroom(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.assertEqual(dmg_size_mb(root), 64)
            binary = root / "app/Contents/MacOS/inkstone"
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"x" * (5 * 1024 * 1024))
            (root / "GUIDE.md").write_bytes(b"x")
            self.assertEqual(dmg_size_mb(root), 71)

    def test_release_requires_all_platforms_and_valid_checksums(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory)
            for target, suffixes in (
                ("x86_64-pc-windows-msvc", (".zip", "-setup.exe")),
                ("aarch64-apple-darwin", (".dmg", ".app.tar.gz")),
            ):
                stem = f"inkstone-0.1.0-{target}"
                lines = []
                for suffix in suffixes:
                    path = output / (stem + suffix)
                    path.write_bytes(b"fixture")
                    lines.append(f"{digest(path)}  {path.name}\n")
                (output / (stem + ".sha256")).write_text("".join(lines))
            verify_release(output, "0.1.0")
            extra = output / "obsolete-package.zip"
            extra.write_bytes(b"left over from an earlier draft upload")
            with self.assertRaisesRegex(ValueError, "Unexpected release attachments"):
                verify_release(output, "0.1.0")
            extra.unlink()
            verify_release(output, "0.1.0")
            path.write_bytes(b"corrupt")
            with self.assertRaises(ValueError):
                verify_release(output, "0.1.0")
            path.unlink()
            with self.assertRaises(FileNotFoundError):
                verify_release(output, "0.1.0")

    def test_nested_files_named_like_the_manifest_are_verified(self):
        for manifest in ("resources.json", ".resources.json"):
            with self.subTest(manifest=manifest), tempfile.TemporaryDirectory() as directory:
                stage = Path(directory)
                resource = stage / "app" / manifest
                resource.parent.mkdir()
                resource.write_bytes(b"application resource")
                inventory(stage, "0.1.0", "test-target", manifest=manifest)
                verify(stage, manifest=manifest)
                resource.write_bytes(b"modified resource")
                with self.assertRaises(ValueError):
                    verify(stage, manifest=manifest)

    def test_integrity_and_unexpected_files(self):
        with tempfile.TemporaryDirectory() as directory:
            stage = Path(directory)
            binary = stage / "inkstone.exe"
            binary.write_bytes(b"test binary")
            inventory(stage, "0.1.0", "x86_64-pc-windows-msvc")
            with self.assertRaisesRegex(ValueError, "inkstone-mcp"):
                verify(stage)
            (stage / "inkstone-mcp.exe").write_bytes(b"stdio fixture")
            inventory(stage, "0.1.0", "x86_64-pc-windows-msvc")
            verify(stage)
            binary.write_bytes(b"tampered")
            with self.assertRaises(ValueError):
                verify(stage)
            binary.write_bytes(b"test binary")
            extra = stage / "extra.dll"
            extra.write_bytes(b"unexpected")
            with self.assertRaises(ValueError):
                verify(stage)
            extra.unlink()
            binary.unlink()
            with self.assertRaises(ValueError):
                verify(stage)


if __name__ == "__main__":
    unittest.main()
