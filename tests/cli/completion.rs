use super::*;
use std::os::unix::fs::symlink;

fn run_picker(
    f: &Fixture,
    args: &[&str],
    keys: &str,
    redirect: &str,
    no_color: Option<&str>,
    expected: i32,
) -> (String, String) {
    let mut python = f.command("python3", &f.root);
    if let Some(value) = no_color {
        python.env("NO_COLOR", value);
    }
    let out = python
        .env("TERM", "xterm")
        .args([
            "-c",
            r#"
import errno, fcntl, os, pathlib, select, struct, subprocess, sys, termios, time
keys, redirect, expected = sys.argv[1:4]
def snapshot():
    return {p: p.read_bytes() if p.is_file() else None for p in pathlib.Path.home().rglob('*')}
before = snapshot()
master, slave = os.openpty()
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 120, 0, 0))
child = subprocess.Popen(sys.argv[4:], env=dict(os.environ, PATH=os.getcwd()),
                         stdin=None if redirect in ('stdin', 'both') else slave,
                         stderr=None if redirect in ('stderr', 'both') else slave)
os.close(slave)
end = time.monotonic() + 10
seen = b''
while select.select([master], [], [], max(0, end-time.monotonic()))[0]:
    try:
        data = os.read(master, 4096)
    except OSError as error:
        if error.errno != errno.EIO:
            raise
        break
    if not data:
        break
    seen += data
    if keys and b'Choose a shell' in seen and b'PowerShell' in seen:
        assert snapshot() == before
        os.write(master, keys.encode())
        keys = ''
else:
    child.kill()
    child.wait()
    raise TimeoutError(seen)
sys.stderr.buffer.write(seen)
actual = child.wait(timeout=2)
if actual != int(expected):
    sys.exit(f'expected bs exit {expected}, got {actual}')
if actual or '--print' in sys.argv:
    assert snapshot() == before
"#,
            keys,
            redirect,
            &expected.to_string(),
            env!("CARGO_BIN_EXE_bs"),
            "completion",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        stderr.contains("Choose a shell"),
        !keys.is_empty(),
        "{stderr}"
    );
    (String::from_utf8(out.stdout).unwrap(), stderr)
}

#[test]
fn picker_filters_and_installs_only_the_selected_loader_once() {
    let f = Fixture::new();
    let fish = f.home.join(".config/fish/completions/bs.fish");

    let (stdout, prompt) = run_picker(&f, &["--quiet"], "fi\r", "", None, 0);

    assert!(stdout.is_empty());
    for label in ["Bash", "Zsh", "Fish", "PowerShell", "❯", "\x1b[1m"] {
        assert!(prompt.contains(label), "{prompt:?}");
    }
    assert!(!prompt.contains("installed"));
    let loader = fs::read(&fish).unwrap();
    assert_eq!(f.home.read_dir().unwrap().count(), 1);
    fs::remove_file(&fish).unwrap();

    let (status, _) = run_picker(&f, &["fish"], "", "", None, 0);

    assert!(status.contains("Fish completion installed"), "{status}");
    assert_eq!(fs::read(&fish).unwrap(), loader);
    for (args, color) in [
        (&["--no-color"][..], None),
        (&[], Some("")),
        (&[], Some("1")),
    ] {
        let (status, prompt) = run_picker(&f, args, "fish\r", "", color, 0);

        assert!(prompt.contains("❯ Bash"), "{prompt:?}");
        assert!(status.contains("Fish completion already installed"));
        assert_eq!(fs::read(&fish).unwrap(), loader);
    }
}

#[test]
fn cancelling_or_printing_never_installs_or_discovers_profiles() {
    let f = Fixture::new();
    fs::write(f.home.join(".bashrc"), b"# existing").unwrap();
    install_executable(
        &f.root.join("pwsh"),
        "#!/bin/sh\n: > \"$HOME/probed\"\n",
        0o755,
    );

    for (args, keys) in [(&[][..], "power\x1b"), (&["--print"], "\x03")] {
        let (stdout, stderr) = run_picker(&f, args, keys, "", None, 1);

        assert!(stdout.is_empty());
        assert_eq!(
            stderr.matches("✖ Completion cancelled").count(),
            1,
            "{stderr}"
        );
    }

    run_picker(&f, &["--print"], "power\r", "", None, 0);
    assert!(!f.home.join("probed").exists());
}

#[test]
fn picker_prints_only_the_explicit_script_without_a_shell_runtime() {
    let f = Fixture::new();
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let (script, stderr) = run_picker(&f, &[shell, "--print"], "", "", None, 0);

        let (selected, _) = run_picker(&f, &["--print"], &format!("{shell}\r"), "", None, 0);

        assert!(stderr.is_empty());
        assert!(!script.is_empty());
        assert_eq!(selected, script);
    }
}

#[test]
fn picker_requires_valid_arguments_and_terminal_stdin_and_stderr() {
    let f = Fixture::new();
    let usage = "bs: Usage: bs completion [<shell>] [--print]
Specify bash, zsh, fish or powershell when running non-interactively.
See bs help completion for details.\n";
    let check_usage = |args: &[&str], redirect| {
        let (stdout, stderr) = run_picker(&f, args, "", redirect, None, 1);

        assert!(stdout.is_empty());
        if matches!(redirect, "stderr" | "both") {
            assert_eq!(stderr, usage);
        } else {
            assert_eq!(strip_color(&stderr).replace("\r\n", "\n"), usage);
            assert!(stderr.contains("See \x1b[36mbs help completion\x1b[0m for details."));
        }
    };
    for args in [&[][..], &["--print"]] {
        for redirect in ["stdin", "stderr", "both"] {
            check_usage(args, redirect);
        }
    }
    for args in [
        &["--no-interactive"][..],
        &["--print", "--no-interactive"],
        &["sh"],
        &["bash", "fish"],
        &["--print", "bash"],
        &["--print", "--print"],
        &["fish", "--print", "--print"],
    ] {
        check_usage(args, "");
    }
}

#[test]
fn completes_print_only_with_compatible_interactivity() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "
        tab completion --pr
        tab completion --no-interactive --pr
        tab completion --no-interactive bash --pr
        tab completion --print ''
        tab completion bash --print --no-
    ",
    );

    assert_eq!(
        replies,
        "[--print]\n[]\n[--print]\n[-q --quiet --no-color --no-pager]\n[--no-interactive --no-color --no-pager]\n"
    );
}

fn assert_linked_install(rc: &Path, shell: &str, install: impl Fn() -> Output) {
    let link = rc.with_file_name("intermediate");
    let target = rc.with_file_name("actual config");
    fs::write(&target, b"# existing").unwrap();
    symlink("actual config", &link).unwrap();
    symlink("intermediate", rc).unwrap();

    for status in ["installed in", "already installed in"] {
        let output = install();

        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .contains(&format!("{status} {}", target.display())),
            "{output:?}"
        );
        assert_eq!(fs::read_link(rc).unwrap(), Path::new("intermediate"));
        assert_eq!(fs::read_link(&link).unwrap(), Path::new("actual config"));
        let content = fs::read_to_string(&target).unwrap();
        assert!(content.starts_with("# existing\n"));
        assert_eq!(
            content
                .matches(&format!("bs completion {shell} --print"))
                .count(),
            1
        );
    }
}

fn run_completion(fixture: &Fixture, cwd: &Path, script: &str) -> String {
    let generated =
        fixture.run_butter_without_git(&fixture.root, &["completion", "bash", "--print"]);
    assert!(generated.status.success(), "{generated:?}");
    assert!(generated.stderr.is_empty());
    assert!(!fixture.home.join(".bashrc").exists());
    let adapter = fixture.root.join("completion.bash");
    fs::write(&adapter, generated.stdout).unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_bs")).parent().unwrap();
    let output = Command::new("bash")
        .args(["--noprofile", "--norc", "-ec"])
        .arg(format!(
            r#"
            source "$1"
            complete -p bs | grep -q -- '-F _bs bs'
            tab() {{
                COMP_WORDS=(bs "$@")
                COMP_CWORD=$#
                _bs
                printf '[%s]\n' "${{COMPREPLY[*]}}"
            }}
            {script}"#
        ))
        .arg("bash")
        .arg(adapter)
        .current_dir(cwd)
        .env_clear()
        .env(
            "PATH",
            format!("{}:{}", bin.display(), fixture.path.display()),
        )
        .env("HOME", &fixture.home)
        .env("TMPDIR", &fixture.root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn offers_no_web_once_only_for_submit() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "tab submit --no-w; tab s --stack --no-w; tab submit --no-web --no-w; tab sync --no-w",
    );

    assert_eq!(replies, "[--no-web]\n[--no-web]\n[]\n[]\n");
}

#[test]
fn completes_global_options_without_consuming_prefixes_values_or_literals() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "
        tab --q
        tab -q tra
        tab --no-interactive help su
        tab --no-color create api --no-
        tab --no-pager ls --no-p
        tab ls -l -q
        tab submit --stack --q
        tab -q submit --stack --q
        tab --quiet track -q
        tab --quiet -q ls --no-
        tab track --parent --q
        tab create api -um --q
        tab sync --stack --q
        tab top --stack api --q
        tab --quiet create -- --no-
        tab ls --bad --q
        tab unknown --q
        tab --no-color restack --stack api --d
    ",
    );

    assert_eq!(
        replies,
        "[--quiet]\n[track]\n[submit]\n[--no-verify --no-explain --no-interactive --no-pager]\n[]\n[-q]\n[--quiet]\n[]\n[]\n[]\n[]\n[]\n[]\n[--quiet]\n[]\n[]\n[]\n[--dry-run]\n"
    );
}

#[test]
fn completes_create_explain_across_bash_word_breaks() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "
        tab create --ex
        tab c --explain = d
        tab create --explain =
        tab create --explain = deep --dr
        tab create --explain=deep --ex
        tab create -m --explain = d
        tab create --no-explain --ex
    ",
    );

    assert_eq!(
        replies,
        "[--explain --explain=deep]\n[deep]\n[deep]\n[--dry-run]\n[]\n[]\n[]\n"
    );
}

#[test]
fn completes_create_short_cluster_only_after_the_message() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "
        tab create api -am ''
        tab create api -am 'Add API' ''
        tab create api -a -m 'Add API' ''
        tab create -um help api ''
        tab create api -au ''
        ",
    );

    let remaining = "[--dry-run --no-verify --explain --explain=deep --no-explain -q --quiet --no-interactive --no-color --no-pager]\n";
    assert_eq!(replies, format!("[]\n{}[]\n", remaining.repeat(3)));
}

#[test]
fn completes_absorb_with_only_compatible_remaining_flags() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "
        tab abs
        tab help abs
        tab absorb ''
        tab absorb -uf ''
        tab absorb --all --dry-run ''
        tab absorb --force --u
        tab absorb -au ''
        tab absorb -f --force ''
        tab absorb -p ''
        tab absorb api ''
        ",
    );

    let globals = "-q --quiet --no-interactive --no-color --no-pager";
    assert_eq!(
        replies,
        format!(
            "[absorb]\n[absorb]\n[-a --all -u --update -f --force --dry-run help --help -h {globals}]\n[--dry-run {globals}]\n[-f --force {globals}]\n[--update]\n[]\n[]\n[]\n[]\n"
        )
    );
}

#[test]
fn completes_modify_only_with_compatible_remaining_options() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "
        tab mo
        tab help mo
        tab modify ''
        tab modify -cam --q
        tab modify --message ''
        tab modify -ucm help ''
        tab modify --message 'Add UI' --dry-run --all ''
        tab modify -an ''
        tab modify --edit --c
        tab modify -c --e
        tab modify -c --no-e
        tab modify --commit -c ''
        tab modify -au ''
        tab modify -c --m
        ",
    );

    let globals = "-q --quiet --no-interactive --no-color --no-pager";
    assert_eq!(
        replies,
        format!(
            "[modify move]\n[modify move]\n[-c --commit -a --all -u --update -m --message -n --no-edit --edit --dry-run --no-verify help --help -h {globals}]\n[]\n[]\n[--dry-run --no-verify {globals}]\n[-c --commit --no-verify {globals}]\n[--dry-run --no-verify {globals}]\n[]\n[]\n[]\n[]\n[]\n[--message]\n"
        )
    );
}

#[test]
fn completes_rename_flags_but_not_trunk() {
    let f = harness::setup();

    let replies = run_completion(
        &f,
        &f.root.join("repo"),
        "tab ren
         tab help ren
         tab rename --f
         tab rename -f --f
         tab rename trunk --d
         tab rename tr
         tab rename -- tr",
    );

    assert_eq!(
        replies,
        "[rename]\n[rename]\n[--force]\n[]\n[--dry-run]\n[]\n[]\n"
    );
}

#[test]
fn completes_rename_with_only_the_current_tracked_name_in_an_open_slot() {
    let f = harness::setup();
    let repo = f.root.join("repo");
    harness::add_layer(&f, "feat/other", "trunk");
    harness::add_layer(&f, "feat/fxi-login", "trunk");
    harness::git(&f, &["branch", "feat/fix-login"]);

    let replies = run_completion(
        &f,
        &repo,
        "tab rename feat/
         tab -q rename -f --dry-run feat/
         tab rename --dry-run --force -- ''
         tab rename feat/fix
         tab rename other feat/
         tab rename -- other feat/
         tab rename -- -- feat/
         tab rename -f --force feat/
         git switch -q feat/fix-login
         tab rename feat/
         git switch -q --detach
         tab rename feat/
         git symbolic-ref HEAD refs/heads/feat/fxi-login
         git update-ref -d refs/heads/feat/fxi-login
         tab rename feat/",
    );

    assert_eq!(
        replies,
        "[feat/fxi-login]\n[feat/fxi-login]\n[feat/fxi-login]\n[]\n[]\n[]\n[]\n[]\n[]\n[]\n[]\n"
    );
}

#[test]
fn suppresses_rename_for_invalid_saved_names_and_indirect_or_missing_refs() {
    let f = harness::setup();
    let repo = f.root.join("repo");
    harness::add_layer(&f, "feat/other", "trunk");
    harness::add_layer(&f, "feat/fxi-login", "trunk");

    let replies = run_completion(
        &f,
        &repo,
        "tab rename feat/
         cp .git/butter-stacks saved
         sed 's/trunk/bad..trunk/g' saved > .git/butter-stacks
         tab rename feat/
         sed 's/other/other..bad/g' saved > .git/butter-stacks
         tab rename feat/
         mv saved .git/butter-stacks
         git update-ref -d refs/heads/feat/fxi-login
         git tag refs/heads/feat/fxi-login trunk
         tab rename feat/
         git tag -d refs/heads/feat/fxi-login > /dev/null
         ln -s ../trunk .git/refs/heads/feat/fxi-login
         tab rename feat/",
    );

    assert_eq!(replies, "[feat/fxi-login]\n[]\n[]\n[]\n[]\n");
}

#[test]
fn completes_literal_help_for_rename_only_with_usable_tracking_data() {
    let f = harness::setup();
    let repo = f.root.join("repo");
    harness::add_layer(&f, "help", "trunk");

    let replies = run_completion(
        &f,
        &repo,
        "tab rename -- he
        printf 'invalid' > .git/butter-stacks
        tab rename -- he",
    );

    assert_eq!(replies, "[help]\n[]\n");
}

#[test]
fn completes_pop_and_its_unused_preview_flag_offline() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "
        tab po
        tab help po
        tab -q pop --d
        tab pop --dry-run --d
        tab pop branch --d
        ",
    );

    assert_eq!(replies, "[pop]\n[pop]\n[--dry-run]\n[]\n[]\n");
}

#[test]
fn completes_fold_and_squash_without_consuming_globals_as_messages() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "
        tab fold --dry-run --k
        tab fold -k --k
        tab fold --keep --d
        tab squash --dry-run --m
        tab squash -m --q
        tab squash --message --quiet fix --d
        tab squash -m 'Add UI' --d
        tab squash -n --e
        tab squash --edit --m
        tab squash --no-edit --d
        ",
    );

    assert_eq!(
        replies,
        "[--keep]\n[]\n[--dry-run]\n[--message]\n[]\n[]\n[--dry-run]\n[]\n[]\n[--dry-run]\n"
    );
}

#[test]
fn completes_maintenance_commands_offline_without_versions_or_used_options() {
    let mut f = Fixture::new();
    f.record_curl_calls();

    for (words, expected) in [
        (&["uni"][..], "uninstall\n"),
        (&["conf"], "config\n"),
        (&["config", "edu"], "education.explain\n"),
        (&["config", "--l"], "--list\n"),
        (&["config", "--u"], "--unset\n"),
        (&["config", "--unset", "e"], "education.explain\n"),
        (&["config", "--list", "e"], ""),
        (&["config", "--unset", "education.explain", "d"], ""),
        (&["config", "education.explain", "o"], "off\n"),
        (&["config", "education.explain", "s"], "standard\n"),
        (&["config", "-q", "education.explain", "d"], "deep\n"),
        (&["config", "education.explain", "deep", "s"], ""),
        (&["help", "uni"], "uninstall\n"),
        (&["-q", "uninstall", "--no-interactive", "--y"], "--yes\n"),
        (&["uninstall", "--yes", "--y"], ""),
        (&["uninstall", "--yes", "--q"], "--quiet\n"),
        (&["uninstall", "--yes", "--yes", "--q"], ""),
        (&["uninstall", "extra", "--y"], ""),
        (&["gui"], "guide\n"),
        (&["help", "gui"], "guide\n"),
        (&["guide", "in"], "intro\n"),
        (&["guide", "--l"], "--list\n"),
        (&["guide", "--list", "i"], ""),
        (&["guide", "--list", "--d"], ""),
        (&["guide", "--list", "--nex"], ""),
        (&["guide", "--list", "--q"], "--quiet\n"),
        (&["guide", "intro", "i"], ""),
        (&["guide", "intro", "--nex"], ""),
        (&["guide", "intro", "--l"], ""),
        (&["guide", "intro", "--d"], "--dry-run\n"),
        (&["guide", "--next", "i"], ""),
        (&["guide", "--next", "--l"], ""),
        (&["guide", "--dry-run", "--l"], ""),
        (&["-q", "guide", "--dry-run", "--no-color", "i"], "intro\n"),
        (&["guide", "--dry-run", "intro", "--d"], ""),
        (&["guide", "intro", "--next", ""], ""),
        (&["guide", "unknown", ""], ""),
        (&["guide", "fi"], "fixup\n"),
        (&["guide", "--dry-run", "f"], "fixup\n"),
        (&["guide", "fixup", "--d"], "--dry-run\n"),
        (&["guide", "fixup", "--ne"], ""),
        (&["guide", "fixup", "--l"], ""),
        (&["guide", "fixup", "i"], ""),
        (&["guide", "intro", "f"], ""),
        (&["guide", "--next", "f"], ""),
        (&["guide", "--list", "f"], ""),
        (&["guide", "--dry-run", "--ne"], "--next\n"),
        (&["guide", "--next", "--d"], "--dry-run\n"),
        (&["guide", "--next", "--ne"], ""),
        (&["guide", "--next", "--dry-run", "--q"], "--quiet\n"),
        (&["guide", "--next", "--next", ""], ""),
        (&["upg"][..], "upgrade\n"),
        (&["help", "upg"], "upgrade\n"),
        (&["upgrade", "--c"], "--check\n"),
        (&["upgrade", "--check", "--v"], "--version\n"),
        (&["upgrade", "--check", "--c"], ""),
        (&["upgrade", "--version", ""], ""),
        (&["upgrade", "--version", "--q"], ""),
        (&["upgrade", "--version", "latest", "--c"], ""),
        (&["upgrade", "--version", "1.2", "--check", "--q"], ""),
        (&["upgrade", "--version", "v1.2.3", "--v"], ""),
        (&["-q", "upgrade", "--version", "1.2.3", "--c"], "--check\n"),
        (
            &["upgrade", "--version", "1.2.3", "--check", "--q"],
            "--quiet\n",
        ),
        (&["upgrade", "--check", "--version", "v1.2.3", "--c"], ""),
        (&["upgrade", "--version", "--quiet", ""], ""),
    ] {
        let args = [&["__complete"][..], words].concat();

        let out = f.run_butter_with_path(&f.root, &args, f.root.as_os_str());

        assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
        assert_eq!(out.stdout, expected.as_bytes(), "{words:?}");
        assert!(!f.root.join("curl-called").exists());
    }
}

#[test]
fn completes_commands_and_flags_without_a_repository() {
    let fixture = Fixture::new();

    let replies = run_completion(
        &fixture,
        &fixture.root,
        "
        tab tr
        tab gui
        tab guide in
        tab guide fi
        tab guide --l
        tab guide intro --ne
        tab guide --list in
        tab upgrade --c
        tab help su
        tab -h al
        tab --help --a
        tab down he
        tab completion b
        tab completion bash --p
        tab completion z
        tab completion fish --p
        tab completion p
        tab completion powershell --p
        tab track --r
        tab ls --l
        tab ls -l
        tab create foo -a --u
        tab submit --stack --d
        tab down --s
        tab init ''
        tab init --h
        tab track feature/
        tab top --stack ''
    ",
    );

    assert_eq!(
        replies,
        concat!(
            "[track trunk tr]\n[guide]\n[intro]\n[fixup]\n[--list]\n[]\n[]\n[--check]\n[submit]\n[all]\n[--all]\n[help]\n[bash]\n[--print]\n[zsh]\n",
            "[--print]\n[powershell]\n[--print]\n[--refresh]\n[--long]\n[-l]\n[]\n",
            "[--dry-run]\n[]\n[-- help --help -h -q --quiet --no-interactive --no-color --no-pager]\n[--help]\n[]\n[]\n"
        )
    );
}

#[test]
fn reorder_omits_noninteractive_completion_before_and_after_preview() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "tab reorder --no-\ntab reorder --dry-run --no-",
    );

    assert_eq!(
        replies,
        "[--no-color --no-pager]\n[--no-color --no-pager]\n"
    );
}

#[test]
fn completes_previews_only_in_valid_option_positions() {
    let f = Fixture::new();

    let replies = run_completion(
        &f,
        &f.root,
        "
        for cmd in create track reorder restack sync; do
            tab \"$cmd\" --d
            tab \"$cmd\" --dry-run --d
        done
        for cmd in init completion top bottom up down; do tab \"$cmd\" --d; done
        for cmd in create track; do
            tab \"$cmd\" --dry-run --
            tab \"$cmd\" --dry-run -- --d
            tab \"$cmd\" --dry-run -- help ''
        done
        tab create api -m --d
        tab create api -m help -a --d
        tab create --dry-run api --update --a
        tab track child --parent --d
        tab track --refresh --d
        tab track --dry-run --r
        for cmd in restack sync; do
            tab \"$cmd\" --stack --d
            tab \"$cmd\" --stack help --d
            tab \"$cmd\" --dry-run --s
            tab \"$cmd\" --dry-run --stack api ''
        done
    ",
    );

    assert_eq!(
        replies,
        concat!(
            "[--dry-run]\n[]\n[--dry-run]\n[]\n[--dry-run]\n[]\n[--dry-run]\n[]\n",
            "[--dry-run]\n[]\n",
            "[]\n[]\n[]\n[]\n[]\n[]\n",
            "[--all --update --no-verify --explain --explain=deep --no-explain -- --quiet --no-interactive --no-color --no-pager]\n[]\n[]\n[--parent --refresh -- --quiet --no-interactive --no-color --no-pager]\n[]\n[]\n",
            "[]\n[--dry-run]\n[]\n[]\n[--dry-run]\n[--refresh]\n",
            "[]\n[--dry-run]\n[--stack]\n[-q --quiet --no-interactive --no-color --no-pager]\n[]\n[--dry-run]\n[--stack]\n[-q --quiet --no-interactive --no-color --no-pager]\n"
        )
    );
}

#[test]
fn completes_help_and_aliases_once_and_distinguishes_literal_branch_positions() {
    let f = Fixture::new();
    let repo = f.root.join("repo");
    f.create_checkout(&repo);
    f.run_git(&repo, &["branch", "help"]);
    let candidates = |words: &[&str]| {
        let args = [&["__complete"][..], words].concat();
        let output = f.run_butter(&repo, &args);
        assert!(output.status.success() && output.stderr.is_empty());
        String::from_utf8(output.stdout).unwrap()
    };

    let commands = candidates(&[""]);
    for (alias, _) in super::help::COMMAND_ALIASES {
        assert_eq!(
            commands.lines().filter(|&line| line == alias).count(),
            1,
            "{alias}"
        );
    }
    for prefix in ["help", "--help", "-h"] {
        let topics = candidates(&[prefix, ""]);
        for topic in super::help::COMMANDS
            .into_iter()
            .chain(super::help::COMMAND_ALIASES.map(|(alias, _)| alias))
            .chain(["all", "--all", "-a"])
        {
            assert_eq!(
                topics.lines().filter(|&line| line == topic).count(),
                1,
                "{topics}"
            );
        }
        let expected = super::help::COMMANDS.len()
            + super::help::COMMAND_ALIASES.len()
            + if prefix == "help" { 10 } else { 8 };
        assert_eq!(topics.lines().count(), expected);
    }
    assert_eq!(candidates(&["help"]), "help\n");
    for command in super::help::COMMANDS {
        assert_eq!(candidates(&[command, "he"]), "help\n", "{command}");
        assert_eq!(candidates(&[command, "--h"]), "--help\n", "{command}");
        assert_eq!(candidates(&[command, "-h"]), "-h\n", "{command}");
    }
    for command in ["init", "track"] {
        assert_eq!(candidates(&[command, "--", "he"]), "help\n");
        assert_eq!(candidates(&[command, "--", "-"]), "");
    }
    assert!(f.run_butter(&repo, &["init", "trunk"]).status.success());
    assert_eq!(candidates(&["guide", "tr"]), "");
    assert_eq!(candidates(&["track", "help", "--parent", ""]), "trunk\n");
    assert_eq!(candidates(&["track", "--dry-run", "--", "he"]), "help\n");
    for words in [
        ["help", "create", ""],
        ["-h", "all", ""],
        ["down", "--help", ""],
    ] {
        assert_eq!(
            candidates(&words),
            "-q\n--quiet\n--no-interactive\n--no-color\n--no-pager\n"
        );
    }
    for words in [
        &["create", "--", ""][..],
        &["create", "--", "help", ""],
        &["track", "--", "help", ""],
        &["track", "--", "help", "--parent", ""],
        &["track", "--dry-run", "--", "help", "--parent", ""],
        &["create", "a", "b", ""],
        &["create", "-m", ""],
        &["submit", "--stack", "he"],
    ] {
        assert_eq!(candidates(words), "", "{words:?}");
    }
}

#[test]
fn color_distinguishes_missing_pwsh_from_failed_profile_discovery() {
    let mut f = Fixture::new();
    fs::create_dir(f.root.join("repo")).unwrap();
    let bin = f.root.join("bin");
    fs::create_dir(&bin).unwrap();
    let python = Command::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .output()
        .unwrap();
    assert!(python.status.success());
    symlink(
        String::from_utf8(python.stdout).unwrap().trim_end(),
        bin.join("python3"),
    )
    .unwrap();
    f.path = bin.clone().into_os_string();
    let args = ["completion", "powershell"];
    let problem = "could not discover $PROFILE.CurrentUserAllHosts";
    let advice = "; ensure PowerShell 7.3+ (pwsh) is on PATH";

    let (missing, _) = f.assert_color_parity(Terminal::Stderr, &args, false);

    let warning = expected_problem(33, problem);
    assert!(
        missing.starts_with(&format!("{warning}{advice}: ")),
        "{missing:?}"
    );
    let pwsh = bin.join("pwsh");
    let failure = expected_problem(31, problem);
    for script in ["exit 42", "echo invalid"] {
        install_executable(&pwsh, &format!("#!/bin/sh\n{script}\n"), 0o755);

        assert_eq!(f.terminal_error(&args), format!("{failure}{advice}\n"));
    }
}

#[test]
fn prints_powershell_without_pwsh_and_explains_missing_runtime_on_install() {
    let fixture = Fixture::new();

    let printed =
        fixture.run_butter_without_git(&fixture.root, &["completion", "powershell", "--print"]);
    let install = fixture.run_butter_without_git(&fixture.root, &["completion", "powershell"]);

    assert!(
        printed.status.success() && printed.stderr.is_empty(),
        "{printed:?}"
    );
    assert!(String::from_utf8_lossy(&printed.stdout).contains("Register-ArgumentCompleter"));
    assert!(!install.status.success());
    let error = String::from_utf8_lossy(&install.stderr);
    assert!(error.contains("pwsh") && error.contains("7.3"), "{error}");
    assert_eq!(fs::read_dir(&fixture.home).unwrap().count(), 0);
}

fn run_with_powershell(fixture: &Fixture, program: &str, args: &[&str]) -> Output {
    let bin = Path::new(env!("CARGO_BIN_EXE_bs")).parent().unwrap();
    Command::new("timeout")
        .args(["20s", program])
        .args(args)
        .env_clear()
        .env("POWERSHELL_TELEMETRY_OPTOUT", "1")
        .env(
            "PATH",
            format!("{}:{}", bin.display(), fixture.path.display()),
        )
        .env("HOME", &fixture.home)
        .env("TMPDIR", &fixture.root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(&fixture.root)
        .output()
        .unwrap()
}

#[test]
#[ignore = "requires PowerShell 7.3+"]
fn preserves_powershell_profile_bytes_and_rejects_unsafe_targets() {
    let fixture = Fixture::new();
    let discovery = run_with_powershell(
        &fixture,
        "pwsh",
        &[
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$PROFILE.CurrentUserAllHosts",
        ],
    );
    assert!(discovery.status.success(), "{discovery:?}");
    let profile = PathBuf::from(String::from_utf8(discovery.stdout).unwrap().trim_end());
    assert!(profile.starts_with(&fixture.home));
    fs::create_dir_all(profile.parent().unwrap()).unwrap();
    let original = b"\xef\xbb\xbf# user profile\r\n# last line";
    fs::write(&profile, original).unwrap();
    let install = || run_with_powershell(&fixture, "bs", &["completion", "powershell"]);

    let first = install();
    assert!(first.status.success(), "{first:?}");
    let installed = fs::read(&profile).unwrap();
    let repeated = install();

    assert!(repeated.status.success(), "{repeated:?}");
    assert!(installed.starts_with(original));
    assert!(installed[original.len()..].starts_with(b"\r\n"));
    assert!(installed.ends_with(b"\r\n"));
    assert_eq!(fs::read(&profile).unwrap(), installed);

    for invalid in [b"\xff\xfe#\0".as_slice(), b"#\0x\0", b"#\x80"] {
        fs::write(&profile, invalid).unwrap();
        let output = install();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("UTF-8"),
            "{output:?}"
        );
        assert_eq!(fs::read(&profile).unwrap(), invalid);
    }
    fs::remove_file(&profile).unwrap();
    assert_linked_install(&profile, "powershell", install);
    let target = fs::canonicalize(&profile).unwrap();
    fs::write(&target, b"#\x80").unwrap();
    let rejected = install();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("UTF-8"));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("--print"));
    assert_eq!(fs::read(target).unwrap(), b"#\x80");
}

#[test]
#[ignore = "requires PowerShell 7.3+"]
fn loads_powershell_profile_and_completes_literal_live_refs() {
    let fixture = Fixture::new();
    let repo = fixture.root.join("repo");
    fixture.create_checkout(&repo);
    fs::write(fixture.root.join("profile.ps1"), "").unwrap();
    fs::write(repo.join("base.txt"), "").unwrap();
    for branch in ["base", "feature/auth", "literal/O'Brien$name"] {
        fixture.run_git(&repo, &["branch", branch]);
    }
    assert!(
        fixture
            .run_butter(&repo, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&repo, &["track", "base", "--parent", "trunk"])
            .status
            .success()
    );
    let installed = run_with_powershell(&fixture, "bs", &["completion", "powershell"]);
    assert!(installed.status.success(), "{installed:?}");

    let output = run_with_powershell(
        &fixture,
        "pwsh",
        &[
            "-NoLogo",
            "-NonInteractive",
            "-Command",
            r#"
        function Tab($line) {
            $matches = (TabExpansion2 $line $line.Length).CompletionMatches
            '[' + ($matches.CompletionText -join ',') + ']'
        }
        Tab 'bs gui'
        Tab 'bs guide in'
        Tab 'bs guide fi'
        Tab 'bs guide --l'
        Tab 'bs guide intro --ne'
        Tab 'bs guide --list in'
        Tab 'bs --q'
        Tab 'bs -q ls --no-c'
        Tab 'bs tra'
        Tab 'bs upgrade --check --v'
        Tab 'bs upgrade --version pro'
        Tab 'bs help su'
        Tab 'bs down --h'
        Tab 'bs ls --l'
        Tab 'bs fold --dry-run --k'
        Tab 'bs pop --d'
        Tab 'bs squash -n --d'
        Tab 'bs reorder --d'
        Tab 'bs modify -cam --d'
        Tab 'bs modify -cam fix --d'
        Tab 'bs modify --edit --c'
        Tab 'bs absorb -u --f'
        Tab 'bs init pro'
        Set-Location repo
        Tab 'bs --no-interactive track feature/'
        Tab 'bs track b'
        Tab 'bs track --refresh '
        Tab 'bs create api --d'
        Tab 'bs restack --stack base --d'
        Tab 'bs sync --dry-run --stack b'
        Tab 'bs untrack b'
        Tab 'bs untrack --missing b'
        Tab 'bs swi'
        Tab 'bs sw --s'
        Tab 'bs co b'
        Tab 'bs switch -- t'
        Tab 'bs switch --stack b'
        Tab 'bs switch trunk b'
        Tab 'bs move -s b'
        Tab 'bs move --source base t'
        Tab 'bs init literal/'
        Tab 'bs track ''literal/O''''Brien$name'' --parent t'
        git branch -m feature/auth feature/login
        Tab 'bs init feature/'
        Tab 'bs info --b'
        Tab 'bs -q parent -b b'
        Tab 'bs children --branch t'
        Tab 'bs rename --f'
        git switch -q base
        Tab 'bs rename --force b'
    "#,
        ],
    );

    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "[guide]\n[intro]\n[fixup]\n[--list]\n[]\n[]\n[--quiet]\n[--no-color]\n[track]\n[--version]\n[]\n[submit]\n[--help]\n[--long]\n[--keep]\n[--dry-run]\n[--dry-run]\n[--dry-run]\n[]\n[--dry-run]\n[]\n[--force]\n[]\n[feature/auth]\n[]\n[--dry-run,-q,--quiet,--no-interactive,--no-color,--no-pager,base]\n[--dry-run]\n[--dry-run]\n[base]\n[base]\n[]\n[switch]\n[--stack]\n[base]\n[trunk]\n[]\n[]\n[base]\n[trunk]\n['literal/O''Brien$name']\n[trunk]\n[feature/login]\n[--branch]\n[base]\n[trunk]\n[--force]\n[base]\n"
    );
}

#[test]
fn installs_zsh_and_fish_once_and_prints_without_touching_config() {
    for (shell, variable, relative, custom) in [
        ("zsh", "ZDOTDIR", ".zshrc", ".zshrc"),
        (
            "fish",
            "XDG_CONFIG_HOME",
            ".config/fish/completions/bs.fish",
            "fish/completions/bs.fish",
        ),
    ] {
        let fixture = Fixture::new();
        let path = fixture.home.join(relative);
        let config = fixture.root.join("custom config");
        let target = config.join(custom);
        let run = |args: &[&str], is_custom: bool| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_bs"));
            command
                .env_clear()
                .env("HOME", &fixture.home)
                .env("PATH", "")
                .current_dir(&fixture.root);
            if is_custom {
                command.env(variable, &config);
            }
            command
                .args(["completion", shell])
                .args(args)
                .output()
                .unwrap()
        };

        let printed = run(&["--print"], false);

        assert!(
            printed.status.success() && printed.stderr.is_empty(),
            "{printed:?}"
        );
        assert!(String::from_utf8_lossy(&printed.stdout).contains("bs __complete"));
        assert!(!path.exists());
        assert!(run(&[], false).status.success());
        let loader = fs::read(&path).unwrap();
        assert!(
            String::from_utf8_lossy(&loader).contains(&format!("bs completion {shell} --print"))
        );
        assert!(run(&[], false).status.success());
        assert_eq!(fs::read(&path).unwrap(), loader);

        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"# existing").unwrap();
        for _ in 0..2 {
            assert!(run(&[], true).status.success());
        }
        assert_eq!(
            fs::read(&target).unwrap(),
            [b"# existing\n".as_slice(), &loader].concat()
        );
        fs::remove_file(&target).unwrap();
        assert_linked_install(&target, shell, || run(&[], true));
        assert_eq!(fs::read(&path).unwrap(), loader);
    }
}

fn run_shell(fixture: &Fixture, shell: &str, script: &str) -> String {
    let repo = fixture.root.join("repo");
    fixture.create_checkout(&repo);
    fixture.run_git(&repo, &["branch", "feature/auth"]);
    fixture.run_git(&repo, &["branch", "literal/$name"]);
    fixture.run_git(&repo, &["branch", "base"]);
    for args in [
        &["init", "trunk"][..],
        &["track", "base", "--parent", "trunk"],
    ] {
        assert!(fixture.run_butter(&repo, args).status.success());
    }
    fs::write(fixture.root.join("missing-file"), "").unwrap();
    let installed = fixture.run_butter_without_git(&fixture.root, &["completion", shell]);
    assert!(installed.status.success(), "{installed:?}");
    let bin = Path::new(env!("CARGO_BIN_EXE_bs")).parent().unwrap();

    let output = Command::new("timeout")
        .args(["10s", shell, "-c", script])
        .env_clear()
        .env(
            "PATH",
            format!("{}:{}", bin.display(), fixture.path.display()),
        )
        .env("HOME", &fixture.home)
        .env("TMPDIR", &fixture.root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("TERM", "xterm")
        .current_dir(&fixture.root)
        .output()
        .unwrap();

    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
#[ignore = "requires Fish"]
fn loads_fish_completions_and_tracks_live_refs() {
    let fixture = Fixture::new();

    let replies = run_shell(
        &fixture,
        "fish",
        "
        complete -C 'bs gui'
        complete -C 'bs guide in'
        complete -C 'bs guide fi'
        complete -C 'bs guide --l'
        complete -C 'bs guide intro --ne'
        complete -C 'bs guide --list in'
        complete -C 'bs --q'
        complete -C 'bs -q ls --no-c'
        complete -C 'bs ls --no-p'
        complete -C 'bs tra'
        complete -C 'bs upgrade --c'
        complete -C 'bs help su'
        complete -C 'bs down --h'
        complete -C 'bs ls --l'
        complete -C 'bs fold --dry-run --k'
        complete -C 'bs pop --d'
        complete -C 'bs squash -n --d'
        complete -C 'bs reorder --d'
        complete -C 'bs modify -cam --d'
        complete -C 'bs modify -cam fix --d'
        complete -C 'bs modify --edit --c'
        complete -C 'bs absorb -u --f'
        complete -C 'bs init missing'
        cd repo
        complete -C 'bs --no-interactive track feature/'
        complete -C 'bs track b'
        complete -C 'bs init literal/'
        complete -C 'bs -q --no-interactive --no-color --no-pager track --refresh '
        complete -C 'bs create api --d'
        complete -C 'bs restack --stack base --d'
        complete -C 'bs sync --dry-run --stack b'
        complete -C 'bs untrack b'
        complete -C 'bs untrack --missing b'
        complete -C 'bs swi'
        complete -C 'bs sw --s'
        complete -C 'bs co b'
        complete -C 'bs switch -- t'
        complete -C 'bs switch --stack b'
        complete -C 'bs switch trunk b'
        complete -C 'bs move -s b'
        complete -C 'bs move --source base t'
        git branch -m feature/auth feature/login
        complete -C 'bs init feature/'
        complete -C 'bs info --b'
        complete -C 'bs -q parent -b b'
        complete -C 'bs children --branch t'
        complete -C 'bs rename --f'
        git switch -q base
        complete -C 'bs rename --dry-run b'
    ",
    );

    assert_eq!(
        replies,
        "guide\nintro\nfixup\n--list\n--quiet\n--no-color\n--no-pager\ntrack\n--check\nsubmit\n--help\n--long\n--keep\n--dry-run\n--dry-run\n--dry-run\n--dry-run\n--force\nfeature/auth\nliteral/$name\n--dry-run\nbase\n--dry-run\n--dry-run\nbase\nbase\nswitch\n--stack\nbase\ntrunk\nbase\ntrunk\nfeature/login\n--branch\nbase\ntrunk\n--force\nbase\n"
    );
}

#[test]
#[ignore = "requires Zsh with zpty"]
fn loads_zsh_completions_and_tracks_live_refs() {
    let fixture = Fixture::new();
    fs::write(fixture.home.join(".zshrc"), r#"
        lines=('bs gui' 'bs guide in' 'bs guide fi' 'bs guide --l' 'bs guide intro --ne' 'bs guide --list in'
               'bs --q' 'bs -q ls --no-c' 'bs ls --no-p' 'bs tra' 'bs help su' 'bs down --h' 'bs ls --l' 'bs init missing' 'bs track feature/' 'bs track b' 'bs init literal/'
               'bs fold --dry-run --k' 'bs pop --d' 'bs squash -n --d'
               'bs upgrade --version 1.2.3 --c' 'bs reorder --d' 'bs modify -cam --d' 'bs modify -cam fix --d' 'bs modify --edit --c'
               'bs absorb -u --f'
               'bs track --refresh --d' 'bs track --refresh --dry-run b' 'bs create api --d' 'bs restack --stack base --d' 'bs --quiet sync --dry-run --stack b'
               'bs swi' 'bs switch --s' 'bs switch b' 'bs switch -- t' 'bs switch --stack b' 'bs switch trunk b'
               'bs sw --s' 'bs co b'
               'bs move -s b' 'bs move --source base t'
               'bs untrack b' 'bs untrack --missing b' 'bs init feature/'
               'bs info --b' 'bs -q parent -b b' 'bs children --branch t' 'bs rename --f' 'bs rename -- b')
        zle-line-init() {
            if (( ! $#lines )); then
                BUFFER=exit
            else
                BUFFER=$lines[1]
                [[ $BUFFER == 'bs track feature/' ]] && cd repo
                [[ $BUFFER == 'bs init feature/' ]] && git branch -m feature/auth feature/login
                [[ $BUFFER == 'bs rename -- b' ]] && git switch -q base
                CURSOR=$#BUFFER
                shift lines
                zle complete-word
                print -r -- "${BUFFER% }" >> "$HOME/replies"
                BUFFER=''
            fi
            zle accept-line
        }
        zle -N zle-line-init
    "#).unwrap();

    let terminal = run_shell(
        &fixture,
        "zsh",
        r#"
        zmodload zsh/zpty
        zpty session zsh -i
        while zpty -r session line; do print -r -- "$line"; done
    "#,
    );

    assert!(
        !terminal.contains("bs:") && !terminal.contains("not a git repository"),
        "{terminal}"
    );
    assert_eq!(
        fs::read_to_string(fixture.home.join("replies")).unwrap(),
        "bs guide\nbs guide intro\nbs guide fixup\nbs guide --list\nbs guide intro --ne\nbs guide --list in\nbs --quiet\nbs -q ls --no-color\nbs ls --no-pager\nbs track\nbs help submit\nbs down --help\nbs ls --long\nbs init missing\nbs track feature/auth\nbs track b\nbs init literal/\\$name\nbs fold --dry-run --keep\nbs pop --dry-run\nbs squash -n --dry-run\nbs upgrade --version 1.2.3 --check\nbs reorder --dry-run\nbs modify -cam --d\nbs modify -cam fix --dry-run\nbs modify --edit --c\nbs absorb -u --force\nbs track --refresh --dry-run\nbs track --refresh --dry-run base\nbs create api --dry-run\nbs restack --stack base --dry-run\nbs --quiet sync --dry-run --stack base\nbs switch\nbs switch --stack\nbs switch base\nbs switch -- trunk\nbs switch --stack b\nbs switch trunk b\nbs sw --stack\nbs co base\nbs move -s base\nbs move --source base trunk\nbs untrack base\nbs untrack --missing b\nbs init feature/login\nbs info --branch\nbs -q parent -b base\nbs children --branch trunk\nbs rename --force\nbs rename -- base\n"
    );
}

#[test]
fn completes_move_names_in_both_orders_without_suggesting_cycles() {
    use super::harness::{add_layer, git, setup};
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    add_layer(&f, "other", "trunk");
    git(&f, &["branch", "outside"]);
    git(&f, &["switch", "api"]);

    let replies = run_completion(
        &f,
        &f.root.join("repo"),
        "
        tab move --s
        tab move -- ''
        tab move --source ''
        tab move --dry-run -s web -- ''
        tab move web --source ''
        tab move trunk -s a
        tab move --source api trunk --d
        tab move trunk --dry-run -s api --s
        tab move trunk -s --q
        tab move -s api -s ''
        tab move -s trunk t
        tab move outside --source ''
    ",
    );

    assert_eq!(
        replies,
        "[--source]\n[other trunk]\n[api other web]\n[api other trunk]\n[other]\n[api]\n[--dry-run]\n[]\n[]\n[]\n[]\n[]\n"
    );
}

#[test]
fn completes_only_one_branch_selector_and_only_saved_targets() {
    use super::harness::{add_layer, git, setup};
    let f = setup();
    add_layer(&f, "api", "trunk");
    git(&f, &["branch", "untracked"]);

    let replies = run_completion(
        &f,
        &f.root.join("repo"),
        "
        tab trunk --b
        tab trunk -b ''
        for cmd in parent children info; do
            tab $cmd -b
            tab $cmd --b
            tab $cmd a
            tab $cmd -- -b
            tab $cmd -- -b ''
            for flag in -b --branch; do
                tab -q $cmd $flag ''
                tab $cmd $flag --q
                tab $cmd $flag api ''
                tab $cmd $flag api --branch ''
            done
        done
    ",
    );

    let values =
        "[api trunk]\n[]\n[-q --quiet --no-interactive --no-color --no-pager]\n[]\n".repeat(2);
    let command = format!("[-b]\n[--branch]\n[]\n[]\n[]\n{values}");
    assert_eq!(replies, format!("[]\n[]\n{}", command.repeat(3)));
}

#[test]
fn completes_switch_only_for_live_tracked_branches_and_trunk() {
    use super::harness::{add_layer, git, setup};
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "parent", "trunk");
    for name in ["child", "gone", "help"] {
        add_layer(&f, name, "parent");
    }
    git(&f, &["branch", "-D", "gone"]);
    git(&f, &["switch", "-c", "other"]);
    let before = get_navigation_snapshot(&f, &repo);

    let replies = run_completion(
        &f,
        &repo,
        "
        tab sw
        tab sw --s
        tab co c
        tab switch --s
        tab switch --t
        tab switch -t
        tab switch --trunk ''
        tab switch -t ''
        tab switch --no-interactive c
        tab switch he
        tab switch -- ''
        tab switch -- help ''
        tab switch --stack ''
        tab switch parent ''
        tab switch --stack --quiet --s
        tab switch --dry-run ''
        ",
    );

    assert_eq!(
        replies,
        "[switch sw]\n[--stack]\n[child]\n[--stack]\n[--trunk]\n[-t]\n[-q --quiet --no-interactive --no-color --no-pager]\n[-q --quiet --no-interactive --no-color --no-pager]\n[child]\n[help]\n[child help parent trunk]\n[]\n[-q --quiet --no-interactive --no-color --no-pager]\n[-q --quiet --no-interactive --no-color --no-pager]\n[]\n[]\n"
    );
    assert_eq!(get_navigation_snapshot(&f, &repo), before);
}

#[test]
fn completes_available_live_branches_for_delete_and_only_leaves_for_untrack() {
    use super::harness::{add_layer, git, setup};
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "parent", "trunk");
    for name in ["child", "gone", "occupied", "help"] {
        add_layer(&f, name, "parent");
    }
    git(&f, &["branch", "-D", "gone"]);
    git(&f, &["worktree", "add", "../linked", "occupied"]);
    let before = get_navigation_snapshot(&f, &repo);

    let replies = run_completion(
        &f,
        &repo,
        "
        tab untr
        tab untrack --m
        tab untrack --missing ''
        tab untrack --dry-run --m
        tab untrack --dry-run c
        tab untrack -- ''
        tab untrack child ''
        tab untrack --dry-run -- help ''
        tab untrack --missing --dry-run ''
        tab del
        tab delete --upstack --force --dry-run -- ''
        tab delete --dry-run p
        tab delete --upstack child --f
        tab delete -f --f
        tab delete child p
        tab delete -- help ''
    ",
    );

    assert_eq!(
        replies,
        concat!(
            "[untrack]\n[--missing]\n[--dry-run -q --quiet --no-interactive --no-color --no-pager]\n[--missing]\n[child]\n[child help]\n[--dry-run -q --quiet --no-interactive --no-color --no-pager]\n[]\n[-q --quiet --no-interactive --no-color --no-pager]\n",
            "[delete]\n[child help parent]\n[parent]\n[--force]\n[]\n[]\n[]\n"
        )
    );
    assert_eq!(get_navigation_snapshot(&f, &repo), before);
}

fn install(fixture: &Fixture) -> Output {
    fixture.run_butter_without_git(&fixture.root, &["completion", "bash"])
}

fn run_interactive(fixture: &Fixture, path: &Path, script: &str) -> String {
    let output = Command::new("bash")
        .args([
            "--noprofile",
            "--norc",
            "-c",
            r#"PATH=$1; exec "$BASH" --noprofile -ic "$2""#,
            "bash",
        ])
        .arg(path)
        .arg(script)
        .env_clear()
        .env("PATH", &fixture.path)
        .env("HOME", &fixture.home)
        .env("TMPDIR", &fixture.root)
        .env("LC_ALL", "C")
        .current_dir(&fixture.root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        assert!(
            line.contains("cannot set terminal process group")
                || line.contains("no job control in this shell"),
            "{line}"
        );
    }
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn installs_for_new_interactive_shells_and_stays_quiet_without_bs() {
    let fixture = Fixture::new();
    let bin = Path::new(env!("CARGO_BIN_EXE_bs")).parent().unwrap();
    fs::write(fixture.home.join(".hushlogin"), "").unwrap();

    let installed = install(&fixture);

    assert!(
        installed.status.success() && installed.stderr.is_empty(),
        "{installed:?}"
    );
    assert!(String::from_utf8_lossy(&installed.stdout).contains("new Bash"));
    assert!(fixture.home.join(".bashrc").is_file());
    assert_eq!(
        run_interactive(
            &fixture,
            bin,
            r#"complete -p bs && COMP_WORDS=(bs tra) && COMP_CWORD=1 && _bs && printf '%s' "${COMPREPLY[@]}""#
        ),
        "complete -F _bs bs\ntrack"
    );
    assert_eq!(
        run_interactive(&fixture, &fixture.root.join("empty-bin"), ":"),
        ""
    );
}

#[test]
fn appends_once_preserving_existing_bytes_and_only_matching_an_exact_line() {
    let fixture = Fixture::new();
    let rc = fixture.home.join(".bashrc");
    let original = b"# \xff\n# if command -v bs >/dev/null 2>&1; then source <(bs completion bash --print); fi";
    fs::write(&rc, original).unwrap();

    assert!(install(&fixture).status.success());
    let first = fs::read(&rc).unwrap();
    let repeated = install(&fixture);

    assert!(repeated.status.success());
    assert!(first.starts_with(original));
    assert_eq!(
        &first[original.len()..],
        b"\nif command -v bs >/dev/null 2>&1; then source <(bs completion bash --print); fi\n"
    );
    assert_eq!(fs::read(&rc).unwrap(), first);
}

#[test]
fn refuses_missing_or_empty_home_without_falling_back_to_cwd() {
    let fixture = Fixture::new();
    for home in [None, Some("")] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_bs"));
        command
            .env_clear()
            .current_dir(&fixture.root)
            .args(["completion", "bash"]);
        if let Some(value) = home {
            command.env("HOME", value);
        }

        let output = command.output().unwrap();

        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("HOME"));
        assert!(!fixture.root.join(".bashrc").exists());
    }
}

#[test]
fn follows_existing_bash_config_links() {
    let fixture = Fixture::new();

    assert_linked_install(&fixture.home.join(".bashrc"), "bash", || install(&fixture));
}

#[test]
fn refuses_invalid_config_targets_with_manual_setup_instructions() {
    let fixture = Fixture::new();
    let rc = fixture.home.join(".bashrc");
    let missing = fixture.home.join("missing");
    let fifo = fixture.home.join("fifo");
    assert!(
        Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    fs::create_dir(&rc).unwrap();

    let assert_rejected = || {
        let printed = fixture.run_butter_bounded(&fixture.root, &["completion", "bash", "--print"]);
        let output = fixture.run_butter_bounded(&fixture.root, &["completion", "bash"]);

        assert!(printed.status.success() && printed.stderr.is_empty());
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains(".bashrc") && error.contains("bs completion bash --print"),
            "{error}"
        );
    };
    assert_rejected();
    fs::remove_dir(&rc).unwrap();
    for target in [&missing, &rc, &fixture.home, &fifo] {
        symlink(target, &rc).unwrap();
        assert_rejected();
        assert_eq!(fs::read_link(&rc).unwrap(), *target);
        assert!(!missing.exists());
        fs::remove_file(&rc).unwrap();
    }
}

#[test]
fn reads_live_local_names_from_nested_directories_without_resourcing() {
    let fixture = Fixture::new();
    let repo = fixture.root.join("repo");
    fixture.create_checkout(&repo);
    fixture.run_git(&repo, &["tag", "feature/tag"]);
    fs::create_dir(repo.join("nested")).unwrap();

    let replies = run_completion(
        &fixture,
        &repo.join("nested"),
        "
        git branch feature/auth
        tab init feature/
        git branch -m feature/auth feature/login
        tab init feature/
        tab track feature/
        tab create feature/
        tab create new -m feature/
        tab submit --stack feature/
    ",
    );

    assert_eq!(
        replies,
        "[feature/auth]\n[feature/login]\n[feature/login]\n[]\n[]\n[]\n"
    );
    assert!(!repo.join(".git/butter-stacks").exists());
}

#[test]
fn filters_adoption_repair_and_stack_roots_without_changing_state() {
    let fixture = Fixture::new();
    let repo = fixture.root.join("repo");
    fixture.create_checkout(&repo);
    for name in ["base", "child", "middle", "leaf", "x$(touch${IFS}oops)"] {
        fixture.run_git(&repo, &["branch", name]);
    }
    fixture.run_git(&repo, &["switch", "-c", "later"]);
    commit_empty(&fixture, &repo, "later");
    fixture.run_git(&repo, &["switch", "trunk"]);
    assert!(
        fixture
            .run_butter(&repo, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(
                &repo,
                &["track", "child", "--parent", "base", "--parent", "trunk"]
            )
            .status
            .success()
    );
    let before = get_navigation_snapshot(&fixture, &repo);

    let replies = run_completion(
        &fixture,
        &repo,
        r#"
        tab track b
        tab track l
        tab track --refresh ''
        tab track --dry-run --refresh ''
        tab track --dry-run leaf --parent m
        tab track leaf --parent base --d
        tab track --dry-run leaf --parent base ''
        tab track --dry-run -- l
        tab track leaf --parent m
        tab track leaf --parent later --parent ''
        tab track leaf --parent middle --parent l
        tab track leaf --parent middle --parent b
        tab track leaf --parent middle --p
        tab track leaf --parent base --p
        tab track leaf --parent base --parent ''
        tab track base --parent ''
        tab track child --parent ''
        tab track child --parent base --parent ''
        for cmd in up top bottom restack sync; do tab "$cmd" --stack ''; done
        for cmd in restack sync; do tab "$cmd" --dry-run --stack ''; done
        tab init x
    "#,
    );

    assert_eq!(
        replies,
        concat!(
            "[]\n[later leaf]\n[--dry-run -q --quiet --no-interactive --no-color --no-pager base child]\n[-q --quiet --no-interactive --no-color --no-pager base child]\n[middle]\n[--dry-run]\n[-q --quiet --no-interactive --no-color --no-pager]\n[later leaf]\n",
            "[middle]\n[]\n[]\n[base]\n[--parent]\n[]\n[]\n",
            "[trunk]\n[base trunk]\n[]\n[base]\n[base]\n[base]\n[base]\n[base]\n",
            "[base]\n[base]\n[x\\$\\(touch\\$\\{IFS\\}oops\\)]\n"
        )
    );
    assert_eq!(get_navigation_snapshot(&fixture, &repo), before);
}

#[test]
fn uses_shared_metadata_and_worktree_head_even_with_stale_cutoffs() {
    let fixture = Fixture::new();
    let repo = fixture.root.join("repo");
    fixture.create_checkout(&repo);
    fixture.run_git(&repo, &["branch", "base"]);
    fixture.run_git(&repo, &["worktree", "add", "../linked", "base"]);
    assert!(
        fixture
            .run_butter(&repo, &["init", "trunk"])
            .status
            .success()
    );
    assert!(
        fixture
            .run_butter(&repo, &["track", "base", "--parent", "trunk"])
            .status
            .success()
    );
    let linked = fixture.root.join("linked");

    let replies = run_completion(&fixture, &linked, "
        tab top --stack ''
        tab track --parent ''
        git -c user.name=test -c user.email=test@example.invalid commit --amend --allow-empty -qm amended
        tab track --refresh b
    ");

    assert_eq!(replies, "[]\n[trunk]\n[base]\n");
}
