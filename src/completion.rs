use crate::{
    CliResult, Diagnostic, create, failure, git, help, restack::move_branch, stack, track, warning,
};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) const SHELLS: [&str; 4] = ["bash", "zsh", "fish", "powershell"];

fn parse_args(args: &[String]) -> Option<(Option<&str>, bool)> {
    let (args, should_print) = match args {
        [rest @ .., flag] if flag == "--print" => (rest, true),
        _ => (args, false),
    };
    match args {
        [] => Some((None, should_print)),
        [shell] if SHELLS.contains(&shell.as_str()) => Some((Some(shell), should_print)),
        _ => None,
    }
}

pub(super) fn run(args: &[String], invocation: &crate::Invocation) -> CliResult<()> {
    let usage = || {
        Diagnostic::usage("bs completion [<shell>] [--print]")
            .text("\nSpecify bash, zsh, fish or powershell when running non-interactively.\nSee ")
            .suggest("bs help completion")
            .text(" for details.")
    };
    let (shell, should_print) = parse_args(args).ok_or_else(usage)?;
    let shell = match shell {
        Some(shell) => shell,
        None if invocation.is_interactive() => {
            let choices = vec!["Bash", "Zsh", "Fish", "PowerShell"];
            let result = invocation.select("Choose a shell", choices).prompt();
            let selected = crate::terminal::handle_prompt(result, "Completion", |error| {
                failure("could not select a shell").detail(error)
            })?;
            SHELLS
                .into_iter()
                .find(|shell| shell.eq_ignore_ascii_case(selected))
                .ok_or_else(usage)?
        }
        None => return Err(usage()),
    };
    if !should_print {
        return install(shell, invocation);
    }
    let script = match shell {
        "bash" => include_str!("completion.bash"),
        "zsh" => include_str!("completion.zsh"),
        "fish" => include_str!("completion.fish"),
        "powershell" => include_str!("completion.ps1"),
        _ => unreachable!(),
    };
    print!("{script}");
    Ok(())
}

fn get_directory(variable: &str) -> Option<PathBuf> {
    env::var_os(variable)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

fn discover_powershell_profile() -> CliResult<PathBuf> {
    const ERROR: &str = "could not discover $PROFILE.CurrentUserAllHosts";
    const ADVICE: &str = "; ensure PowerShell 7.3+ (pwsh) is on PATH";
    let discovery_failure = || failure(ERROR).text(ADVICE);
    let output = Command::new("pwsh")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "if ($PSVersionTable.PSVersion -lt '7.3.0') { exit 1 }; [Console]::Write($PROFILE.CurrentUserAllHosts)",
        ])
        .output()
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                warning(ERROR).text(ADVICE)
            } else {
                discovery_failure()
            }
            .detail(error)
        })?;
    let path = String::from_utf8(output.stdout).map_err(|_| discovery_failure())?;
    if !output.status.success()
        || path.contains(['\r', '\n', '\0'])
        || !Path::new(&path).is_absolute()
        || Path::new(&path).file_name().is_none()
    {
        return Err(discovery_failure());
    }
    Ok(path.into())
}

pub(crate) fn get_destination(shell: &str) -> CliResult<(&'static str, PathBuf, &'static str)> {
    let home = || get_directory("HOME");
    let missing = warning("set HOME to your home directory before installing shell completion");
    Ok(match shell {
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
    })
}

fn install(shell: &str, invocation: &crate::Invocation) -> CliResult<()> {
    let (name, rc, loader) = get_destination(shell)?;
    let result = if matches!(shell, "fish" | "powershell") {
        fs::create_dir_all(rc.parent().unwrap())
    } else {
        Ok(())
    };
    let (target, added) = result
        .and_then(|()| append_loader(&rc, loader, shell == "powershell"))
        .map_err(|error| {
            failure(format!("could not install completion in {}", rc.display()))
                .text(format!(": {error}. Add "))
                .command(loader)
                .text(format!(" to your {name} configuration manually."))
        })?;
    let status = if added {
        "installed"
    } else {
        "already installed"
    };
    invocation.status(format_args!(
        "{name} completion {status} in {}. Open a new {name} session to use it.",
        target.display()
    ));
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
    let mut invocation = crate::Invocation::default();
    let Ok(previous) = invocation.parse(previous.to_vec()) else {
        return;
    };
    let mut options = Vec::new();
    if let Some(local) = options_for_command(&previous, invocation.no_interactive) {
        options = local;
        if !invocation.quiet {
            options.extend(["-q", "--quiet"]);
        }
        if !invocation.no_interactive
            && previous.first().is_none_or(|name| name != "reorder")
            && previous != ["completion", "--print"]
        {
            options.push("--no-interactive");
        }
        if !invocation.no_color {
            options.push("--no-color");
        }
        if !invocation.no_pager {
            options.push("--no-pager");
        }
    }
    for option in &options {
        if option.starts_with(prefix) {
            println!("{option}");
        }
    }
    if !prefix.starts_with('-')
        && let Ok(names) = branches(&previous)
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

// None means no options, including globals (e.g. a pending value or literal tail).
fn options_for_command(previous: &[String], is_noninteractive: bool) -> Option<Vec<&'static str>> {
    let Some((command, args)) = previous.split_first() else {
        return Some(
            help::completion_names()
                .chain(["--help", "-h", "--version", "-V"])
                .collect(),
        );
    };
    if previous.iter().any(|arg| arg == "--") {
        return None;
    }
    if matches!(command.as_str(), "-V" | "--version") && args.is_empty() {
        return Some(vec![]);
    }
    let can_add_branch_options = args == ["help"]
        && matches!(
            command.as_str(),
            "create" | "track" | "untrack" | "delete" | "move" | "rename"
        );
    if args.len() == 1
        && !can_add_branch_options
        && help::render(previous, crate::terminal::Color(false)).is_ok_and(|page| page.is_some())
    {
        return Some(vec![]);
    }
    if help::ALIASES.contains(&command.as_str()) {
        if !args.is_empty() {
            return None;
        }
        let mut topics: Vec<_> = help::completion_names().chain(help::INDEX_TOPICS).collect();
        if command == "help" {
            topics.extend(["-h", "--help"]);
        }
        return Some(topics);
    }
    let mut flags = match command.as_str() {
        "config" => {
            use crate::config::{KEY, VALUES};
            match args {
                [] => vec![KEY, "--unset", "--list"],
                [flag] if flag == "--unset" => vec![KEY],
                [key] if key == KEY => VALUES.to_vec(),
                [flag] if flag == "--list" => vec![],
                [flag, key] if flag == "--unset" && key == KEY => vec![],
                [key, value] if key == KEY && VALUES.contains(&value.as_str()) => vec![],
                _ => return None,
            }
        }
        "guide" => match crate::guide::parse_args(args).ok()? {
            (false, false) => vec!["--next", "--dry-run"],
            (true, false) => vec!["--dry-run"],
            (false, true) => vec!["--next"],
            (true, true) => vec![],
        },
        "uninstall" if args.is_empty() => vec!["--yes"],
        "uninstall" if args == ["--yes"] => vec![],
        "upgrade" => {
            let options = crate::upgrade::parse_args(args).ok()?;
            let mut flags = Vec::new();
            if !options.check {
                flags.push("--check");
            }
            if options.pin.is_none() {
                flags.push("--version");
            }
            flags
        }
        "completion" => match parse_args(args)? {
            (None, true) if is_noninteractive => return None,
            (_, true) => vec![],
            (Some(_), false) => vec!["--print"],
            (None, false) if is_noninteractive => SHELLS.to_vec(),
            (None, false) => [SHELLS.as_slice(), &["--print"]].concat(),
        },
        "ls" if args.is_empty() => vec!["-l", "--long"],
        "ls" if crate::list::parse_args(args).is_ok() => vec![],
        "trunk" if args.is_empty() => vec![],
        "parent" | "children" | "info" => match crate::data::parse_args(command, args).ok()? {
            None => vec!["-b", "--branch"],
            Some(_) => vec![],
        },
        "pop" | "reorder" if args.is_empty() => vec!["--dry-run"],
        "pop" | "reorder" if args == ["--dry-run"] => vec![],
        "fold" | "squash" => get_combine_options(command, args)?,
        "delete" => get_delete_options(args)?,
        "rename" => {
            let options = crate::rename::parse_args(args).ok()?;
            let mut flags = Vec::new();
            if !options.force {
                flags.extend(["-f", "--force"]);
            }
            if !options.dry_run {
                flags.push("--dry-run");
            }
            if options.name.is_none() {
                flags.push("--");
            }
            flags
        }
        "move" => {
            let options = move_branch::parse_args(args).ok()?;
            let mut flags = Vec::new();
            if options.source.is_none() {
                flags.extend(["-s", "--source"]);
            }
            if !options.dry_run {
                flags.push("--dry-run");
            }
            if options.destination.is_none() {
                flags.push("--");
            }
            flags
        }
        "continue" | "abort" | "down" if args.is_empty() => vec![],
        "switch" => match args {
            [] => vec!["--stack", "-t", "--trunk", "--"],
            [flag] if matches!(flag.as_str(), "--stack" | "-t" | "--trunk") => vec![],
            [name] if !name.starts_with('-') => vec![],
            _ => return None,
        },
        "init" if args.is_empty() => vec!["--"],
        "init" if args.len() == 1 && !args[0].starts_with('-') => vec![],
        "restack" | "sync" => match crate::restack::parse_args(command, args).ok()? {
            (None, false) => vec!["--stack", "--dry-run"],
            (None, true) => vec!["--stack"],
            (Some(_), false) => vec!["--dry-run"],
            (Some(_), true) => vec![],
        },
        name if accepts_stack(name) && args.is_empty() => vec!["--stack"],
        "up" | "top" | "bottom" if crate::nav::parse_args(command, args).is_ok() => vec![],
        "submit" => {
            let parsed = crate::submit::parse_args(args).ok()?;
            let mut flags = vec![];
            if !parsed.stack {
                flags.push("--stack");
            }
            if !parsed.dry_run {
                flags.push("--dry-run");
            }
            if !parsed.no_verify {
                flags.push("--no-verify");
            }
            if !parsed.no_web {
                flags.push("--no-web");
            }
            flags
        }
        "untrack" => match crate::untrack::parse_args(args).ok()? {
            (crate::untrack::Selection::Current, false) => vec!["--missing", "--dry-run", "--"],
            (crate::untrack::Selection::Current, true) => vec!["--missing", "--"],
            (_, false) => vec!["--dry-run"],
            (_, true) => vec![],
        },
        "track" => {
            let parsed = track::parse_args(args).ok()?;
            let mut flags = vec![];
            if !parsed.dry_run {
                flags.push("--dry-run");
            }
            if let Some(parent) = parsed.parents.last() {
                let Ok(Some(state)) = read_state() else {
                    return Some(flags);
                };
                let reference = format!("refs/heads/{parent}");
                if state.trunk == reference
                    || state.edges.iter().any(|edge| edge.child == reference)
                {
                    return Some(flags);
                }
                flags.push("--parent");
            } else if !parsed.refresh {
                flags.extend(["--parent", "--refresh"]);
            }
            flags
        }
        "absorb" => {
            let parsed = crate::absorb::parse_args(args).ok()?;
            let mut flags = vec![];
            if !parsed.stage_all && !parsed.stage_update {
                flags.extend(["-a", "--all", "-u", "--update"]);
            }
            if !parsed.force {
                flags.extend(["-f", "--force"]);
            }
            if !parsed.dry_run {
                flags.push("--dry-run");
            }
            flags
        }
        "modify" => {
            let parsed = crate::modify_args::parse_args(args).ok()?;
            let mut flags = vec![];
            let has_edit_mode = parsed.edit || parsed.no_edit;
            if !parsed.commit && !has_edit_mode {
                flags.extend(["-c", "--commit"]);
            }
            if !parsed.stage_all && !parsed.stage_update {
                flags.extend(["-a", "--all", "-u", "--update"]);
            }
            if parsed.message.is_none() && !has_edit_mode {
                flags.extend(["-m", "--message"]);
                if !parsed.commit {
                    flags.extend(["-n", "--no-edit", "--edit"]);
                }
            }
            if !parsed.dry_run {
                flags.push("--dry-run");
            }
            if !parsed.no_verify {
                flags.push("--no-verify");
            }
            flags
        }
        "create" => {
            let parsed = create::parse_args(args).ok()?;
            let mut flags = vec![];
            if parsed.message.is_none() {
                flags.push("-m");
            }
            if !parsed.dry_run {
                flags.push("--dry-run");
            }
            if !parsed.stage_all && !parsed.stage_update {
                flags.extend(["-a", "--all", "-u", "--update"]);
            }
            if !parsed.no_verify {
                flags.push("--no-verify");
            }
            if parsed.explanation.is_none() {
                flags.extend(["--explain", "--explain=deep", "--no-explain"]);
            }
            if parsed.accepts_separator() {
                flags.push("--");
            }
            flags
        }
        _ => return None,
    };
    if command == "track" && (args.is_empty() || args == ["--dry-run"]) {
        flags.push("--");
    }
    if args.is_empty() {
        flags.extend(help::ALIASES);
    }
    Some(flags)
}

fn get_delete_options(args: &[String]) -> Option<Vec<&'static str>> {
    let mut flags = vec!["--upstack", "-f", "--force", "--dry-run", "--"];
    for arg in args {
        let option = match arg.as_str() {
            "-f" | "--force" => "--force",
            "--upstack" | "--dry-run" => arg.as_str(),
            name if !name.starts_with('-') && !name.is_empty() => "--",
            _ => return None,
        };
        if !flags.contains(&option) {
            return None;
        }
        flags.retain(|&flag| flag != option && !(option == "--force" && flag == "-f"));
    }
    Some(flags)
}

fn get_combine_options(command: &str, args: &[String]) -> Option<Vec<&'static str>> {
    let mut choices = if command == "fold" {
        vec!["-k", "--keep"]
    } else {
        vec!["-m", "--message", "-n", "--no-edit", "--edit"]
    };
    let mut has_preview = false;
    let mut can_skip_hooks = command == "squash";
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--dry-run" && !has_preview {
            has_preview = true;
        } else if arg == "--no-verify" && can_skip_hooks {
            can_skip_hooks = false;
        } else if choices.contains(&arg.as_str()) {
            if matches!(arg.as_str(), "-m" | "--message") {
                args.next().filter(|value| !value.starts_with('-'))?;
            }
            choices.clear();
        } else {
            return None;
        }
    }
    if !has_preview {
        choices.push("--dry-run");
    }
    if can_skip_hooks {
        choices.push("--no-verify");
    }
    Some(choices)
}

fn branches(previous: &[String]) -> CliResult<Vec<String>> {
    match previous {
        [command, args @ ..] if command == "rename" && can_complete_rename(args) => {
            let (file, _, state) = crate::nav::read_metadata()?;
            let current = crate::rename::read_source(file.parent().unwrap(), &state)?;
            Ok(vec![
                current
                    .reference
                    .strip_prefix("refs/heads/")
                    .unwrap()
                    .to_owned(),
            ])
        }
        [command, args @ ..] if command == "move" => complete_move(args),
        [command, args @ ..]
            if (command == "switch" && (args.is_empty() || args == ["--"]))
                || (matches!(command.as_str(), "parent" | "children" | "info")
                    && (args == ["-b"] || args == ["--branch"])) =>
        {
            let Some(state) = read_state()? else {
                return Ok(vec![]);
            };
            let inventory = stack::inventory(&state)?;
            let mut names: Vec<_> = inventory
                .tips
                .keys()
                .filter_map(|reference| reference.strip_prefix("refs/heads/").map(str::to_owned))
                .collect();
            names.sort_unstable();
            Ok(names)
        }
        [command, args @ ..] if matches!(command.as_str(), "untrack" | "delete") => {
            let args = match args {
                [before @ .., separator] if separator == "--" => before,
                _ => args,
            };
            let can_complete = if command == "delete" {
                get_delete_options(args).is_some_and(|flags| flags.contains(&"--"))
            } else {
                args.is_empty() || args == ["--dry-run"]
            };
            if !can_complete {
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
                    (command == "delete" || state.children(&edge.child).is_empty())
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

fn can_complete_rename(args: &[String]) -> bool {
    let args = match args {
        [before @ .., separator] if separator == "--" => before,
        _ => args,
    };
    crate::rename::parse_args(args).is_ok_and(|options| options.name.is_none())
}

fn complete_move(args: &[String]) -> CliResult<Vec<String>> {
    let (args, is_source) = match args {
        [before @ .., flag] if matches!(flag.as_str(), "-s" | "--source") => (before, true),
        [before @ .., separator] if separator == "--" => (before, false),
        _ => (args, false),
    };
    let options = move_branch::parse_args(args)?;
    if (is_source && options.source.is_some()) || (!is_source && options.destination.is_some()) {
        return Ok(vec![]);
    }
    let Some(state) = read_state()? else {
        return Ok(vec![]);
    };
    let inventory = stack::inventory(&state)?;
    let excluded = if is_source {
        if let Some(name) = options.destination {
            let target = format!("refs/heads/{name}");
            if !inventory.tips.contains_key(&target) {
                return Ok(vec![]);
            }
            state.path(&target)
        } else {
            vec![]
        }
    } else {
        let source = match options.source {
            Some(name) => {
                let source = format!("refs/heads/{name}");
                if source == state.trunk || !inventory.tips.contains_key(&source) {
                    return Ok(vec![]);
                }
                source
            }
            None => crate::nav::read_current_branch()?,
        };
        state.subtree(&source)
    };
    let mut names: Vec<_> = inventory
        .tips
        .keys()
        .filter(|name| {
            !(is_source && **name == state.trunk)
                && !excluded.iter().any(|edge| edge.child == **name)
        })
        .map(|name| name.strip_prefix("refs/heads/").unwrap().to_owned())
        .collect();
    names.sort_unstable();
    Ok(names)
}

fn local_names() -> CliResult<Vec<String>> {
    Ok(
        git::run_git(&["for-each-ref", "--format=%(refname:strip=2)", "refs/heads"])?
            .lines()
            .map(str::to_owned)
            .collect(),
    )
}

fn read_state() -> CliResult<Option<stack::StackState>> {
    let (_, path) = stack::get_state_paths()?;
    match fs::read(path) {
        Ok(bytes) => {
            let state = stack::parse_state(&bytes)?;
            stack::validate_graph(&state)?;
            Ok(Some(state))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string().into()),
    }
}

#[cfg(test)]
mod tests {
    use super::options_for_command;

    fn get_options(input: &str) -> Option<Vec<&'static str>> {
        let words = input
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        options_for_command(&words, false)
    }

    #[test]
    fn suppresses_even_globals_for_pending_values_literal_tails_and_invalid_options() {
        for input in [
            "create -m",
            "create api -am",
            "create api -um",
            "modify -cam",
            "modify --message",
            "squash -m",
            "squash --message",
            "squash -mtext",
            "squash -n --edit",
            "squash -m text --no-edit",
            "squash --dry-run --dry-run",
            "fold -k --keep",
            "fold -kk",
            "fold --dry-run --dry-run",
            "move -s",
            "move --source",
            "track --parent",
            "parent -b",
            "info --branch",
            "children -- -b",
            "info -b api --branch",
            "trunk -b",
            "upgrade --version",
            "top --stack",
            "restack --stack",
            "sync --stack",
            "create --",
            "create --no-verify --",
            "track --no-verify",
            "fold --no-verify",
            "restack --no-verify",
            "track --dry-run -- help",
            "move -- target",
            "unknown",
            "completion sh",
            "completion --print fish",
            "completion --print --print",
            "help missing",
            "create api web",
            "create -au",
            "modify --commit -c",
            "modify --edit -c",
            "modify -au",
            "submit --stack --stack",
            "reorder --dry-run --dry-run",
            "untrack --missing api",
            "delete -f --force",
            "delete --upstack --upstack",
            "delete --dry-run --dry-run",
            "delete api ui",
            "delete --stack",
        ] {
            let options = get_options(input);

            assert_eq!(options, None, "{input}");
        }
    }

    #[test]
    fn still_allows_globals_after_local_options_are_exhausted() {
        for input in [
            "-V",
            "--version",
            "ls -l",
            "children -b api",
            "info --branch api",
            "completion bash --print",
            "completion --print",
            "uninstall --yes",
            "upgrade --check --version v1.2.3",
            "reorder --dry-run",
            "move api -s web --dry-run",
            "create api -am message --dry-run --no-verify --explain",
            "modify -ucm message --dry-run --no-verify",
            "fold --dry-run -k",
            "squash --message help --dry-run --no-verify",
            "sync --stack api --dry-run",
            "restack --dry-run --stack api",
            "top --stack api",
            "submit --stack --dry-run --no-verify --no-web",
            "untrack --missing --dry-run",
            "track --refresh --dry-run",
            "help help",
            "help create",
            "-h all",
            "down --help",
            "switch help",
        ] {
            let options = get_options(input);

            assert_eq!(options, Some(vec![]), "{input}");
        }
    }

    #[test]
    fn offers_only_compatible_unused_options_after_clusters_and_previews() {
        for (input, expected) in [
            (
                "create api -am message",
                "--dry-run --no-verify --explain --explain=deep --no-explain",
            ),
            ("create -um help api --no-verify --no-explain", "--dry-run"),
            (
                "create --dry-run --explain=deep",
                "-m -a --all -u --update --no-verify --",
            ),
            (
                "create --no-verify --dry-run --explain",
                "-m -a --all -u --update --",
            ),
            ("modify -ucm help", "--dry-run --no-verify"),
            ("modify -an --no-verify", "--dry-run"),
            ("fold --dry-run", "-k --keep"),
            (
                "squash --dry-run",
                "-m --message -n --no-edit --edit --no-verify",
            ),
            ("squash --edit --no-verify", "--dry-run"),
            (
                "modify --edit",
                "-a --all -u --update --dry-run --no-verify",
            ),
            (
                "modify --commit",
                "-a --all -u --update -m --message --dry-run --no-verify",
            ),
            ("move -s topic", "--dry-run --"),
            ("move target --dry-run", "-s --source"),
            ("track --dry-run", "--parent --refresh --"),
            ("track --refresh", "--dry-run"),
            ("untrack --dry-run", "--missing --"),
            ("delete --dry-run", "--upstack -f --force --"),
            ("delete --force api", "--upstack --dry-run"),
            ("delete api -f --upstack", "--dry-run"),
            ("restack --stack api", "--dry-run"),
            ("sync --dry-run", "--stack"),
            ("submit --stack", "--dry-run --no-verify --no-web"),
            ("submit --no-verify", "--stack --dry-run --no-web"),
            ("submit --no-web", "--stack --dry-run --no-verify"),
            ("upgrade --check", "--version"),
            ("completion fish", "--print"),
            (
                "completion",
                "bash zsh fish powershell --print help --help -h",
            ),
        ] {
            let options = get_options(input).unwrap();

            assert_eq!(
                options,
                expected.split_whitespace().collect::<Vec<_>>(),
                "{input}"
            );
        }
    }

    #[test]
    fn rename_accepts_one_trailing_separator_only_before_the_name() {
        for (input, expected) in [
            ("", true),
            ("--", true),
            ("--force --dry-run --", true),
            ("--dry-run -f", true),
            ("-- --", false),
            ("-- help", false),
            ("new --", false),
            ("-f --force", false),
            ("--bad", false),
        ] {
            let args = input
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();

            let available = super::can_complete_rename(&args);

            assert_eq!(available, expected, "{input}");
        }
    }

    #[test]
    fn rename_offers_only_unused_flags_and_separator_before_the_name() {
        assert_eq!(get_options("rename -f"), Some(vec!["--dry-run", "--"]));
        assert_eq!(
            get_options("rename x --dry-run"),
            Some(vec!["-f", "--force"])
        );
        assert_eq!(get_options("rename --force --dry-run --"), None);
        assert_eq!(get_options("rename x y"), None);
    }

    #[test]
    fn allows_branch_options_after_bare_help_but_not_explicit_help_flags() {
        for (command, expected) in [
            (
                "create",
                "-m --dry-run -a --all -u --update --no-verify --explain --explain=deep --no-explain",
            ),
            ("move", "-s --source --dry-run"),
            ("rename", "-f --force --dry-run"),
            ("track", "--dry-run --parent --refresh"),
            ("untrack", "--dry-run"),
            ("delete", "--upstack -f --force --dry-run"),
        ] {
            let options = get_options(&format!("{command} help")).unwrap();

            assert_eq!(
                options,
                expected.split_whitespace().collect::<Vec<_>>(),
                "{command}"
            );
            for flag in ["-h", "--help"] {
                assert_eq!(get_options(&format!("{command} {flag}")), Some(vec![]));
            }
        }
    }

    #[test]
    fn distinguishes_command_and_help_topic_choices() {
        let topics = "guide init create track untrack ls trunk parent children info switch up down top bottom modify absorb pop delete fold squash rename move reorder restack sync continue abort submit config upgrade uninstall completion help";
        let aliases = "c tr ut l sw co u d t b m ab dl f sq rn mv ro r y cn s update";
        for (input, suffix) in [
            ("", "--help -h --version -V"),
            ("help", "--all -a all -h --help"),
            ("--help", "--all -a all"),
            ("-h", "--all -a all"),
        ] {
            let options = get_options(input).unwrap();

            assert_eq!(
                options.join(" "),
                format!("{topics} {aliases} {suffix}"),
                "{input}"
            );
        }
        assert_eq!(get_options("trunk"), Some(vec!["help", "--help", "-h"]));
        assert_eq!(
            get_options("reorder"),
            Some(vec!["--dry-run", "help", "--help", "-h"])
        );
    }
}
