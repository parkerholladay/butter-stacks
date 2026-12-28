use super::*;

fn build_config_command(f: &Fixture, cwd: &Path) -> Command {
    let mut command = f.command(env!("CARGO_BIN_EXE_bs"), cwd);
    command
        .env("GIT_CONFIG_GLOBAL", f.home.join("preferences"))
        .arg("config");
    command
}

fn run_config(f: &Fixture, cwd: &Path, args: &[&str]) -> Output {
    f.run_command(build_config_command(f, cwd).args(args))
}

fn assert_success(out: Output, expected: &str) {
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    assert_eq!(out.stdout, expected.as_bytes());
}

#[test]
fn manages_global_preferences_without_a_repository() {
    let f = Fixture::new();
    let run = |args: &[&str]| run_config(&f, &f.root, args);
    let file = f.home.join("preferences");

    assert_success(run(&["education.explain"]), "off\n");
    assert_success(run(&["--list"]), "education.explain=off\n");
    assert!(!file.exists());
    assert_success(run(&["--unset", "education.explain", "-q"]), "");
    fs::write(&file, "[user]\n\tname = private\n").unwrap();

    for value in ["standard", "off", "deep"] {
        assert_success(run(&["education.explain", value, "--quiet"]), "");
        let stored = f.run_git(
            &f.root,
            &[
                "config",
                "--file",
                file.to_str().unwrap(),
                "--get",
                "butter-stacks.explain",
            ],
        );

        assert_eq!(stored.stdout, format!("{value}\n").as_bytes());
        assert_success(run(&["-q", "education.explain"]), &format!("{value}\n"));
        assert_success(
            run(&["--list", "-q"]),
            &format!("education.explain={value}\n"),
        );
    }

    assert_success(
        run(&["--unset", "education.explain"]),
        "unset education.explain\n",
    );
    assert_success(run(&["--unset", "education.explain", "-q"]), "");
    assert_success(run(&["education.explain"]), "off\n");
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        "[user]\n\tname = private\n"
    );
}

#[test]
fn ignores_and_preserves_repository_settings() {
    let f = Fixture::new();
    let repo = f.root.join("repo");
    f.create_checkout(&repo);
    f.run_git(&repo, &["config", "butter-stacks.explain", "deep"]);
    let local = repo.join(".git/config");
    let before = fs::read(&local).unwrap();

    assert_success(run_config(&f, &repo, &["education.explain"]), "off\n");
    assert_success(
        run_config(&f, &repo, &["education.explain", "standard"]),
        "education.explain=standard\n",
    );

    assert_success(
        run_config(&f, &f.root, &["education.explain"]),
        "standard\n",
    );
    assert_eq!(fs::read(local).unwrap(), before);
}

#[test]
fn rejects_invalid_inputs_without_leaking_values_or_changing_settings() {
    let f = Fixture::new();
    let file = f.home.join("preferences");
    let original = "[butter-stacks]\n\texplain = private\n";
    fs::write(&file, original).unwrap();

    for args in [
        &[][..],
        &["private.key", "off"],
        &["--unset", "private.key"],
        &["--unset"],
        &["--list", "education.explain"],
        &["education.explain", "private"],
        &["education.explain", "Deep"],
        &["education.explain", "deep", "private"],
        &["education.explain"],
        &["--list"],
    ] {
        let out = run_config(&f, &f.root, args);

        assert!(!out.status.success() && out.stdout.is_empty(), "{args:?}");
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(
            error.contains("education.explain") && !error.contains("private"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
    }
}

#[test]
fn handles_missing_preferences_with_git_tracing() {
    let f = Fixture::new();
    let run = |args: &[&str]| {
        f.run_command(
            build_config_command(&f, &f.root)
                .env("GIT_TRACE", "1")
                .env("GIT_TRACE_SETUP", "1")
                .env("GIT_TRACE_PERFORMANCE", "1")
                .env("GIT_TRACE2", "1")
                .env("GIT_TRACE2_EVENT", "1")
                .env("GIT_TRACE2_PERF", "1")
                .args(args),
        )
    };

    let get = run(&["education.explain"]);
    let list = run(&["--list"]);
    let unset = run(&["--unset", "education.explain"]);

    assert_success(get, "off\n");
    assert_success(list, "education.explain=off\n");
    assert_success(unset, "unset education.explain\n");
    assert!(!f.home.join("preferences").exists());
}

#[test]
fn rejects_inaccessible_global_config_with_or_without_tracing() {
    let f = Fixture::new();
    let directory = f.home.join("private-directory");
    fs::create_dir(&directory).unwrap();

    for trace in [false, true] {
        for arg in ["education.explain", "--list"] {
            let mut command = build_config_command(&f, &f.root);
            command.env("GIT_CONFIG_GLOBAL", &directory);
            if trace {
                command.env("GIT_TRACE", "1").env("GIT_TRACE2_EVENT", "1");
            }

            let out = f.run_command(command.arg(arg));

            assert_eq!(out.status.code(), Some(1), "{arg}, trace={trace}: {out:?}");
            assert!(out.stdout.is_empty());
            let error = String::from_utf8(out.stderr).unwrap();
            assert!(
                error.contains("Git") && !error.contains("private"),
                "{error}"
            );
        }
    }
    assert_eq!(fs::read_dir(directory).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn rejects_non_utf8_values_without_disclosing_them_or_writing() {
    use std::os::unix::ffi::OsStrExt;

    let f = Fixture::new();
    let file = f.home.join("preferences");
    let original = "[butter-stacks]\n\texplain = standard\n";
    fs::write(&file, original).unwrap();

    let out = f.run_command(
        build_config_command(&f, &f.root)
            .arg("education.explain")
            .arg(OsStr::from_bytes(b"private\xff")),
    );

    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(error.contains("UTF-8") && !error.contains("private") && !error.contains("panic"));
    assert_eq!(fs::read_to_string(file).unwrap(), original);
}

#[test]
fn preserves_locked_preferences_and_reports_failed_writes() {
    let f = Fixture::new();
    let file = f.home.join("preferences");
    let original = "[butter-stacks]\n\texplain = standard\n";
    fs::write(&file, original).unwrap();
    fs::write(file.with_extension("lock"), "").unwrap();

    for args in [
        ["education.explain", "deep"],
        ["--unset", "education.explain"],
    ] {
        let out = f.run_command(
            build_config_command(&f, &f.root)
                .env("GIT_TRACE", "1")
                .args(args),
        );

        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        assert!(String::from_utf8(out.stderr).unwrap().contains("Git"));
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
    }
}

#[test]
fn distinguishes_git_errors_from_missing_preferences() {
    let f = Fixture::new();
    let file = f.home.join("preferences");
    fs::write(&file, "[private\n").unwrap();

    for args in [
        &["--list"][..],
        &["education.explain"],
        &["education.explain", "deep"],
        &["--unset", "education.explain"],
    ] {
        let out = run_config(&f, &f.root, args);

        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(
            error.contains("Git") && !error.contains("private"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), "[private\n");
    }
}
