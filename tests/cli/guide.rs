use super::*;
use std::collections::BTreeMap;

fn command(f: &Fixture, cwd: &Path) -> Command {
    let mut cmd = f.command(env!("CARGO_BIN_EXE_bs"), cwd);
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("LOCALAPPDATA", f.home.join(".local/share"));
    cmd
}

fn root(f: &Fixture) -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else {
        ".local/share"
    };
    f.home.join(base).join("butter-stacks/hello-bs")
}

fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_symlink() {
            files.insert(
                path.clone(),
                fs::read_link(path)
                    .unwrap()
                    .into_os_string()
                    .into_encoded_bytes(),
            );
        } else if path.is_dir() {
            files.insert(path.clone(), vec![]);
            files.extend(snapshot(&path));
        } else {
            files.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    files
}

fn check_overrides(f: &Fixture, cwd: &Path, args: &[&str]) {
    let repo = f.root.join("repo");
    let before = snapshot(&f.root);
    for key in ["GIT_DIR", "GIT_INDEX_FILE"] {
        for preview in [true, false] {
            let mut cmd = command(f, cwd);
            let mut invocation = args.to_vec();
            if preview {
                let position = if args.contains(&"--next") {
                    args.len()
                } else {
                    1
                };
                invocation.insert(position, "--dry-run");
            }
            cmd.args(invocation);
            if key == "GIT_DIR" {
                cmd.env(key, repo.join(".git")).env("GIT_WORK_TREE", &repo);
            } else {
                cmd.env(key, repo.join(".git/index"));
            }

            let out = f.run_command(&mut cmd);

            assert!(!out.status.success() && out.stdout.is_empty());
            let msg = String::from_utf8(out.stderr).unwrap();
            assert!(msg.contains(key) && msg.contains("clean shell"));
            assert!(
                msg.contains("retry the same command") && !msg.contains("bs guide"),
                "{msg}"
            );
            assert!(
                !msg.contains("git ")
                    && !msg.contains("bs create")
                    && !msg.contains(repo.to_str().unwrap())
            );
            assert_eq!(before, snapshot(&f.root));
        }
    }
}

#[test]
fn rejects_git_overrides_without_turning_fixup_previews_into_writes() {
    let f = harness::setup();

    check_overrides(&f, &f.root.join("repo"), &["guide", "fixup"]);
}

fn run(f: &Fixture, cwd: &Path, args: &[&str]) -> String {
    let out = f.run_command(command(f, cwd).args(args));
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    let text = String::from_utf8(out.stdout).unwrap();
    if args.first() == Some(&"guide") {
        println!("{args:?}\n{text}");
        assert!(!text.starts_with('\n') && !text.ends_with("\n\n") && !text.contains("\n\n\n"));
        if args.contains(&"--next") {
            assert!(!text.contains("Hello, world!") && !text.contains(root(f).to_str().unwrap()));
        }
    }
    text
}

#[test]
fn lists_offline_and_rejects_invalid_modes_before_setup() {
    let f = Fixture::new();
    let before = snapshot(&f.root);
    let invoke = |args: &[&str]| {
        f.run_command(
            command(&f, &f.root)
                .env("PATH", &f.home)
                .env("GIT_DIR", "invalid")
                .env("HOME", "relative")
                .env("LOCALAPPDATA", "relative")
                .env("XDG_DATA_HOME", "relative")
                .args(["--no-pager", "guide"])
                .args(args),
        )
    };

    let out = invoke(&["--quiet", "--list", "--no-interactive", "--no-color"]);

    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    assert_eq!(
        out.stdout,
        b"Usage: bs guide [<topic>]\n\nAvailable guides\n  intro              Build a stack and revise an earlier layer.\n  fixup              Use Git fixups and autosquash to revise an earlier layer.\n\nDefault: intro (bundled). fixup requires bs-education beside bs. See bs help guide for setup.\n"
    );
    for args in [
        &["create"][..],
        &["fixup", "--next"],
        &["fixup", "intro"],
        &["--unknown"],
        &["intro", "intro"],
        &["intro", "--next"],
        &["--next", "intro"],
        &["--list", "--next"],
        &["--list", "--list"],
        &["intro", "--list"],
        &["--list", "intro"],
        &["--list", "--dry-run"],
        &["--dry-run", "--list"],
        &["intro", "--dry-run", "--dry-run"],
        &["--next", "--next"],
    ] {
        let out = invoke(args);
        assert!(!out.status.success() && out.stdout.is_empty(), "{args:?}");
        let msg = String::from_utf8(out.stderr).unwrap();
        assert!(
            msg.contains("bs guide") && msg.contains("--list") && msg.contains("intro"),
            "{msg}"
        );
    }
    assert_eq!(before, snapshot(&f.root));
}

#[cfg(unix)]
#[test]
fn requires_a_valid_fixup_lesson_before_setup_and_before_preparing_an_edit() {
    let f = Fixture::new();
    let bs = f.root.join("bs");
    let peer = f.root.join("bs-education");
    let repo = root(&f).with_file_name("fixup");
    assert!(
        Command::new("cp")
            .arg(env!("CARGO_BIN_EXE_bs"))
            .arg(&bs)
            .status()
            .unwrap()
            .success()
    );

    for (cwd, mode, state) in [(&f.root, "fixup", "start"), (&repo, "--next", "unstaged")] {
        let invoke = || {
            f.run_command(
                f.command(bs.to_str().unwrap(), cwd)
                    .env("SECRET", "private")
                    .args(["guide", mode]),
            )
        };
        let before = snapshot(&f.home);
        for script in [
            None,
            Some("exit 2"),
            Some(r#"echo '{"lesson":"bad","extra":0}'"#),
            Some("exec sleep 10"),
        ] {
            if let Some(script) = script {
                install_executable(&peer, &format!("#!/bin/sh\n{script}\n"), 0o700);
            }

            let out = invoke();

            assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("bs-education"),
                "{out:?}"
            );
            assert_eq!(snapshot(&f.home), before);
        }
        install_executable(
            &peer,
            r#"#!/bin/sh
test "$#" = 1 && test "$1" = --guide && test -z "$HOME$SECRET" || exit 2
cat > facts
printf '%s\n' '{"lesson":"Review `api.js`\n\n  git diff"}'
"#,
            0o700,
        );

        let out = invoke();

        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            super::explain::read_facts(&f),
            serde_json::json!({"guide":"fixup","state":state})
        );
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.ends_with("Review api.js\n\n  git diff\n"));
        if state == "start" {
            assert!(text.find("cd ").unwrap() < text.find("git diff").unwrap());
            let outside = invoke();
            assert!(outside.status.success());
            let nav = String::from_utf8(outside.stdout).unwrap();
            assert!(
                nav.contains("cd '")
                    && nav.contains("bs guide --next")
                    && !nav.contains("git diff")
            );
            let next = f.run_command(
                f.command(bs.to_str().unwrap(), cwd)
                    .args(["guide", "--next"]),
            );
            assert!(!next.status.success());
            assert!(String::from_utf8_lossy(&next.stderr).contains("fixup"));
        } else {
            let prepared = snapshot(&repo);
            let again = invoke();
            assert!(again.status.success());
            assert_eq!(snapshot(&repo), prepared);
            assert!(!String::from_utf8_lossy(&again.stdout).contains("Prepared"));
        }
        fs::remove_file(&peer).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn rechecks_the_practice_files_after_receiving_the_lesson() {
    let f = Fixture::new();
    let bs = f.root.join("bs");
    let peer = f.root.join("bs-education");
    let repo = root(&f).with_file_name("fixup");
    assert!(
        Command::new("cp")
            .arg(env!("CARGO_BIN_EXE_bs"))
            .arg(&bs)
            .status()
            .unwrap()
            .success()
    );
    let invoke = |cwd: &Path, arg: &str| {
        f.run_command(f.command(bs.to_str().unwrap(), cwd).args(["guide", arg]))
    };
    install_executable(
        &peer,
        "#!/bin/sh\ncat >/dev/null\necho '{\"lesson\":\"Start\"}'",
        0o700,
    );
    assert!(invoke(&f.root, "fixup").status.success());
    let rebase = repo.join(".git/rebase-merge");
    fs::create_dir(&rebase).unwrap();
    let before = snapshot(&repo);

    let stopped = invoke(&repo, "--next");

    assert!(!stopped.status.success());
    assert!(String::from_utf8_lossy(&stopped.stderr).contains("rebase"));
    assert_eq!(snapshot(&repo), before);
    fs::remove_dir(rebase).unwrap();

    f.run_git(&repo, &["tag", "checkpoint"]);
    let before = snapshot(&repo);

    let stopped = invoke(&repo, "--next");

    assert!(!stopped.status.success() && stopped.stdout.is_empty());
    let message = String::from_utf8(stopped.stderr).unwrap();
    assert!(
        message.contains("unexpected refs") && message.contains("git show-ref"),
        "{message}"
    );
    assert!(!message.contains("target api"));
    assert_eq!(snapshot(&repo), before);
    f.run_git(&repo, &["tag", "-d", "checkpoint"]);

    std::os::unix::fs::symlink(&repo, f.root.join("practice")).unwrap();
    install_executable(
        &peer,
        "#!/bin/sh\ncat >/dev/null\nprintf 'mine' > practice/api.js\necho '{\"lesson\":\"Review\"}'",
        0o700,
    );

    let result = invoke(&repo, "--next");

    assert!(!result.status.success() && result.stdout.is_empty());
    assert_eq!(fs::read(repo.join("api.js")).unwrap(), b"mine");
}

#[test]
fn practices_automatic_and_manual_replay_offline() {
    let mut f = harness::setup();
    #[cfg(unix)]
    {
        f.wrap_git("case \" $* \" in *' push '*|*' fetch '*) touch \"$HOME/trap\"; exit 1;; esac");
        install_executable(
            &f.root.join("git-bin/gh"),
            "#!/bin/sh\ntouch \"$HOME/trap\"; exit 1",
            0o700,
        );
    }
    let caller = f.root.join("repo");
    fs::write(caller.join("dirty"), "keep").unwrap();
    let repo = root(&f);
    let bs = |args: &[&str]| run(&f, &repo, args);
    let git = |args: &[&str]| {
        String::from_utf8(f.run_git(&repo, args).stdout)
            .unwrap()
            .trim()
            .to_string()
    };
    let next = &["guide", "--next"];
    let check_review = |lesson: &str, change: &str| {
        let assert_instruction = |text: &str| {
            assert!(text.lines().any(|line| line == "  git diff HEAD -- api.js"));
        };
        let diff = || git(&["diff", "HEAD", "--", "api.js"]);
        assert_instruction(lesson);
        let unstaged = diff();
        assert!(
            unstaged
                .lines()
                .any(|line| line.starts_with('+') && line.contains(change))
        );

        git(&["add", "api.js"]);

        assert_instruction(&bs(next));
        assert_eq!(diff(), unstaged);
    };
    check_overrides(&f, &caller, &["guide"]);
    let original = snapshot(&caller);

    let welcome = run(
        &f,
        &caller,
        &["guide", "intro", "--quiet", "--no-interactive"],
    );

    assert!(welcome.contains("Hello, world! Welcome to Butter Stacks."));
    assert!(welcome.contains("bs init main"));
    assert_eq!(original, snapshot(&caller));
    check_overrides(&f, &caller, &["guide"]);
    let returned = run(&f, &caller, &["guide"]);
    assert!(returned.contains("bs guide --next") && !returned.contains("bs init"));
    let path = repo.to_str().unwrap();
    let is_cd = |line: &str| line.starts_with("cd ") || line.starts_with("Set-Location ");
    let suffix = Path::new("butter-stacks").join("hello-bs");
    let suffix = suffix.to_str().unwrap();
    for output in [&welcome, &returned] {
        assert_eq!(output.matches(suffix).count(), 1);
        assert!(
            output
                .lines()
                .any(|line| is_cd(line) && line.contains(suffix))
        );
    }
    let inside = bs(next);
    assert!(inside.contains("bs init main"));
    assert!(inside.ends_with("first.\n\n  bs init main\n  bs guide --next\n"));
    assert!(!inside.lines().any(is_cd));
    bs(&["init", "main"]);
    let review = bs(&["guide"]);
    assert_eq!(bs(&["guide", "intro"]), review);
    assert!(review.lines().any(|line| line == path));
    assert!(review.contains("Prepare api.js") && !review.contains("bs create api"));
    assert!(!repo.join("api.js").exists());
    let prepared = bs(next);
    assert!(prepared.starts_with("Prepared api.js (unstaged).\n\nAdd search"));
    assert!(prepared.ends_with(
        "branch.\n\n  git status\n  bs create api -am \"Search the catalog\"\n  bs guide --next\n"
    ));
    git(&["add", "api.js"]);
    let staged = snapshot(&repo);
    assert!(bs(next).contains("bs create api"));
    assert_eq!(staged, snapshot(&repo));
    bs(&["create", "api", "-am", "Search the catalog"]);
    git(&["switch", "main"]);
    assert!(bs(next).ends_with("branch.\n\n  git switch api\n  bs guide --next\n"));
    git(&["switch", "api"]);
    assert!(bs(next).contains("bs create web"));
    bs(&["create", "web", "-am", "Show search results"]);
    let web = git(&["rev-parse", "web"]);
    assert!(bs(next).contains("bs down"));
    bs(&["down"]);
    let sort = bs(next);
    assert!(sort.contains("bs modify -u -n"));
    check_review(&sort, ".sort()");
    git(&["restore", "--staged", "--", "api.js"]);
    bs(&["modify", "-u", "-n"]);
    assert_eq!(git(&["branch", "--show-current"]), "api");
    let sorted = git(&["rev-parse", "api"]);
    assert_eq!(git(&["rev-parse", "web^"]), sorted);
    let replayed = git(&["rev-parse", "web"]);
    assert_ne!(web, replayed);
    check_overrides(&f, &repo, next);
    let before = snapshot(&f.root);
    let preview = bs(&["guide", "--dry-run", "--next"]);
    assert!(preview.starts_with("Dry run: No changes."));
    assert!(preview.contains("Would prepare api.js") && preview.contains("Review 2:"));
    assert!(preview.contains("Run bs guide --next to prepare api.js"));
    assert!(!preview.contains("git add") && !preview.contains("git commit --amend --no-edit"));
    assert_eq!(snapshot(&f.root), before);
    let empty = bs(next);
    assert!(empty.contains("git commit --amend --no-edit"));
    check_overrides(&f, &repo, next);
    check_review(&empty, "q ?");
    git(&["commit", "--amend", "--no-edit"]);
    let restack = bs(next);
    assert!(restack.contains("web (needs restack)") && restack.contains("bs restack --dry-run"));
    #[cfg(unix)]
    let check_marker = |plain: &str| {
        let render = |args: &[&str], no_color: &str| {
            let output = f.run_command(
                f.terminal_command(Some(Terminal::Stdout(80)))
                    .current_dir(&repo)
                    .env("TERM", "xterm")
                    .env("NO_COLOR", no_color)
                    .args(args),
            );
            String::from_utf8(output.stdout).unwrap()
        };

        let styled = render(next, "");

        assert!(!plain.contains(['\x1b', '*', '`']));
        assert_eq!(strip_color(&styled), plain);
        assert_eq!(render(&["guide", "--next", "--no-color"], ""), plain);
        assert_eq!(render(next, "1"), plain);
        assert_eq!(styled.matches("\x1b[33m").count(), 1);
        assert!(styled.contains("\x1b[33m(needs restack)\x1b[0m"));
        styled
    };
    #[cfg(unix)]
    {
        let styled = check_marker(&restack);
        assert!(styled.contains("\x1b[1mbs ls\x1b[0m"));
        assert!(styled.contains("\n  \x1b[36mbs restack --dry-run\x1b[0m"));
    }
    let state = || fs::read_to_string(repo.join(".git/butter-stacks")).unwrap();
    assert!(state().contains(&format!("refs/heads/web\trefs/heads/api\t{sorted}")));
    assert_eq!(git(&["rev-parse", "web"]), replayed);
    let saved = state();
    let tracking = repo.join(".git/butter-stacks");
    fs::write(
        &tracking,
        saved.replace(&sorted, &git(&["rev-parse", "api"])),
    )
    .unwrap();
    reject(&f, &repo, next);
    fs::write(&tracking, saved).unwrap();
    let before = snapshot(&repo);
    bs(&["restack", "--dry-run"]);
    assert_eq!(before, snapshot(&repo));
    bs(&["restack"]);
    assert!(bs(next).contains("bs up"));
    bs(&["up"]);
    let api = git(&["rev-parse", "api"]);
    assert_eq!(git(&["rev-parse", "web^"]), api);
    assert!(state().contains(&format!("refs/heads/web\trefs/heads/api\t{api}")));
    assert_eq!(git(&["rev-list", "--count", "main..web"]), "2");
    let search = git(&["show", "web:api.js"]);
    assert!(search.contains("q ?") && search.contains(".sort() : []"));
    assert_eq!(git(&["remote"]), "");
    let before = snapshot(&repo);
    let done = bs(next);
    assert!(done.contains("After git commit --amend, use bs restack"));
    assert!(done.contains("authenticated gh") && done.contains("Save any work"));
    assert!(done.contains("cd ..") && done.contains("remove the hello-bs directory"));
    assert!(done.contains(
        "Look for web above api without the (needs restack) marker.\n\
         Only the display commit belongs to web.\n\n  bs ls --long\n\nIn a configured GitHub project"
    ));
    assert!(!done.contains("git show web:api.js"));
    assert!(!done.contains("--next") && !done.contains('`'));
    assert!(done.contains("api → main, then web → api") && done.contains("bs help submit"));
    assert_eq!(bs(next), done);
    #[cfg(unix)]
    {
        let styled = check_marker(&done);
        assert!(styled.contains("\x1b[1mbs submit\x1b[0m"));
        assert!(styled.contains("\x1b[36mbs help submit\x1b[0m"));
    }
    assert_eq!(before, snapshot(&repo));
    assert_eq!(original, snapshot(&caller));
    assert!(!f.home.join("trap").exists());
}

fn reject(f: &Fixture, cwd: &Path, args: &[&str]) -> String {
    let before = snapshot(&f.root);

    let out = f.run_command(command(f, cwd).args(args));

    assert!(!out.status.success(), "{args:?}");
    assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    assert_eq!(before, snapshot(&f.root));
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn rejects_shared_reflogs_before_handoff_or_preparation() {
    let f = Fixture::new();
    let repo = root(&f);
    run(&f, &f.root, &["guide"]);
    run(&f, &repo, &["init", "main"]);
    let outside = f.root.join("keep");
    fs::write(&outside, "unrelated").unwrap();

    for name in [
        "HEAD",
        "refs/heads/main",
        "refs/heads/api",
        "refs/heads/web",
    ] {
        let log = repo.join(".git/logs").join(name);
        if log.exists() {
            fs::remove_file(&log).unwrap();
        }
        fs::hard_link(&outside, &log).unwrap();

        reject(&f, &f.root, &["guide"]);
        reject(&f, &repo, &["guide", "--next"]);
        fs::remove_file(log).unwrap();
    }
    assert!(run(&f, &repo, &["guide", "--next"]).contains("bs create api"));
}

#[test]
fn previews_do_not_write_git_traces() {
    let f = Fixture::new();
    let trace = f.home.join("trace");
    let preview = |cwd: &Path, args: &[&str]| {
        let out = f.run_command(command(&f, cwd).env("GIT_TRACE", &trace).args(args));
        assert!(out.status.success() && !trace.exists(), "{out:?}");
    };

    preview(&f.root, &["guide", "--dry-run"]);
    run(&f, &f.root, &["guide"]);
    preview(&root(&f), &["guide", "--next", "--dry-run"]);
}

#[cfg(unix)]
#[test]
fn rejects_redirected_branch_storage_before_handoff() {
    let f = Fixture::new();
    let repo = root(&f);
    run(&f, &f.root, &["guide"]);
    run(&f, &repo, &["init", "main"]);
    f.run_git(
        &f.root,
        &["clone", "--no-hardlinks", repo.to_str().unwrap(), "other"],
    );
    let heads = repo.join(".git/refs/heads");
    fs::rename(&heads, repo.join(".git/original-heads")).unwrap();
    std::os::unix::fs::symlink(f.root.join("other/.git/refs/heads"), heads).unwrap();

    reject(&f, &repo, &["guide", "--next"]);
    reject(&f, &f.root, &["guide"]);
}

#[test]
fn global_ignore_cannot_hide_lesson_files() {
    let f = Fixture::new();
    let config = f.home.join(".config/git");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("ignore"), ".gitattributes\n*.js\n").unwrap();

    run(&f, &f.root, &["guide"]);
    let repo = root(&f);
    run(&f, &repo, &["init", "main"]);
    run(&f, &repo, &["guide", "--next"]);

    assert_eq!(
        f.run_git(&repo, &["status", "--short"]).stdout,
        b"?? api.js\n"
    );
}

#[test]
fn global_attributes_cannot_reencode_the_starter() {
    let f = Fixture::new();
    let config = f.home.join("xdg");
    fs::create_dir_all(config.join("git")).unwrap();
    fs::write(
        config.join("git/attributes"),
        ".gitattributes working-tree-encoding=UTF-16LE\n",
    )
    .unwrap();
    let mut cmd = command(&f, &f.root);
    cmd.env("XDG_CONFIG_HOME", config).arg("guide");

    assert!(f.run_command(&mut cmd).status.success());
    let out = f.run_command(cmd.current_dir(root(&f)).arg("--next"));

    assert!(out.status.success(), "{out:?}");
}

#[test]
fn previews_and_stops_leave_both_directories_alone() {
    let f = Fixture::new();
    let repo = root(&f);
    let next = &["guide", "--next"];
    let preview = &["guide", "--dry-run"];
    for flag in ["--dry-run", "--next", "demo"] {
        reject(&f, &f.root, &["guide", flag, flag]);
    }
    let live = reject(&f, &f.root, next);
    assert!(live.contains("`bs guide`"));
    let missing = reject(&f, &f.root, &["guide", "--next", "--dry-run"]);
    assert!(missing.contains("`bs guide --dry-run`") && missing.contains("`bs guide --list`"));
    assert!(!missing.contains("`bs guide`"));
    let before = snapshot(&f.root);
    let setup = run(&f, &f.root, preview);
    assert_eq!(run(&f, &f.root, &["guide", "intro", "--dry-run"]), setup);
    assert_eq!(run(&f, &f.root, &["guide", "--dry-run", "intro"]), setup);

    let path = repo.to_str().unwrap();
    assert_eq!(setup.matches(path).count(), 1);
    assert!(setup.lines().any(|line| line == path));
    assert!(setup.contains("Would create") && setup.contains("cannot verify"));
    assert!(setup.contains("starter commit") && setup.contains("Run bs guide to begin."));
    for instruction in ["cd ", "Set-Location", "bs init", "bs guide --next"] {
        assert!(!setup.contains(instruction), "{setup}");
    }
    assert_eq!(before, snapshot(&f.root));
    run(&f, &f.root, &["guide"]);
    let before = snapshot(&f.root);
    let outside = run(&f, &f.root, preview);
    assert!(
        outside.ends_with("  bs guide --next --dry-run\n") && !outside.contains("Enter it now")
    );
    let navigation = if cfg!(windows) {
        "Set-Location -LiteralPath "
    } else {
        "cd "
    };
    let suffix = Path::new("butter-stacks").join("hello-bs");
    let suffix = suffix.to_str().unwrap();
    let mut commands = outside.lines().filter(|line| line.starts_with(navigation));
    assert!(commands.next().unwrap().contains(suffix));
    assert!(commands.next().is_none());
    assert_eq!(outside.matches(suffix).count(), 1);
    assert_eq!(before, snapshot(&f.root));
    reject(&f, &f.root, next);
    run(&f, &repo, &["init", "main"]);
    for name in [".git/MERGE_HEAD", "other", "api.js"] {
        let path = repo.join(name);
        fs::write(&path, "mine").unwrap();
        reject(&f, &repo, next);
        reject(&f, &repo, &["guide", "--next", "--dry-run"]);
        fs::remove_file(path).unwrap();
    }
    let external = f.root.join("keep");
    fs::write(&external, "mine").unwrap();
    let path = repo.join("api.js");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&external, &path).unwrap();
        reject(&f, &repo, next);
        fs::remove_file(&path).unwrap();
    }
    run(&f, &repo, next);
    f.run_git(&repo, &["add", "api.js"]);
    fs::write(&path, "mine").unwrap();
    reject(&f, &repo, next);
    f.run_git(&repo, &["restore", "api.js"]);
    run(&f, &repo, &["create", "api", "-am", "Alternative message"]);
    fs::hard_link(path, f.root.join("link")).unwrap();
    reject(&f, &repo, next);
    fs::remove_file(f.root.join("link")).unwrap();
    f.run_git(&repo, &["branch", "extra"]);
    reject(&f, &repo, next);
    fs::write(repo.join(".git/hello-bs"), "bad").unwrap();
    reject(&f, &f.root, &["guide"]);
}

#[test]
fn intro_identifies_extra_refs_before_tracking_exists() {
    let f = Fixture::new();
    let repo = root(&f);
    run(&f, &f.root, &["guide"]);
    f.run_git(&repo, &["tag", "checkpoint"]);
    let before = snapshot(&repo);

    let out = f.run_command(command(&f, &repo).args(["guide", "--next", "--dry-run"]));

    assert!(!out.status.success() && out.stdout.is_empty());
    let message = String::from_utf8(out.stderr).unwrap();
    assert!(
        message.contains("git show-ref") && !message.contains("bs ls"),
        "{message}"
    );
    assert_eq!(snapshot(&repo), before);
}

#[cfg(unix)]
#[test]
fn narrow_setup_preview_wraps_prose_but_not_the_practice_path() {
    let f = harness::setup();
    let args = ["guide", "--dry-run"];
    let redirected = run(&f, &f.root.join("repo"), &args);

    let (styled, plain) = f.assert_color_parity(Terminal::Stdout(28), &args, true);

    assert!(styled.contains("\x1b[1mDry run:"));
    assert_eq!(
        plain.split_whitespace().collect::<Vec<_>>(),
        redirected.split_whitespace().collect::<Vec<_>>()
    );
    let repo = root(&f);
    let path = repo.to_str().unwrap();
    assert!(plain.lines().any(|line| line == path));
    assert!(
        plain.lines().all(|line| line == path || line.len() <= 28),
        "{plain}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn guards_the_destination_and_ignores_global_setup() {
    let f = harness::setup();
    let caller = f.root.join("repo");
    let data = f.root.join("my 'data $HOME");
    let mut cmd = f.command(env!("CARGO_BIN_EXE_bs"), &caller);
    cmd.arg("guide");
    let linked = f.root.join("linked");
    f.run_git(
        &caller,
        &["worktree", "add", "--detach", linked.to_str().unwrap()],
    );
    for path in [
        &caller,
        &linked,
        &caller.join(".git/objects"),
        &f.root.join("relative/../data"),
    ] {
        assert!(
            !f.run_command(cmd.env("XDG_DATA_HOME", path))
                .status
                .success()
        );
        assert!(!path.join("butter-stacks").exists());
    }
    fs::create_dir(&data).unwrap();
    let app = data.join("butter-stacks");
    std::os::unix::fs::symlink(&caller, &app).unwrap();
    assert!(
        !f.run_command(cmd.env("XDG_DATA_HOME", &data))
            .status
            .success()
    );
    fs::remove_file(&app).unwrap();
    fs::create_dir(&app).unwrap();
    let repo = app.join("hello-bs");
    fs::create_dir(&repo).unwrap();
    assert!(!f.run_command(&mut cmd).status.success());
    fs::remove_dir(&repo).unwrap();
    let config = f.home.join(".gitconfig");
    fs::write(
        &config,
        "[commit]\n gpgSign = true\n[core]\n hooksPath = ~/hooks\n",
    )
    .unwrap();
    let hooks = f.home.join("hooks");
    fs::create_dir(&hooks).unwrap();
    install_executable(
        &hooks.join("pre-commit"),
        "#!/bin/sh\ntouch \"$HOME/trap\"; exit 1",
        0o700,
    );
    let home = snapshot(&f.home);

    let out = f.run_command(
        cmd.env("GIT_CONFIG_GLOBAL", config)
            .env("GIT_TEMPLATE_DIR", hooks),
    );

    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    let expected_cd = format!("cd '{}'", repo.to_str().unwrap().replace('\'', "'\\''"));
    assert!(text.lines().any(|line| line == expected_cd));
    let entered = f.run_command(
        f.command("bash", &caller)
            .args(["-c", &format!("{expected_cd} && pwd")]),
    );
    assert_eq!(
        String::from_utf8(entered.stdout).unwrap().trim_end(),
        repo.to_str().unwrap()
    );
    assert_eq!(home, snapshot(&f.home));
    assert!(!repo.join(".git/pre-commit").exists());
    f.run_git(
        &repo,
        &["config", "core.worktree", caller.to_str().unwrap()],
    );
    assert!(
        !f.run_command(cmd.current_dir(repo).arg("--next"))
            .status
            .success()
    );
}

#[cfg(unix)]
#[test]
fn prefixes_practice_reviews_and_previews_unless_advancing() {
    let f = harness::setup();
    let terminal = Terminal::Stdout(80);
    let preview = f.terminal(terminal, &["guide", "--dry-run"], true);
    assert!(!root(&f).exists());
    let error = f.terminal(terminal, &["guide", "--next"], false);
    f.terminal(terminal, &["guide"], true);
    let inside = |args: &[&str]| {
        let out = f.run_command(
            f.terminal_command(Some(terminal))
                .current_dir(root(&f))
                .env("TERM", "xterm")
                .args(args),
        );
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };

    let review = inside(&["guide"]);
    let named = inside(&["guide", "intro"]);
    let named_preview = inside(&["guide", "intro", "--dry-run"]);
    let next_preview = inside(&["guide", "--next", "--dry-run"]);
    let next = inside(&["guide", "--next"]);

    assert!(error.is_empty());
    assert_eq!(review, named);
    for text in [&review, &preview, &named_preview] {
        assert!(text.starts_with(&format!("{}Hello, world!", logo::colored_logo())));
        assert_eq!(strip_color(text).matches(logo::LOGO).count(), 1);
    }
    for text in [&preview, &named_preview, &next_preview] {
        assert!(strip_color(text).contains("Dry run: No changes."));
    }
    for text in [next_preview, next] {
        let plain = strip_color(&text);
        assert!(!plain.contains(logo::LOGO) && !plain.contains("Hello, world!"));
        assert!(!plain.contains(root(&f).to_str().unwrap()));
    }
}

#[cfg(unix)]
#[test]
fn keeps_partial_setup_and_styles_only_the_receiving_terminal() {
    let mut f = harness::setup();
    let args = ["guide", "--dry-run"];
    let (styled, plain) = f.assert_color_parity(Terminal::Stdout(100), &args, true);
    assert!(styled.contains("\x1b[1mDry run:"));
    let practice = harness::setup();
    let welcome = practice.terminal(Terminal::Stdout(100), &["guide"], true);
    assert!(welcome.contains("\x1b[36mbs init main"));
    let out = f.run_command(
        f.terminal_command(Some(Terminal::Stdout(100)))
            .env("NO_COLOR", "1")
            .env("TERM", "xterm")
            .args(args),
    );
    assert_eq!(out.stdout, plain.as_bytes());
    assert!(f.terminal_error(&["guide", "--next"]).contains("\x1b[33m"));
    f.wrap_git("case \" $* \" in *' --version '*) if [ ! -f \"$HOME/new\" ]; then echo 'git version 2.38.1'; exit; fi;; *' commit '*) exit 1;; esac");
    reject(&f, &f.root, &["guide"]);
    assert!(!root(&f).exists());
    fs::write(f.home.join("new"), "").unwrap();
    let partial = f.run_butter(&f.root, &["guide"]);
    assert!(!partial.status.success());
    assert!(
        String::from_utf8(partial.stderr)
            .unwrap()
            .contains("hello-bs")
    );
    assert!(root(&f).join(".git").is_dir());
    reject(&f, &f.root, &["guide"]);
}
