use std::{env, process::ExitCode};

const HELP: &str = "Usage: bs <COMMAND>

Commands:
  init [<local-trunk>]  Initialize tracked stacks
  track [<branch>] [--parent <parent> ...]  Adopt an existing local stack
  track --refresh [<branch>]  Repair stale cutoffs on the branch's path and below it
  create <branch> [-m <message>] [-a|--all | -u|--update] [--no-interactive]
                        Create a child from trunk or any tracked branch
  ls [--long]           List tracked stacks; --long includes commit details
  restack [--stack <root-branch>]  Rebase the path to this branch and its descendants
  sync [--stack <root-branch>]  Update trunk and restack all arms affected by landings
  submit [--stack] [--dry-run]  Publish GitHub PRs through this branch; --stack adds descendants
  continue              Resume restacking after staging resolutions
  abort                 Cancel only the current restack rebase
  up [--stack <root-branch>]  Switch to a child, choosing at a fork
  down                  Switch to the saved parent
  top [--stack <root-branch>]  Switch to a tip, choosing at each fork
  bottom [--stack <root-branch>]  Switch to the first branch above trunk or select one from trunk
  completion <bash|zsh|fish|powershell> [--print]  Install shell completion or print the script
  help                  Show this help
  --help                Show this help
  --version             Show version
";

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
        [command, rest @ ..] if command == "completion" => completion::run(rest),
        [command, words @ ..] if command == "__complete" => {
            completion::print_candidates(words);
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

mod completion;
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
