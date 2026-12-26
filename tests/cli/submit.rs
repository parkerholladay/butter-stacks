use super::harness::git;
use super::{Fixture, fs, install_executable};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

fn get_fake_gh() -> &'static Path {
    static GH: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    GH.get_or_init(build_fake_gh)
        .as_deref()
        .unwrap_or_else(|error| panic!("cannot prepare fake_gh: {error}"))
}

fn build_fake_gh() -> Result<PathBuf, String> {
    let output = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "test",
            "--locked",
            "--offline",
            "--test",
            "fake_gh",
            "--no-run",
            "--message-format=json",
        ])
        .output()
        .map_err(|error| format!("cannot run Cargo: {error}"))?;
    let messages = String::from_utf8_lossy(&output.stdout);
    if output.status.success() {
        for line in messages.lines() {
            let message: Value = serde_json::from_str(line)
                .map_err(|error| format!("invalid Cargo message {line}: {error}"))?;
            if message["reason"] == "compiler-artifact"
                && message["target"]["name"] == "fake_gh"
                && message["target"]["kind"] == json!(["test"])
                && let Some(path) = message["executable"].as_str()
                && Path::new(path).is_absolute()
            {
                return Ok(path.into());
            }
        }
    }
    Err(format!(
        "Cargo did not build the fake_gh test executable ({}):\n{}\n{messages}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn run(f: &Fixture, args: &[&str], success: bool) -> String {
    let out = f.run_butter(&f.root.join("repo"), args);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.success(), success, "{args:?}: {text}");
    text
}

const CHECKING: &str = "Checking stack and existing PRs…\n";
const UPDATING: &str = "Updating stack navigation comments…\n";

fn format_publication(rows: &str) -> String {
    format!("{CHECKING}{rows}{UPDATING}")
}

fn save(f: &Fixture, state: &Value) {
    fs::write(f.root.join("state"), state.to_string()).unwrap();
}

fn state(f: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(f.root.join("state")).unwrap()).unwrap()
}

fn cache_path(f: &Fixture) -> PathBuf {
    f.root.join("repo/.git/butter-stacks-remote")
}

fn cache(f: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(cache_path(f)).unwrap()).unwrap()
}

fn assert_tracking(f: &Fixture, branch: &str, remote: &str, target: &str) {
    assert_eq!(
        git(f, &["config", &format!("branch.{branch}.remote")]),
        remote
    );
    assert_eq!(
        git(f, &["config", &format!("branch.{branch}.merge")]),
        format!("refs/heads/{target}")
    );
    assert_eq!(
        git(
            f,
            &[
                "rev-parse",
                "--symbolic-full-name",
                &format!("{branch}@{{upstream}}")
            ]
        ),
        format!("refs/remotes/{remote}/{target}")
    );
}

fn snapshot_preview(f: &Fixture) -> Value {
    let files = [
        "b",
        ".git/config",
        ".git/index",
        ".git/HEAD",
        ".git/butter-stacks",
        ".git/butter-stacks-tips",
        ".git/butter-stacks-remote",
        ".git/butter-stacks-remote.lock",
        "../state",
    ]
    .map(|name| {
        let path = f.root.join("repo").join(name);
        (path.exists(), fs::read(path).ok())
    });
    json!([
        files,
        git(f, &["show-ref"]),
        git(f, &["--git-dir=../remote", "show-ref"])
    ])
}

fn calls(f: &Fixture) -> String {
    let path = f.root.join("calls");
    let log = fs::read_to_string(&path).unwrap();
    fs::write(path, "").unwrap();
    log
}

fn assert_read_only(log: &str) {
    for line in log.lines() {
        if let Some(fields) = line.strip_prefix("POST graphql ") {
            let fields: Value = serde_json::from_str(fields).unwrap();
            let query = fields["query"].as_str().unwrap();
            assert!(query.starts_with("query") && !query.contains("mutation"));
        } else {
            assert!(
                !["POST", "PATCH", "DELETE", "PUT", "git push", "git fetch"]
                    .iter()
                    .any(|prefix| line.starts_with(prefix)),
                "{line}"
            );
        }
    }
}

fn setup() -> Fixture {
    let mut f = Fixture::new();
    f.create_checkout(&f.root.join("repo"));
    git(&f, &["config", "user.name", "Butter"]);
    git(&f, &["config", "user.email", "test@example.invalid"]);
    git(&f, &["init", "--bare", "../remote"]);
    git(&f, &["remote", "add", "origin", "../remote"]);
    git(&f, &["push", "origin", "trunk"]);
    run(&f, &["init", "trunk"], true);
    for branch in ["other", "a", "b", "c"] {
        git(&f, &["switch", "-c", branch]);
        fs::write(f.root.join("repo").join(branch), branch).unwrap();
        git(&f, &["add", branch]);
        git(&f, &["commit", "-m", &format!("Add {branch}")]);
        if branch == "other" {
            git(&f, &["switch", "trunk"]);
        }
    }
    run(&f, &["track", "other", "--parent", "trunk"], true);
    run(
        &f,
        &[
            "track", "c", "--parent", "b", "--parent", "a", "--parent", "trunk",
        ],
        true,
    );
    git(&f, &["switch", "b"]);
    save(&f, &json!({"prs":[],"comments":[]}));
    let bin = f.root.join("bin");
    fs::create_dir(&bin).unwrap();
    std::os::unix::fs::symlink(get_fake_gh(), bin.join("gh")).unwrap();
    install_executable(
        &bin.join("git"),
        r#"#!/bin/sh
echo "git $*" >> ../calls
PATH=${PATH#*:}
if [ "$1 $2" = 'remote get-url' ]; then
    git "$@" | sed 's|^\.\./remote$|https://github.com/team/example.git|'
else
    exec git "$@"
fi
"#,
        0o755,
    );
    f.path =
        std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&f.path))).unwrap();
    f
}

#[test]
fn submit_repairs_only_selected_cutoffs_and_publishes_verified_tips() {
    let f = setup_rewrite();
    let metadata = f.root.join("repo/.git/butter-stacks");
    let before = snapshot_preview(&f);
    calls(&f);

    let dry = run(&f, &["submit", "--dry-run"], true);
    assert_eq!(snapshot_preview(&f), before);
    assert_read_only(&calls(&f));
    let applied = run(&f, &["submit"], true);

    assert!(
        dry.contains("Would repair cutoff for b") && !dry.contains("Would repair cutoff for c")
    );
    assert!(applied.contains("Repaired cutoff for b"));
    assert!(!fs::read_to_string(metadata).unwrap().contains(&format!(
        "refs/heads/c\trefs/heads/b\t{}",
        git(&f, &["rev-parse", "b"])
    )));
    assert!(cache(&f)["branches"].get("refs/heads/c").is_none());
    assert!(run(&f, &["submit", "--stack"], true).contains("Repaired cutoff for c"));
    for branch in ["a", "b", "c"] {
        let tip = git(&f, &["rev-parse", branch]);
        assert_eq!(git(&f, &["--git-dir=../remote", "rev-parse", branch]), tip);
        assert_eq!(
            cache(&f)["branches"][format!("refs/heads/{branch}")]["pushed_sha"],
            tip
        );
    }
}

fn setup_rewrite() -> Fixture {
    let f = setup();
    rewrite_stack(&f);
    f
}

fn rewrite_stack(f: &Fixture) {
    git(f, &["switch", "c"]);
    fs::write(f.root.join("repo/fix"), "fixed").unwrap();
    git(f, &["add", "fix"]);
    git(f, &["commit", "--fixup=a"]);
    git(
        f,
        &[
            "-c",
            "sequence.editor=true",
            "rebase",
            "-i",
            "--autosquash",
            "--update-refs",
            "trunk",
        ],
    );
    git(f, &["switch", "b"]);
}

#[test]
fn submit_uses_sibling_proof_without_publishing_or_updating_that_sibling() {
    let f = setup();
    git(&f, &["switch", "-c", "arm"]);
    git(&f, &["commit", "--allow-empty", "-m", "arm"]);
    run(&f, &["track", "--parent", "b"], true);
    rewrite_stack(&f);
    git(&f, &["switch", "arm"]);
    git(&f, &["merge", "--no-edit", "b"]);
    let tip_row = || {
        let tips: Value =
            serde_json::from_slice(&fs::read(f.root.join("repo/.git/butter-stacks-tips")).unwrap())
                .unwrap();
        tips["refs/heads/c"].clone()
    };
    let before = tip_row();

    let output = run(&f, &["submit", "--stack"], true);

    assert!(output.contains("Repaired cutoff for b"));
    assert!(!output.contains("Repaired cutoff for c"));
    assert_eq!(tip_row(), before);
    assert!(!git(&f, &["--git-dir=../remote", "show-ref"]).contains("refs/heads/c"));
    assert!(run(&f, &["ls", "--long"], true).contains("Add c"));
}

#[test]
fn submit_defers_repairs_until_pr_planning_and_reports_them_on_push_failure() {
    let f = setup_rewrite();
    let tips = f.root.join("repo/.git/butter-stacks-tips");
    let saved = fs::read(&tips).unwrap();
    fs::remove_file(&tips).unwrap();
    let before = snapshot_preview(&f);

    assert!(run(&f, &["submit"], false).contains("stale cutoff"));
    assert_eq!(snapshot_preview(&f), before);
    fs::write(tips, saved).unwrap();
    let mut data = state(&f);
    data["pull_errors"] = json!({"b":"transport"});
    save(&f, &data);
    let before = snapshot_preview(&f);
    let error = run(&f, &["submit"], false);

    assert!(!error.contains("stale cutoff"), "{error}");
    assert_eq!(snapshot_preview(&f), before);
    data["pull_errors"] = json!({});
    save(&f, &data);
    install_executable(
        &f.root.join("repo/.git/hooks/pre-push"),
        "#!/bin/sh\nexit 1\n",
        0o700,
    );
    let error = run(&f, &["submit", "--quiet"], false);
    assert!(
        error.contains("Repaired cutoff for b") && error.contains("push of a stopped"),
        "{error}"
    );
    assert!(!cache_path(&f).exists());
    assert!(!run(&f, &["submit", "--dry-run"], true).contains("Would repair"));
}

#[test]
fn no_verify_skips_pre_push_for_every_selected_branch() {
    let f = setup();
    install_executable(
        &f.root.join("repo/.git/hooks/pre-push"),
        "#!/bin/sh\necho blocked >> .git/push-log\nexit 1\n",
        0o700,
    );
    let log = f.root.join("repo/.git/push-log");
    let remote = || git(&f, &["--git-dir=../remote", "show-ref"]);
    let original = remote();

    run(&f, &["submit"], false);

    assert_eq!(fs::read_to_string(&log).unwrap(), "blocked\n");
    assert_eq!(remote(), original);
    let before = snapshot_preview(&f);

    run(&f, &["submit", "--no-verify", "--stack", "--dry-run"], true);

    assert_eq!(snapshot_preview(&f), before);
    run(&f, &["submit", "--stack", "--no-verify"], true);
    assert_eq!(fs::read_to_string(log).unwrap(), "blocked\n");
    for branch in ["a", "b", "c"] {
        assert_eq!(
            git(&f, &["--git-dir=../remote", "rev-parse", branch]),
            git(&f, &["rev-parse", branch])
        );
    }
}

fn switch_to_tracked_branch(f: &Fixture, branch: &str, parent: &str) {
    git(f, &["switch", "-c", branch, parent]);
    run(f, &["track", branch, "--parent", parent], true);
}

fn setup_fork() -> Fixture {
    let f = setup();
    switch_to_tracked_branch(&f, "arm", "a");
    git(&f, &["commit", "--allow-empty", "-m", "Add arm"]);
    git(&f, &["switch", "a"]);
    f
}

fn run_interactive(f: &Fixture, args: &[&str], success: bool) -> std::process::Output {
    let out = f
        .terminal_env("python3")
        .args([
            "-c",
            r#"
import os, select, subprocess, sys, tty
master, slave = os.openpty()
tty.setraw(slave)
child = subprocess.run(sys.argv[1:], stdin=slave, stderr=slave, timeout=15)
while select.select([master], [], [], 0)[0]:
    sys.stderr.buffer.write(os.read(master, 4096))
sys.exit(child.returncode)
"#,
            env!("CARGO_BIN_EXE_bs"),
            "--no-color",
        ])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{out:?}");
    out
}

#[test]
fn opens_only_the_last_published_pr_after_navigation_even_on_forks() {
    let f = setup_fork();
    run(&f, &["submit"], true);
    let mut data = state(&f);
    data["prs"][0]["number"] = json!(9);
    data["comments"] = json!([]);
    save(&f, &data);
    assert!(!calls(&f).contains("WEB "));

    let out = run_interactive(&f, &["s", "--stack", "-q"], true);
    let log = calls(&f);

    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    assert_eq!(log.matches("WEB ").count(), 1);
    assert!(log.ends_with("WEB https://github.com/team/example/pull/4 {}\n"));
    assert!(log.contains("POST repos/team/example/issues/4/comments"));

    git(&f, &["switch", "b"]);
    let out = run_interactive(&f, &["submit"], true);
    let log = calls(&f);

    assert!(String::from_utf8_lossy(&out.stdout).contains("pull/3 (up to date)"));
    assert_eq!(log.matches("WEB ").count(), 1);
    assert!(log.ends_with("WEB https://github.com/team/example/pull/3 {}\n"));
}

#[test]
fn skips_browser_on_preview_comment_failure_and_opt_out() {
    let f = setup();
    let mut data = state(&f);
    data["fail"] = json!("POST repos/team/example/issues/2/comments");
    save(&f, &data);

    run_interactive(&f, &["submit", "--dry-run"], true);
    let out = run_interactive(&f, &["submit"], false);

    assert!(String::from_utf8_lossy(&out.stderr).contains("writing comment for #2"));
    assert!(!calls(&f).contains("WEB "));

    let mut data = state(&f);
    data["fail"] = Value::Null;
    save(&f, &data);

    run_interactive(&f, &["submit", "--no-interactive"], true);
    run_interactive(&f, &["submit", "--no-web", "--stack", "--no-verify"], true);

    assert!(!calls(&f).contains("WEB "));
}

#[test]
fn warns_with_a_manual_link_without_failing_quiet_submit() {
    let f = setup();
    let mut data = state(&f);
    data["fail"] = json!("WEB");
    save(&f, &data);

    let out = run_interactive(&f, &["submit", "-q"], true);
    let error = String::from_utf8(out.stderr).unwrap();

    assert!(out.stdout.is_empty());
    assert!(error.contains("bs:") && error.contains("https://github.com/team/example/pull/2"));
    assert!(!error.contains("rerun") && !error.contains("browser stderr"));
}

#[test]
fn rejects_duplicate_or_valued_no_web_with_submit_usage() {
    let f = Fixture::new();
    fs::create_dir_all(f.root.join("repo")).unwrap();
    for args in ["--no-web --no-web", "--no-web=true", "--no-web false"] {
        let args = format!("submit {args}");

        let error = run(&f, &args.split_whitespace().collect::<Vec<_>>(), false);

        assert!(error.contains("[--no-web]"), "{error}");
    }
}

fn run_submit(f: &Fixture, width: Option<u16>, term: &str, args: &[&str]) -> std::process::Output {
    let mut cmd = f.terminal_command(width.map(super::Terminal::Stdout));
    cmd.env("TERM", term);
    if term == "dumb" || width.is_none() {
        cmd.env("FORCE_HYPERLINK", "1");
    }
    cmd.arg("submit").args(args).output().unwrap()
}

fn submit_output(f: &Fixture, width: Option<u16>, term: &str, args: &[&str]) -> String {
    let out = run_submit(f, width, term, args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn does_not_write_cache_until_a_push_succeeds() {
    let f = setup();
    git(&f, &["push", "../remote", "other:refs/heads/a"]);
    git(&f, &["branch", "-u", "origin/trunk", "a"]);
    calls(&f);

    let error = run(&f, &["submit"], false);

    assert!(error.contains("push of a stopped"), "{error}");
    assert!(!cache_path(&f).exists());
    assert!(!calls(&f).contains("%(upstream:remoteref)"));
    assert_tracking(&f, "a", "origin", "trunk");
}

#[test]
fn shares_observations_across_worktrees_and_remote_renames_not_repositories() {
    let f = setup();
    run(&f, &["submit"], true);
    let saved = cache(&f);
    git(&f, &["remote", "rename", "origin", "source"]);
    git(&f, &["branch", "-u", "source/trunk", "trunk"]);
    git(&f, &["branch", "-u", "source/trunk", "a"]);
    git(&f, &["worktree", "add", "../linked", "a"]);
    let mut data = state(&f);
    data["prs"][0]["title"] = json!("Edited title");
    data["prs"][0]["draft"] = json!(true);
    save(&f, &data);

    let out = f.run_butter(&f.root.join("linked"), &["submit"]);

    assert!(out.status.success(), "{out:?}");
    assert_tracking(&f, "a", "source", "a");
    let mut changed = cache(&f);
    assert_eq!(changed["remote"], "source");
    assert_eq!(
        changed["branches"]["refs/heads/b"],
        saved["branches"]["refs/heads/b"]
    );
    let pr = &changed["branches"]["refs/heads/a"]["pr"];
    assert_eq!(pr["title"], "Edited title");
    assert_eq!(pr["draft"], true);

    changed["repository"] = json!("github.com/another/project");
    fs::write(cache_path(&f), changed.to_string()).unwrap();
    let out = f.run_butter(&f.root.join("linked"), &["submit"]);

    assert!(out.status.success(), "{out:?}");
    assert_eq!(cache(&f)["branches"].as_object().unwrap().len(), 1);
    assert_eq!(cache(&f)["repository"], "github.com/team/example");
}

#[test]
fn records_only_the_push_on_create_failure_then_recovers_without_a_fetch_mapping() {
    let f = setup();
    let mut data = state(&f);
    data["fail"] = json!("POST repos/team/example/pulls");
    save(&f, &data);
    fs::write(cache_path(&f), "{broken").unwrap();

    let error = run(&f, &["submit"], false);

    assert!(error.contains("pushed a; creating PR"));
    assert_tracking(&f, "a", "origin", "a");
    let branches = &cache(&f)["branches"];
    assert_eq!(branches.as_object().unwrap().len(), 1);
    assert_eq!(
        branches["refs/heads/a"]["pushed_sha"],
        git(&f, &["--git-dir=../remote", "rev-parse", "a"])
    );
    assert_eq!(
        branches["refs/heads/a"]["head_sha"],
        git(&f, &["rev-parse", "origin/a"])
    );
    assert_eq!(branches["refs/heads/a"]["pr"], Value::Null);

    data["fail"] = Value::Null;
    save(&f, &data);
    git(
        &f,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/trunk:refs/remotes/origin/trunk",
        ],
    );
    run(&f, &["submit"], true);

    let row = &cache(&f)["branches"]["refs/heads/a"];
    assert_eq!(row["pr"]["number"], 1);
    assert_eq!(row["head_sha"], Value::Null);
    assert_eq!(
        row["pushed_sha"],
        git(&f, &["--git-dir=../remote", "rev-parse", "a"])
    );
}

#[test]
fn omits_uncertain_pushed_tip_when_an_earlier_hook_moves_the_next_branch() {
    let f = setup();
    install_executable(
        &f.root.join("repo/.git/hooks/pre-push"),
        "#!/bin/sh\ngit update-ref refs/heads/b refs/heads/c\n",
        0o700,
    );

    run(&f, &["submit"], true);

    let branches = &cache(&f)["branches"];
    assert_eq!(
        branches["refs/heads/a"]["pushed_sha"],
        git(&f, &["rev-parse", "a"])
    );
    assert_eq!(
        branches["refs/heads/b"]["head_sha"],
        git(&f, &["rev-parse", "c"])
    );
    assert_eq!(branches["refs/heads/b"]["pushed_sha"], Value::Null);
}

#[test]
fn warns_once_without_overwriting_unavailable_cache_or_masking_publication_failure() {
    let f = setup();
    let path = cache_path(&f);
    let lock = path.with_extension("lock");
    fs::write(&lock, "owned").unwrap();
    let mut data = state(&f);
    data["fail"] = json!("POST repos/team/example/pulls");
    save(&f, &data);

    let error = run(&f, &["submit", "-q"], false);

    assert_eq!(error.matches("remote cache").count(), 1, "{error}");
    assert!(!error.contains("butter-stacks-remote"), "{error}");
    assert!(error.contains("pushed a; creating PR") && error.contains("rerun"));
    assert_eq!(fs::read_to_string(&lock).unwrap(), "owned");
    assert!(!path.exists());
    fs::remove_file(&lock).unwrap();
    data["fail"] = Value::Null;
    save(&f, &data);
    fs::write(&path, r#"{"version":2}"#).unwrap();

    let out = f.run_butter(&f.root.join("repo"), &["submit", "-q"]);

    assert!(out.status.success() && out.stdout.is_empty());
    assert_eq!(
        String::from_utf8(out.stderr)
            .unwrap()
            .matches("remote cache")
            .count(),
        1
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"version":2}"#);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();

    let warning = run(&f, &["submit", "-q"], true);

    assert_eq!(warning.matches("remote cache").count(), 1);
    assert!(path.is_dir() && !lock.exists());
    calls(&f);
    run(&f, &["ls"], true);
    assert!(!calls(&f).contains("GET "));
}

#[test]
fn global_options_keep_plain_progress_through_comment_failure_and_silence_retries() {
    let f = setup();
    let mut data = state(&f);
    data["fail"] = json!("POST repos/team/example/issues/2/comments");
    save(&f, &data);
    let before = git(&f, &["--git-dir=../remote", "show-ref"]);
    let preview = run(&f, &["submit", "--stack", "-q", "--dry-run"], true);
    assert!(preview.contains("Dry run") && preview.contains("c:"));
    assert_eq!(git(&f, &["--git-dir=../remote", "show-ref"]), before);
    assert_eq!(state(&f), data);

    let out = f.run_butter(&f.root.join("repo"), &["-q", "submit"]);

    assert!(!out.status.success() && out.stdout.is_empty());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(!error.contains(CHECKING) && !error.contains(UPDATING));
    for text in [
        "a: https://github.com/team/example/pull/1 (created)",
        "b: https://github.com/team/example/pull/2 (created)",
        "comment for #1",
        "writing comment for #2",
        "bs submit",
    ] {
        assert!(error.contains(text), "{error}");
    }
    let mut data = state(&f);
    assert_eq!(data["comments"].as_array().unwrap().len(), 1);
    data["fail"] = Value::Null;
    save(&f, &data);
    assert_eq!(run(&f, &["submit", "--quiet"], true), "");
    assert_eq!(state(&f)["comments"].as_array().unwrap().len(), 2);
}

#[test]
fn global_options_keep_full_plain_failure_progress_with_narrow_link_capable_stdout() {
    let f = setup();
    let branch = "feature/long-branch-for-narrow-terminal";
    switch_to_tracked_branch(&f, branch, "b");
    git(&f, &["commit", "--allow-empty", "-m", "New layer"]);
    let mut data = state(&f);
    data["fail"] = json!("POST repos/team/example/issues/3/comments");
    save(&f, &data);

    let out = run_submit(&f, Some(21), "xterm-kitty", &["-q"]);

    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains(&format!(
            "{branch}: https://github.com/team/example/pull/3 (created)"
        )),
        "{error}"
    );
    assert!(
        error.contains("writing comment for #3") && !error.contains('\x1b'),
        "{error}"
    );
}

#[test]
fn color_links_only_known_numbers_and_fits_terminal_cells() {
    let f = setup();
    switch_to_tracked_branch(&f, "界e\u{301}-middle-end", "trunk");
    git(&f, &["commit", "--allow-empty", "-m", "New layer"]);
    let link = "\x1b]8;;https://github.com/team/example/pull/1\x1b\\#1\x1b]8;;\x1b\\";

    let kitty = |width, args: &[&str]| submit_output(&f, Some(width), "xterm-kitty", args);
    let new = kitty(80, &["--dry-run"]);
    let published = kitty(21, &[]);
    let preview = kitty(24, &["--dry-run"]);
    assert_eq!(
        super::strip_color(&preview),
        kitty(24, &["--no-color", "-q", "--dry-run"])
    );

    assert_eq!(
        new,
        "\x1b[1mDry run (no writes)\x1b[0m: push to origin, set upstream and cache PRs\n界e\u{301}-middle-end: (created)\n"
    );
    assert_eq!(
        published,
        format_publication(&format!("界e\u{301}…end: {link} (created)\n"))
    );
    assert_eq!(
        preview,
        format!("\x1b[1mDry run\x1b[0m: origin\n界e\u{301}…end: {link} (up to date)\n")
    );
}

#[test]
fn keeps_plain_terminal_numbers_and_unabridged_pipes_even_when_forced() {
    let f = setup();
    git(&f, &["switch", "a"]);

    let pipe = submit_output(&f, None, "xterm-kitty", &[]);
    let preview = submit_output(&f, None, "xterm-kitty", &["--dry-run"]);
    let unknown = submit_output(&f, Some(0), "xterm", &["--dry-run"]);
    let tiny = submit_output(&f, Some(1), "dumb", &[]);

    assert_eq!(
        pipe,
        format_publication("a: https://github.com/team/example/pull/1 (created)\n")
    );
    assert_eq!(
        preview,
        "Dry run (no writes): push to origin, set upstream and cache PRs\na: #1 (up to date)\n"
    );
    assert_eq!(super::strip_color(&unknown), preview);
    assert_eq!(tiny, format_publication("…: #1 (up to date)\n"));
}

#[test]
fn fork_d_publishes_both_arms_from_root_and_protects_tree_comments() {
    let f = setup_fork();
    git(&f, &["config", "branch.trunk.remote", "origin"]);
    git(&f, &["config", "branch.trunk.merge", "refs/heads/main"]);
    git(&f, &["push", "origin", "trunk:main"]);

    run(&f, &["submit"], true);

    assert_eq!(state(&f)["prs"].as_array().unwrap().len(), 1);

    run(&f, &["submit", "--stack"], true);
    let mut data = state(&f);
    let prs = data["prs"].as_array().unwrap();

    assert_eq!(prs.len(), 4);
    for branch in ["a", "arm", "b", "c"] {
        assert_tracking(&f, branch, "origin", branch);
    }
    assert_tracking(&f, "trunk", "origin", "main");
    for (pr, (head, base)) in prs
        .iter()
        .zip([("a", "main"), ("arm", "a"), ("b", "a"), ("c", "b")])
    {
        assert_eq!(pr["head"]["ref"], head);
        assert_eq!(pr["base"]["ref"], base);
    }
    assert_eq!(data["comments"].as_array().unwrap().len(), 4);
    let body = data["comments"][2]["body"].as_str().unwrap();
    assert_eq!(
        body,
        "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n`◯` #2\n\n`│ ◯` #4\n\n`│ ◯` #3 ← current\n\n`◯─┘` #1"
    );

    calls(&f);
    run(&f, &["submit", "--stack"], true);
    let log = calls(&f);

    assert!(!log.contains("POST repos/") && !log.contains("PATCH"));
    assert_eq!(state(&f), data);

    data["comments"][2]["body"] = json!(format!("{body}\n  - human notes"));
    save(&f, &data);

    let error = run(&f, &["submit", "--stack"], false);

    assert!(error.contains("conflicting Butter comment on #3"));
    assert_eq!(state(&f), data);
}

#[test]
fn fork_d_reads_sibling_context_without_publishing_it_from_an_arm() {
    let f = setup_fork();
    git(&f, &["switch", "arm"]);
    run(&f, &["submit"], true);
    git(&f, &["commit", "--allow-empty", "-m", "unpublished"]);
    git(&f, &["branch", "-u", "origin/trunk", "arm"]);
    let sibling = cache(&f)["branches"]["refs/heads/arm"].clone();
    git(&f, &["switch", "b"]);
    let mut before = state(&f);
    before["prs"][1]["base"]["ref"] = json!("trunk");
    save(&f, &before);
    calls(&f);

    let preview = run(&f, &["submit", "--stack", "--dry-run"], true);
    let log = calls(&f);

    assert_eq!(
        preview,
        "Dry run (no writes): push to origin, set upstream and cache PRs\na: #1 (up to date)\nb: (created)\nc: (created)\n"
    );
    assert!(log.contains(r#""h1":"arm""#));
    assert!(log.contains("GET repos/team/example/issues/1/comments"));
    assert!(!log.contains("issues/2/"));
    assert_read_only(&log);
    assert_eq!(state(&f), before);

    run(&f, &["submit"], true);

    assert_eq!(state(&f)["prs"].as_array().unwrap().len(), 3);
    assert_eq!(state(&f)["prs"][2]["head"]["ref"], "b");

    run(&f, &["submit", "--stack"], true);
    let data = state(&f);
    let log = calls(&f);

    assert_eq!(data["prs"][3]["head"]["ref"], "c");
    assert_tracking(&f, "arm", "origin", "trunk");
    assert_eq!(cache(&f)["branches"]["refs/heads/arm"], sibling);
    assert_eq!(data["prs"][1], before["prs"][1]);
    assert_eq!(data["comments"][1], before["comments"][1]);
    assert!(
        data["comments"][0]["body"]
            .as_str()
            .unwrap()
            .ends_with("`◯` #2\n\n`│ ◯` #4\n\n`│ ◯` #3\n\n`◯─┘` #1 ← current")
    );
    assert!(
        !log.contains("issues/2/") && !log.contains("team:other") && !log.contains(":\"other\"")
    );
    assert!(!log.contains("pullRequest(number: 2)"));
    assert!(
        !log.lines()
            .any(|line| line.starts_with("git push") && line.contains("refs/heads/arm"))
    );
}

#[test]
fn previews_then_publishes_only_through_current_without_touching_local_work() {
    let f = setup();
    git(&f, &["tag", "-a", "v1", "-m", "release"]);
    git(&f, &["config", "push.followTags", "true"]);
    fs::write(f.root.join("repo/b"), "staged").unwrap();
    git(&f, &["add", "b"]);
    fs::write(f.root.join("repo/b"), "unstaged").unwrap();
    git(&f, &["remote", "add", "fork", "../remote"]);
    git(&f, &["fetch", "fork"]);
    for branch in ["a", "other"] {
        git(&f, &["branch", "-u", "fork/trunk", branch]);
    }
    calls(&f);
    let snapshot = || {
        ["b", ".git/index", ".git/HEAD", ".git/butter-stacks"]
            .map(|p| fs::read(f.root.join("repo").join(p)).unwrap())
    };
    let before = snapshot();
    let preview_before = snapshot_preview(&f);
    let initial = state(&f);
    calls(&f);

    let preview = run(&f, &["submit", "--dry-run"], true);
    let log = calls(&f);

    assert_eq!(
        preview,
        "Dry run (no writes): push to origin, set upstream and cache PRs\na: (created)\nb: (created)\n"
    );
    assert_read_only(&log);
    assert_eq!(log.matches("pullRequests(").count(), 3);
    assert_eq!(state(&f), initial);
    assert_eq!(snapshot(), before);
    assert_eq!(snapshot_preview(&f), preview_before);
    let preview_calls = log;
    calls(&f);

    let output = run(&f, &["submit"], true);
    let data = state(&f);
    let log = calls(&f);

    assert_eq!(
        output,
        format_publication(
            "a: https://github.com/team/example/pull/1 (created)\nb: https://github.com/team/example/pull/2 (created)\n"
        )
    );
    assert!(log.find("GET ").unwrap() < log.find("git push").unwrap());
    assert!(!log.contains("git fetch"));
    assert!(log.contains("--force-if-includes") && log.contains("--force-with-lease=refs/heads/a"));
    assert_eq!(snapshot(), before);
    assert_tracking(&f, "a", "origin", "a");
    assert_tracking(&f, "b", "origin", "b");
    assert_tracking(&f, "other", "fork", "trunk");
    assert_eq!(
        git(
            &f,
            &[
                "for-each-ref",
                "--format=%(upstream)",
                "refs/heads/c",
                "refs/heads/trunk"
            ]
        ),
        ""
    );
    assert_eq!(log.matches("GET ").count(), 1);
    assert_eq!(log.matches("POST graphql ").count(), 2);
    assert_eq!(log.matches("POST repos/").count(), 4);
    assert_eq!(log.matches("%(upstream:remoteref)").count(), 1);
    let git_reads = |log: &str| {
        log.lines()
            .filter(|line| {
                line.starts_with("git ")
                    && !line.starts_with("git push ")
                    && !line.starts_with("git --git-dir=../remote ")
            })
            .count()
    };
    assert_eq!(git_reads(&log), git_reads(&preview_calls) + 1, "{log}");
    let saved = cache(&f);
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["repository"], "github.com/team/example");
    assert_eq!(saved["remote"], "origin");
    assert_eq!(saved["branches"].as_object().unwrap().len(), 2);
    let row = &saved["branches"]["refs/heads/a"];
    assert!(row["observed_at"].as_u64().unwrap() > 0);
    assert_eq!(
        row["head_sha"],
        git(&f, &["--git-dir=../remote", "rev-parse", "a"])
    );
    assert_eq!(
        row["pr"],
        json!({"number":1,"base":"trunk","title":"Add a","draft":false,"state":"open"})
    );
    assert!(!saved.to_string().contains("human description"));
    assert_eq!(
        git(
            &f,
            &["--git-dir=../remote", "for-each-ref", "--format=%(refname)"]
        ),
        "refs/heads/a\nrefs/heads/b\nrefs/heads/trunk"
    );
    assert_eq!(data["prs"][0]["title"], "Add a");
    assert_eq!(data["prs"][0]["base"]["ref"], "trunk");
    assert_eq!(data["prs"][1]["title"], "Add b");
    assert_eq!(data["prs"][1]["base"]["ref"], "a");
    assert_eq!(data["comments"].as_array().unwrap().len(), 2);
    assert_eq!(
        data["comments"][1]["body"],
        "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n- #2 ← current\n- #1"
    );
}

#[test]
fn joins_nested_forks_in_list_order() {
    let f = setup_fork();
    switch_to_tracked_branch(&f, "d", "b");
    git(&f, &["commit", "--allow-empty", "-m", "Add d"]);
    git(&f, &["switch", "a"]);

    run(&f, &["submit", "--stack"], true);
    let data = state(&f);
    run(&f, &["submit", "--stack"], true);

    assert_eq!(
        data["comments"][0]["body"],
        "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n`◯` #2\n\n`│ ◯` #4\n\n`│ │ ◯` #5\n\n`│ ◯─┘` #3\n\n`◯─┘` #1 ← current"
    );
    assert_eq!(state(&f), data);
}

#[test]
fn upgrades_legacy_navigation_in_place_once() {
    let f = setup_fork();
    run(&f, &["submit", "--stack"], true);
    let expected = state(&f);
    let mut old = expected.clone();
    old["comments"][0]["body"] =
        json!("<!-- butter-stacks:navigation:v1 -->\n**Butter stack**\n\n- #1 ← current\n- #3");
    old["comments"][2]["body"] = json!(
        "<!-- butter-stacks:navigation:v1 -->\n**Butter stack**\n\n- #1\n  - #2\n  - #3 ← current\n    - #4"
    );
    save(&f, &old);
    calls(&f);

    run(&f, &["submit", "--stack", "--dry-run"], true);
    let preview = calls(&f);

    assert_eq!(state(&f), old);
    assert_read_only(&preview);

    run(&f, &["submit", "--stack"], true);
    let log = calls(&f);

    assert!(log.contains("PATCH repos/team/example/issues/comments/100 "));
    assert!(log.contains("PATCH repos/team/example/issues/comments/102 "));
    assert!(!log.contains("POST repos/"));
    assert_eq!(state(&f), expected);

    run(&f, &["submit", "--stack"], true);
    let log = calls(&f);

    assert!(!log.contains("PATCH") && !log.contains("POST repos/"));
    assert_eq!(state(&f), expected);
}

#[test]
fn refuses_to_overwrite_malformed_navigation() {
    let f = setup_fork();
    run(&f, &["submit", "--stack"], true);
    let mut data = state(&f);
    let rows = "`◯` #2\n\n`│ ◯` #3\n\n`◯─┴` #1 ← current";
    data["comments"][0]["body"] = json!(format!(
        "<!-- butter-stacks:navigation:v1 -->\n**Butter Stacks**\n\n{rows}"
    ));
    save(&f, &data);
    calls(&f);

    let error = run(&f, &["submit", "--stack"], false);
    let log = calls(&f);

    assert!(error.contains("conflicting Butter comment on #1"));
    assert!(!log.contains("PATCH") && !log.contains("POST repos/"));
    assert_eq!(state(&f), data);
}

#[test]
fn retries_partial_publication_retargets_expands_and_keeps_open_descendants() {
    let f = setup();
    let mut data = state(&f);
    data["fail"] = json!("POST repos/team/example/issues/2/comments");
    save(&f, &data);

    let error = run(&f, &["submit"], false);

    assert!(error.contains("b: https://github.com/team/example/pull/2 (created)"));
    assert!(error.contains("writing comment for #2") && error.contains("bs submit"));
    assert_eq!(cache(&f)["branches"]["refs/heads/b"]["pr"]["number"], 2);
    assert_tracking(&f, "b", "origin", "b");
    let mut data = state(&f);
    assert_eq!(data["comments"].as_array().unwrap().len(), 1);
    data["fail"] = Value::Null;
    data["prs"][1]["base"]["ref"] = json!("trunk");
    data["comments"]
        .as_array_mut()
        .unwrap()
        .push(json!({"pr":1,"body":"my thoughts","id":500,"user":{"id":1}}));
    save(&f, &data);
    calls(&f);

    let preview = run(&f, &["submit", "--stack", "--dry-run"], true);
    let log = calls(&f);

    assert_eq!(
        preview,
        "Dry run (no writes): push to origin, set upstream and cache PRs\na: #1 (up to date)\nb: #2 (retargeted)\nc: (created)\n"
    );
    assert!(log.contains("GET repos/team/example/issues/2/comments"));
    assert_eq!(state(&f), data);
    assert_read_only(&log);

    let output = run(&f, &["submit", "--stack"], true);
    let data = state(&f);

    assert_eq!(
        output,
        format_publication(
            "a: https://github.com/team/example/pull/1 (up to date)\nb: https://github.com/team/example/pull/2 (retargeted)\nc: https://github.com/team/example/pull/3 (created)\n"
        )
    );
    assert_eq!(data["prs"][1]["base"]["ref"], "a");
    assert_eq!(cache(&f)["branches"]["refs/heads/b"]["pr"]["base"], "a");
    assert_eq!(data["prs"][1]["body"], "human description");
    assert_eq!(data["prs"].as_array().unwrap().len(), 3);
    assert_eq!(data["comments"][1]["body"], "my thoughts");
    assert_eq!(data["comments"].as_array().unwrap().len(), 4);
    assert!(data["comments"][0]["body"].as_str().unwrap().contains("#3"));
    calls(&f);

    run(&f, &["submit"], true);
    let log = calls(&f);

    assert_eq!(state(&f), data);
    assert!(!log.contains("PATCH") && !log.contains("POST repos/") && !log.contains("issues/3/"));
}

fn setup_seven_layers() -> Fixture {
    let f = setup();
    for (branch, parent) in [("d", "c"), ("e", "d"), ("f", "e"), ("g", "f")] {
        switch_to_tracked_branch(&f, branch, parent);
        git(&f, &["commit", "--allow-empty", "-m", branch]);
    }
    f
}

#[test]
fn batches_raw_head_variables_without_interpolating_branch_names() {
    let f = setup();
    let head = r#"feature/$h0"={test}"#;
    switch_to_tracked_branch(&f, head, "c");
    git(&f, &["commit", "--allow-empty", "-m", "New layer"]);
    calls(&f);

    run(&f, &["submit", "--dry-run"], true);
    let log = calls(&f);

    assert_read_only(&log);
    assert_eq!(log.matches("POST graphql ").count(), 1);
    let fields = log
        .lines()
        .find_map(|line| line.strip_prefix("POST graphql "))
        .unwrap();
    let fields: Value = serde_json::from_str(fields).unwrap();
    assert_eq!(fields["h3"], head);
    assert!(!fields["query"].as_str().unwrap().contains(head));
    assert!(!log.contains("GET repos/team/example/pulls"));
}

#[test]
fn rejects_later_pull_batch_failures_before_any_writes() {
    let f = setup_seven_layers();
    for failure in ["transport", "partial", "errors"] {
        let mut data = state(&f);
        data["pull_errors"] = json!({"g":failure});
        save(&f, &data);
        let before = snapshot_preview(&f);
        for args in [&["submit"][..], &["submit", "--dry-run"]] {
            calls(&f);

            let error = run(&f, args, false);
            let log = calls(&f);

            assert!(
                (error.contains("for g") || error.contains("for f, g"))
                    && error.contains("rerun `bs submit"),
                "{error}"
            );
            assert_eq!(log.matches("POST graphql ").count(), 2);
            assert_read_only(&log);
            assert_eq!(snapshot_preview(&f), before);
        }
    }
}

#[test]
fn rereads_only_truncated_or_null_source_heads_and_rejects_missing_fields() {
    let f = setup();
    run(&f, &["submit"], true);
    let mut data = state(&f);
    let mut old = data["prs"][0].clone();
    old["state"] = json!("closed");
    data["prs"]
        .as_array_mut()
        .unwrap()
        .splice(..0, vec![old; 20]);
    save(&f, &data);
    calls(&f);

    let preview = run(&f, &["submit", "--dry-run"], true);
    let log = calls(&f);

    assert!(preview.contains("a: #1 (up to date)"));
    assert_eq!(log.matches("GET repos/team/example/pulls ").count(), 1);
    assert!(log.contains(r#""head":"team:a""#));
    data["prs"].as_array_mut().unwrap().drain(..20);
    data["pull_errors"] = json!({"b":"null"});
    save(&f, &data);
    assert_eq!(run(&f, &["submit", "--dry-run"], true), preview);
    assert!(calls(&f).contains(r#""head":"team:b""#));
    data["pull_errors"]["b"] = json!("missing");
    save(&f, &data);
    let error = run(&f, &["submit"], false);
    let log = calls(&f);
    assert!(
        error.contains("GraphQL") && error.contains("for b"),
        "{error}"
    );
    assert!(!log.contains("GET repos/team/example/pulls"));
    assert_read_only(&log);
}

#[test]
fn batches_comment_reads_after_publication_and_skips_unchanged_writes() {
    let f = setup_seven_layers();

    run(&f, &["submit"], true);
    let first = calls(&f);
    let published = state(&f);
    run(&f, &["submit"], true);
    let repeat = calls(&f);

    for log in [&first, &repeat] {
        let batches: Vec<_> = log
            .lines()
            .filter(|l| l.starts_with("POST graphql ") && l.contains("pullRequest("))
            .collect();
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].matches("pullRequest(").count(), 5);
        assert_eq!(batches[1].matches("pullRequest(").count(), 2);
        let preflight = log.split_once("git push").unwrap().0;
        assert_eq!(preflight.matches("POST graphql ").count(), 2);
        assert_eq!(preflight.matches("pullRequests(").count(), 7);
        assert!(!log.contains("GET repos/team/example/issues"));
    }
    assert!(
        first.rfind("POST repos/team/example/pulls").unwrap() < first.find("pullRequest(").unwrap()
    );
    assert_eq!(first.matches("POST repos/team/example/issues/").count(), 7);
    assert!(!repeat.contains("POST repos/") && !repeat.contains("PATCH"));
    assert_eq!(state(&f), published);
}

#[test]
fn rejects_failed_or_partial_batches_before_writing_any_comments() {
    let f = setup();
    for failure in ["transport", "errors", "partial"] {
        let mut data = state(&f);
        data["fail"] = json!((failure == "transport").then_some("POST graphql"));
        data["graphql_error"] = json!(failure);
        save(&f, &data);

        let error = run(&f, &["submit"], false);
        let log = calls(&f);

        assert!(
            error.contains("#2") && error.contains("rerun `bs submit`"),
            "{error}"
        );
        assert_eq!(
            log.lines().filter(|l| l.contains("pullRequest(")).count(),
            1
        );
        assert!(!log.contains("/issues/"));
        assert_eq!(state(&f)["comments"], json!([]));
    }
}

#[test]
fn reads_all_comments_only_for_the_pr_with_another_page() {
    let f = setup();
    run(&f, &["submit"], true);
    let mut data = state(&f);
    let notes = vec![json!({"pr":1,"body":"notes","user":{"id":7}}); 20];
    data["comments"].as_array_mut().unwrap().splice(..0, notes);
    save(&f, &data);
    calls(&f);

    run(&f, &["submit"], true);
    let log = calls(&f);

    assert_eq!(
        log.lines().filter(|l| l.contains("pullRequest(")).count(),
        1
    );
    assert!(log.contains("GET repos/team/example/issues/1/comments"));
    assert!(!log.contains("issues/2/"));
    assert_eq!(state(&f), data);
}

#[test]
fn protects_human_edits_between_the_batch_and_patch() {
    let f = setup();
    run(&f, &["submit"], true);
    let mut data = state(&f);
    data["edit_after_query"] = json!(true);
    save(&f, &data);
    calls(&f);

    let error = run(&f, &["submit", "--stack"], false);
    let log = calls(&f);

    assert!(error.contains("conflicting Butter comment on #1"));
    assert!(
        log.find("pullRequest(").unwrap()
            < log
                .find("GET repos/team/example/issues/1/comments")
                .unwrap()
    );
    assert!(!log.contains("PATCH") && !log.contains("POST repos/team/example/issues"));
    assert!(
        state(&f)["comments"][0]["body"]
            .as_str()
            .unwrap()
            .ends_with("Human review notes")
    );
}

#[test]
fn preserves_review_notes_added_while_creating_the_next_pr() {
    let f = setup();
    run(&f, &["submit"], true);
    let mut data = state(&f);
    let original = data["comments"][0]["body"].as_str().unwrap().to_owned();
    data["edit_during_expansion"] = json!(true);
    save(&f, &data);

    let output = f.run_butter(&f.root.join("repo"), &["submit", "--stack"]);
    let error = String::from_utf8(output.stderr).unwrap();
    let data = state(&f);

    assert_eq!(data["prs"][2]["number"], 3);
    assert_eq!(
        data["comments"][0]["body"],
        format!("{original}\nHuman review notes")
    );
    assert!(!output.status.success());
    assert!(
        error.contains("conflicting Butter comment on #1"),
        "{error}"
    );
    assert!(error.contains("rerun `bs submit --stack`"), "{error}");
}

#[test]
fn refuses_edited_foreign_and_duplicate_navigation_comments() {
    let f = setup();
    run(&f, &["submit"], true);
    let original = state(&f);
    for change in ["edit", "foreign", "duplicate"] {
        let mut data = original.clone();
        let comment = &mut data["comments"][0];
        match change {
            "edit" => {
                comment["body"] = json!(format!(
                    "{}\nhuman notes",
                    comment["body"].as_str().unwrap()
                ))
            }
            "foreign" => comment["user"]["id"] = json!(7),
            _ => data["comments"]
                .as_array_mut()
                .unwrap()
                .push(original["comments"][0].clone()),
        }
        save(&f, &data);

        if change == "edit" {
            fs::write(cache_path(&f).with_extension("lock"), "busy").unwrap();
            let before = snapshot_preview(&f);
            calls(&f);
            let preview = run(&f, &["submit", "--dry-run"], false);
            let log = calls(&f);

            assert_eq!(snapshot_preview(&f), before);
            fs::remove_file(cache_path(&f).with_extension("lock")).unwrap();
            assert!(
                preview.contains("conflicting Butter comment on #1"),
                "{preview}"
            );
            assert_read_only(&log);
            assert_eq!(state(&f), data);
        }

        let error = run(&f, &["submit"], false);

        assert!(
            error.contains("conflicting Butter comment on #1"),
            "{error}"
        );
        assert_eq!(state(&f), data);
    }
}

#[test]
fn distinguishes_forks_ambiguous_reads_failures_and_closed_tips() {
    let f = setup();
    run(&f, &["submit"], true);
    let mut data = state(&f);
    data["prs"][0]["head"]["repo"]["full_name"] = json!("fork/example");
    save(&f, &data);

    run(&f, &["submit"], true);

    assert_eq!(state(&f)["prs"].as_array().unwrap().len(), 3);
    calls(&f);
    let original = state(&f);
    for issue in ["ambiguous", "closed", "auth", "reading PRs"] {
        let mut data = original.clone();
        data["prs"][0]["head"]["repo"]["full_name"] = json!("team/example");
        if issue == "closed" {
            data["prs"].as_array_mut().unwrap().pop();
            data["prs"][0]["state"] = json!("closed");
            data["prs"][0]["head"]["sha"] = json!(git(&f, &["rev-parse", "a"]));
        }
        if issue == "auth" {
            data["fail"] = json!("GET user");
        }
        if issue == "reading PRs" {
            data["pull_errors"] = json!({"a":"transport"});
        }
        save(&f, &data);

        let error = run(&f, &["submit"], false);

        assert!(error.contains(issue), "{error}");
        assert!(!calls(&f).contains("git push"));
        assert_eq!(state(&f), data);
    }
}

#[test]
fn uses_configured_upstream_and_rejects_unsafe_targets() {
    let f = setup();
    git(&f, &["remote", "rename", "origin", "source"]);
    git(&f, &["config", "branch.trunk.remote", "source"]);
    git(&f, &["config", "branch.trunk.merge", "refs/heads/main"]);
    git(&f, &["push", "source", "trunk:main"]);
    calls(&f);

    let preview = run(&f, &["submit", "--dry-run"], true);
    assert_eq!(
        preview,
        "Dry run (no writes): push to source, set upstream and cache PRs\na: (created)\nb: (created)\n"
    );
    run(&f, &["submit"], true);

    assert_eq!(state(&f)["prs"][0]["base"]["ref"], "main");
    assert_tracking(&f, "a", "source", "a");
    assert_tracking(&f, "b", "source", "b");
    for (key, value) in [
        ("branch.trunk.merge", "refs/heads/b"),
        ("remote.source.mirror", "true"),
        ("remote.source.pushurl", "../other"),
    ] {
        git(&f, &["config", key, value]);
        calls(&f);

        run(&f, &["submit"], false);

        assert!(!calls(&f).contains("git push"));
        git(&f, &["config", "--unset", key]);
    }
    for _ in 0..2 {
        git(
            &f,
            &["config", "--add", "remote.source.pushurl", "../remote"],
        );
    }

    let error = run(&f, &["submit"], false);

    assert!(error.contains("one push URL"));
    assert!(!calls(&f).contains("git push"));
}

#[test]
fn accepts_restack_but_rejects_external_updates_even_after_background_fetch() {
    let f = setup();
    run(&f, &["submit"], true);
    let previous = cache(&f);
    git(&f, &["switch", "a"]);
    git(&f, &["commit", "--amend", "-m", "amended"]);
    git(&f, &["switch", "b"]);
    assert!(run(&f, &["submit"], false).contains("restack"));
    run(&f, &["restack"], true);
    let mut data = state(&f);
    data["prs"][1]["base"]["ref"] = json!("trunk");
    save(&f, &data);

    let preview = run(&f, &["submit", "--dry-run"], true);
    assert_eq!(cache(&f), previous);
    let output = run(&f, &["submit"], true);

    assert_eq!(
        preview,
        "Dry run (no writes): push to origin, set upstream and cache PRs\na: #1 (updated)\nb: #2 (updated, retargeted)\n"
    );
    assert_eq!(
        output,
        format_publication(
            "a: https://github.com/team/example/pull/1 (updated)\nb: https://github.com/team/example/pull/2 (updated, retargeted)\n"
        )
    );
    assert_eq!(state(&f)["prs"][1]["base"]["ref"], "a");
    assert_eq!(
        git(&f, &["rev-parse", "b"]),
        git(&f, &["rev-parse", "origin/b"])
    );
    let saved = cache(&f)["branches"]["refs/heads/b"].clone();
    assert_ne!(
        saved["pushed_sha"],
        previous["branches"]["refs/heads/b"]["pushed_sha"]
    );
    assert_eq!(saved["pushed_sha"], git(&f, &["rev-parse", "b"]));
    assert_eq!(
        saved["head_sha"],
        git(&f, &["--git-dir=../remote", "rev-parse", "b"])
    );
    git(&f, &["branch", "-u", "origin/trunk", "b"]);
    git(&f, &["push", "../remote", "c:refs/heads/b"]);
    let mut data = state(&f);
    data["prs"][0]["title"] = json!("Parent before rejected push");
    save(&f, &data);
    calls(&f);
    for fetched in [false, true] {
        if fetched {
            git(&f, &["fetch", "origin"]);
            assert_ne!(saved["pushed_sha"], git(&f, &["rev-parse", "origin/b"]));
            assert_eq!(cache(&f)["branches"]["refs/heads/b"], saved);
            calls(&f);
        }

        let error = run(&f, &["submit"], false);

        assert!(error.contains("a: https://github.com/team/example/pull/1 (up to date)"));
        assert!(!error.contains("/pull/2"));
        assert!(
            error.contains("push") && error.contains("bs submit"),
            "{error}"
        );
        assert!(!calls(&f).contains("git fetch"));
        assert_tracking(&f, "b", "origin", "trunk");
        assert_eq!(
            cache(&f)["branches"]["refs/heads/a"]["pr"]["title"],
            "Parent before rejected push"
        );
        assert_eq!(cache(&f)["branches"]["refs/heads/b"], saved);
        assert_eq!(
            git(&f, &["--git-dir=../remote", "rev-parse", "b"]),
            git(&f, &["rev-parse", "c"])
        );
    }
}

fn setup_retarget() -> (Fixture, Value) {
    let f = setup();
    run(&f, &["submit"], true);
    let mut data = state(&f);
    data["prs"][1]["base"]["ref"] = json!("trunk");
    (f, data)
}

#[test]
fn color_highlights_only_unknown_heads_and_preserves_external_failure_detail() {
    let (f, mut data) = setup_retarget();
    data["missing_sha"] = json!(true);
    data["fail"] = json!("PATCH repos/team/example/pulls/2");
    data["detail"] = json!("run `bs abort` or gh auth login");
    save(&f, &data);
    let output = |args: &[&str]| submit_output(&f, Some(80), "xterm", args);
    let results = "a: #1 (\x1b[33mhead unknown\x1b[0m)\nb: #2 (retargeted)\n";

    let preview = output(&["--dry-run", "-q"]);
    let plain = output(&["--no-color", "--dry-run"]);

    assert_eq!(
        preview,
        format!(
            "\x1b[1mDry run (no writes)\x1b[0m: push to origin, set upstream and cache PRs\n{results}"
        )
    );
    assert_eq!(super::strip_color(&preview), plain);
    assert_eq!(state(&f), data);
    let error = f.terminal_error(&["submit", "-q"]);
    assert_eq!(
        error,
        "a: https://github.com/team/example/pull/1 (head unknown)\n\
         \x1b[31mbs:\x1b[0m pushed b; retargeting #2 to a: \
         \x1b[1mgh PATCH repos/team/example/pulls/2\x1b[0m \x1b[31mfailed\x1b[0m; \
         check `\x1b[36mgh auth status\x1b[0m` and repository access: run `bs abort` or gh auth login\n\
         Resolve the issue and rerun `\x1b[36mbs submit\x1b[0m`.\n"
    );
    assert_eq!(
        super::strip_color(&error),
        run(&f, &["submit", "-q"], false)
    );
    data["fail"] = Value::Null;
    save(&f, &data);
    assert_eq!(output(&[]), format_publication(results));
    assert!(!state(&f).to_string().contains("\\u001b"));
}

#[test]
fn reports_completed_push_but_not_pr_success_when_retarget_fails() {
    let (f, mut data) = setup_retarget();
    data["fail"] = json!("PATCH repos/team/example/pulls/2");
    save(&f, &data);

    let error = run(&f, &["submit"], false);

    let error = error.strip_prefix(CHECKING).unwrap();
    assert!(!error.contains(UPDATING));
    assert!(error.contains("a: https://github.com/team/example/pull/1 (up to date)"));
    assert!(!error.contains("/pull/2"));
    assert!(error.contains("pushed b") && error.contains("retargeting #2 to a"));
    assert!(error.contains("rerun `bs submit`"));
    assert_eq!(cache(&f)["branches"]["refs/heads/b"]["pr"], Value::Null);
    assert_tracking(&f, "b", "origin", "b");

    let quiet = f.run_butter(&f.root.join("repo"), &["submit", "--quiet"]);
    assert!(!quiet.status.success() && quiet.stdout.is_empty());
    assert_eq!(String::from_utf8(quiet.stderr).unwrap(), error);
    data["fail"] = Value::Null;
    save(&f, &data);
    run(&f, &["submit"], true);
    assert_eq!(cache(&f)["branches"]["refs/heads/b"]["pr"]["base"], "a");
}

#[test]
fn avoids_claiming_head_changes_without_a_pr_sha() {
    let (f, mut data) = setup_retarget();
    data["missing_sha"] = json!(true);
    save(&f, &data);

    let preview = run(&f, &["submit", "--dry-run"], true);
    let output = run(&f, &["submit"], true);

    assert_eq!(
        preview,
        "Dry run (no writes): push to origin, set upstream and cache PRs\na: #1 (head unknown)\nb: #2 (retargeted)\n"
    );
    assert_eq!(
        output,
        format_publication(
            "a: https://github.com/team/example/pull/1 (head unknown)\nb: https://github.com/team/example/pull/2 (retargeted)\n"
        )
    );
}

#[test]
fn validates_scope_operations_and_selected_history_before_publication() {
    let f = setup();
    assert!(run(&f, &["--help"], true).contains("submit"));
    assert!(run(&f, &["submit", "--help"], true).contains("--dry-run"));
    run(&f, &["submit", "--stack", "--stack"], false);
    git(&f, &["branch", "untracked"]);
    for branch in ["trunk", "untracked", "--detach"] {
        git(&f, &["switch", branch]);
        assert!(run(&f, &["submit"], false).contains("tracked"));
    }
    git(&f, &["switch", "trunk"]);
    git(&f, &["commit", "--allow-empty", "-m", "advance"]);
    git(&f, &["switch", "b"]);
    let marker = f.root.join("repo/.git/MERGE_HEAD");
    fs::write(&marker, "").unwrap();
    assert!(run(&f, &["submit"], false).contains("operation"));
    fs::remove_file(marker).unwrap();
    git(&f, &["branch", "-f", "c", "other"]);

    run(&f, &["submit", "--dry-run"], true);

    assert!(run(&f, &["submit", "--stack"], false).contains("refresh"));
    git(&f, &["branch", "-f", "c", "b"]);
    assert!(run(&f, &["submit", "--stack"], false).contains("empty"));
    git(&f, &["symbolic-ref", "refs/heads/c", "refs/heads/b"]);
    assert!(run(&f, &["submit", "--stack"], false).contains("symbolic ref"));
    git(
        &f,
        &["symbolic-ref", "refs/heads/trunk", "refs/heads/other"],
    );
    assert!(run(&f, &["submit"], false).contains("symbolic ref `refs/heads/trunk`"));
    assert!(!calls(&f).contains("git push"));
    assert!(!cache_path(&f).exists());
}
