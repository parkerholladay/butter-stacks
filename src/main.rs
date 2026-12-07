use std::{env, process::ExitCode};

const HELP: &str = "Usage: butter <COMMAND>\n\nCommands:\n  init [<local-trunk>]  Initialize tracked stacks\n  track [<branch>] [--parent <parent> ...]  Adopt an existing local stack\n  create <branch> [-m <message>] [-a|--all | -u|--update] [--no-interactive]\n                        Create a child branch from the current stack tip\n  ls                    List tracked stacks\n  up                    Switch to the immediate child\n  down                  Switch to the saved parent\n  top                   Switch to the tip of this stack\n  bottom                Switch to the first branch above trunk\n  help                  Show this help\n  --help                Show this help\n  --version             Show version\n";

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("butter: {message}");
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
            println!("butter {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [command] if matches!(command.as_str(), "bottom" | "down" | "top" | "up") => {
            git::require_supported_version()?;
            nav::navigate(command)
        }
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
        [command] if command == "ls" => {
            git::require_supported_version()?;
            list::list_stacks()
        }
        [command, rest @ ..] if command == "track" => {
            git::require_supported_version()?;
            track::track(rest)
        }
        _ => Err("unknown command; run `butter --help` for usage".to_owned()),
    }
}

mod create;
mod git;
mod init;
mod list;
mod nav;
mod stack;
mod store;
mod terminal;
mod track;
