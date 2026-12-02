use std::{
    env,
    process::{Command, ExitCode},
};

const HELP: &str = "Usage: butter <COMMAND>\n\nCommands:\n  ls       List tracked stacks\n  help     Show this help\n  --help   Show this help\n  --version  Show version\n";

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
        [arg] if matches!(arg.as_str(), "help" | "--help" | "-h") => {
            print!("{HELP}");
            Ok(())
        }
        [arg] if arg == "--version" || arg == "-V" => {
            println!("butter {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [arg] if arg == "ls" => list_stacks(),
        _ => Err("unknown command; run `butter --help` for usage".to_owned()),
    }
}

fn list_stacks() -> Result<(), String> {
    let output = Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map_err(|error| format!("could not discover a Git checkout: {error}"))?;
    if !output.status.success() || String::from_utf8_lossy(&output.stdout).trim() != "true" {
        return Err("not inside a Git working tree; run `butter ls` from a checkout".to_owned());
    }

    println!("No tracked stacks.");
    Ok(())
}
