import errno
import json
import os
from pathlib import Path
import re
import select
import shutil
import subprocess
import tempfile
import unittest

from test_upgrade import BINARY, WINDOWS, get_binary, get_receipt


class UninstallTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(cls.enterClassContext(tempfile.TemporaryDirectory()))
        cls.source = get_binary(root)

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.bin = self.root / "custom install" / ("Bin" if WINDOWS else "bin")
        self.bin.mkdir(parents=True)
        self.binary = self.bin / BINARY
        self.receipt = self.bin / ".bs-install"
        shutil.copy(self.source, self.binary)
        home = self.root / "home"
        zsh = home / "zsh"
        config = home / "config"
        zsh.mkdir(parents=True)
        self.bashrc = home / ".bashrc"
        self.env = dict(os.environ, HOME=str(home), USERPROFILE=str(home), ZDOTDIR=str(zsh),
                        XDG_CONFIG_HOME=str(config), CARGO_HOME=str(home / ".cargo"),
                        PATH=str(self.bin), NO_COLOR="1")
        if WINDOWS:
            # Keep the executable entry out of PATH (no HKCU edits). Shadow pwsh
            # in the application directory with a binary that rejects -NoProfile.
            shutil.copy(self.source, self.bin / "pwsh.exe")
        else:
            self.env["PATH"] = os.pathsep.join([str(self.binary), str(self.bin)])
            pwsh = self.bin / "pwsh"
            pwsh.write_text('#!/bin/sh\nprintf %s "$HOME/profile.ps1"\n')
            pwsh.chmod(0o755)
        self.version = self.execute("--version").stdout.strip().removeprefix("bs ")
        self.receipt.write_bytes(get_receipt(self.binary, self.version))
        self.bashrc.write_bytes(b"# keep\r\n")
        self.execute("completion", "bash")
        self.original = self.bashrc.read_bytes()
        self.assertIn(b"bs completion bash", self.original)

    def execute(self, *args, succeeds=True):
        result = subprocess.run([self.binary, *args], cwd=self.root, env=self.env,
                                stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)
        self.assertEqual(result.returncode == 0, succeeds, result)
        return result

    def assert_preserved(self):
        self.assertEqual(self.binary.read_bytes(), self.source.read_bytes())
        self.assertEqual(self.bashrc.read_bytes(), self.original)

    def test_redirected_input_requires_explicit_consent(self):
        result = self.execute("uninstall", succeeds=False)

        self.assertIn("--yes", result.stderr)
        self.assert_preserved()
        self.assertEqual(self.receipt.read_bytes(), get_receipt(self.binary, self.version))

    def test_removes_standalone_loader_after_existing_bash_conditional(self):
        profile = (b'if [ -f "$HOME/.bash_aliases" ]; then\n'
                   b'    . "$HOME/.bash_aliases"\n'
                   b'fi\n')
        self.bashrc.write_bytes(profile)
        self.execute("completion", "bash")
        self.assertIn(b"bs completion bash", self.bashrc.read_bytes())

        result = self.execute("uninstall", "--yes")

        self.assertEqual(self.bashrc.read_bytes(), profile, result.stderr)

    def test_quiet_yes_removes_only_running_install_and_generated_settings(self):
        other = self.root / "other"
        other.mkdir()
        shutil.copy(self.binary, other / BINARY)
        shutil.copy(self.receipt, other / ".bs-install")
        self.env["PATH"] = str(other) + os.pathsep + self.env["PATH"]
        git = self.root / "project/.git"
        git.mkdir(parents=True)
        protected = [git / "config", self.bin / "notes"]
        for path in protected:
            path.write_bytes(b"untouched")
        profiles = {"zsh": Path(self.env["ZDOTDIR"]) / ".zshrc",
                    "fish": Path(self.env["XDG_CONFIG_HOME"]) / "fish/completions/bs.fish"}
        expected = b"# keep\r\n"
        if not WINDOWS:
            profiles["powershell"] = Path(self.env["HOME"]) / "profile.ps1"
            directory = f'export PATH="{self.bin}:$PATH"\n'.encode()
            executable = f'export PATH="{self.binary}:$PATH"\n'.encode()
            self.bashrc.write_bytes(self.original + directory + executable)
            expected += directory
        for shell, profile in profiles.items():
            profile.parent.mkdir(parents=True, exist_ok=True)
            profile.write_bytes(b"# user settings\n")
            self.execute("completion", shell)
            self.assertIn(b"bs completion", profile.read_bytes())
        existing = set(self.bin.iterdir()) - {self.binary, self.receipt}

        result = self.execute("--quiet", "uninstall", "--yes")

        self.assertIn(self.version, result.stderr)
        self.assertIn(str(self.binary), result.stderr)
        self.assertIn(str(self.receipt), result.stderr)
        self.assertFalse(self.binary.exists())
        self.assertFalse(self.receipt.exists())
        self.assertEqual(self.bashrc.read_bytes(), expected)
        for profile in profiles.values():
            self.assertEqual(profile.read_bytes(), b"# user settings\n")
        for path in protected:
            self.assertEqual(path.read_bytes(), b"untouched")
        self.assertEqual((other / BINARY).read_bytes(), self.source.read_bytes())
        self.assertEqual((other / ".bs-install").read_bytes(), get_receipt(self.source, self.version))
        remaining = set(self.bin.iterdir()) - existing
        if WINDOWS and remaining:
            stage, = remaining
            leftovers = list(stage.iterdir())
            if leftovers:
                moved, = leftovers
                self.assertEqual(moved.read_bytes(), self.source.read_bytes())
                self.assertRegex(result.stderr, rf"after bs exits, (?:remove|delete) {re.escape(str(moved))} ")
            self.assertRegex(result.stderr, rf"(?:remove|delete|then) {re.escape(str(stage))} when empty")
        else:
            self.assertFalse(remaining)

    def test_conflicting_records_refuse_removal_then_cargo_alone_gets_root_advice(self):
        package = f"butter-stacks {self.version} (registry+https://github.com/rust-lang/crates.io-index)"
        record = self.bin.parent / ".crates2.json"
        data = json.dumps({"installs": {package: {"bins": [BINARY]}}})
        record.write_text(data)

        conflict = self.execute("uninstall", "--yes", succeeds=False)

        self.assertNotIn("cargo uninstall", conflict.stderr)
        self.assert_preserved()
        self.assertEqual(self.receipt.read_bytes(), get_receipt(self.binary, self.version))
        self.receipt.unlink()

        cargo = self.execute("uninstall", "--yes", succeeds=False)

        self.assertIn("cargo uninstall --root", cargo.stderr)
        self.assertIn(str(self.bin.parent), cargo.stderr)
        self.assertIn("butter-stacks", cargo.stderr)
        self.assertEqual(record.read_text(), data)
        self.assert_preserved()

    if not WINDOWS:
        def confirm(self, answer, before_answer=None, succeeds=True, submit=True):
            import termios
            master, slave = os.openpty()
            termios.tcsetwinsize(slave, (24, 120))
            self.addCleanup(os.close, master)
            stdout = self.enterContext(tempfile.TemporaryFile())
            with os.fdopen(slave, "wb") as tty:
                process = subprocess.Popen([self.binary, "--quiet", "uninstall"], cwd=self.root,
                                           env=self.env, stdin=tty, stderr=tty, stdout=stdout)
            output = bytearray()
            answer_offset = None
            try:
                while True:
                    self.assertTrue(select.select([master], [], [], 30 if submit else 5)[0], output)
                    try:
                        chunk = os.read(master, 4096)
                    except OSError as error:
                        if error.errno != errno.EIO:
                            raise
                        break
                    if not chunk:
                        break
                    output.extend(chunk)
                    if answer_offset is None and b"Uninstall Butter Stacks? [y/N]" in output:
                        for value in (self.version, self.binary, self.receipt, self.bashrc):
                            self.assertIn(os.fsencode(value), output)
                        self.assert_preserved()
                        if before_answer:
                            before_answer()
                        os.write(master, answer + (b"\n" if submit else b""))
                        answer_offset = len(output)
                process.wait(timeout=30)
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()
            self.assertIsNotNone(answer_offset, output)
            self.assertEqual(stdout.tell(), 0)
            self.assertEqual(process.returncode == 0, succeeds, output)
            return output[answer_offset:].decode()

        def test_cancels_without_accepting_typed_consent(self):
            for key in (b"\x1b", b"\x03", b"\x04"):
                with self.subTest(key=key):
                    output = self.confirm(b"yes" + key, succeeds=False, submit=False)

                    self.assertEqual(output.count("✖ Uninstall cancelled"), 1, output)
                    self.assertNotIn("<canceled>", output)
                    self.assertNotIn("bs:", output)
                    self.assert_preserved()
                    self.assertEqual(self.receipt.read_bytes(), get_receipt(self.binary, self.version))

        def test_empty_and_negative_answers_decline_successfully(self):
            for answer in (b"", b"n"):
                with self.subTest(answer=answer):
                    output = self.confirm(answer)

                    self.assertNotIn("cancelled", output)
                    self.assert_preserved()
                    self.assertEqual(self.receipt.read_bytes(), get_receipt(self.binary, self.version))

        def test_affirmative_answer_removes_verified_install(self):
            self.confirm(b"yes")

            self.assertFalse(self.binary.exists())
            self.assertFalse(self.receipt.exists())
            self.assertEqual(self.bashrc.read_bytes(), b"# keep\r\n")

        def test_changed_receipt_stops_before_settings_and_reports_recovery(self):
            output = self.confirm(b"y", lambda: self.receipt.write_bytes(b"changed"), succeeds=False)

            self.assertRegex(output.lower(), "retry|try again|reinstall|original|verify|check|manual|bs uninstall")
            self.assert_preserved()
            self.assertEqual(self.receipt.read_bytes(), b"changed")

        def test_quiet_partial_cleanup_reports_completed_edit_and_remaining_work(self):
            zsh = Path(self.env["ZDOTDIR"]) / ".zshrc"
            self.execute("completion", "zsh")
            edited = zsh.read_bytes() + b"# saved during confirmation\n"

            output = self.confirm(b"yes", lambda: zsh.write_bytes(edited), succeeds=False)

            self.assertIn(f"Removed completion loader from {self.bashrc}", output)
            self.assertIn(str(zsh), output)
            self.assertIn("binary and receipt not removed", output)
            self.assertRegex(output.lower(), "retry|try again|rerun|manual|bs uninstall")
            self.assertEqual(self.bashrc.read_bytes(), b"# keep\r\n")
            self.assertEqual(zsh.read_bytes(), edited)
            self.assertEqual(self.binary.read_bytes(), self.source.read_bytes())
            self.assertEqual(self.receipt.read_bytes(), get_receipt(self.binary, self.version))
