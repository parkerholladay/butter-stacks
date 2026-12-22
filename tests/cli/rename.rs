use super::{
    dry_run::check,
    fs,
    harness::{add_chain, add_layer, bs, git, oid, setup},
};

#[cfg(unix)]
use super::{Terminal, install_executable};

#[test]
fn relinks_an_amended_fork_without_replaying_or_staging() {
    let f = setup();
    let repo = f.root.join("repo");
    add_chain(&f, &["api", "mobile"]);
    add_layer(&f, "web", "api");
    git(&f, &["switch", "api"]);
    git(&f, &["commit", "--amend", "--allow-empty", "-m", "changed"]);
    git(&f, &["config", "branch.api.description", "keep"]);
    fs::write(repo.join("file"), "staged").unwrap();
    git(&f, &["add", "file"]);
    fs::write(repo.join("file"), "unstaged").unwrap();
    fs::write(repo.join("other"), "untracked").unwrap();
    let index = fs::read(repo.join(".git/index")).unwrap();
    let log = fs::read(repo.join(".git/logs/refs/heads/api")).unwrap();
    let metadata = repo.join(".git/butter-stacks");
    let before = fs::read_to_string(&metadata).unwrap();
    let tips = ["rev-parse", "HEAD", "mobile", "web", "trunk"];
    let commits = git(&f, &tips);

    check(&f, &repo, &["rename", "api-v2", "--dry-run"], true);
    bs(&f, &["rename", "api-v2"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "api-v2");
    assert_eq!(git(&f, &tips), commits);
    assert_eq!(
        fs::read_to_string(metadata).unwrap(),
        before.replace("refs/heads/api", "refs/heads/api-v2")
    );
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
    assert_eq!(git(&f, &["show", ":file"]), "staged");
    assert_eq!(fs::read_to_string(repo.join("file")).unwrap(), "unstaged");
    assert_eq!(fs::read_to_string(repo.join("other")).unwrap(), "untracked");
    assert!(
        fs::read(repo.join(".git/logs/refs/heads/api-v2"))
            .unwrap()
            .starts_with(&log)
    );
    assert_eq!(git(&f, &["config", "branch.api-v2.description"]), "keep");
    for child in ["mobile", "web"] {
        git(&f, &["switch", child]);
        bs(&f, &["down"]);
        assert_eq!(git(&f, &["branch", "--show-current"]), "api-v2");
    }
}

#[test]
fn refuses_to_merge_residual_destination_settings_even_with_force() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    git(&f, &["config", "branch.api-v2.remote", "other"]);
    git(
        &f,
        &["config", "branch.api-v2.merge", "refs/heads/unrelated"],
    );

    for flag in ["--dry-run", "--force"] {
        let error = check(&f, &repo, &["rename", "api-v2", flag], false);

        assert!(
            error.contains("settings") && error.contains("api-v2"),
            "{error}"
        );
    }
}

#[test]
fn requires_a_literal_valid_name_and_an_available_direct_destination() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    git(&f, &["branch", "feature/web"]);
    git(
        &f,
        &["symbolic-ref", "refs/heads/alias", "refs/heads/absent"],
    );

    for name in [
        "@{-1}",
        "bad name",
        "HEAD",
        "alias",
        "feature",
        "feature/web",
        "feature/web/child",
    ] {
        check(&f, &repo, &["rename", "-f", name], false);
    }
    assert!(check(&f, &repo, &["rename", "--no-interactive"], false).contains("new name"));
    assert!(check(&f, &repo, &["rename", "--dry-run"], false).contains("new name"));
    check(&f, &repo, &["rename", "api"], true);
    bs(&f, &["rename", "--", "help"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "help");
}

#[test]
fn respects_locks_operations_and_other_worktrees() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    let args = ["rename", "--force", "next"];
    let lock = repo.join(".git/butter-stacks.lock");
    fs::create_dir(&lock).unwrap();
    assert!(check(&f, &repo, &args, false).contains("lock"));
    fs::remove_dir(lock).unwrap();
    let merge = repo.join(".git/MERGE_HEAD");
    fs::write(&merge, oid(&f, "trunk")).unwrap();
    assert!(check(&f, &repo, &args, false).contains("operation"));
    fs::remove_file(merge).unwrap();
    git(&f, &["worktree", "add", "--force", "../other", "api"]);
    assert!(check(&f, &repo, &args, false).contains("worktree"));
    let other = f.root.join("other");
    f.run_git(&other, &["switch", "--detach"]);
    let bisect = repo.join(".git/worktrees/other/BISECT_START");
    fs::write(&bisect, "next\n").unwrap();
    assert!(check(&f, &repo, &args, false).contains("bisect"));
    fs::remove_file(bisect).unwrap();
    f.run_git(&other, &["switch", "trunk"]);

    bs(&f, &args);

    assert_eq!(git(&f, &["branch", "--show-current"]), "next");
}

#[test]
fn previews_and_renames_with_reftable_storage_when_supported() {
    let f = super::Fixture::new();
    let repo = f.root.join("repo");
    fs::create_dir(&repo).unwrap();
    let init = f.run_git_output(
        &repo,
        &["init", "-q", "-b", "trunk", "--ref-format=reftable"],
    );
    if init.status.code() == Some(129)
        && String::from_utf8_lossy(&init.stderr).contains("ref-format")
    {
        eprintln!("Skipping reftable regression: Git init lacks --ref-format");
        return;
    }
    assert!(init.status.success(), "{init:?}");
    assert_eq!(git(&f, &["rev-parse", "--show-ref-format"]), "reftable");
    eprintln!("Testing reftable with {}", git(&f, &["--version"]));
    super::commit_empty(&f, &repo, "root");
    bs(&f, &["init", "trunk"]);
    git(&f, &["switch", "-c", "api"]);
    bs(&f, &["track", "--parent", "trunk"]);
    let tip = oid(&f, "HEAD");
    let alias = "refs/heads/topic/sub/alias";
    git(&f, &["symbolic-ref", alias, "refs/heads/missing"]);

    for name in ["topic", "topic/sub/alias/nested", "topic/sub/alias"] {
        for flag in ["--dry-run", "--force"] {
            let error = check(&f, &repo, &["rename", name, flag], false);

            assert!(
                error.contains("conflicts with an existing local branch"),
                "{error}"
            );
        }
    }
    check(&f, &repo, &["rename", "next", "--dry-run"], true);
    bs(&f, &["rename", "next"]);

    assert_eq!(git(&f, &["symbolic-ref", alias]), "refs/heads/missing");
    assert_eq!(git(&f, &["branch", "--show-current"]), "next");
    assert_eq!(oid(&f, "HEAD"), tip);
    assert_eq!(bs(&f, &["parent"]).trim(), "trunk");
}

#[test]
fn rejects_dangling_symbolic_namespace_conflicts_but_allows_moving_the_source() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    git(
        &f,
        &[
            "symbolic-ref",
            "refs/heads/topic/sub/alias",
            "refs/heads/missing",
        ],
    );

    for name in ["topic", "topic/sub/alias/nested"] {
        for flag in ["--dry-run", "--force"] {
            let error = check(&f, &repo, &["rename", name, flag], false);

            assert!(error.contains("conflict"), "{error}");
        }
    }
    bs(&f, &["rename", "api/sub"]);
    bs(&f, &["rename", "api"]);
    assert_eq!(
        git(&f, &["symbolic-ref", "refs/heads/topic/sub/alias"]),
        "refs/heads/missing"
    );
}

#[test]
fn refuses_source_settings_git_cannot_move_but_allows_unrelated_config() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    git(&f, &["config", "extensions.worktreeConfig", "true"]);
    git(&f, &["config", "include.path", "extra"]);
    fs::write(
        repo.join(".git/extra"),
        "[branch \"api\"]\n description = included\n",
    )
    .unwrap();

    for flag in ["--dry-run", "--force"] {
        let error = check(&f, &repo, &["rename", "next", flag], false);

        assert!(
            error.contains("settings") && error.contains("api"),
            "{error}"
        );
    }
    fs::write(
        repo.join(".git/extra"),
        "[branch \"other\"]\n description = included\n",
    )
    .unwrap();
    git(&f, &["config", "--worktree", "branch.api.remote", "fork"]);
    check(&f, &repo, &["rename", "next", "--dry-run"], false);
    check(&f, &repo, &["rename", "next", "-f"], false);
    git(
        &f,
        &["config", "--worktree", "--unset", "branch.api.remote"],
    );
    git(&f, &["config", "--worktree", "branch.other.remote", "fork"]);
    bs(&f, &["rename", "next"]);
    assert_eq!(git(&f, &["config", "branch.other.remote"]), "fork");
}

#[test]
fn leaves_metadata_untouched_without_suggesting_reversal_if_upstream_mapping_changes() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    git(&f, &["config", "branch.api.remote", "origin"]);
    git(&f, &["config", "branch.api.merge", "refs/heads/api"]);
    git(
        &f,
        &[
            "config",
            "remote.origin.url",
            "https://github.com/team/project.git",
        ],
    );
    for (branch, target) in [("api", "api"), ("next", "web")] {
        let file = format!("{branch}.config");
        git(
            &f,
            &[
                "config",
                &format!("includeIf.onbranch:{branch}.path"),
                &file,
            ],
        );
        fs::write(
            repo.join(".git").join(file),
            format!("[remote \"origin\"]\n fetch = +refs/heads/api:refs/remotes/origin/{target}\n"),
        )
        .unwrap();
        git(
            &f,
            &[
                "update-ref",
                &format!("refs/remotes/origin/{target}"),
                "HEAD",
            ],
        );
    }
    let metadata = repo.join(".git/butter-stacks");
    let before = fs::read(&metadata).unwrap();
    let upstream = ["rev-parse", "--symbolic-full-name", "@{u}"];
    assert_eq!(git(&f, &upstream), "refs/remotes/origin/api");

    let output = f.run_butter(&repo, &["rename", "next", "--force"]);

    assert!(
        !output.status.success() && output.stdout.is_empty(),
        "{output:?}"
    );
    assert_eq!(git(&f, &upstream), "refs/remotes/origin/web");
    assert_eq!(fs::read(metadata).unwrap(), before);
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        !error.contains("upstream stays") && !error.contains("git branch -m"),
        "{error}"
    );
    for part in [
        "upstream",
        "git status",
        "git branch -vv",
        "git reflog",
        "bs ls",
    ] {
        assert!(error.contains(part), "{error}");
    }
}

#[test]
fn guards_both_cached_prs_and_keeps_upstream_and_remote_history() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    git(
        &f,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/team/project.git",
        ],
    );
    git(&f, &["update-ref", "refs/remotes/origin/api", "HEAD"]);
    git(&f, &["branch", "--set-upstream-to=origin/api"]);
    git(
        &f,
        &["config", "--add", "branch.api.merge", "refs/heads/other"],
    );
    let remote = oid(&f, "origin/api");
    let cache = repo.join(".git/butter-stacks-remote");
    let bytes = serde_json::json!({"version":1,"remote":"previous","repository":"github.com/Team/Project","branches":{
        "refs/heads/api":{"observed_at":1,"head_sha":null,"pr":{"state":"open","number":5,"draft":true}},
        "refs/heads/api-v2":{"observed_at":2,"head_sha":null,"pr":{"state":"open","number":7,"title":"secret"}}
    }}).to_string();
    fs::write(&cache, &bytes).unwrap();
    #[cfg(unix)]
    let f = {
        let mut f = f;
        install_executable(
            &f.root.join("gh"),
            "#!/bin/sh\ntouch network; exit 1",
            0o755,
        );
        install_executable(
            &f.root.join("git"),
            "#!/bin/sh\nPATH=${PATH#*:}\ncase $1 in push|fetch|ls-remote) touch network; exit 1;; esac\nexec git \"$@\"",
            0o755,
        );
        f.path = std::env::join_paths(
            std::iter::once(f.root.clone()).chain(std::env::split_paths(&f.path)),
        )
        .unwrap();
        f
    };
    check(&f, &repo, &["rename", "api"], true);
    let preview = check(&f, &repo, &["rename", "-q", "api-v2", "--dry-run"], true);
    let rejected = check(&f, &repo, &["rename", "api-v2"], false);

    let output = f.run_butter(&repo, &["rename", "-q", "api-v2", "-f"]);

    for message in [preview, rejected] {
        for part in [
            "api: PR #5",
            "api-v2: PR #7",
            "last seen open",
            "--force",
            "origin/api",
            "bs submit --dry-run",
        ] {
            assert!(message.contains(part), "{message}");
        }
        assert!(!message.contains("secret"));
        assert!(!message.contains("origin/other"), "{message}");
    }
    assert!(
        output.status.success() && output.stdout.is_empty(),
        "{output:?}"
    );
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("origin/api")
    );
    assert!(!repo.join("network").exists());
    assert_eq!(fs::read_to_string(cache).unwrap(), bytes);
    assert_eq!(
        git(&f, &["rev-parse", "--symbolic-full-name", "@{u}"]),
        "refs/remotes/origin/api"
    );
    assert_eq!(
        git(
            &f,
            &[
                "for-each-ref",
                "--format=%(objectname) %(refname)",
                "refs/remotes"
            ]
        ),
        format!("{remote} refs/remotes/origin/api")
    );
}

#[cfg(unix)]
#[test]
fn inspects_actual_progress_after_git_reports_failure_following_the_move() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "it's", "trunk");
    let metadata = repo.join(".git/butter-stacks");
    let before = fs::read(&metadata).unwrap();
    let tip = oid(&f, "HEAD");
    install_executable(
        &f.root.join("git"),
        "#!/bin/sh\nPATH=${PATH#*:}\nif [ \"$1 $2\" = 'branch -m' ]; then git \"$@\"; exit 1; fi\nexec git \"$@\"",
        0o755,
    );
    let path =
        std::env::join_paths(std::iter::once(f.root.clone()).chain(std::env::split_paths(&f.path)))
            .unwrap();

    let output = f.run_butter_with_path(&repo, &["rename", "-q", "next"], &path);

    assert!(!output.status.success() && output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("git branch -m -- 'it'\\''s'"), "{error}");
    assert_eq!(git(&f, &["branch", "--show-current"]), "next");
    assert_eq!(oid(&f, "HEAD"), tip);
    assert_eq!(fs::read(metadata).unwrap(), before);
    assert!(!repo.join(".git/butter-stacks.lock").exists());
}

#[cfg(unix)]
#[test]
fn edits_the_current_name_in_preview_and_cancels_execution() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    let run = |keys, args: &[&str]| {
        f.terminal_env("python3")
            .env("TERM", "xterm")
            .args([
                "-c",
                r#"
import fcntl, os, pty, select, struct, sys, termios
stdout = os.dup(1)
pid, fd = pty.fork()
if not pid:
    os.dup2(stdout, 1)
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack('HHHH',24,120,0,0))
    os.execv(sys.argv[2],sys.argv[2:])
seen = b''
while b'New branch name:' not in seen:
    if not select.select([fd],[],[],10)[0]:
        os.kill(pid,9)
        raise TimeoutError(seen)
    seen += os.read(fd,4096)
os.write(fd,sys.argv[1].encode())
while select.select([fd],[],[],10)[0]:
    try:
        data = os.read(fd,4096)
    except OSError:
        break
    if not data: break
    seen += data
else:
    os.kill(pid,9)
    raise TimeoutError(seen)
sys.stderr.buffer.write(seen)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid,0)[1]))
"#,
                keys,
                env!("CARGO_BIN_EXE_bs"),
                "rename",
                "--no-color",
            ])
            .args(args)
            .output()
            .unwrap()
    };

    let preview = run("-v2\r", &["--dry-run"]);

    assert!(preview.status.success(), "{preview:?}");
    assert!(
        String::from_utf8(preview.stdout)
            .unwrap()
            .contains("Would rename api to api-v2")
    );
    for keys in ["-partial\x1b", "-partial\x03"] {
        let cancel = run(keys, &[]);

        let text = String::from_utf8(cancel.stderr).unwrap();
        assert_eq!(cancel.status.code(), Some(1), "{text}");
        assert!(cancel.stdout.is_empty());
        assert_eq!(text.matches("✖ Rename cancelled").count(), 1, "{text}");
        assert!(
            !text.contains("<canceled>") && !text.contains("bs:"),
            "{text}"
        );
        assert_eq!(git(&f, &["branch", "--show-current"]), "api");
    }
}

#[cfg(unix)]
#[test]
fn styles_only_the_terminal_stream_and_preserves_quiet_preview() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    fs::write(f.root.join("repo/.git/butter-stacks-remote"), "secret").unwrap();
    let args = ["rename", "next", "--dry-run", "-q"];

    let stdout = f.terminal_output(Terminal::Stdout(120), &args);
    let stderr = f.terminal_output(Terminal::Stderr, &args);

    assert!(stdout.status.success() && stderr.status.success());
    assert!(
        String::from_utf8(stdout.stdout)
            .unwrap()
            .contains("\x1b[1mWould rename")
    );
    assert!(
        String::from_utf8(stderr.stderr)
            .unwrap()
            .contains("\x1b[33m")
    );
    assert!(!stdout.stderr.contains(&27) && !stderr.stdout.contains(&27));
    let preview = String::from_utf8(stderr.stdout).unwrap();
    let (first, last) = preview.split_once("Would relink").unwrap();
    assert!(first.contains("Would rename") && last.contains("live PRs"));
    assert!(!String::from_utf8(stdout.stderr).unwrap().contains("secret"));
}
