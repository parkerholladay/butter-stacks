import hashlib
import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlsplit


SCRIPT = Path(__file__).resolve().parents[1] / "scripts/publish-release.py"
spec = importlib.util.spec_from_file_location("publisher", SCRIPT)
publisher = importlib.util.module_from_spec(spec)
spec.loader.exec_module(publisher)

REPO = "parkerholladay/butter-stacks"
SHA = "a" * 40
TAG = "v1.2.3"
REF = f"refs/tags/{TAG}"
NOTES = "private fixture notes"
DRAFT = dict(id=1, tag_name=TAG, draft=True, name=TAG, body=NOTES, assets=[])
CREATE = ["POST /git/refs", "POST /releases"]
ARCHIVES = {
    "x86_64-unknown-linux-musl": "tar.gz",
    "aarch64-unknown-linux-musl": "tar.gz",
    "aarch64-apple-darwin": "tar.gz",
    "x86_64-pc-windows-msvc": "zip",
}
UPLOAD = ["POST /releases/1/assets"] * (len(ARCHIVES) + 3)
PUBLISH = ["PATCH /releases/1"]


class PublisherTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(directory.name)
        Path("CHANGELOG.md").write_text(f"## [Unreleased]\n\n## 1.2.3\n{NOTES}")
        Path("scripts").mkdir()
        self.files = {"install.sh": b"echo install\n", "install.ps1": b"Write-Output install\r\n"}
        for name, content in self.files.items():
            (Path("scripts") / name).write_bytes(content)
        for target, extension in ARCHIVES.items():
            folder = Path(f"downloaded/release-1-{target}")
            folder.mkdir(parents=True)
            name = f"butter-{TAG}-{target}.{extension}"
            self.files[name] = target.encode()
            (folder / name).write_bytes(self.files[name])
        self.enterContext(patch.dict(os.environ, REPOSITORY=REPO, PUSH_SHA=SHA,
                                     GH_TOKEN="private-token", PR_NUMBER="7", GITHUB_RUN_ATTEMPT="1"))
        self.enterContext(patch.object(publisher, "get_candidate", return_value={"number": 7}))
        self.enterContext(patch.object(publisher, "validate_commit"))
        self.enterContext(patch.object(publisher, "get_version", return_value="1.2.3"))
        self.enterContext(patch.object(publisher.GitHub, "request", self.request))
        self.enterContext(patch.object(subprocess, "run", self.read_tag))
        self.delays = []
        self.enterContext(patch("time.sleep", self.delays.append))
        self.writes = []
        self.assets = []
        self.uploads = {}
        self.corrupt_asset = None
        self.tag = None
        self.tag_response = None
        self.created = {"id": 1}
        self.existing = []
        self.by_id = DRAFT
        self.listed = DRAFT
        self.missing_id = self.missing_list = 0
        self.id_status = 404
        self.duplicate = self.move_tag = self.incomplete = self.uncertain = False

    def read_tag(self, args, **options):
        self.assertEqual(args, ["git", "ls-remote", "--tags", "origin", REF, REF + "^{}"])
        output = f"{self.tag}\t{REF}\n" if self.tag else ""
        if self.writes[:2] == CREATE and self.tag_response is not None:
            if isinstance(self.tag_response, Exception):
                raise self.tag_response
            output = self.tag_response
        return subprocess.CompletedProcess(args, 0, stdout=output)

    def request(self, method, url, data=None, upload=None):
        parsed = urlsplit(url)
        path = parsed.path.removeprefix(f"/repos/{REPO}")
        action = f"{method} {path}"
        if method != "GET":
            self.writes.append(action)
        if action == "POST /git/refs":
            self.tag = data["sha"]
            return {}, {}
        if action == "POST /releases":
            return self.created, {}
        if action == "GET /releases":
            if not self.writes:
                return self.existing, {}
            if self.missing_list:
                self.missing_list -= 1
                return [], {}
            if self.duplicate and "page=2" not in parsed.query:
                return [DRAFT], {"Link": f'<{url}&page=2>; rel="next"'}
            return [self.listed], {}
        if action == "GET /releases/1":
            if self.missing_id:
                self.missing_id -= 1
                raise HTTPError(url, self.id_status, "private-response", {}, None)
            if self.move_tag:
                self.tag = "b" * 40
            return self.by_id, {}
        if action == "POST /releases/1/assets":
            name, = parse_qs(parsed.query)["name"]
            content = upload.read_bytes()
            self.uploads[name] = content
            digest = hashlib.sha256(content).hexdigest() if name != self.corrupt_asset else "0" * 64
            self.assets.append(dict(name=name, size=len(content),
                                    digest="sha256:" + digest, state="uploaded"))
            return {}, {}
        if action == "GET /releases/1/assets":
            return self.assets[:-1] if self.incomplete else self.assets, {}
        if action == "PATCH /releases/1":
            if self.uncertain:
                raise TimeoutError
            return dict(DRAFT, draft=False), {}
        self.fail(action)

    def assert_stopped(self, check, delays=(), writes=CREATE):
        Path("downloaded/SHA256SUMS").unlink(missing_ok=True)
        with self.assertRaises(ValueError) as raised:
            publisher.publish()

        message = str(raised.exception)
        self.assertRegex(message, check)
        self.assertIn("read-only", message)
        self.assertIn("inspect", message)
        for secret in [NOTES, "private-response", "private-token"]:
            self.assertNotIn(secret, message)
        self.assertEqual(self.delays, list(delays))
        self.assertEqual(self.writes, writes)

    def test_waits_for_both_views_without_repeating_writes(self):
        self.missing_id = 2
        self.missing_list = 3

        publisher.publish()

        self.assertEqual(self.delays, [1, 2, 4])
        self.assertEqual(self.writes, CREATE + UPLOAD + PUBLISH)

    def test_times_out_when_id_is_not_visible(self):
        self.missing_id = 4

        self.assert_stopped("ID.*not visible", [1, 2, 4])

    def test_times_out_when_list_is_empty(self):
        self.missing_list = 4

        self.assert_stopped("list.*not visible", [1, 2, 4])

    def test_does_not_retry_other_http_errors(self):
        self.missing_id = 1
        self.id_status = 503

        self.assert_stopped("ID read failed")

    def test_stops_backoff_as_soon_as_conflict_appears(self):
        self.missing_id = 3
        self.missing_list = 1
        self.listed = dict(DRAFT, body="private-response")

        self.assert_stopped("list body mismatch", [1])

    def test_refuses_later_page_duplicate_even_during_id_delay(self):
        self.duplicate = True
        self.missing_id = 1

        self.assert_stopped("ambiguous")

    def test_refuses_invalid_creation_ids(self):
        for value in [True, None, -1, 0, "1"]:
            with self.subTest(value=value):
                self.writes.clear()
                self.tag = None
                self.created = {"id": value}

                self.assert_stopped("ID")

    def test_conflicts_override_delayed_visibility(self):
        for view in ["by_id", "listed"]:
            for field, value in [("id", True), ("id", 2), ("draft", False), ("name", "other"),
                                 ("tag_name", "wrong"),
                                 ("body", "private-response"), ("assets", None), ("assets", [{}])]:
                with self.subTest(view=view, field=field, value=value):
                    self.tag = None
                    self.writes.clear()
                    self.by_id = self.listed = DRAFT
                    setattr(self, view, {**DRAFT, field: value})
                    self.missing_id = int(view == "listed")
                    self.missing_list = int(view == "by_id")

                    check = {"id": "ID", "tag_name": "tag"}.get(field, field)
                    self.assert_stopped(check)

    def test_stops_if_tag_moves_before_upload(self):
        self.move_tag = True

        self.assert_stopped("tag")

    def test_refuses_duplicate_tag_records(self):
        for suffix in ("", "^{}"):
            with self.subTest(suffix=suffix):
                self.writes.clear()
                self.assets.clear()
                self.tag = None
                direct = f"{'c' * 40}\t{REF}\n" if suffix else ""
                ref = REF + suffix
                self.tag_response = direct + f"{'b' * 40}\t{ref}\n{SHA}\t{ref}\n"

                self.assert_stopped("ambiguous.*tag")

    def test_stops_on_failed_tag_lookup_during_visibility_delay(self):
        self.missing_list = 2
        self.tag_response = subprocess.CalledProcessError(128, ["git"], stderr="private-response")

        self.assert_stopped("tag lookup failed")

    def test_stops_on_malformed_tag_lookup(self):
        self.tag_response = "private-response"

        self.assert_stopped("malformed.*tag")

    def test_resolves_annotated_tag_to_peeled_commit(self):
        self.tag_response = f"{'c' * 40}\t{REF}\n{SHA}\t{REF}^{{}}\n"

        publisher.publish()

        self.assertEqual(self.writes, CREATE + UPLOAD + PUBLISH)

    def test_resumes_empty_draft(self):
        self.tag = SHA
        self.existing = [DRAFT]

        publisher.publish()

        self.assertEqual(self.writes, UPLOAD + PUBLISH)

    def test_does_not_retry_missing_existing_draft(self):
        self.tag = SHA
        self.existing = [DRAFT]
        self.missing_id = 1

        self.assert_stopped("ID", writes=[])

    def test_published_release_is_a_noop(self):
        self.tag = SHA
        self.existing = [dict(DRAFT, draft=False)]

        publisher.publish()

        self.assertEqual(self.writes, [])

    def test_refuses_orphan_partial_and_mismatched_releases(self):
        self.tag = SHA
        for rows in [[], [dict(DRAFT, assets=[{}])], [dict(DRAFT, body="other")]]:
            with self.subTest(rows=rows):
                self.existing = rows

                with self.assertRaises(ValueError):
                    publisher.publish()

                self.assertEqual(self.writes, [])

    def test_publishes_archives_and_checkout_installers_with_checksums(self):
        expected = [f"{hashlib.sha256(data).hexdigest()}  {name}"
                    for name, data in self.files.items()]

        publisher.publish()

        self.assertEqual(self.writes, CREATE + UPLOAD + PUBLISH)
        sums = self.uploads.pop("SHA256SUMS")
        self.assertEqual(self.uploads, self.files)
        self.assertCountEqual(sums.decode("ascii").splitlines(), expected)

    def test_missing_linux_arm64_archive_stops_before_tag_creation(self):
        target = "aarch64-unknown-linux-musl"
        archive = f"butter-{TAG}-{target}.tar.gz"
        (Path(f"downloaded/release-1-{target}") / archive).unlink()

        with self.assertRaisesRegex(ValueError, f"missing/duplicate archive {archive}"):
            publisher.publish()

        self.assertEqual(self.writes, [])

    def test_invalid_installer_stops_before_tag_creation(self):
        path = Path("scripts/install.sh")
        for kind in ("missing", "empty", "symlink", "directory"):
            with self.subTest(kind=kind):
                path.unlink(missing_ok=True)
                if kind == "empty":
                    path.touch()
                elif kind == "symlink":
                    path.symlink_to("install.ps1")
                elif kind == "directory":
                    path.mkdir()

                with self.assertRaisesRegex(ValueError, "install.sh"):
                    publisher.publish()

                self.assertEqual(self.writes, [])

    def test_rejects_installer_in_downloaded_archive_tree(self):
        folder = next(Path("downloaded").iterdir())
        (folder / "install.sh").write_bytes(b"unexpected")

        with self.assertRaisesRegex(ValueError, "unexpected files"):
            publisher.publish()

        self.assertEqual(self.writes, [])

    def test_corrupt_installer_upload_prevents_publish(self):
        self.corrupt_asset = "install.ps1"

        with self.assertRaisesRegex(ValueError, "digest"):
            publisher.publish()

        self.assertEqual(self.writes, CREATE + UPLOAD)

    def test_incomplete_upload_prevents_publish(self):
        self.incomplete = True

        with self.assertRaisesRegex(ValueError, "asset set"):
            publisher.publish()

        self.assertEqual(self.writes, CREATE + UPLOAD)

    def test_does_not_retry_uncertain_publication(self):
        self.uncertain = True

        with self.assertRaisesRegex(RuntimeError, "uncertain; do not retry"):
            publisher.publish()

        self.assertEqual(self.writes, CREATE + UPLOAD + PUBLISH)
