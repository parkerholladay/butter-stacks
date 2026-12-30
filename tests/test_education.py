import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SUFFIX = ".exe" if os.name == "nt" else ""


class EducationFixture(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        install = Path(cls.enterClassContext(tempfile.TemporaryDirectory())).resolve()
        cls.bs = shutil.copy(ROOT / f"target/debug/bs{SUFFIX}", install)
        shutil.copy(ROOT / f"education/target/debug/bs-education{SUFFIX}", install)

    def setUp(self):
        self.home = home = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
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


class CreateEducationTests(EducationFixture):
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


def snapshot(root):
    return {path.relative_to(root): path.read_bytes() if path.is_file() else None
            for path in root.rglob("*")}


class FixupEducationTests(EducationFixture):
    def setUp(self):
        super().setUp()
        self.caller = self.repo
        self.env.update(GIT_SEQUENCE_EDITOR=":", GIT_EDITOR=":",
                        LOCALAPPDATA=str(self.home / "data"), XDG_DATA_HOME=str(self.home / "data"))
        data = "Library/Application Support" if sys.platform == "darwin" else "data"
        self.practice = self.home / data / "butter-stacks/fixup"
        self.intro = self.practice.with_name("hello-bs")
        self.git("add", "private.txt")
        self.file.write_text("unstaged caller edit\n")
        self.preferences = Path(self.env["GIT_CONFIG_GLOBAL"])
        self.git("config", "--global", "rebase.autoSquash", "false")
        self.git("config", "--global", "rebase.updateRefs", "false")
        self.caller_before = snapshot(self.caller)
        self.preferences_before = self.preferences.read_bytes()

    def guide(self, *args, status=0, readonly=False):
        if readonly:
            before = snapshot(self.home)

        result = self.execute(self.bs, "guide", *args, status=status)

        if readonly:
            self.assertEqual(snapshot(self.home), before)
        self.assertEqual(snapshot(self.caller), self.caller_before)
        self.assertEqual(self.preferences.read_bytes(), self.preferences_before)
        return result.stdout + "\n" + result.stderr

    def start(self):
        welcome = self.guide("fixup")
        self.repo = self.practice
        self.api = self.repo / "api.js"
        self.config = self.repo / ".git/config"
        self.config_before = self.config.read_bytes()
        return welcome

    def prepare_commit(self):
        self.guide("--next")
        self.git("add", "api.js")
        self.git("commit", "--fixup=api")

    def assert_navigation(self, text, destination):
        if os.name == "nt":
            commands = [line.strip() for line in text.splitlines()
                        if line.lstrip().startswith("Set-Location ")]
            quoted = str(destination).replace("'", "''")
            self.assertEqual(commands, [f"Set-Location -LiteralPath '{quoted}'"])
        else:
            commands = [shlex.split(line) for line in text.splitlines()
                        if line.lstrip().startswith("cd ")]
            self.assertEqual(commands, [["cd", str(destination)]])

    def test_fixup_rewrites_only_the_api_change_and_revisits_the_recap(self):
        for args in [("--dry-run", "fixup"), ("fixup", "--dry-run")]:
            preview = self.guide(*args, readonly=True)
            self.assertIn("fixup", preview)

        welcome = self.start()

        self.assert_navigation(welcome, self.practice)
        self.assertIn("bs guide --next", welcome)
        self.assertFalse(self.intro.exists())
        self.assertFalse((self.repo / ".git/butter-stacks").exists())
        self.assertEqual(self.git("branch", "--show-current"), "web")
        main, api, web = self.git("rev-parse", "main", "api", "web").splitlines()
        self.assertEqual(self.git("rev-parse", "web^", "api^").splitlines(), [api, main])
        self.assertEqual(self.git("diff", "--name-only", "main", "api"), "api.js")
        self.assertEqual(self.git("diff", "--name-only", "api", "web"), "web.js")
        web_file = self.git("show", "web:web.js")
        self.assertNotIn(".sort()", self.api.read_text())
        self.assertIn("bs guide --next", self.guide("fixup", readonly=True))
        self.assertIn("api.js", self.guide("--next", "--dry-run", readonly=True))

        unstaged = self.guide("--next")

        self.assertLess(unstaged.index("git diff"), unstaged.index("git add"))
        self.assertIn("git add api.js", self.guide("--next", readonly=True))
        self.assertEqual(self.git("status", "--porcelain"), " M api.js")
        corrected = self.api.read_text()
        self.assertIn(".sort()", corrected)

        self.git("add", "api.js")
        staged = self.guide("--next", readonly=True)

        self.assertLess(staged.index("git diff --cached"), staged.index("git commit --fixup=api"))
        self.git("commit", "--fixup=api")
        self.assertEqual(self.git("log", "-1", "--format=%s"),
                         "fixup! " + self.git("log", "-1", "--format=%s", "api"))
        self.assertEqual(self.git("rev-parse", "web^"), web)
        committed = self.guide("--next", readonly=True)
        rebase = committed.index("git rebase -i --autosquash --update-refs main")
        self.assertLess(committed.index("worktree"), rebase)
        self.assertLess(committed.index("unrelated"), rebase)
        self.assertIn("update-ref refs/heads/api", committed)
        self.assertIn("todo", committed)
        self.assertEqual(self.config.read_bytes(), self.config_before)

        self.git("rebase", "-i", "--autosquash", "--update-refs", "main")
        recap = self.guide("--next", readonly=True)

        self.assertEqual(self.git("branch", "--show-current"), "web")
        self.assertEqual(self.git("status", "--porcelain"), "")
        new_api, new_web = self.git("rev-parse", "api", "web").splitlines()
        self.assertNotEqual(api, new_api)
        self.assertNotEqual(web, new_web)
        self.assertEqual(self.git("rev-parse", "main", "api^", "web^").splitlines(),
                         [main, main, new_api])
        self.assertEqual(self.git("diff", "--name-only", "main", "api"), "api.js")
        self.assertEqual(self.git("show", "api:api.js"), corrected.rstrip())
        self.assertEqual(self.git("diff", "--name-only", "api", "web"), "web.js")
        self.assertEqual(self.git("show", "web:web.js"), web_file)
        self.assertEqual(self.config.read_bytes(), self.config_before)
        self.assertFalse((self.repo / ".git/butter-stacks").exists())
        self.assertFalse(self.intro.exists())
        self.assertIn("git rebase -i main", recap)
        self.assertIn("rebase.autoSquash", recap)
        self.assertIn("rebase.updateRefs", recap)
        self.assertIn("cutoff", recap)
        self.assertIn("aside", recap)
        self.assertEqual(self.guide("--next", readonly=True), recap)
        self.assertIn("git rebase -i main", self.guide("fixup", readonly=True))

        saved = self.practice.with_name("saved")
        self.practice.rename(saved)
        before = snapshot(saved)
        self.repo = self.caller
        self.start()

        self.assertEqual(snapshot(saved), before)
        self.assertNotIn(".sort()", self.api.read_text())

    def test_missing_companion_blocks_setup_preview_without_creating_practice(self):
        self.bs = shutil.copy(self.bs, self.home)

        recovery = self.guide("fixup", "--dry-run", status=1, readonly=True)

        self.assertIn("bs-education", recovery)
        self.assertIn("bs help guide", recovery)
        self.assertIn("fixup", self.guide("--list", readonly=True))

    def test_next_outside_both_guides_preserves_the_requested_mode(self):
        self.guide("intro")
        self.start()
        self.repo = self.caller
        install = Path(self.enterContext(tempfile.TemporaryDirectory()))
        paired = self.bs
        self.bs = shutil.copy(paired, install)
        peer = install / f"bs-education{SUFFIX}"
        peer.write_text("#!/bin/sh\ntouch launched\nexit 1\n")
        peer.chmod(0o755)

        for flags in [(), ("--dry-run",)]:
            recovery = self.guide("--next", *flags, status=1, readonly=True)

            for mode in ["intro", "fixup", "--next"]:
                self.assertIn(" ".join(("bs guide", mode, *flags)), recovery)
            self.assertEqual(recovery.count("--dry-run"), 3 if flags else 0)
            self.assertFalse((install / "launched").exists())

        self.repo = self.intro
        self.assertIn("bs init main", self.guide("--next", readonly=True))
        self.assertFalse((install / "launched").exists())
        self.repo = self.practice
        self.assertIn("bs help guide", self.guide("--next", status=1, readonly=True))
        self.bs = paired
        self.assertIn("Would prepare api.js", self.guide("--next", "--dry-run", readonly=True))

    def test_accidental_tracking_stops_fixup_without_removing_metadata(self):
        self.start()
        self.execute(self.bs, "init", "main")
        self.assertTrue((self.repo / ".git/butter-stacks").is_file())

        for mode in ["fixup", "--next"]:
            for flags in [(), ("--dry-run",)]:
                with self.subTest(mode=mode, flags=flags):
                    recovery = self.guide(mode, *flags, status=1, readonly=True)

                    self.assertIn("ordinary Git branches", recovery)
                    self.assertIn("without Butter Stacks tracking", recovery)
                    self.assertIn("move it aside", recovery)
                    self.assertIn("bs guide fixup", recovery)

    def test_wrong_branch_blocks_preview_and_preparation_then_resumes_beside_intro(self):
        self.guide("intro")
        intro = snapshot(self.intro)
        self.start()
        self.git("switch", "api")

        for args in [("--next", "--dry-run"), ("--next",)]:
            recovery = self.guide(*args, status=1, readonly=True)
            self.assertIn("web", recovery)

        self.git("switch", "web")
        self.assertIn("git add", self.guide("--next"))
        self.assertEqual(snapshot(self.intro), intro)

    def test_outside_previews_lead_to_an_edit_preview_not_a_live_edit(self):
        self.guide("intro")
        self.repo = self.intro
        self.execute(self.bs, "init", "main")
        self.repo = self.caller
        self.start()
        self.repo = self.caller
        choices = self.guide("--next", "--dry-run", status=1, readonly=True)

        for topic, root in [("intro", self.intro), ("fixup", self.practice)]:
            with self.subTest(topic=topic):
                self.repo = self.caller
                self.assertIn(f"bs guide {topic} --dry-run", choices)
                handoff = self.guide(topic, "--dry-run", readonly=True)

                self.assert_navigation(handoff, root)
                commands = [line.strip() for line in handoff.splitlines()
                            if line.lstrip().startswith("bs guide --next")]
                self.assertEqual(commands, ["bs guide --next --dry-run"])
                self.repo = root
                preview = self.guide(*commands[0].split()[2:], readonly=True)
                self.assertIn("Would prepare api.js", preview)

                self.repo = self.caller
                live = self.guide(topic, readonly=True)
                self.assert_navigation(live, root)
                self.assertIn("  bs guide --next\n", live)
                self.repo = root
                self.assertIn("Prepared api.js", self.guide("--next"))

    def test_unexpected_directory_is_visible_in_recovery_even_with_clean_git_status(self):
        self.guide("intro")
        self.start()
        for root in [self.intro, self.practice]:
            with self.subTest(root=root):
                self.repo = root
                (root / ".private").mkdir()
                self.assertEqual(self.git("status", "--porcelain"), "")

                for args in [("--next", "--dry-run"), ("--next",)]:
                    recovery = self.guide(*args, status=1, readonly=True)

                    for hint in ["git status", "directory", "hidden", "empty"]:
                        self.assertIn(hint, recovery)
                    self.assertNotIn(".private", recovery)

    @unittest.skipUnless(os.name == "posix", "requires a PTY")
    def test_narrow_lesson_prose_wraps_without_changing_commands_or_redirects(self):
        import termios
        import tty

        def terminal(*flags):
            master, slave = os.openpty()
            with os.fdopen(master, "rb", buffering=0) as reader, os.fdopen(slave, "wb") as writer:
                tty.setraw(slave)
                termios.tcsetwinsize(slave, (24, 28))
                subprocess.run([self.bs, "guide", "--next", "--dry-run", *flags],
                               cwd=self.repo, env={**self.env, "TERM": "xterm"},
                               stdout=writer, check=True, timeout=30)
                os.set_blocking(master, False)
                return reader.read().decode()

        self.guide("intro")
        self.start()
        for root in [self.intro, self.practice]:
            with self.subTest(root=root):
                self.repo = root
                before = snapshot(self.home)
                redirected = self.execute(self.bs, "guide", "--next", "--dry-run").stdout

                plain = terminal("--no-color")
                styled = terminal()

                self.assertEqual(snapshot(self.home), before)
                self.assertIn("\033[1mDry run:", styled)
                self.assertIn("\033[36m", styled)
                self.assertEqual(styled.replace("\033[1m", "").replace("\033[36m", "")
                                 .replace("\033[0m", ""), plain)
                self.assertNotIn("\033", plain + redirected)
                self.assertIn("Dry run: No changes. Git cannot verify", redirected)
                self.assertEqual(plain.split(), redirected.split())
                commands = lambda text: [line for line in text.splitlines() if line.startswith("  ")]
                self.assertEqual(commands(plain), commands(redirected))
                for line in plain.splitlines():
                    if not line.startswith("  "):
                        self.assertLessEqual(len(line), 28, line)

    def test_wrong_fixup_target_requires_repair_before_rebase(self):
        self.start()
        self.guide("--next")
        self.git("add", "api.js")
        self.git("commit", "--fixup=web")

        recovery = self.guide("--next", status=1, readonly=True)

        self.assertIn("target api", recovery)
        self.assertIn("git log", recovery)
        self.assertIn("aside", recovery)
        self.assertNotIn("git show web:api.js", recovery)
        self.assertNotIn("git rebase -i --autosquash", recovery)
        subject = self.git("log", "-1", "--format=%s", "api")
        self.git("commit", "--amend", "-m", f"fixup! {subject}")
        self.assertIn("git rebase -i --autosquash", self.guide("--next", readonly=True))

    def assert_committed_mismatch(self, path):
        for flags in [(), ("--dry-run",)]:
            recovery = self.guide("--next", *flags, status=1, readonly=True)

            self.assertIn(f"git show {path}", recovery)
            self.assertIn("aside", recovery)
            self.assertNotIn("target api", recovery)
            self.assertNotIn("git rebase -i", recovery)

    def test_wrong_sorting_change_identifies_the_commit_before_and_after_autosquash(self):
        self.start()
        self.api.write_text("export const search = () => [];\n")
        self.git("add", "api.js")
        self.git("commit", "--fixup=api")

        self.assert_committed_mismatch("web:api.js")

        self.git("rebase", "-i", "--autosquash", "--update-refs", "main")

        self.assert_committed_mismatch("web^:api.js")

    def test_wrong_display_contents_identify_web_after_autosquash(self):
        self.start()
        self.prepare_commit()
        self.git("rebase", "-i", "--autosquash", "--update-refs", "main")
        (self.repo / "web.js").write_text("console.log('wrong display');\n")

        self.git("commit", "-a", "--amend", "--no-edit")

        self.assert_committed_mismatch("web:web.js")

    def test_autosquash_without_update_refs_leaves_api_behind(self):
        self.start()
        old_api = self.git("rev-parse", "api")
        self.prepare_commit()
        self.git("rebase", "-i", "--autosquash", "--no-update-refs", "main")

        recovery = self.guide("--next", status=1, readonly=True)

        self.assertIn("api", recovery)
        self.assertIn("update-refs", recovery)
        self.assertIn("git show web^:api.js", recovery)
        self.assertEqual(self.git("rev-parse", "api"), old_api)
        self.assertNotEqual(self.git("rev-parse", "web^"), old_api)
        self.git("branch", "-f", "api", "web^")
        self.assertIn("git rebase -i main", self.guide("--next", readonly=True))
