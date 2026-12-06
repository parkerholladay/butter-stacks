use std::{env, process::ExitCode};

const HELP: &str = "Usage: butter <COMMAND>\n\nCommands:\n  init [<local-trunk>]  Initialize tracked stacks\n  track [<branch>] [--parent <parent> ...]  Adopt an existing local stack\n  ls                    List tracked stacks\n  help                  Show this help\n  --help                Show this help\n  --version             Show version\n";

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("butter: {message}");
            ExitCode::FAILURE
        }
    }
}

fn should_check_git_version(args: &[String]) -> bool {
    matches!(args, [command] if matches!(command.as_str(), "init" | "ls"))
        || matches!(args, [command, _] if command == "init")
        || matches!(args, [command, ..] if command == "track")
}

mod git_version;

fn run(args: Vec<String>) -> Result<(), String> {
    if should_check_git_version(&args) {
        git_version::require_supported_version()?;
    }

    match args.as_slice() {
        [] => {
            print!("{HELP}");
            Ok(())
        }
        [arg] if matches!(arg.as_str(), "help" | "--help" | "-h") => {
            print!("{HELP}");
            Ok(())
        }
        [arg] if arg == "--version" || arg == "-V" => {
            println!("butter {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [arg] if arg == "ls" => list::list_stacks(),
        [arg] if arg == "init" => init::initialize(None),
        [command, trunk] if command == "init" => init::initialize(Some(trunk)),
        [command, rest @ ..] if command == "track" => track::track(rest),
        _ => Err("unknown command; run `butter --help` for usage".to_owned()),
    }
}

mod git;
mod init;
mod list;
mod stack;
mod store;
mod terminal;
mod track;
