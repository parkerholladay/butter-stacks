use crate::{CliResult, Diagnostic, Invocation, failure, git, warning};
use std::{
    env, fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    process::Command,
};

pub(crate) mod catalog;
mod lesson;
use lesson::{Goal, inspect};

const MARKER: &str = ".git/hello-bs";
const ATTRIBUTES: &str = "* text eol=lf\n";
const NULL_FILE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

fn data_root(os: &str, get: impl Fn(&str) -> Option<PathBuf>) -> CliResult<PathBuf> {
    let home = || get("HOME").filter(|p| p.is_absolute() && p.parent().is_some());
    let root = match os {
        "windows" => get("LOCALAPPDATA"),
        "macos" => home().map(|p| p.join("Library/Application Support")),
        _ => get("XDG_DATA_HOME")
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| home().map(|p| p.join(".local/share"))),
    };
    root.filter(|p| {
        p.is_absolute()
            && p.parent().is_some()
            && !p.components().any(|c| c == Component::ParentDir)
            && p.to_str().is_some_and(|s| {
                !s.contains(char::is_control)
                    && match os {
                        "windows" => !s.contains(['‘', '’', '‚', '‛']),
                        _ => !s.contains(r"\\") && !s.contains(r"\'"),
                    }
            })
    })
    .ok_or_else(|| {
        let (variable, avoid) = match os {
            "windows" => ("LOCALAPPDATA", "curly single quotes"),
            "macos" => ("HOME", r"\\ or \'"),
            _ => ("XDG_DATA_HOME (or HOME if unset)", r"\\ or \'"),
        };
        warning("invalid user data directory").text(format!(
            "; set {variable} to an absolute UTF-8 path below the filesystem root without .. components, control characters or {avoid}"
        ))
    })
}

fn command(root: &Path, args: &[&str]) -> Command {
    let mut cmd = git::sanitized_command_for(Path::new("git"), Some(root), args);
    for (key, _) in env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            cmd.env_remove(key);
        }
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", NULL_FILE)
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=.git/hooks",
            "-c",
            &format!("core.attributesFile={NULL_FILE}"),
            "-c",
            &format!("core.excludesFile={NULL_FILE}"),
        ])
        .args(args);
    cmd
}

fn git(root: &Path, args: &[&str]) -> CliResult<String> {
    let out = command(root, args).output().map_err(io_error)?;
    if !out.status.success() || !out.stderr.is_empty() {
        return Err(failure("cannot verify practice repository").stderr(&out.stderr));
    }
    git::decode_stdout(out.stdout)
}

fn io_error(e: io::Error) -> Diagnostic {
    failure("cannot access practice files").detail(e)
}

fn exists(path: &Path) -> CliResult<bool> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error(e)),
        Ok(meta) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err(warning("redirected practice path"));
                }
            }
            if meta.is_symlink() || !(meta.is_file() || meta.is_dir()) {
                return Err(warning("unsafe practice path").detail(path.display()));
            }
            Ok(true)
        }
    }
}

fn is_single_file(path: &Path) -> CliResult<bool> {
    let meta = path.symlink_metadata().map_err(io_error)?;
    if !meta.is_file() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(meta.nlink() == 1)
    }
    #[cfg(windows)]
    crate::upgrade::windows::has_single_link(path).map_err(io_error)
}

fn destination(data: &Path) -> CliResult<PathBuf> {
    let mut base = data;
    while !exists(base)? {
        base = base
            .parent()
            .ok_or_else(|| warning("missing data directory"))?;
    }
    let resolved = base.canonicalize().map_err(io_error)?;
    let app = data.join("butter-stacks");
    exists(&app)?;
    for dir in resolved.ancestors().chain(app.ancestors()) {
        if exists(&dir.join(".git"))?
            || (exists(&dir.join("HEAD"))?
                && (dir.join("objects").exists() || dir.join("commondir").exists()))
        {
            return Err(warning(
                "practice directory overlaps Git storage or a checkout",
            ));
        }
    }
    Ok(app.join("hello-bs"))
}

fn write_new(path: &Path, bytes: &str) -> CliResult<()> {
    fs::File::create_new(path)
        .and_then(|mut f| f.write_all(bytes.as_bytes()))
        .map_err(io_error)
}

fn marker(root: &Path, oid: &str) -> CliResult<String> {
    let resolved = root.canonicalize().map_err(io_error)?;
    Ok(format!("hello-bs-v1\n{}\n{oid}\n", resolved.display()))
}

fn start(root: &Path) -> CliResult<()> {
    fs::create_dir_all(root.parent().unwrap()).map_err(io_error)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(root).map_err(io_error)?;
    git(root, &["init", "-q", "-b", "main", "--template="])?;
    fs::create_dir(root.join(".git/hooks")).map_err(io_error)?;
    for (key, value) in [
        ("user.name", "Catalog Learner"),
        ("user.email", "learner@example.invalid"),
        ("commit.gpgSign", "false"),
        ("core.hooksPath", ".git/hooks"),
        ("core.attributesFile", NULL_FILE),
        ("core.excludesFile", NULL_FILE),
    ] {
        git(root, &["config", "--local", key, value])?;
    }
    write_new(&root.join(".gitattributes"), ATTRIBUTES)?;
    git(root, &["add", ".gitattributes"])?;
    git(root, &["commit", "-q", "-m", "Start the catalog"])?;
    let oid = git(root, &["rev-parse", "HEAD"])?;
    write_new(&root.join(MARKER), &marker(root, oid.trim())?)
}

fn resume(root: &Path, next: bool, cd: &str) -> CliResult<Goal> {
    let dir = root.join(".git");
    let invalid = || {
        warning("not an independent practice repository")
            .text(format!("; inspect {}", root.display()))
    };
    if !root.is_dir() || !exists(&dir)? || !dir.is_dir() {
        return Err(invalid());
    }
    for name in ["hello-bs", "config", "objects", "HEAD", "refs", "index"] {
        if !exists(&dir.join(name))? {
            return Err(invalid());
        }
    }
    for name in [
        "packed-refs",
        "refs/heads",
        "logs",
        "logs/refs",
        "logs/refs/heads",
    ] {
        exists(&dir.join(name))?;
    }
    for reference in [
        "HEAD",
        "refs/heads/main",
        "refs/heads/api",
        "refs/heads/web",
    ] {
        exists(&dir.join(reference))?;
        let log = dir.join("logs").join(reference);
        if exists(&log)? && !is_single_file(&log)? {
            return Err(warning("unsafe practice reflog").detail(log.display()));
        }
    }
    for name in [
        "commondir",
        "gitdir",
        "worktrees",
        "objects/info/alternates",
        "info/grafts",
        "shallow",
    ] {
        if exists(&dir.join(name))? {
            return Err(invalid());
        }
    }
    let info = git(
        root,
        &[
            "rev-parse",
            "--show-prefix",
            "--is-inside-work-tree",
            "refs/heads/main",
        ],
    )?;
    let main = info
        .trim_end()
        .strip_prefix("\ntrue\n")
        .ok_or_else(invalid)?;
    if fs::read(root.join(MARKER)).map_err(io_error)? != marker(root, main)?.as_bytes() {
        return Err(invalid());
    }
    if Path::new(".").canonicalize().map_err(io_error)? != root.canonicalize().map_err(io_error)? {
        if next {
            return Err(warning("return to the practice directory first").text(format!(": {cd}")));
        }
        return Ok(Goal::Return);
    }
    inspect(root, main).map_err(|e| e.text("; inspect your practice files and history"))
}

enum Mode {
    List,
    Start { named: bool, preview: bool },
    Next { preview: bool },
}

fn parse_args(args: &[String]) -> CliResult<Mode> {
    let (args, preview) = match args {
        [flag] if flag == "--list" => return Ok(Mode::List),
        [flag, rest @ ..] | [rest @ .., flag] if flag == "--dry-run" => (rest, true),
        _ => (args, false),
    };
    match args {
        [] => Ok(Mode::Start {
            named: false,
            preview,
        }),
        [arg] if arg == "--next" => Ok(Mode::Next { preview }),
        [arg] if catalog::GUIDES.iter().any(|guide| guide.id == arg) => Ok(Mode::Start {
            named: true,
            preview,
        }),
        _ => Err(Diagnostic::usage(
            "bs guide [intro | --next] [--dry-run]\n       bs guide --list",
        )),
    }
}

pub(super) fn candidates(args: &[String]) -> Option<Vec<&'static str>> {
    let mode = parse_args(args).ok()?;
    let mut options = Vec::new();
    if let Mode::Start {
        named: false,
        preview,
    } = mode
    {
        options.extend(catalog::GUIDES.iter().map(|guide| guide.id));
        if !preview {
            options.push("--list");
        }
        options.push("--next");
    }
    if matches!(
        mode,
        Mode::Start { preview: false, .. } | Mode::Next { preview: false }
    ) {
        options.push("--dry-run");
    }
    Some(options)
}

pub(super) fn run(args: &[String], invocation: &Invocation) -> CliResult<()> {
    let (next, preview) = match parse_args(args)? {
        Mode::List => {
            println!("{}", crate::help::render_guides(invocation.stdout()));
            return Ok(());
        }
        Mode::Start { preview, .. } => (false, preview),
        Mode::Next { preview } => (true, preview),
    };
    let selectors = git::INHERITED_SELECTORS
        .into_iter()
        .filter(|k| env::var_os(k).is_some())
        .collect::<Vec<_>>();
    if !selectors.is_empty() {
        return Err(warning("Git overrides could redirect practice commands")
            .detail(selectors.join(", "))
            .text("; open a clean shell and run ")
            .command("bs guide"));
    }
    let data = data_root(env::consts::OS, |k| env::var_os(k).map(PathBuf::from))?;
    let root = destination(&data)?;
    let path = root.to_str().unwrap();
    let cd = if cfg!(windows) {
        format!("Set-Location -LiteralPath '{}'", path.replace('\'', "''"))
    } else {
        format!("cd {}", crate::nav::bash_quote(path))
    };
    let color = invocation.stdout();
    let new = !exists(&root)?;
    if next && new {
        return Err(warning("no practice repository yet")
            .text("; run ")
            .command("bs guide"));
    }
    git::check_supported_version(command(Path::new("."), &["--version"]))?;
    let goal = if new {
        if !preview {
            start(&root).map_err(|e| e.text(format!("; inspect {path} before retrying")))?;
        }
        Goal::Init
    } else {
        resume(&root, next, &cd)?
    };
    let show_cd = (new && !preview) || goal == Goal::Return;
    if !next {
        print!("{}", color.stdout_logo());
        lesson::display(&[catalog::intro::WELCOME], color);
        if !show_cd {
            println!("{path}");
        }
        println!();
    }
    if preview {
        display_preview(color);
        if new {
            lesson::display_text(
                "`Would create` a practice repository on main with a starter commit",
                color,
            );
            lesson::display_text("and local Git settings.", color);
            println!();
            lesson::display_prose("Run `bs guide` to begin.", color, "36");
            return Ok(());
        }
        println!();
    }
    if show_cd {
        if !preview {
            lesson::display(&[catalog::intro::RESUME], color);
            println!();
        }
        println!("{cd}\n");
    }
    goal.teach(&root, next, preview, color)
}

fn display_preview(color: crate::terminal::Color) {
    lesson::display_text(
        "`Dry run:` No changes. Git cannot verify write access or future commands.",
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_powershell_quote_variants() {
        let base = env::current_dir().unwrap();
        for name in ["‚", "‛", "‘", "’"] {
            assert!(data_root("windows", |_| Some(base.join(name))).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_ambiguous_fish_escapes() {
        let base = env::current_dir().unwrap();
        for name in [r"a\\b", r"a\'b"] {
            assert!(data_root("linux", |_| Some(base.join(name))).is_err());
        }
    }

    #[test]
    fn selects_only_absolute_user_data_paths() {
        for (os, key, suffix) in [
            ("linux", "HOME", ".local/share"),
            ("linux", "XDG_DATA_HOME", ""),
            ("macos", "HOME", "Library/Application Support"),
            ("windows", "LOCALAPPDATA", ""),
        ] {
            let base = env::current_dir().unwrap();
            assert_eq!(
                data_root(os, |k| (k == key).then(|| base.clone())).unwrap(),
                base.join(suffix)
            );
            assert!(data_root(os, |_| None).is_err());
            assert!(data_root(os, |_| Some("../relative".into())).is_err());
        }
    }
}
