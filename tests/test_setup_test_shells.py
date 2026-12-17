import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor


SCRIPT = Path(__file__).resolve().parents[1] / "scripts/setup-test-shells.sh"


def write_program(path, body):
    path.write_text("#!/bin/sh\nset -eu\n" + body + "\n")
    path.chmod(0o700)


@unittest.skipUnless(platform.system() == "Linux", "requires Linux")
class SetupTestShells(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.cache = self.root / "private cache"
        self.bin = self.root / "installed shells"
        self.bin.mkdir()
        for name in ("awk", "bash", "cat", "chmod", "env", "flock", "grep",
                     "ln", "mkdir", "mktemp", "mv", "realpath", "rm", "sha256sum", "stat",
                     "tar", "uname"):
            (self.bin / name).symlink_to(shutil.which(name))
        self.env = dict(PATH=str(self.bin), HOME=str(self.root), XDG_CACHE_HOME=str(self.cache),
                        TMPDIR=str(self.root), ZDOTDIR=str(self.root), XDG_CONFIG_HOME=str(self.root))
        write_program(self.bin / "fish", 'test "$1" = -c && test -z "${XDG_CONFIG_HOME-}"')
        write_program(self.bin / "zsh", 'test -z "${ZDOTDIR-}" && test "${2-}" = "zmodload zsh/zpty"')
        self.probe = """
test "$HOME" != "${PATH%/installed shells}"
test "$POWERSHELL_TELEMETRY_OPTOUT" = 1
case "$*" in *-NoProfile*) echo 7.7;; *) exit 1;; esac
"""
        write_program(self.bin / "pwsh", self.probe)
        self.downloads = self.root / "downloads"
        write_program(self.bin / "apt-get", 'echo unexpected >> "$TMPDIR/downloads"; exit 1')
        write_program(self.bin / "apt-cache", 'echo unexpected >> "$TMPDIR/downloads"; exit 1')

    def run_setup(self):
        return subprocess.run([SCRIPT], env=self.env, capture_output=True, text=True, timeout=15)

    def get_bin(self, result):
        self.assertEqual(result.returncode, 0, result.stderr)
        path = Path(result.stdout.rstrip("\n"))
        self.assertEqual(result.stdout, f"{path}\n")
        self.assertTrue(path.is_absolute() and path.is_relative_to(self.cache))
        self.assertTrue(path.is_dir())
        self.assertEqual(path.stat().st_mode & 0o077, 0)
        return path

    def assert_failure(self, result, message):
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")
        self.assertIn(message, result.stderr)

    def test_installed_pwsh_7_7_and_other_shells_need_no_apt_or_shadowing(self):
        result = self.run_setup()

        self.assertEqual(list(self.get_bin(result).iterdir()), [])
        self.assertFalse(self.downloads.exists())

    def test_requires_bash_on_path_before_downloading(self):
        (self.bin / "bash").unlink()

        self.assert_failure(self.run_setup(), "Bash")

        self.assertFalse(self.downloads.exists())

    def test_refuses_invalid_cache_paths(self):
        for path in ("relative", str(self.root / "bad:path"), str(self.root / "bad\npath")):
            with self.subTest(path=path):
                self.env["XDG_CACHE_HOME"] = path

                self.assert_failure(self.run_setup(), "XDG_CACHE_HOME")

    def test_does_not_follow_a_cache_symlink_or_modify_shared_storage(self):
        target = self.root / "shared"
        target.mkdir()
        self.cache.mkdir()
        entry = self.cache / "butter-stacks"
        entry.symlink_to(target)

        self.assert_failure(self.run_setup(), "cache")
        entry.unlink()
        entry.mkdir(mode=0o755)
        entry.chmod(0o755)
        self.assert_failure(self.run_setup(), "cache")

        self.assertEqual(list(target.iterdir()), [])
        self.assertEqual(list(entry.iterdir()), [])

    def test_rejects_a_poisoned_bin_before_running_it(self):
        path = self.get_bin(self.run_setup())
        marker = self.root / "poison"
        write_program(path / "pwsh", f'echo poison > "{marker}"')
        write_program(path / "bash", f'echo poison > "{marker}"')
        self.env["PATH"] = f"{path}:{self.bin}"

        self.assert_failure(self.run_setup(), "cache")

        self.assertFalse(marker.exists())

    def prepare_download(self, *, version="7.7.1-1.deb", body=None):
        release = platform.freedesktop_os_release()
        if (platform.machine(), release["ID"], release.get("VERSION_ID")) != ("x86_64", "ubuntu", "22.04"):
            self.skipTest("APT fallback requires Ubuntu 22.04 amd64")
        (self.bin / "dpkg-deb").symlink_to(shutil.which("dpkg-deb"))
        write_program(self.bin / "pwsh", "exit 1")
        source = self.root / "package"
        (source / "DEBIAN").mkdir(parents=True)
        (source / "DEBIAN/control").write_text(
            f"Package: powershell\nVersion: {version}\nArchitecture: amd64\n"
            "Maintainer: Test <test@example.org>\nDescription: test\n"
        )
        pwsh = source / "opt/microsoft/powershell/7/pwsh"
        pwsh.parent.mkdir(parents=True)
        write_program(pwsh, body or self.probe)
        archive = self.root / "fixture.deb"
        subprocess.run(["dpkg-deb", "--build", source, archive], check=True, capture_output=True,
                       env=dict(os.environ, SOURCE_DATE_EPOCH="0"))
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        self.metadata = self.root / "metadata"
        self.metadata.write_text("Package: powershell\nArchitecture: amd64\n"
                                 f"Version: 7.7.1-1.deb\nSHA256: {digest}\n")
        write_program(self.bin / "apt-cache", 'cat "$TMPDIR/metadata"')
        write_program(self.bin / "apt-get", """
case "$*" in *"download powershell=7.7.1-1.deb") ;; *) exit 1;; esac
echo download >> "$TMPDIR/downloads"
cat "$TMPDIR/fixture.deb" > powershell_7.7.1-1.deb_amd64.deb
""")
        return archive

    def test_replaces_pwsh_7_6_once_even_for_concurrent_callers_and_prefers_new_install(self):
        self.prepare_download()
        write_program(self.bin / "pwsh", "echo 7.6")

        with ThreadPoolExecutor(2) as pool:
            results = [pool.submit(self.run_setup) for _ in range(2)]
        first, second = [self.get_bin(future.result()) for future in results]
        write_program(self.bin / "pwsh", self.probe)
        installed = self.get_bin(self.run_setup())

        self.assertEqual(first, second)
        self.assertEqual(list(first.iterdir()), [first / "pwsh"])
        self.assertEqual(self.downloads.read_text(), "download\n")
        self.assertEqual(list(installed.iterdir()), [])

    def test_rejects_malformed_pwsh_version_even_when_probe_exits_successfully(self):
        self.prepare_download(body="echo 7.7-preview")

        self.assert_failure(self.run_setup(), "pwsh")

        self.assertFalse(list(self.cache.rglob("pwsh")))

    def test_rejects_missing_ambiguous_or_wrong_metadata_before_download(self):
        self.prepare_download()
        original = self.metadata.read_text()
        for data in ("", original + "\n" + original, original.replace("SHA256:", "\nSHA256:"),
                     original.replace("amd64", "arm64"),
                     original.replace("7.7", "7.6"), original.replace("SHA256:", "MD5sum:")):
            with self.subTest(metadata=data):
                self.metadata.write_text(data)

                self.assert_failure(self.run_setup(), "metadata")

        self.assertFalse(self.downloads.exists())

    def test_rejects_corrupt_archive_before_extraction(self):
        archive = self.prepare_download()
        archive.write_bytes(archive.read_bytes() + b"tampered")
        (self.bin / "dpkg-deb").unlink()
        write_program(self.bin / "dpkg-deb", 'echo used > "$TMPDIR/used"; exit 1')

        self.assert_failure(self.run_setup(), "SHA256")

        self.assertFalse((self.root / "used").exists())

    def test_rejects_mismatched_package_identity(self):
        self.prepare_download(version="7.6.0")

        self.assert_failure(self.run_setup(), "powershell")

        self.assertFalse(list(self.cache.rglob("pwsh")))

    def test_missing_pwsh_and_failed_probe_leave_no_partial_publication(self):
        self.prepare_download(body="exit 1")
        (self.bin / "pwsh").unlink()

        self.assert_failure(self.run_setup(), "pwsh")

        self.assertFalse(list(self.cache.rglob("pwsh")))

    def test_interrupted_publication_does_not_block_the_next_setup(self):
        self.prepare_download()
        move = self.bin / "mv"
        move.unlink()
        write_program(move, 'echo interrupted >&2; exit 1')

        self.assert_failure(self.run_setup(), "interrupted")
        self.assertFalse(list(self.cache.rglob("pwsh")))
        move.unlink()
        move.symlink_to(shutil.which("mv"))
        path = self.get_bin(self.run_setup())

        self.assertTrue((path / "pwsh").is_file())
        self.assertEqual(self.downloads.read_text(), "download\ndownload\n")
