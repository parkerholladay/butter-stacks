use super::*;
use serde_json::{Value, json};

const MISSING: &[u8] = b"bs: bs-education not found; install it beside the bs executable. The result and exit status are unchanged. Don't undo or retry just for the explanation.\n";
const FAILED: &[u8] = b"bs: bs-education could not provide an explanation. The result and exit status are unchanged. Don't undo or retry just for the explanation.\n";

fn install_pair(f: &Fixture) {
    let status = Command::new("cp")
        .arg(env!("CARGO_BIN_EXE_bs"))
        .arg(f.root.join("bs"))
        .status()
        .unwrap();
    assert!(status.success());
    install_executable(
        &f.root.join("bs-education"),
        r#"#!/bin/sh
test "$#" = 1 && test "$1" = --render && test -z "$HOME$SECRET" || exit 2
cat > facts
echo '{"lesson":"Example lesson"}'
"#,
        0o755,
    );
}

fn run(f: &Fixture, cwd: &Path, args: &[&str]) -> Output {
    f.run_command(
        f.command(f.root.join("bs").to_str().unwrap(), cwd)
            .env("GIT_CONFIG_GLOBAL", f.home.join("preferences"))
            .env("SECRET", "private")
            .args(args),
    )
}

pub(super) fn read_facts(f: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(f.root.join("facts")).unwrap()).unwrap()
}

pub(super) fn capture(f: &Fixture, cwd: &Path, args: &[&str]) -> Output {
    install_pair(f);
    let output = run(f, cwd, &[args, &["--explain"]].concat());
    assert!(output.stderr.ends_with(b"Example lesson\n"), "{output:?}");
    output
}

#[test]
fn create_reports_alternate_add_without_claiming_live_staging() {
    let f = harness::setup();
    let repo = f.root.join("repo");
    fs::write(repo.join("private"), "content").unwrap();
    let index = fs::read(repo.join(".git/index")).ok();
    let metadata = fs::read(repo.join(".git/butter-stacks")).unwrap();

    let failure = capture(&f, &repo, &["create", "web", "-a"]);

    assert_eq!(failure.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&failure.stderr).contains("require -m"));
    assert_eq!(fs::read(repo.join(".git/index")).ok(), index);
    assert_eq!(fs::read(repo.join(".git/butter-stacks")).unwrap(), metadata);
    assert_eq!(harness::git(&f, &["branch", "--list", "web"]), "");
    assert_eq!(read_facts(&f)["outcome"], "failed");
    assert_eq!(read_facts(&f)["staging_result"], "alternate_only");

    let success = run(&f, &repo, &["create", "web", "-u", "--explain"]);

    assert!(success.status.success(), "{success:?}");
    assert_eq!(read_facts(&f)["outcome"], "branch_only");
    assert_eq!(read_facts(&f)["staging_result"], "alternate_ready");
}

#[test]
fn create_only_reads_global_preference_without_override() {
    let mut f = harness::setup();
    install_pair(&f);
    let repo = f.root.join("repo");
    let parent = harness::oid(&f, "HEAD");
    let config = f.home.join("preferences");
    let trace = f.home.join("calls");
    f.wrap_git(r#"echo "$1 $2" >> "$HOME/calls""#);
    let preview = |args: &[&str]| {
        fs::write(&trace, "").unwrap();
        let out = run(&f, &repo, &[&["c", "--quiet", "--dry-run"], args].concat());
        assert!(out.status.success(), "{out:?}");
        (out, fs::read_to_string(&trace).unwrap())
    };
    fs::write(&config, "[butter-stacks]\nexplain = deep\n").unwrap();

    let (off, baseline) = preview(&["--no-explain", "--", "help"]);
    let (standard, explicit) = preview(&["--explain", "--", "help"]);

    assert_eq!(off.stdout, standard.stdout);
    assert!(off.stderr.is_empty());
    assert_eq!(standard.stderr, b"Example lesson\n");
    assert_eq!(read_facts(&f)["depth"], "standard");
    assert_eq!(baseline, explicit);
    assert!(!baseline.contains("config --global"));

    let (deep, calls) = preview(&["--", "help"]);

    assert_eq!(deep.stderr, standard.stderr);
    assert_eq!(calls.matches("config --global\n").count(), 1);
    assert_eq!(calls.replace("config --global\n", ""), baseline);
    assert_eq!(
        read_facts(&f),
        json!({"command":"create","depth":"deep","outcome":"plan_branch","staging":"keep",
            "no_verify":false,"parent":"trunk","parent_oid":parent,"branch":"help"})
    );
    for value in ["off", "invalid"] {
        fs::write(&config, format!("[butter-stacks]\nexplain = {value}\n")).unwrap();
        assert!(preview(&["web"]).0.stderr.is_empty());
    }
    fs::write(repo.join("secret.txt"), "token").unwrap();
    let (out, calls) = preview(&["web", "-am", "secret message", "--explain=deep"]);
    assert!(!calls.contains("config --global"));
    assert_eq!(out.stderr, standard.stderr);
    assert_eq!(
        read_facts(&f),
        json!({"command":"create","depth":"deep","outcome":"plan_commit","staging":"all",
            "no_verify":false,"parent":"trunk","parent_oid":parent,"branch":"web"})
    );
}

#[test]
fn rejects_conflicts_and_missing_messages_before_lookup() {
    let mut f = harness::setup();
    f.wrap_git(r#"touch "$HOME/called""#);
    for args in [&["help", "create"][..], &["__complete", "c", "--ex"]] {
        assert!(f.run_butter(&f.root, args).status.success());
    }
    for args in [
        &["c", "web", "--explain", "--explain"][..],
        &["create", "web", "--explain=deep", "--no-explain"],
        &["create", "web", "--no-explain", "--no-explain"],
        &["create", "web", "--explain", "--explain=deep"],
        &["create", "-am", "--explain"],
        &["create", "web", "--explain=standard"],
        &["modify", "--explain", "--dry-run"],
    ] {
        let out = f.run_butter(&f.root.join("repo"), args);

        assert_eq!(out.status.code(), Some(1), "{args:?}");
        if args[1] == "-am" {
            assert!(String::from_utf8_lossy(&out.stderr).contains("missing value for -m"));
        }
    }
    assert!(!f.home.join("called").exists());
}

#[test]
fn create_keeps_unsafe_inputs_and_failed_lookups_out_of_lessons() {
    let mut f = harness::setup();
    install_pair(&f);
    let repo = f.root.join("repo");
    f.wrap_git(r#"if test "$1 $2" = "config --global"; then echo private >&2; exit 2; fi"#);

    let off = run(&f, &repo, &["create", "web", "--dry-run"]);
    let unsupported = run(&f, &repo, &["create", "café", "--dry-run", "--explain"]);

    assert!(off.status.success() && off.stderr.is_empty(), "{off:?}");
    assert!(unsupported.status.success(), "{unsupported:?}");
    assert_eq!(unsupported.stderr, FAILED);
    assert!(!f.root.join("facts").exists());

    let failed = run(
        &f,
        &repo,
        &["create", "private:invalid", "-a", "--dry-run", "--explain"],
    );

    assert_eq!(failed.status.code(), Some(1));
    assert!(failed.stderr.ends_with(b"Example lesson\n"));
    assert_eq!(
        read_facts(&f),
        json!({"command":"create","depth":"standard","outcome":"plan_failed",
            "staging":"all","no_verify":false})
    );
}

#[test]
fn create_rejects_bidi_controls_without_printing_the_lesson() {
    let f = harness::setup();
    install_pair(&f);
    let repo = f.root.join("repo");
    let args = ["create", "invalid:name", "--dry-run"];
    let baseline = run(&f, &repo, &args);
    let mut expected = baseline.stderr;
    expected.extend_from_slice(FAILED);

    for code in [
        "202e", "061c", "200e", "200f", "202a", "202b", "202c", "202d", "2066", "2067", "2068",
        "2069",
    ] {
        install_executable(
            &f.root.join("bs-education"),
            &format!("#!/bin/sh\ncat >/dev/null\nprintf '%s' '{{\"lesson\":\"A\\u{code}B\"}}'\n"),
            0o755,
        );

        let out = run(&f, &repo, &[&args[..], &["--explain"]].concat());

        assert_eq!(out.status, baseline.status);
        assert_eq!(out.stdout, baseline.stdout);
        assert_eq!(out.stderr, expected, "U+{code}");
    }
}

#[test]
fn missing_explanation_leaves_the_created_branch_checked_out() {
    let f = harness::setup();
    install_pair(&f);
    fs::remove_file(f.root.join("bs-education")).unwrap();

    let out = run(&f, &f.root.join("repo"), &["create", "web", "--explain"]);

    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stderr, MISSING);
    assert_eq!(harness::git(&f, &["branch", "--show-current"]), "web");
}

#[test]
fn unavailable_explanation_styles_only_the_problem_on_terminal_stderr() {
    let f = harness::setup();
    let args = ["create", "café", "--dry-run", "--explain"];

    let (styled, plain) = f.assert_color_parity(harness::Terminal::Stderr, &args, true);

    assert_eq!(plain.as_bytes(), FAILED);
    let problem = "bs-education could not provide an explanation";
    assert_eq!(
        styled,
        plain.replace(
            &format!("bs: {problem}"),
            &harness::expected_problem(33, problem)
        )
    );
}

#[test]
fn create_ignores_missing_unsafe_broken_and_stalled_companions() {
    let mut f = harness::setup();
    install_pair(&f);
    let repo = f.root.join("repo");
    let peer = f.root.join("bs-education");
    let decoy = repo.join("bs-education");
    fs::rename(&peer, &decoy).unwrap();
    f.path =
        std::env::join_paths(std::iter::once(repo.clone()).chain(std::env::split_paths(&f.path)))
            .unwrap();
    let baseline = run(&f, &repo, &["create", "web", "--dry-run"]);
    assert!(baseline.status.success());
    assert!(baseline.stderr.is_empty());
    let check = |warning: &[u8]| {
        let out = run(&f, &repo, &["create", "web", "--dry-run", "--explain"]);
        assert_eq!(out.status, baseline.status);
        assert_eq!(out.stdout, baseline.stdout);
        assert_eq!(out.stderr, warning);
    };

    check(MISSING);
    let args = ["create", "invalid:name", "--dry-run"];
    let off = run(&f, &repo, &[&args[..], &["--no-explain"]].concat());
    let failed = run(&f, &repo, &[&args[..], &["--explain"]].concat());

    assert_eq!(off.status.code(), Some(1));
    assert!(!off.stderr.is_empty());
    assert_eq!(failed.status, off.status);
    assert_eq!(failed.stdout, off.stdout);
    assert_eq!(failed.stderr, [off.stderr.as_slice(), MISSING].concat());

    std::os::unix::fs::symlink(&decoy, &peer).unwrap();
    check(FAILED);
    fs::remove_file(&peer).unwrap();
    for script in [
        "echo '{\"lesson\":\"private\"}'; exit 1",
        "echo private",
        "echo '{\"lesson\":\"private\\u001b\"}'",
        "echo '{\"lesson\":\"private\",\"extra\":true}'",
        "echo '{\"lesson\":\"private\",\"lesson\":\"private\"}'",
        "echo '{\"lesson\":\" \"}'",
        "printf '{\"lesson\":\"private\\377\"}'",
        "printf '{\"lesson\":\"private%40000s\"}' x",
        "yes private | head -c 65536",
        "exec 1>&-; exec sleep 8",
        "exec sleep 8",
    ] {
        install_executable(
            &peer,
            &format!("#!/bin/sh\necho private >&2\n{script}\n"),
            0o755,
        );
        let start = std::time::Instant::now();
        check(FAILED);
        assert!(start.elapsed().as_secs() < 7);
    }
    assert_eq!(harness::git(&f, &["branch", "--list", "web"]), "");
    assert!(!f.root.join("facts").exists());
}
