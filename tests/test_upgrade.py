import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import unittest
import zipfile

from test_installer import BINARY, OLD, RELEASES, TARGET, WINDOWS, build_archive, get_current_archive


TESTS = Path(__file__).resolve().parent
CURL = "curl.exe" if WINDOWS else "curl"
LATEST = f"{RELEASES}/latest/download/SHA256SUMS"


def get_binary(root):
    if not (os.environ.get("ARCHIVE") or os.environ.get("GITHUB_ACTIONS")):
        return TESTS.parent / "target/debug" / BINARY
    archive = get_current_archive(root)
    binary = root / BINARY
    if WINDOWS:
        with zipfile.ZipFile(archive) as package:
            name, = [n for n in package.namelist() if n.replace("\\", "/") == f"{archive.stem}/{BINARY}"]
            binary.write_bytes(package.read(name))
    else:
        with tarfile.open(archive) as package:
            binary.write_bytes(package.extractfile(f"{archive.name.removesuffix('.tar.gz')}/{BINARY}").read())
        binary.chmod(0o755)
    return binary


def get_receipt(binary, version):
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    return f"bs {version} {digest}".encode() + (b"" if WINDOWS else b"\n")


class UpgradeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(cls.enterClassContext(tempfile.TemporaryDirectory()))
        cls.source = get_binary(root)
        cls.curl = root / CURL
        subprocess.run(["rustc", TESTS / "fixtures/upgrade_curl.rs", "-o", cls.curl], check=True)
        cls.old = build_archive(root, OLD)
        cls.new = build_archive(root, "999.0.0")

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.bin = self.root / "custom install" / ("Bin" if WINDOWS else "bin")
        self.bin.mkdir(parents=True)
        self.binary = self.bin / BINARY
        self.receipt = self.bin / ".bs-install"
        self.log = self.root / "requests"
        self.log.touch()
        shutil.copy(self.source, self.binary)
        tools = self.root / "tools"
        tools.mkdir()
        shutil.copy(self.curl, tools / CURL)
        if WINDOWS:
            # Windows can search the application directory before System32 and PATH.
            shutil.copy(self.curl, self.bin / CURL)
        self.env = dict(os.environ, PATH=str(tools), HOME=str(self.root), USERPROFILE=str(self.root),
                        CARGO_HOME=str(self.root), FIXTURE_ROOT=str(self.root), NO_COLOR="1")
        self.version = self.execute("--version").stdout.strip().removeprefix("bs ")
        self.receipt.write_bytes(get_receipt(self.binary, self.version))
        self.offer(self.new)

    def execute(self, *args, succeeds=True, umask=-1):
        result = subprocess.run([self.binary, *args], cwd=self.root, env=self.env,
                                stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60,
                                umask=umask)
        self.assertEqual(result.returncode == 0, succeeds, result)
        return result

    def offer(self, archive):
        data = archive.read_bytes()
        (self.root / "archive").write_bytes(data)
        digest = hashlib.sha256(data).hexdigest()
        (self.root / "SHA256SUMS").write_bytes(f"{digest}  {archive.name}\n".encode())

    def assert_requests(self, *urls):
        requests = [line.split("\t") for line in self.log.read_text().splitlines()]
        self.assertEqual([args[-1] for args in requests], list(urls))
        for args in requests:
            self.assertEqual(args[0], "-q")

    def snapshot(self):
        return {p: (p.stat().st_mtime_ns, p.stat().st_ino, hashlib.sha256(p.read_bytes()).digest())
                for p in self.bin.iterdir()}

    def assert_preserved(self, before):
        self.assertEqual(self.snapshot(), before)
        self.assertEqual(self.execute("--version").stdout.strip(), f"bs {self.version}")

    def assert_upgraded(self, result, version):
        self.assertIn(version, result.stdout)
        self.assertEqual(self.execute("--version").stdout.strip(), f"bs {version}")
        self.assertEqual(self.receipt.read_bytes(), get_receipt(self.binary, version))
        remaining = set(self.bin.iterdir()) - {self.binary, self.receipt, self.bin / CURL}
        if WINDOWS and remaining:
            backup, = remaining
            self.assertIn(backup.name, result.stderr)
            self.assertRegex(result.stderr.lower(), "remove|delete|clean")
        else:
            self.assertFalse(remaining)

    def test_updates_running_copy_to_resolved_latest(self):
        if not WINDOWS:
            self.binary.chmod(0o750)
            self.receipt.chmod(0o600)

        result = self.execute("upgrade", umask=-1 if WINDOWS else 0o022)

        self.assert_upgraded(result, "999.0.0")
        self.assert_requests(LATEST, f"{RELEASES}/download/v999.0.0/{self.new.name}")
        if not WINDOWS:
            self.assertEqual(self.binary.stat().st_mode & 0o777, 0o750)
            self.assertEqual(self.receipt.stat().st_mode & 0o777, 0o600)

    def test_explicit_downgrade(self):
        self.offer(self.old)
        prefix = f"{RELEASES}/download/v{OLD}"

        result = self.execute("upgrade", "--version", f"v{OLD}")

        self.assert_upgraded(result, OLD)
        self.assert_requests(f"{prefix}/SHA256SUMS", f"{prefix}/{self.old.name}")

    def test_quiet_check_reports_both_versions_without_ownership_or_writes(self):
        self.receipt.unlink()
        before = self.snapshot()

        result = self.execute("--quiet", "upgrade", "--check")

        self.assertIn(self.version, result.stdout)
        self.assertIn("999.0.0", result.stdout)
        self.assert_preserved(before)
        self.assert_requests(LATEST)

    def test_check_previews_pinned_downgrade_without_archive_or_writes(self):
        self.offer(self.old)
        before = self.snapshot()

        result = self.execute("upgrade", "--version", OLD, "--check")

        self.assertIn(self.version, result.stdout)
        self.assertIn(OLD, result.stdout)
        self.assertIn("downgrade", result.stdout.lower())
        self.assert_preserved(before)
        self.assert_requests(f"{RELEASES}/download/v{OLD}/SHA256SUMS")

    def test_current_version_skips_archive_and_writes(self):
        name = f"butter-v{self.version}-{TARGET}"
        (self.root / "SHA256SUMS").write_bytes(f"{'a' * 64}  {name}\n".encode())
        before = self.snapshot()

        result = self.execute("upgrade")

        self.assertIn(self.version, result.stdout)
        self.assert_preserved(before)
        self.assert_requests(LATEST)

    def test_older_latest_does_not_downgrade(self):
        self.offer(self.old)
        before = self.snapshot()

        self.execute("upgrade")

        self.assert_preserved(before)
        self.assert_requests(LATEST)

    def test_quiet_checksum_failure_explains_problem_and_preserves_install(self):
        (self.root / "archive").write_bytes(b"corrupt")
        before = self.snapshot()

        result = self.execute("--quiet", "upgrade", succeeds=False)

        self.assertRegex(result.stderr.lower(), "sha-?256|checksum")
        self.assertRegex(result.stderr.lower(), "retry|try again|verify|reinstall|check |download again")
        self.assert_preserved(before)
        self.assert_requests(LATEST, f"{RELEASES}/download/v999.0.0/{self.new.name}")

    def test_wrong_staged_version_with_valid_checksum_preserves_install(self):
        archive = build_archive(self.root, "999.0.0", reported_version=OLD)
        self.offer(archive)
        before = self.snapshot()

        result = self.execute("upgrade", succeeds=False)

        self.assertIn("version", result.stderr.lower())
        self.assertIn("999.0.0", result.stderr)
        self.assertRegex(result.stderr.lower(), "retry|try again|verify")
        self.assert_preserved(before)
        self.assert_requests(LATEST, f"{RELEASES}/download/v999.0.0/{archive.name}")

    def test_unmanaged_install_requires_manual_update(self):
        self.receipt.unlink()
        before = self.snapshot()

        result = self.execute("upgrade", succeeds=False)

        self.assertRegex(result.stderr.lower(), "installer|reinstall|package manager|manually")
        self.assert_preserved(before)
        self.assert_requests()

    def assert_refused_before_download(self):
        before = self.snapshot()

        self.execute("upgrade", succeeds=False)

        self.assert_preserved(before)
        self.assert_requests()

    def test_refuses_hardlinked_executable(self):
        (self.root / "other-bs").hardlink_to(self.binary)
        self.assert_refused_before_download()

    def test_refuses_hardlinked_receipt(self):
        (self.root / "other-receipt").hardlink_to(self.receipt)
        self.assert_refused_before_download()

    if WINDOWS:
        def test_refuses_install_directory_junction(self):
            subprocess.run(["cmd.exe", "/d", "/c", "mklink", "/J", "alias", "Bin"],
                           cwd=self.bin.parent, check=True)
            self.binary = self.bin.parent / "alias" / BINARY

            self.assert_refused_before_download()

        def run_powershell(self, script):
            setup = """
                $ErrorActionPreference = 'Stop'
                $user = [Security.Principal.WindowsIdentity]::GetCurrent().User
                $bin = [IO.Directory]::GetCurrentDirectory()
                $files = [IO.Path]::Combine($bin, 'bs.exe'), [IO.Path]::Combine($bin, '.bs-install')
            """
            subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", setup + script],
                           cwd=self.bin, check=True, timeout=30)

        def test_upgrade_keeps_files_private_under_shared_parent(self):
            self.run_powershell("""
                foreach ($file in $files) {
                    $acl = [IO.File]::GetAccessControl($file, 'Access')
                    $acl.SetAccessRuleProtection($true, $false)
                    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
                        $user, 'FullControl', 'Allow'))
                    [IO.File]::SetAccessControl($file, $acl)
                }
                $shared = [IO.Directory]::GetAccessControl($bin, 'Access')
                $everyone = [Security.Principal.SecurityIdentifier]::new('S-1-1-0')
                $shared.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
                    $everyone, 'Read', 'ContainerInherit, ObjectInherit', 'None', 'Allow'))
                [IO.Directory]::SetAccessControl($bin, $shared)
                $control = [IO.File]::GetAccessControl([IO.Path]::Combine($bin, 'curl.exe'), 'Access')
                $rules = $control.GetAccessRules($false, $true, [Security.Principal.SecurityIdentifier])
                if ($rules.IdentityReference -notcontains $everyone) { throw 'Expected shared parent' }
            """)

            result = self.execute("upgrade")

            self.assert_upgraded(result, "999.0.0")
            self.assert_requests(LATEST, f"{RELEASES}/download/v999.0.0/{self.new.name}")
            self.run_powershell("""
                foreach ($file in $files) {
                    $acl = [IO.File]::GetAccessControl($file, 'Access')
                    $rules = $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])
                    if (!$rules.Count) { throw "No access rules on $file" }
                    foreach ($rule in $rules) {
                        if ($rule.IdentityReference -ne $user -or $rule.AccessControlType -ne 'Allow') {
                            throw "Unexpected access rule on $file"
                        }
                    }
                }
            """)

    def test_cargo_install_directs_user_to_cargo(self):
        self.receipt.unlink()
        package = f"butter-stacks {self.version} (registry+https://github.com/rust-lang/crates.io-index)"
        record = {"installs": {package: {"bins": [BINARY]}}}
        (self.bin.parent / ".crates2.json").write_text(json.dumps(record))
        before = self.snapshot()

        result = self.execute("upgrade", succeeds=False)

        self.assertIn("cargo install", result.stderr)
        self.assertIn("butter-stacks", result.stderr)
        self.assertIn("--registry crates-io", result.stderr)
        self.assertIn(str(self.bin.parent), result.stderr)
        self.assertRegex(result.stderr, r"""--root (?:['"][^'"]+['"]|[^\s/\\:]+(?=\s|`|$))""")
        self.assert_preserved(before)
        self.assert_requests()

    def test_ordinary_commands_and_invalid_arguments_make_no_requests(self):
        before = self.snapshot()

        self.execute("--help")
        self.execute("upgrade", "--version", "latest", succeeds=False)

        self.assert_preserved(before)
        self.assert_requests()
