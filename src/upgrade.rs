use std::{env, process::Command};

use crate::{CliResult, Diagnostic, Invocation, failure, warning};

mod archive;
mod install;
pub(crate) mod ownership;
#[cfg(test)]
mod tests;
#[cfg(windows)]
pub(crate) mod windows;

const REPOSITORY: &str = "https://github.com/parkerholladay/butter-stacks";
pub(crate) const INSTALLED: &str = env!("CARGO_PKG_VERSION");
pub(crate) const BINARY: &str = if cfg!(windows) { "bs.exe" } else { "bs" };

#[derive(Default)]
pub(super) struct Options {
    pub(super) check: bool,
    pub(super) pin: Option<String>,
}

pub(super) fn parse_args(args: &[String]) -> CliResult<Options> {
    let usage = || Diagnostic::usage("bs upgrade [--check] [--version <version>]");
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--check" if !options.check => options.check = true,
            "--version" if options.pin.is_none() => {
                let value = args.next().ok_or_else(usage)?;
                let version = value.strip_prefix('v').unwrap_or(value);
                if parse_version(version).is_none() {
                    return Err(warning("invalid --version").text("; use X.Y.Z or vX.Y.Z"));
                }
                options.pin = Some(version.to_owned());
            }
            _ => return Err(usage()),
        }
    }
    Ok(options)
}

fn parse_version(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        *number = part.parse().ok()?;
        if part != number.to_string() {
            return None;
        }
    }
    parts.next().is_none().then_some(numbers)
}

fn target(os: &str, arch: &str) -> CliResult<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Ok("x86_64-unknown-linux-musl.tar.gz"),
        ("linux", "aarch64") => Ok("aarch64-unknown-linux-musl.tar.gz"),
        ("macos", "aarch64") => Ok("aarch64-apple-darwin.tar.gz"),
        ("windows", "x86_64") => Ok("x86_64-pc-windows-msvc.zip"),
        _ => Err(
            warning(format!("unsupported upgrade platform: {os}/{arch}"))
                .text("; update using your original installation method"),
        ),
    }
}

struct Release {
    version: String,
    archive: String,
    digest: String,
}

fn resolve_release(sums: &str, target: &str, pin: Option<&str>) -> CliResult<Release> {
    let invalid = || {
        failure(format!("expected one valid {target} entry in SHA256SUMS"))
            .text("; verify the release and retry")
    };
    let suffix = format!("-{target}");
    let mut rows = sums.lines().filter(|row| row.contains(&suffix));
    let (digest, archive) = rows
        .next()
        .and_then(|row| row.split_once("  "))
        .ok_or_else(invalid)?;
    let version = archive
        .strip_prefix("butter-v")
        .and_then(|s| s.strip_suffix(&suffix))
        .ok_or_else(invalid)?;
    if rows.next().is_some()
        || digest.len() != 64
        || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        || parse_version(version).is_none()
        || pin.is_some_and(|pin| pin != version)
    {
        return Err(invalid());
    }
    Ok(Release {
        version: version.into(),
        archive: archive.into(),
        digest: digest.to_ascii_lowercase(),
    })
}

fn download(path: &str) -> CliResult<Vec<u8>> {
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let output = Command::new(curl)
        .args([
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "120",
        ])
        .arg(format!("{REPOSITORY}/releases/{path}"))
        .output()
        .map_err(|e| {
            warning(format!("cannot run {curl}"))
                .detail(e)
                .text("; install curl and retry")
        })?;
    if !output.status.success() {
        return Err(failure(format!("could not download {path}"))
            .text("; check your connection and release version, then retry")
            .stderr(&output.stderr));
    }
    Ok(output.stdout)
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Upgrade,
    Current,
    Newer,
    Downgrade,
}

fn select(installed: [u64; 3], target: [u64; 3], pinned: bool) -> Decision {
    use std::cmp::Ordering;
    match installed.cmp(&target) {
        Ordering::Less => Decision::Upgrade,
        Ordering::Equal => Decision::Current,
        Ordering::Greater if pinned => Decision::Downgrade,
        Ordering::Greater => Decision::Newer,
    }
}

pub(super) fn run(args: &[String], invocation: &Invocation) -> CliResult<()> {
    let options = parse_args(args)?;
    let target = target(env::consts::OS, env::consts::ARCH)?;
    let installed = parse_version(INSTALLED).ok_or_else(|| {
        warning("not a stable build").text("; use your original installation method")
    })?;
    let installation = if options.check {
        None
    } else {
        let path = env::current_exe().map_err(|e| failure("cannot locate running bs").detail(e))?;
        Some(ownership::Installation::inspect(
            path,
            options.pin.as_deref(),
        )?)
    };
    let route = options
        .pin
        .as_ref()
        .map_or_else(|| "latest/download".into(), |v| format!("download/v{v}"));
    let sums = download(&format!("{route}/SHA256SUMS"))?;
    let sums = str::from_utf8(&sums)
        .map_err(|_| failure("invalid SHA256SUMS").text("; verify the release and retry"))?;
    let release = resolve_release(sums, target, options.pin.as_deref())?;
    let version = &release.version;
    let decision = select(
        installed,
        parse_version(version).unwrap(),
        options.pin.is_some(),
    );
    let status = match decision {
        Decision::Upgrade => "upgrade available",
        Decision::Current => "already current; no change",
        Decision::Newer => "installed version is newer; no change",
        Decision::Downgrade => "explicit downgrade",
    };
    let Some(installation) = installation else {
        println!("installed: bs {INSTALLED}; target: bs {version}; {status}");
        return Ok(());
    };
    let action = match decision {
        Decision::Current | Decision::Newer => {
            invocation.status(format!("keeping bs {INSTALLED}; {status}"));
            return Ok(());
        }
        Decision::Upgrade => "upgraded",
        Decision::Downgrade => "downgraded",
    };
    install::replace(installation, &release, invocation)?;
    invocation.status(format!("{action} bs {INSTALLED} to bs {version}"));
    Ok(())
}
