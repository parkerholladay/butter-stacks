use diagnostic::{CliResult, Diagnostic, failure, warning};
use invocation::Invocation;
use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let mut invocation = Invocation::default();
    let status = match run(&mut invocation) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            invocation.report_failure();
            eprintln!("{}", message.report(invocation.stderr()));
            ExitCode::FAILURE
        }
    };
    if let Some(lesson) = &invocation.lesson {
        lesson.report(invocation.stderr());
    }
    status
}

fn run(invocation: &mut Invocation) -> CliResult<()> {
    let args = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| warning("command arguments must be valid UTF-8"))?;
    if let [command, words @ ..] = args.as_slice()
        && command == "__complete"
    {
        completion::print_candidates(words);
        return Ok(());
    }
    let args = invocation.parse(args)?;
    dispatch(&args, invocation)
}

fn dispatch(args: &[String], invocation: &mut Invocation) -> CliResult<()> {
    if let Some(page) = help::render(args, invocation.stdout())? {
        pager::write_report(invocation, &format!("{page}\n"));
        return Ok(());
    }
    match args {
        [arg] if arg == "--version" || arg == "-V" => {
            println!("bs {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [command, rest @ ..] if command == "completion" => completion::run(rest, invocation),
        [command, rest @ ..] if command == "config" => config::run(rest, invocation),
        [command, rest @ ..] if command == "guide" => guide::run(rest, invocation),
        [command, rest @ ..] if command == "upgrade" => upgrade::run(rest, invocation),
        [command, rest @ ..] if command == "uninstall" => uninstall::run(rest, invocation),
        [command, rest @ ..] if command == "switch" => switch::run(rest, invocation),
        [command, rest @ ..] if command == "rename" => rename::run(rest, invocation),
        [command, rest @ ..] if command == "move" => restack::move_branch::run(rest, invocation),
        [command, rest @ ..] if command == "delete" => restack::delete::run(rest, invocation),
        [command, rest @ ..] if command == "fold" => {
            git::require_supported_version()?;
            restack::fold::run(rest, invocation)
        }
        [command, rest @ ..] if command == "squash" => {
            git::require_supported_version()?;
            restack::squash::run(rest, invocation)
        }
        [command, rest @ ..] if matches!(command.as_str(), "pop" | "reorder") => {
            let dry_run = match rest {
                [] => false,
                [flag] if flag == "--dry-run" => true,
                _ => return Err(Diagnostic::usage(format!("bs {command} [--dry-run]"))),
            };
            git::require_supported_version()?;
            if command == "pop" {
                restack::pop::run(dry_run, invocation)
            } else {
                restack::reorder::run(dry_run, invocation)
            }
        }
        [command, rest @ ..] if matches!(command.as_str(), "restack" | "sync") => {
            let (root, dry_run) = restack::parse_args(command, rest)?;
            git::require_supported_version()?;
            restack::start_with_options(command, root, dry_run, invocation)
        }
        [command, rest @ ..] if matches!(command.as_str(), "bottom" | "down" | "top" | "up") => {
            let selected_root = nav::parse_args(command, rest)?;
            git::require_supported_version()?;
            nav::navigate(command, selected_root, invocation)
        }
        [command, rest @ ..] if matches!(command.as_str(), "continue" | "abort") => match rest {
            [] => {
                git::require_supported_version()?;
                restack::resume(command, invocation)
            }
            _ => Err(Diagnostic::usage(format!("bs {command}"))),
        },
        [command, rest @ ..] if command == "submit" => submit::run(rest, invocation),
        [command, rest @ ..] if command == "absorb" => absorb::run(rest, invocation),
        [command, rest @ ..] if command == "modify" => {
            let options = modify_args::parse_args(rest)?;
            git::require_supported_version()?;
            modify::run(options, invocation)
        }
        [command, rest @ ..] if command == "create" => {
            let options = create::prepare(rest, invocation)?;
            git::require_supported_version()?;
            create::create(options, invocation)
        }
        [command, rest @ ..] if command == "init" => {
            let trunk = match rest {
                [] => None,
                [name] if name != "--" => Some(name),
                [separator, name] if separator == "--" => Some(name),
                _ => {
                    return Err(Diagnostic::usage("bs init [<local-trunk>]")
                        .text(" or ")
                        .reference("bs init -- <local-trunk>"));
                }
            };
            git::require_supported_version()?;
            if !invocation.quiet {
                print!("{}", invocation.stdout().stdout_logo());
            }
            init::initialize(trunk, invocation)
        }
        [command, rest @ ..]
            if matches!(command.as_str(), "trunk" | "parent" | "children" | "info") =>
        {
            data::run(command, rest, invocation)
        }
        [command, rest @ ..] if command == "ls" => {
            let style = list::parse_args(rest)?;
            git::require_supported_version()?;
            list::list_stacks(style, invocation)
        }
        [command, rest @ ..] if command == "track" => {
            git::require_supported_version()?;
            track::track(rest, invocation)
        }
        [command, rest @ ..] if command == "untrack" => untrack::run(rest, invocation),
        _ => Err(Diagnostic::unknown_command()),
    }
}

mod absorb;
mod completion;
mod config;
mod create;
mod data;
mod diagnostic;
mod education;
mod git;
mod guide;
mod help;
mod init;
mod invocation;
mod list;
mod modify;
mod modify_args;
mod nav;
mod pager;
mod rename;
mod restack;
mod stack;
mod store;
mod submit;
mod switch;
mod terminal;
mod track;
mod uninstall;
mod untrack;
mod upgrade;
mod upstream;
