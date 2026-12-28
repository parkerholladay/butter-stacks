use crate::{CliResult, Diagnostic, Invocation, failure, git, warning};
use std::process::Output;

pub(super) const KEY: &str = "education.explain";
pub(super) const VALUES: [&str; 3] = ["off", "standard", "deep"];
const GIT_KEY: &str = "butter-stacks.explain";

pub(super) fn run(args: &[String], invocation: &Invocation) -> CliResult<()> {
    match args {
        [key] if key == KEY => println!("{}", read_preference()?),
        [flag] if flag == "--list" => println!("{KEY}={}", read_preference()?),
        [key, value] if key == KEY && VALUES.contains(&value.as_str()) => {
            let result = run_global_config(&["--replace-all", GIT_KEY, value])?;
            if !result.status.success() {
                return Err(failure(
                    "could not set education.explain in global Git config",
                ));
            }
            invocation.status(format_args!("{KEY}={value}"));
        }
        [flag, key] if flag == "--unset" && key == KEY => {
            let result = run_global_config(&["--unset-all", GIT_KEY])?;
            if !result.status.success() && !is_missing(&result, 5) {
                return Err(failure(
                    "could not unset education.explain in global Git config",
                ));
            }
            invocation.status("unset education.explain");
        }
        _ => {
            return Err(
                Diagnostic::usage("bs config education.explain [off|standard|deep]")
                    .text(" or ")
                    .reference("bs config --unset education.explain")
                    .text(" or ")
                    .reference("bs config --list"),
            );
        }
    }
    Ok(())
}

fn run_global_config(args: &[&str]) -> CliResult<Output> {
    // Git can return the missing-key status with a diagnostic for an unreadable file.
    git::git_command(None, &["config", "--global"])
        .args(args)
        .env("GIT_TRACE", "0")
        .env("GIT_TRACE_SETUP", "0")
        .env("GIT_TRACE_PERFORMANCE", "0")
        .env("GIT_TRACE2", "0")
        .env("GIT_TRACE2_EVENT", "0")
        .env("GIT_TRACE2_PERF", "0")
        .output()
        .map_err(|error| failure("could not run Git").detail(error))
}

fn is_missing(result: &Output, code: i32) -> bool {
    result.status.code() == Some(code) && result.stdout.is_empty() && result.stderr.is_empty()
}

pub(super) fn read_preference() -> CliResult<&'static str> {
    let result = run_global_config(&["--null", "--get", GIT_KEY])?;
    if is_missing(&result, 1) {
        return Ok("off");
    }
    if !result.status.success() {
        return Err(failure(
            "could not read education.explain from global Git config",
        ));
    }
    let stored = result.stdout.strip_suffix(&[0]);
    VALUES
        .into_iter()
        .find(|value| stored == Some(value.as_bytes()))
        .ok_or_else(|| {
            warning("invalid global education.explain value")
                .text("; reset with ")
                .suggest("bs config --unset education.explain")
        })
}
