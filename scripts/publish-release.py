#!/usr/bin/env python3
"""Select and publish Butter's checked-out release commit through GitHub's API."""

import argparse
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request

API = "https://api.github.com"
PREFIX = "release-plz-"
TARGETS = {
    "x86_64-unknown-linux-musl": "tar.gz",
    "aarch64-apple-darwin": "tar.gz",
    "x86_64-pc-windows-msvc": "zip",
}


class GitHub:
    def __init__(self, token, repository):
        self.token = token
        self.repository = repository
        self.repository_id = None

    def request(self, method, url, data=None, upload=None):
        parsed = urllib.parse.urlparse(url)
        if parsed.scheme != "https" or parsed.hostname not in {
            "api.github.com", "uploads.github.com"
        } or parsed.username or parsed.password:
            raise ValueError("refusing untrusted GitHub URL")
        headers = {
            "Accept": "application/vnd.github+json",
            "Authorization": "Bearer " + self.token,
            "X-GitHub-Api-Version": "2022-11-28",
        }
        body = None
        if data is not None:
            headers["Content-Type"] = "application/json"
            body = json.dumps(data).encode()
        if upload is not None:
            headers["Content-Type"] = "application/octet-stream"
            body = pathlib.Path(upload).read_bytes()
        request = urllib.request.Request(url, data=body, headers=headers, method=method)
        try:
            with urllib.request.build_opener(NoRedirect()).open(request, timeout=30) as response:
                payload = response.read()
                return (json.loads(payload) if payload else None, response.headers)
        except urllib.error.HTTPError:
            raise

    def api(self, method, path, data=None):
        return self.request(method, API + "/repos/" + self.repository + path, data)[0]

    def pages(self, path):
        url = API + "/repos/" + self.repository + path
        rows = []
        visited = set()
        expected_path = urllib.parse.urlparse(
            API + "/repos/" + self.repository + path
        ).path
        while url:
            parsed = urllib.parse.urlparse(url)
            if (
                parsed.hostname != "api.github.com"
                or parsed.scheme != "https"
                or parsed.username
                or parsed.password
                or parsed.port not in (None, 443)
            ):
                raise ValueError("untrusted pagination URL")
            if url in visited:
                raise ValueError("repeated pagination URL")
            if len(visited) >= 100:
                raise ValueError("pagination limit exceeded")
            visited.add(url)
            valid_path = parsed.path == expected_path
            if not valid_path and parsed.path.startswith("/repositories/"):
                valid_path = parsed.path == self.get_numeric_path(expected_path)
            if not valid_path:
                raise ValueError("untrusted pagination URL")
            payload, headers = self.request("GET", url)
            if not isinstance(payload, list) or any(not isinstance(row, dict) for row in payload):
                raise ValueError("malformed GitHub list")
            rows.extend(payload)
            links = headers.get("Link", "")
            next_urls = [
                part.split(";", 1)[0].strip()[1:-1]
                for part in links.split(",") if 'rel="next"' in part
            ]
            if len(next_urls) > 1:
                raise ValueError("ambiguous pagination")
            url = next_urls[0] if next_urls else ""
        return rows

    def get_numeric_path(self, expected_path):
        if self.repository_id is None:
            metadata, _ = self.request(
                "GET", API + "/repos/" + self.repository
            )
            if (
                not isinstance(metadata, dict)
                or type(metadata.get("id")) is not int
                or metadata["id"] <= 0
                or metadata.get("full_name") != self.repository
            ):
                raise ValueError("invalid canonical repository metadata")
            self.repository_id = metadata["id"]
        prefix = "/repos/" + self.repository
        if not expected_path.startswith(prefix):
            raise ValueError("invalid canonical operation path")
        return "/repositories/" + str(self.repository_id) + expected_path[len(prefix):]


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, response, code, message, headers, new_url):
        return None


def get_repo():
    repo = os.environ["REPOSITORY"]
    if repo != "parkerholladay/butter-stacks":
        raise ValueError("non-canonical repository")
    return repo


def get_associations(client, sha):
    return client.pages(f"/commits/{sha}/pulls")


def get_candidate(client, sha):
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        raise ValueError("push SHA must be a full Git object ID")
    rows = get_associations(client, sha)
    matches = []
    for row in rows:
        head = row.get("head")
        if not isinstance(head, dict) or not isinstance(head.get("ref"), str):
            raise ValueError("malformed pull request association")
        if head["ref"].startswith(PREFIX):
            matches.append(row)
    if len(matches) > 1:
        raise ValueError("ambiguous release pull requests")
    if not matches:
        return None
    row = matches[0]
    base, head = row.get("base"), row.get("head")
    if not isinstance(base, dict) or not isinstance(head, dict):
        raise ValueError("malformed pull request association")
    for association in (base, head):
        repository = association.get("repo")
        if (
            not isinstance(repository, dict)
            or not isinstance(repository.get("full_name"), str)
            or not repository["full_name"]
        ):
            raise ValueError("malformed pull request association")
    if (
        row.get("state") != "closed"
        or not isinstance(row.get("merged_at"), str)
        or row.get("merge_commit_sha") != sha
        or base.get("ref") != "main"
        or base["repo"]["full_name"] != get_repo()
        or head["repo"]["full_name"] != get_repo()
    ):
        return None
    if type(row.get("number")) is not int or row["number"] <= 0:
        raise ValueError("invalid pull request number")
    return row


def select():
    sha = os.environ["PUSH_SHA"]
    client = GitHub(os.environ["GH_TOKEN"], get_repo())
    row = get_candidate(client, sha)
    output = pathlib.Path(os.environ["GITHUB_OUTPUT"])
    output.write_text(
        f"should_release={'true' if row else 'false'}\n"
        f"pr_number={row['number'] if row else ''}\n"
    )


def execute(*args):
    return subprocess.check_output(args, text=True).strip()


def get_version():
    pkgid = execute("cargo", "pkgid", "--locked", "--offline", "butter-stacks")
    version = pkgid.rsplit("#", 1)[-1].rsplit("@", 1)[-1]
    if not re.fullmatch(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)", version):
        raise ValueError("invalid stable Cargo version")
    return version


def get_notes(version):
    lines = pathlib.Path("CHANGELOG.md").read_text().splitlines()
    start = next(i for i, line in enumerate(lines) if line.strip() == "## [Unreleased]")
    index = start + 1
    while index < len(lines) and not lines[index].strip():
        index += 1
    if index == len(lines):
        raise ValueError("missing versioned changelog entry")
    heading = lines[index].strip()
    match = re.fullmatch(
        r"## \[(\d+\.\d+\.\d+)\]\([^)]+\)(?: - \d{4}-\d{2}-\d{2})?"
        r"|## (\d+\.\d+\.\d+)",
        heading,
    )
    if not match or (match.group(1) or match.group(2)) != version:
        raise ValueError("first changelog entry does not match Cargo version")
    body = []
    for line in lines[index + 1:]:
        if line.startswith("## "):
            break
        body.append(line)
    notes = "\n".join(body).strip()
    if not notes:
        raise ValueError("empty release notes")
    return notes


def validate_commit(client, sha, number):
    if not re.fullmatch(r"[0-9a-f]{40}", sha):
        raise ValueError("event SHA must be a full Git object ID")
    if execute("git", "rev-parse", "HEAD") != sha:
        raise ValueError("checked-out commit differs from event SHA")
    symbolic_ref = subprocess.run(
        ["git", "symbolic-ref", "--quiet", "HEAD"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    if symbolic_ref.returncode == 0:
        raise ValueError("event checkout must be detached")
    if symbolic_ref.returncode != 1:
        raise RuntimeError(
            f"could not verify detached event checkout (git symbolic-ref exited {symbolic_ref.returncode})"
        )
    parents = execute("git", "rev-list", "--parents", "-n", "1", sha).split()
    if len(parents) != 2:
        raise ValueError("event commit must have exactly one parent")
    pr = client.api("GET", f"/pulls/{number}")
    if (
        not isinstance(pr, dict) or pr.get("state") != "closed"
        or not isinstance(pr.get("merged_at"), str)
        or pr.get("merge_commit_sha") != sha
        or pr.get("base", {}).get("ref") != "main"
        or pr.get("base", {}).get("repo", {}).get("full_name") != get_repo()
        or pr.get("head", {}).get("repo", {}).get("full_name") != get_repo()
    ):
        raise ValueError("release PR no longer matches event")
    commits = client.pages(f"/pulls/{number}/commits")
    head_sha = pr.get("head", {}).get("sha")
    if not isinstance(head_sha, str) or not re.fullmatch(r"[0-9a-f]{40}", head_sha):
        raise ValueError("PR head SHA must be a full Git object ID")
    if len(commits) != 1 or commits[0].get("sha") != head_sha or head_sha == sha:
        raise ValueError("release PR must contain one distinct commit")
    resolved = subprocess.run(
        ["git", "cat-file", "-e", head_sha + "^{commit}"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    ref = head_sha
    if resolved.returncode:
        execute("git", "fetch", "--no-tags", "origin",
                f"refs/pull/{number}/head:refs/agent/release-pr-head")
        ref = "refs/agent/release-pr-head"
    if execute("git", "rev-parse", ref) != head_sha:
        raise ValueError("PR head differs from validated API SHA")
    ancestry = subprocess.run(["git", "merge-base", "--is-ancestor", head_sha, sha])
    if ancestry.returncode != 1:
        raise ValueError("PR head must not be an ancestor of event commit")


def get_tag_sha(tag):
    result = subprocess.run(
        ["git", "ls-remote", "--tags", "origin", f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"],
        check=True, text=True, capture_output=True,
    )
    direct, peeled = {}, {}
    for line in result.stdout.splitlines():
        fields = line.split()
        if len(fields) != 2 or not re.fullmatch(r"[0-9a-f]{40}", fields[0]):
            raise ValueError("malformed ls-remote response")
        if fields[1] not in {f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"}:
            raise ValueError("unexpected remote tag ref")
        if fields[1].endswith("^{}"):
            peeled[fields[1][:-3]] = fields[0]
        else:
            direct[fields[1]] = fields[0]
    if len(direct) > 1 or len(peeled) > 1 or (peeled and not direct):
        raise ValueError("ambiguous remote tag")
    return direct.get(f"refs/tags/{tag}"), peeled.get(f"refs/tags/{tag}", direct.get(f"refs/tags/{tag}"))


def require_empty_assets(release):
    if not isinstance(release, dict) or release.get("assets") != []:
        raise ValueError("release assets must be an explicit empty list")


def get_assets(root, version):
    expected = {}
    expected_dirs = set()
    for target, extension in TARGETS.items():
        name = f"butter-v{version}-{target}.{extension}"
        directory = root / f"release-{os.environ['GITHUB_RUN_ATTEMPT']}-{target}"
        expected_dirs.add(directory)
        matches = [directory / name]
        if (
            not directory.is_dir() or directory.is_symlink()
            or matches[0].is_symlink() or not matches[0].is_file()
        ):
            raise ValueError(f"missing/duplicate archive {name}")
        expected[name] = matches[0]
    children = list(root.iterdir())
    if set(children) != expected_dirs:
        raise ValueError("unexpected artifact target directory")
    actual_paths = [path for path in root.rglob("*")]
    if any(path.is_symlink() for path in actual_paths):
        raise ValueError("artifact tree contains a symlink")
    actual_files = [path for path in actual_paths if path.is_file()]
    if len(actual_files) != 3 or {path.name for path in actual_files} != set(expected):
        raise ValueError("artifact directories contain unexpected files")
    assets = dict(expected)
    for name, path in expected.items():
        if path.stat().st_size == 0:
            raise ValueError("empty archive")
    checksums = root / "SHA256SUMS"
    checksums.write_text("".join(
        f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {name}\n"
        for name, path in expected.items()
    ))
    assets[checksums.name] = checksums
    return assets


def publish():
    repo, sha = get_repo(), os.environ["PUSH_SHA"]
    client = GitHub(os.environ["GH_TOKEN"], repo)
    number = int(os.environ["PR_NUMBER"])
    candidate = get_candidate(client, sha)
    if candidate is None or candidate["number"] != number:
        raise ValueError("release PR selection changed")
    validate_commit(client, sha, number)
    version, notes = get_version(), None
    notes = get_notes(version)
    tag = "v" + version
    direct, target = get_tag_sha(tag)
    releases = client.pages("/releases?per_page=100")
    matching = [release for release in releases if release.get("tag_name") == tag]
    if len(matching) > 1:
        raise ValueError("ambiguous releases for tag")
    release = matching[0] if matching else None
    if target and target != sha:
        raise ValueError("remote tag points at another commit")
    if release and release.get("draft") is False and target == sha:
        print("matching release already published; no writes")
        return
    if release is not None:
        require_empty_assets(release)
    if release and (not target or release.get("draft") is not True or release.get("assets")):
        raise ValueError("tag/release is incomplete or not an empty draft")
    if target and not release:
        raise ValueError("tag exists without a matching draft")
    assets = get_assets(pathlib.Path("downloaded"), version)
    if not release:
        client.api("POST", "/git/refs", {
            "ref": "refs/tags/" + tag, "sha": sha,
        })
        direct, target = get_tag_sha(tag)
        if not direct or target != sha:
            raise ValueError("created tag did not resolve to event SHA")
        client.api("POST", "/releases", {
            "tag_name": tag, "name": tag, "target_commitish": sha,
            "body": notes, "draft": True,
        })
        matches = [item for item in client.pages("/releases?per_page=100")
                   if item.get("tag_name") == tag]
        if len(matches) != 1 or matches[0].get("draft") is not True or matches[0].get("assets"):
            raise ValueError("new draft could not be uniquely verified")
        release = matches[0]
        require_empty_assets(release)
    release_id = release.get("id")
    if type(release_id) is not int or release_id <= 0:
        raise ValueError("invalid release ID")
    expected_body = release.get("body")
    if release.get("tag_name") != tag or release.get("name") != tag or expected_body != notes:
        raise ValueError("draft metadata differs from checked-out changelog")
    current = client.api("GET", f"/releases/{release_id}")
    if (
        not isinstance(current, dict) or type(current.get("id")) is not int
        or current.get("id") != release_id or current.get("tag_name") != tag
        or current.get("name") != tag or current.get("body") != notes
        or current.get("draft") is not True or get_tag_sha(tag)[1] != sha
    ):
        raise ValueError("draft/tag changed before upload")
    require_empty_assets(current)
    upload_url = f"https://uploads.github.com/repos/{repo}/releases/{release_id}/assets"
    for name, path in assets.items():
        url = upload_url + "?name=" + urllib.parse.quote(name)
        client.request("POST", url, upload=path)
    remote_assets = client.pages(f"/releases/{release_id}/assets?per_page=100")
    if len(remote_assets) != len(assets) or len({a.get("name") for a in remote_assets}) != len(assets):
        raise ValueError("uploaded asset set mismatch")
    for asset in remote_assets:
        path = assets.get(asset.get("name"))
        if (
            path is None or type(asset.get("size")) is not int
            or asset["size"] != path.stat().st_size
            or asset.get("digest") != "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()
            or asset.get("state") != "uploaded"
        ):
            raise ValueError("uploaded asset digest/size/state mismatch")
    current = client.api("GET", f"/releases/{release_id}")
    if (
        not isinstance(current, dict) or type(current.get("id")) is not int
        or current.get("id") != release_id or current.get("tag_name") != tag
        or current.get("name") != tag or current.get("body") != notes
        or current.get("draft") is not True or get_tag_sha(tag)[1] != sha
    ):
        raise ValueError("draft changed after upload")
    try:
        result = client.api("PATCH", f"/releases/{release_id}", {"draft": False})
    except Exception as error:
        raise RuntimeError(
            "publish response is uncertain; do not retry; owner must reconcile read-only"
        ) from error
    if (
        not isinstance(result, dict) or type(result.get("id")) is not int
        or result.get("id") != release_id or result.get("tag_name") != tag
        or result.get("name") != tag or result.get("draft") is not False
        or result.get("body") != notes
    ):
        raise RuntimeError(
            "publish response is uncertain; do not retry; owner must reconcile read-only"
        )


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("command", choices=("select", "publish"))
    args = parser.parse_args()
    (select if args.command == "select" else publish)()


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        print(f"release publisher failed: {error}", file=sys.stderr)
        sys.exit(1)
