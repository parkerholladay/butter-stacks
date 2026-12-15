import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
COMMANDS = ["bs track --parent main", "bs submit --dry-run", "bs submit"]


class PrepareReleaseTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.env = {
            "HOME": str(self.root),
            "PATH": f"{self.root}:{os.environ['PATH']}",
            "TMPDIR": str(self.root),
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_AUTHOR_NAME": "Fixture",
            "GIT_AUTHOR_EMAIL": "fixture@example.org",
            "GIT_COMMITTER_NAME": "Fixture",
            "GIT_COMMITTER_EMAIL": "fixture@example.org",
        }
        self.checkout = self.root / "checkout"
        self.checkout.mkdir()
        self.git("init", "-b", "main", "--separate-git-dir", str(self.root / "metadata"))
        (self.checkout / "scripts").mkdir()
        shutil.copy(ROOT / "scripts/prepare-release.sh", self.checkout / "scripts")
        shutil.copy(ROOT / "release-plz.toml", self.checkout)
        self.git("add", ".")
        self.git("commit", "-m", "fixture")
        self.git("remote", "add", "origin", str(self.checkout))
        self.git("fetch", "origin", "main")
        self.write_command("cargo", """
[[ $* == 'pkgid --locked --offline butter-stacks' && $CARGO_NET_OFFLINE == true ]] || exit 1
echo 'path+file:///fixture#butter-stacks@1.2.3'
""")
        self.write_command("release-plz", """
case "$1" in
  --version) echo 'release-plz 0.4.3' ;;
  update)
    case "$MODE" in
      fail) exit 1 ;;
      change) echo '## 1.2.3' > CHANGELOG.md ;;
    esac ;;
  *) exit 1 ;;
esac
""")
        self.write_command("bs", 'touch "$HOME/bs-called"; exit 1')

    def git(self, *args):
        return subprocess.check_output(
            ["git", *args], cwd=self.checkout, env=self.env, text=True, stderr=subprocess.PIPE,
        ).strip()

    def write_command(self, name, body):
        path = self.root / name
        path.write_text("#!/usr/bin/env bash\n" + body)
        path.chmod(0o755)

    def run_prepare(self, mode="change"):
        result = subprocess.run(
            ["bash", "scripts/prepare-release.sh"], cwd=self.checkout,
            env={**self.env, "MODE": mode}, text=True, capture_output=True,
        )
        self.assertFalse((self.root / "bs-called").exists())
        return result

    def test_prints_submission_steps_after_verified_commit(self):
        result = self.run_prepare()

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.git("log", "-1", "--format=%s"), "chore(release): v1.2.3")
        self.assertIn("PR title: chore(release): v1.2.3", result.stdout.splitlines())
        self.assertEqual(result.stdout.splitlines()[-4:], ["bs init main", *COMMANDS])

    def test_omits_init_for_existing_tracking(self):
        (self.root / "metadata/butter-stacks").write_text("butter-stacks-v0\nrefs/heads/main\n")

        result = self.run_prepare()

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("bs init", result.stdout)
        self.assertEqual(result.stdout.splitlines()[-3:], COMMANDS)

    def test_suppresses_instructions_without_successful_preparation(self):
        for mode, status in [("noop", 0), ("fail", 1)]:
            with self.subTest(mode=mode):
                result = self.run_prepare(mode)

                self.assertEqual(result.returncode, status, result.stderr)
                self.assertNotIn("bs ", result.stdout + result.stderr)
                self.assertNotIn("PR title:", result.stdout)
