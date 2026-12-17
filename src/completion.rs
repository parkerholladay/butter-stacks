use crate::{create, git, help, stack, track};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

const SHELLS: [&str; 4] = ["bash", "zsh", "fish", "powershell"];

pub(super) fn run(args: &[String]) -> Result<(), String> {
    const USAGE: &str = "Usage: bs completion <bash|zsh|fish|powershell> [--print]
Install completion in .bashrc, .zshrc, fish/completions/bs.fish,
or $PROFILE.CurrentUserAllHosts (PowerShell 7.3+).
Use --print to output the script without changing any files.";
    match args {
        [shell] if SHELLS.contains(&shell.as_str()) => install(shell)?,
        [shell, flag] if flag == "--print" => {
            let script = match shell.as_str() {
                "bash" => include_str!("completion.bash"),
                "zsh" => include_str!("completion.zsh"),
                "fish" => include_str!("completion.fish"),
                "powershell" => include_str!("completion.ps1"),
                _ => return Err(USAGE.to_owned()),
            };
            print!("{script}");
        }
        _ => return Err(USAGE.to_owned()),
    }
    Ok(())
}

fn get_directory(variable: &str) -> Option<PathBuf> {
    env::var_os(variable)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

fn discover_powershell_profile() -> Result<PathBuf, String> {
    const ERROR: &str =
        "could not discover $PROFILE.CurrentUserAllHosts; ensure PowerShell 7.3+ (pwsh) is on PATH";
    let output = Command::new("pwsh")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "if ($PSVersionTable.PSVersion -lt '7.3.0') { exit 1 }; [Console]::Write($PROFILE.CurrentUserAllHosts)",
        ])
        .output()
        .map_err(|error| format!("{ERROR}: {error}"))?;
    let path = String::from_utf8(output.stdout).map_err(|_| ERROR)?;
    if !output.status.success()
        || path.contains(['\r', '\n', '\0'])
        || !Path::new(&path).is_absolute()
        || Path::new(&path).file_name().is_none()
    {
        return Err(ERROR.to_owned());
    }
    Ok(path.into())
}

fn install(shell: &str) -> Result<(), String> {
    let home = || get_directory("HOME");
    let missing = "set HOME to your home directory before installing shell completion";
    let (name, rc, loader) = match shell {
        "bash" => (
            "Bash",
            home().ok_or(missing)?.join(".bashrc"),
            "if command -v bs >/dev/null 2>&1; then source <(bs completion bash --print); fi",
        ),
        "zsh" => (
            "Zsh",
            get_directory("ZDOTDIR")
                .or_else(home)
                .ok_or(missing)?
                .join(".zshrc"),
            "if command -v bs >/dev/null 2>&1; then source <(bs completion zsh --print); fi",
        ),
        "fish" => {
            let config = get_directory("XDG_CONFIG_HOME")
                .or_else(|| home().map(|dir| dir.join(".config")))
                .ok_or(missing)?;
            (
                "Fish",
                config.join("fish/completions/bs.fish"),
                "if type -q bs; bs completion fish --print | source; end",
            )
        }
        "powershell" => (
            "PowerShell",
            discover_powershell_profile()?,
            "if (Get-Command bs -CommandType Application -ErrorAction SilentlyContinue) { . ([scriptblock]::Create((bs completion powershell --print | Out-String))) }",
        ),
        _ => unreachable!(),
    };
    let result = if matches!(shell, "fish" | "powershell") {
        fs::create_dir_all(rc.parent().unwrap())
    } else {
        Ok(())
    };
    let (target, added) = result.and_then(|()| append_loader(&rc, loader, shell == "powershell")).map_err(|error| {
        format!(
            "could not install completion in {}: {error}. Add `{loader}` to your {name} configuration manually.",
            rc.display()
        )
    })?;
    let status = if added {
        "installed"
    } else {
        "already installed"
    };
    println!(
        "{name} completion {status} in {}. Open a new {name} session to use it.",
        target.display()
    );
    Ok(())
}

fn append_loader(rc: &Path, loader: &str, is_powershell: bool) -> io::Result<(PathBuf, bool)> {
    let mut options = fs::OpenOptions::new();
    options.read(true).append(true);
    let target = match fs::symlink_metadata(rc) {
        Ok(metadata) => {
            let path = if metadata.is_symlink() {
                fs::canonicalize(rc)?
            } else {
                rc.to_owned()
            };
            if !fs::symlink_metadata(&path)?.is_file() {
                return Err(io::Error::other("expected a regular file"));
            }
            path
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            options.create_new(true);
            rc.to_owned()
        }
        Err(error) => return Err(error),
    };
    let mut file = options.open(&target)?;
    file.lock()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata()?;
        let current = fs::symlink_metadata(&target)?;
        if !opened.is_file() || (opened.dev(), opened.ino()) != (current.dev(), current.ino()) {
            return Err(io::Error::other("file changed during installation"));
        }
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if is_powershell && (bytes.contains(&0) || std::str::from_utf8(&bytes).is_err()) {
        return Err(io::Error::other(
            "convert the profile to UTF-8 before installing",
        ));
    }
    let bytes = if is_powershell {
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes)
    } else {
        &bytes
    };
    if bytes
        .split(|&byte| byte == b'\n')
        .any(|line| line.strip_suffix(b"\r").unwrap_or(line) == loader.as_bytes())
    {
        return Ok((target, false));
    }
    let newline = if is_powershell && bytes.windows(2).any(|pair| pair == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let separator = if bytes.is_empty() || bytes.ends_with(b"\n") {
        ""
    } else {
        newline
    };
    file.write_all(format!("{separator}{loader}{newline}").as_bytes())?;
    Ok((target, true))
}

pub(super) fn print_candidates(words: &[String]) {
    let Some((prefix, previous)) = words.split_last() else {
        return;
    };
    let options = options(previous);
    for option in &options {
        if option.starts_with(prefix) {
            println!("{option}");
        }
    }
    if !prefix.starts_with('-')
        && let Ok(names) = branches(previous)
    {
        for name in names {
            if name.starts_with(prefix)
                && !name.starts_with('-')
                && !options.contains(&name.as_str())
            {
                println!("{name}");
            }
        }
    }
}

fn accepts_stack(command: &str) -> bool {
    matches!(command, "up" | "top" | "bottom" | "restack" | "sync")
}

fn get_literal_branch_args(args: &[String]) -> Option<&[String]> {
    match args {
        [separator, rest @ ..] if separator == "--" => Some(rest),
        [flag, separator, rest @ ..] if flag == "--dry-run" && separator == "--" => Some(rest),
        _ => None,
    }
}

fn options(previous: &[String]) -> Vec<&'static str> {
    let Some((command, args)) = previous.split_first() else {
        return help::names()
            .chain(["--help", "-h", "--version", "-V"])
            .collect();
    };
    if help::ALIASES.contains(&command.as_str()) {
        if !args.is_empty() {
            return vec![];
        }
        let mut topics: Vec<_> = help::names().chain(help::INDEX_TOPICS).collect();
        if command == "help" {
            topics.extend(["-h", "--help"]);
        }
        return topics;
    }
    if get_literal_branch_args(args).is_some() {
        return vec![];
    }
    let mut flags = match command.as_str() {
        "completion" if args.is_empty() => SHELLS.to_vec(),
        "completion" if args.len() == 1 && SHELLS.contains(&args[0].as_str()) => vec!["--print"],
        "ls" if args.is_empty() => vec!["-l", "--long"],
        "continue" | "abort" | "down" if args.is_empty() => vec![],
        "init" if args.is_empty() => vec!["--"],
        "restack" | "sync" | "submit" if args.is_empty() => vec!["--stack", "--dry-run"],
        name if accepts_stack(name) && args.is_empty() => vec!["--stack"],
        "restack" | "sync" if crate::nav::parse_args(command, args).is_ok() => vec!["--dry-run"],
        "submit" if args == ["--stack"] => vec!["--dry-run"],
        "restack" | "sync" | "submit" if args == ["--dry-run"] => vec!["--stack"],
        "untrack" => match args {
            [] => vec!["--missing", "--dry-run", "--"],
            [flag] if flag == "--dry-run" => vec!["--missing", "--"],
            [word] if word == "--missing" || !word.starts_with('-') => vec!["--dry-run"],
            _ => vec![],
        },
        "track" => {
            let Ok(parsed) = track::parse_args(args) else {
                return vec![];
            };
            let mut flags = vec![];
            if !parsed.dry_run {
                flags.push("--dry-run");
            }
            if let Some(parent) = parsed.parents.last() {
                let Ok(Some(state)) = read_state() else {
                    return flags;
                };
                let reference = format!("refs/heads/{parent}");
                if state.trunk == reference
                    || state.edges.iter().any(|edge| edge.child == reference)
                {
                    return flags;
                }
                flags.push("--parent");
            } else if !parsed.refresh {
                flags.extend(["--parent", "--refresh"]);
            }
            flags
        }
        "create" => {
            let Ok(parsed) = create::parse_args(args) else {
                return vec![];
            };
            let mut flags = vec![];
            if parsed.message.is_none() {
                flags.push("-m");
            }
            if !parsed.no_interactive {
                flags.push("--no-interactive");
            }
            if !parsed.dry_run {
                flags.push("--dry-run");
            }
            if !parsed.stage_all && !parsed.stage_update {
                flags.extend(["-a", "--all", "-u", "--update"]);
            }
            flags
        }
        _ => return vec![],
    };
    if matches!(command.as_str(), "create" | "track") && (args.is_empty() || args == ["--dry-run"])
    {
        flags.push("--");
    }
    if args.is_empty() {
        flags.extend(help::ALIASES);
    }
    flags
}

fn branches(previous: &[String]) -> Result<Vec<String>, String> {
    match previous {
        [command, args @ ..] if command == "untrack" => {
            if !(args.is_empty()
                || args == ["--"]
                || args == ["--dry-run"]
                || args == ["--dry-run", "--"])
            {
                return Ok(vec![]);
            }
            let Some(state) = read_state()? else {
                return Ok(vec![]);
            };
            let inventory = stack::inventory(&state)?;
            let occupied = crate::untrack::occupied_branches(true)?;
            Ok(state
                .edges
                .iter()
                .filter(|edge| {
                    state.children(&edge.child).is_empty()
                        && inventory.tips.contains_key(&edge.child)
                        && !occupied
                            .iter()
                            .any(|branch| branch == edge.child.as_bytes())
                })
                .map(|edge| edge.child.strip_prefix("refs/heads/").unwrap().to_owned())
                .collect())
        }
        [command, args @ ..] if command == "init" && (args.is_empty() || args == ["--"]) => {
            Ok(local_names()?
                .into_iter()
                .filter(|name| !name.starts_with("refs/"))
                .collect())
        }
        [command, args @ ..] if command == "track" => {
            let args = match get_literal_branch_args(args) {
                Some([]) => &[][..],
                Some(_) => return Ok(vec![]),
                None => args,
            };
            if let [before @ .., flag] = args
                && flag == "--parent"
            {
                let Some(state) = read_state()? else {
                    return Ok(vec![]);
                };
                return track::complete_parents(before, &state);
            }
            let parsed = track::parse_args(args)?;
            if parsed.branch.is_some() {
                return Ok(vec![]);
            }
            let state = read_state()?;
            Ok(local_names()?
                .into_iter()
                .filter(|name| {
                    let Some(state) = &state else {
                        return !parsed.refresh;
                    };
                    let reference = format!("refs/heads/{name}");
                    reference != state.trunk
                        && state.edges.iter().any(|edge| edge.child == reference) == parsed.refresh
                })
                .collect())
        }
        [command, args @ ..]
            if (accepts_stack(command) && args == ["--stack"])
                || (matches!(command.as_str(), "restack" | "sync")
                    && args == ["--dry-run", "--stack"]) =>
        {
            let Some(state) = read_state()? else {
                return Ok(vec![]);
            };
            let head = git::run_git(&["symbolic-ref", "--quiet", "--no-recurse", "HEAD"])?;
            if head.trim_end() != state.trunk {
                return Ok(vec![]);
            }
            let roots = state.children(&state.trunk);
            Ok(local_names()?
                .into_iter()
                .filter(|name| {
                    roots
                        .iter()
                        .any(|edge| edge.child.strip_prefix("refs/heads/") == Some(name))
                })
                .collect())
        }
        _ => Ok(vec![]),
    }
}

fn local_names() -> Result<Vec<String>, String> {
    Ok(
        git::run_git(&["for-each-ref", "--format=%(refname:strip=2)", "refs/heads"])?
            .lines()
            .map(str::to_owned)
            .collect(),
    )
}

fn read_state() -> Result<Option<stack::StackState>, String> {
    let (_, path) = stack::get_state_paths()?;
    match fs::read(path) {
        Ok(bytes) => {
            let state = stack::parse_state(&bytes)?;
            stack::validate_graph(&state)?;
            Ok(Some(state))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}
