use std::{env, process::ExitCode};

const HELP: &str = "Usage: bs <COMMAND>\n\nCommands:\n  init [<local-trunk>]  Initialize tracked stacks\n  track [<branch>] [--parent <parent> ...]  Adopt an existing local stack\n  track --refresh [<branch>]  Repair stale stack cutoffs using saved parents\n  create <branch> [-m <message>] [-a|--all | -u|--update] [--no-interactive]\n                        Create a child branch from the current stack tip\n  ls [--long]           List tracked stacks; --long includes commit details\n  restack [--stack <root-branch>]  Rebase one stack from the bottom up\n  sync [--stack <root-branch>]  Update trunk and restack after confirmed landings\n  submit [--stack] [--dry-run]  Publish GitHub PRs through the current branch\n  continue              Resume restacking after staging resolutions\n  abort                 Cancel only the current restack rebase\n  up [--stack <root-branch>]  Switch to the immediate child or select a stack from trunk\n  down                  Switch to the saved parent\n  top [--stack <root-branch>]  Switch to the tip of this stack or select one from trunk\n  bottom [--stack <root-branch>]  Switch to the first branch above trunk or select one from trunk\n  help                  Show this help\n  --help                Show this help\n  --version             Show version\n";

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("bs: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Result<(), String> {
    match args.as_slice() {
        [] => {
            print!("{HELP}");
            Ok(())
        }
        [arg] if matches!(arg.as_str(), "--help" | "-h" | "help") => {
            print!("{HELP}");
            Ok(())
        }
        [arg] if arg == "--version" || arg == "-V" => {
            println!("bs {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [command, rest @ ..]
            if matches!(
                command.as_str(),
                "bottom" | "down" | "top" | "up" | "restack" | "sync"
            ) =>
        {
            match nav::parse_args(command, rest)? {
                nav::NavigationArgs::Help => {
                    println!("{}", nav::usage(command));
                    Ok(())
                }
                nav::NavigationArgs::Run { selected_root } => {
                    git::require_supported_version()?;
                    if matches!(command.as_str(), "restack" | "sync") {
                        return restack::start(command, selected_root.as_deref());
                    }
                    nav::navigate(command, selected_root.as_deref())
                }
            }
        }
        [command, rest @ ..] if matches!(command.as_str(), "continue" | "abort") => match rest {
            [flag] if matches!(flag.as_str(), "--help" | "-h") => {
                println!("Usage: bs {command}");
                Ok(())
            }
            [] => {
                git::require_supported_version()?;
                restack::resume(command)
            }
            _ => Err(format!("Usage: bs {command}")),
        },
        [command, rest @ ..] if command == "submit" => submit::run(rest),
        [command, rest @ ..] if command == "create" => match create::prepare(rest)? {
            create::PreparedCreate::Help => {
                println!("{}", create::usage());
                Ok(())
            }
            create::PreparedCreate::Run(options) => {
                git::require_supported_version()?;
                create::create(options)
            }
        },
        [command, trunk @ ..] if command == "init" && trunk.len() <= 1 => {
            git::require_supported_version()?;
            init::initialize(trunk.first())
        }
        [command, rest @ ..] if command == "ls" => match list::parse_args(rest)? {
            list::ListArgs::Help => {
                println!("{}", list::usage());
                Ok(())
            }
            list::ListArgs::Run(style) => {
                git::require_supported_version()?;
                list::list_stacks(style)
            }
        },
        [command, flag] if command == "track" && matches!(flag.as_str(), "-h" | "--help") => {
            println!("{}", track::USAGE);
            Ok(())
        }
        [command, rest @ ..] if command == "track" => {
            git::require_supported_version()?;
            track::track(rest)
        }
        _ => Err("unknown command; run `bs --help` for usage".to_owned()),
    }
}

mod create;
mod git;
mod init;
mod list;
mod nav;
mod restack;
mod stack;
mod store;
mod submit;
mod terminal;
mod track;
mod upstream;
