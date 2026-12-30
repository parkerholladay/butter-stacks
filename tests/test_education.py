import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SUFFIX = ".exe" if os.name == "nt" else ""


class CreateEducationTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        install = Path(cls.enterClassContext(tempfile.TemporaryDirectory())).resolve()
        cls.bs = shutil.copy(ROOT / f"target/debug/bs{SUFFIX}", install)
        shutil.copy(ROOT / f"education/target/debug/bs-education{SUFFIX}", install)

    def setUp(self):
        home = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.repo = home / "repo"
        self.repo.mkdir()
        self.env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home),
                        TMPDIR=str(home), GIT_CONFIG_NOSYSTEM="1",
                        GIT_CONFIG_GLOBAL=str(home / "preferences"), LC_ALL="C")
        self.git("init", "-b", "base")
        self.git("config", "user.name", "Test")
        self.git("config", "user.email", "test@example.invalid")
        self.git("commit", "--allow-empty", "-m", "start")
        self.execute(self.bs, "init", "base")
        self.parent = self.git("rev-parse", "HEAD")
        self.metadata = self.repo / ".git/butter-stacks"
        self.original = self.metadata.read_bytes()
        self.file = self.repo / "private.txt"
        self.file.write_text("private contents\n")

    def execute(self, *args, status=0):
        result = subprocess.run(args, cwd=self.repo, env=self.env, text=True,
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
        self.assertEqual(result.returncode, status, result)
        return result

    def git(self, *args):
        return self.execute("git", *args).stdout.rstrip()

    def create(self, *args, status=0):
        result = self.execute(self.bs, "create", "story", *args, status=status)
        self.assertNotIn("private", result.stderr)
        self.assertEqual(self.git("rev-parse", "base"), self.parent)
        self.assertEqual(self.file.read_text(), "private contents\n")
        return result

    def assert_unpublished(self):
        self.assertEqual(self.git("branch", "--show-current"), "base")
        self.assertEqual(self.git("branch", "--list", "story"), "")
        self.assertEqual(self.metadata.read_bytes(), self.original)

    def install_hook(self, name, script):
        hook = self.repo / ".git/hooks" / name
        hook.write_text(f"#!/bin/sh\n{script}\n")
        hook.chmod(0o755)

    def test_standard_override_explains_shared_tip(self):
        self.execute(self.bs, "config", "education.explain", "deep")

        result = self.create("--explain")

        self.assertEqual(result.stdout, "switched to story\nCreated story from base.\n")
        self.assertIn("HEAD now points to 'story'", result.stderr)
        self.assertIn("No commit was made", result.stderr)
        self.assertIn(self.parent, result.stderr)
        self.assertNotIn("git update-ref", result.stderr)
        self.assertEqual(self.git("branch", "--show-current"), "story")
        self.assertEqual(self.git("rev-parse", "story"), self.parent)
        self.assertEqual(self.git("status", "--porcelain"), "?? private.txt")
        self.assertIn("story", self.execute(self.bs, "ls").stdout)

    def test_deep_preference_explains_committed_tip_and_cutoff(self):
        self.execute(self.bs, "config", "education.explain", "deep")

        result = self.create("-am", "private message")

        tip = self.git("rev-parse", "story")
        self.assertEqual(self.git("branch", "--show-current"), "story")
        self.assertEqual(self.git("rev-parse", "story^"), self.parent)
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.assertIn("private message", result.stdout)
        self.assertTrue(result.stdout.endswith("Created story from base.\n"))
        self.assertIn("Ran `git add -A`", result.stderr)
        lesson = " ".join(result.stderr.split())
        self.assertIn(f"new commit is: {tip}", lesson)
        self.assertIn("tracks 'base' as the parent", lesson)
        self.assertIn(f"cutoff: {self.parent}", lesson)
        self.assertIn("git show-ref --verify 'refs/heads/base' 'refs/heads/story'", result.stderr)

    def test_preview_explains_only_planned_actions_without_writes(self):
        index = self.repo / ".git/index"
        before = index.read_bytes() if index.exists() else None
        for flags, staging, outcome in [
            ([], "use the current index", "share its tip with no commit"),
            (["-am", "private message"], "git add -A", "A commit would advance only the child"),
        ]:
            with self.subTest(flags=flags):
                plain = self.create("--dry-run", "--no-explain", *flags)
                result = self.create("--dry-run", "--explain=deep", *flags)

                self.assertEqual(plain.stderr, "")
                self.assertEqual(result.stdout, plain.stdout)
                self.assertIn("Would create and switch to story", result.stdout)
                self.assertIn(staging, result.stderr)
                self.assertIn("not executed", result.stderr)
                self.assertIn("HEAD would follow 'story'", result.stderr)
                self.assertIn(outcome, result.stderr)
                self.assertIn(self.parent, result.stderr)
                self.assert_unpublished()
                self.assertEqual(index.read_bytes() if index.exists() else None, before)

    def test_missing_message_explains_temporary_staging_only(self):
        result = self.create("-a", "--explain", status=1)

        self.assertEqual(result.stdout, "")
        diagnostic, _, lesson = result.stderr.partition("Ran `git add -A`")
        self.assertIn("require -m", diagnostic)
        self.assertIn("on a temporary index", lesson)
        self.assertNotIn("on the live index", lesson)
        self.assert_unpublished()
        self.assertEqual(self.git("status", "--porcelain"), "?? private.txt")

    def test_rejected_commit_preserves_diagnostic_and_staged_work(self):
        self.install_hook("pre-commit", "echo rejected >&2\nexit 1")

        result = self.create("-am", "private message", "--explain", status=1)

        self.assertEqual(result.stdout, "switched to story\nswitched to base\n")
        diagnostic, _, lesson = result.stderr.partition("Ran `git add -A`")
        self.assertIn("rejected\nbs: Git commit failed", diagnostic)
        self.assertIn("metadata_saved=false", diagnostic)
        self.assertIn("on the live index", lesson)
        self.assertIn("couldn't verify a new commit", lesson)
        self.assertIn("removed the unchanged child", lesson)
        self.assert_unpublished()
        self.assertEqual(self.git("show", ":private.txt"), "private contents")

    def test_tracking_failure_explains_real_commit_after_recovery_diagnostic(self):
        self.install_hook("post-commit", "echo winner > .git/butter-stacks")

        result = self.create("-am", "private message", "--explain", status=1)

        self.assertIn("private message", result.stdout)
        self.assertNotIn("Created story", result.stdout)
        diagnostic, _, lesson = result.stderr.partition("Ran `git add -A`")
        self.assertIn("metadata was not saved", diagnostic)
        self.assertIn("metadata_saved=false", diagnostic)
        self.assertIn(self.parent, lesson)
        self.assertIn(self.git("rev-parse", "story"), lesson)
        self.assertIn("could not confirm tracking", lesson)
        self.assertIn("bs ls", lesson)
        self.assertEqual(self.git("branch", "--show-current"), "story")
        self.assertEqual(self.git("rev-parse", "story^"), self.parent)
        self.assertEqual(self.git("status", "--porcelain"), "")
        self.assertEqual(self.metadata.read_text(), "winner\n")
