use std::{env, process::ExitCode};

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
    if let [command, words @ ..] = args.as_slice()
        && command == "__complete"
    {
        completion::print_candidates(words);
        return Ok(());
    }
    if let Some(page) = help::render(&args)? {
        println!("{page}");
        return Ok(());
    }
    match args.as_slice() {
        [arg] if arg == "--version" || arg == "-V" => {
            println!("bs {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [command, rest @ ..] if command == "completion" => completion::run(rest),
        [command, rest @ ..] if matches!(command.as_str(), "restack" | "sync") => {
            let (args, dry_run) = match rest {
                [flag, args @ ..] if flag == "--dry-run" => (args, true),
                [stack, _, flag] if stack == "--stack" && flag == "--dry-run" => (&rest[..2], true),
                _ => (rest, false),
            };
            let root = nav::parse_args(command, args)?;
            git::require_supported_version()?;
            restack::start_with_options(command, root, dry_run)
        }
        [command, rest @ ..] if matches!(command.as_str(), "bottom" | "down" | "top" | "up") => {
            let selected_root = nav::parse_args(command, rest)?;
            git::require_supported_version()?;
            nav::navigate(command, selected_root)
        }
        [command, rest @ ..] if matches!(command.as_str(), "continue" | "abort") => match rest {
            [] => {
                git::require_supported_version()?;
                restack::resume(command)
            }
            _ => Err(format!("Usage: bs {command}")),
        },
        [command, rest @ ..] if command == "submit" => submit::run(rest),
        [command, rest @ ..] if command == "create" => {
            let options = create::prepare(rest)?;
            git::require_supported_version()?;
            create::create(options)
        }
        [command, rest @ ..] if command == "init" => {
            let trunk = match rest {
                [] => None,
                [name] if name != "--" => Some(name),
                [separator, name] if separator == "--" => Some(name),
                _ => {
                    return Err("Usage: bs init [<local-trunk>] or bs init -- <local-trunk>".into());
                }
            };
            git::require_supported_version()?;
            init::initialize(trunk)
        }
        [command, rest @ ..] if command == "ls" => {
            let style = list::parse_args(rest)?;
            git::require_supported_version()?;
            list::list_stacks(style)
        }
        [command, rest @ ..] if command == "track" => {
            git::require_supported_version()?;
            track::track(rest)
        }
        [command, rest @ ..] if command == "untrack" => untrack::run(rest),
        _ => Err("unknown command; run `bs --help` for usage".to_owned()),
    }
}

mod completion;
mod create;
mod git;
mod help;
mod init;
mod list;
mod nav;
mod restack;
mod stack;
mod store;
mod submit;
mod terminal;
mod track;
mod untrack;
mod upstream;
