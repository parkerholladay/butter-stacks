import hashlib
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from threading import Thread
import unittest
import zipfile


SCRIPTS = Path(__file__).resolve().parents[1] / "scripts"
RELEASES = "https://github.com/parkerholladay/butter-stacks/releases"
WINDOWS = os.name == "nt"
BINARY = "bs.exe" if WINDOWS else "bs"
TARGET = {
    "linux": ("aarch64-unknown-linux-musl.tar.gz" if platform.machine() in ("aarch64", "arm64")
              else "x86_64-unknown-linux-musl.tar.gz"),
    "darwin": "aarch64-apple-darwin.tar.gz",
    "win32": "x86_64-pc-windows-msvc.zip",
}[sys.platform]
OLD = "0.0.1"


def build_archive(root, version, *, reported_version=None):
    name = f"butter-v{version}-{TARGET}"
    folder = root / name.removesuffix(".zip" if WINDOWS else ".tar.gz")
    folder.mkdir()
    source = root / "stub.rs"
    source.write_text(f'fn main() {{ println!("bs {reported_version or version}"); }}')
    subprocess.run(["rustc", source, "-o", folder / BINARY], check=True)
    (folder / "LICENSE").write_text("fixture")
    archive = root / name
    if WINDOWS:
        with zipfile.ZipFile(archive, "w") as package:
            for file in (folder / BINARY, folder / "LICENSE"):
                package.write(file, f"{folder.name}/{file.name}")
    else:
        with tarfile.open(archive, "w:gz") as package:
            package.add(folder, arcname=folder.name)
    return archive


def get_current_archive(root):
    if os.environ.get("ARCHIVE"):
        return Path(os.environ["ARCHIVE"]).resolve(strict=True)
    if os.environ.get("GITHUB_ACTIONS"):
        raise RuntimeError("ARCHIVE must point to the packaged release on GitHub Actions")
    return build_archive(root, "1.2.3")


def publish(directory, archive):
    destination = directory / "download" / archive.name.split("-")[1]
    destination.mkdir(parents=True)
    path = destination / archive.name
    shutil.copyfile(archive, path)
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    sums = destination / "SHA256SUMS"
    sums.write_bytes(f"{'a' * 64}  install.sh\n{digest}  {path.name}\n".encode())
    return path


class InstallerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(cls.enterClassContext(tempfile.TemporaryDirectory()))
        cls.current = get_current_archive(root)
        match = re.fullmatch(r"butter-v(\d+\.\d+\.\d+)-" + re.escape(TARGET), cls.current.name)
        if not match or match[1] == OLD:
            raise ValueError(f"Expected a distinct native release archive: {cls.current}")
        cls.version = match[1]
        cls.old = build_archive(root, OLD)

    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = root / "test home"
        self.home.mkdir()
        self.env = dict(os.environ, HOME=str(self.home), USERPROFILE=str(self.home),
                        LOCALAPPDATA=str(self.home), SHELL="/bin/bash", ZDOTDIR=str(self.home),
                        NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
        self.bin = self.home / ("Butter Stacks/bin" if WINDOWS else ".local/bin")
        self.startup = self.home / ".bashrc"
        self.startup.write_bytes(b"# existing\n")
        releases = root / "releases"
        publish(releases, self.old)
        self.archive = publish(releases, self.current)
        self.latest = releases / "latest/download/SHA256SUMS"
        self.latest.parent.mkdir(parents=True)
        shutil.copyfile(self.archive.with_name("SHA256SUMS"), self.latest)
        self.requests = []

        class Handler(SimpleHTTPRequestHandler):
            def do_GET(handler):
                self.requests.append(handler.path)
                super().do_GET()

            def log_message(handler, *args):
                pass

        server = self.enterContext(ThreadingHTTPServer(
            ("127.0.0.1", 0), lambda *args: Handler(*args, directory=releases)))
        Thread(target=server.serve_forever, args=(0.02,), daemon=True).start()
        self.addCleanup(server.shutdown)
        script = "install.ps1" if WINDOWS else "install.sh"
        source = (SCRIPTS / script).read_text(encoding="utf-8")
        self.assertIn(RELEASES, source)
        local = source.replace(RELEASES, f"http://127.0.0.1:{server.server_port}")
        self.script = root / script
        local = local.replace("'=https'", "'=http'").replace('"=https"', '"=http"')
        self.script.write_text(local, encoding="utf-8")

    def install(self, *, version=None, directory=None, succeeds=True, piped=False):
        stdin = b"yes\n"
        if WINDOWS:
            command = ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy",
                       "Bypass", "-File", self.script, "-NonInteractive"]
        elif piped:
            command = ["sh"]
            stdin = self.script.read_bytes()
        else:
            command = ["sh", self.script, "--non-interactive"]
        if version:
            command.extend(["-Version" if WINDOWS else "--version", version])
        if directory:
            command.extend(["-InstallDir" if WINDOWS else "--install-dir", directory])
        self.requests.clear()
        result = subprocess.run(command, cwd=self.home, env=self.env, input=stdin,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                start_new_session=not WINDOWS, timeout=60)
        output = result.stdout.decode(errors="replace")
        self.assertEqual(result.returncode == 0, succeeds, output)
        self.assertEqual(self.startup.read_bytes(), b"# existing\n")
        return output

    def assert_installed(self, version):
        binary = self.bin / BINARY
        digest = hashlib.sha256(binary.read_bytes()).hexdigest()
        receipt = (self.bin / ".bs-install").read_text(encoding="ascii")
        self.assertEqual(receipt.rstrip("\n"), f"bs {version} {digest}")
        self.assertEqual(set(self.bin.iterdir()), {binary, self.bin / ".bs-install"})
        actual = subprocess.check_output([binary, "--version"], cwd=self.home, env=self.env)
        self.assertEqual(actual.strip(), f"bs {version}".encode())

    def test_pinned_install_rerun_and_latest_upgrade(self):
        self.install(version=OLD)
        self.assertEqual(self.requests, [f"/download/v{OLD}/SHA256SUMS",
                                         f"/download/v{OLD}/{self.old.name}"])
        self.assert_installed(OLD)
        self.install(version=f"v{OLD}")
        self.assert_installed(OLD)

        output = self.install()

        self.assertEqual(self.requests, ["/latest/download/SHA256SUMS",
                                         f"/download/v{self.version}/{self.current.name}"])
        self.assert_installed(self.version)
        self.assertRegex(output, r"bs (help|init)")
        self.assertIn("PATH", output.upper())

    def test_checksum_mismatch_preserves_working_install(self):
        self.install(version=OLD)
        binary = self.bin / BINARY
        original = binary.read_bytes()
        self.latest.write_bytes(f"{'0' * 64}  {self.archive.name}\n".encode())

        output = self.install(succeeds=False)

        self.assertIn(f"/download/v{self.version}/{self.current.name}", self.requests)
        self.assertIn("SHA256mismatch", "".join(output.split()))
        self.assertEqual(binary.read_bytes(), original)
        self.assert_installed(OLD)

    def test_rejects_wrong_binary_version_with_valid_checksum(self):
        build_archive(self.archive.parent, self.version, reported_version=OLD)
        digest = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        self.latest.write_bytes(f"{digest}  {self.archive.name}\n".encode())

        self.install(succeeds=False)

        self.assertFalse((self.bin / BINARY).exists())

    def test_rejects_ambiguous_checksums_before_download(self):
        self.latest.write_bytes(self.latest.read_bytes() * 2)

        self.install(succeeds=False)

        self.assertEqual(self.requests, ["/latest/download/SHA256SUMS"])
        self.assertFalse((self.bin / BINARY).exists())

    def test_unmanaged_file_requires_consent_and_custom_directory_works(self):
        self.bin.mkdir(parents=True)
        unrelated = self.bin / BINARY
        unrelated.write_bytes(b"existing tool")

        self.install(succeeds=False)
        self.bin = self.home / "other tools"
        self.install(directory=self.bin)

        self.assertEqual(unrelated.read_bytes(), b"existing tool")
        self.assert_installed(self.version)

    def test_modified_managed_file_requires_consent(self):
        self.install(version=OLD)
        binary = self.bin / BINARY
        binary.write_bytes(b"changed")

        self.install(succeeds=False)

        self.assertEqual(binary.read_bytes(), b"changed")

    if not WINDOWS:
        def test_linux_arm64_aliases_select_the_same_archive(self):
            uname = self.home / "uname"
            uname.write_text('#!/bin/sh\ncase "$1" in -s) echo Linux;; -m) echo "$ARCH";; esac\n')
            uname.chmod(0o755)
            self.env["PATH"] = f"{self.home}:{os.environ['PATH']}"
            archive = f"butter-v{self.version}-aarch64-unknown-linux-musl.tar.gz"
            self.archive.with_name(archive).write_bytes(b"invalid")
            self.latest.write_bytes(f"{'0' * 64}  {archive}\n".encode())
            for arch in ("aarch64", "arm64"):
                with self.subTest(arch=arch):
                    self.env["ARCH"] = arch

                    output = self.install(succeeds=False)

                    self.assertEqual(self.requests, ["/latest/download/SHA256SUMS",
                                                     f"/download/v{self.version}/{archive}"])
                    self.assertIn("SHA256 mismatch", output)

        def test_warns_about_old_git_and_earlier_bs(self):
            git = self.home / "git"
            git.write_text("#!/bin/sh\necho git version 2.38.0\n")
            git.chmod(0o755)

            output = self.check_path_conflict(self.home, self.bin)

            self.assertIn("2.39", output)

        def test_warns_about_later_bs(self):
            self.check_path_conflict(self.bin, self.home)

        def check_path_conflict(self, first, second):
            other = self.home / "bs"
            other.write_text('#!/bin/sh\ntouch "$HOME/ran-other"\n')
            other.chmod(0o755)
            self.env["PATH"] = f"{first}:{second}:{os.environ['PATH']}"

            output = self.install(piped=True)

            self.assertFalse((self.home / "ran-other").exists())
            self.assertIn(str(other), output)
            self.assert_installed(self.version)
            return output
