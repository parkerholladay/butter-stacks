use std::{
    env,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{Invocation, git, terminal, warning};

pub(super) fn write_report(invocation: &Invocation, report: &str) {
    if should_page(invocation, report) {
        match start_pager() {
            Ok(Some(pager)) => {
                if !pager.send_report(report) {
                    let problem = warning("pager failed")
                        .text("; rerun with ")
                        .suggest("--no-pager");
                    eprintln!("{}", problem.report(invocation.stderr()));
                }
                return;
            }
            Err(error) => {
                let problem = warning("could not start pager").detail(error);
                eprintln!("{}", problem.report(invocation.stderr()));
            }
            Ok(None) => {}
        }
    }
    print!("{report}");
}

fn should_page(invocation: &Invocation, report: &str) -> bool {
    !invocation.no_pager
        && invocation.is_interactive()
        && io::stdout().is_terminal()
        && supports_paging(env::var("TERM").ok().as_deref())
        && terminal::stdout_size()
            .is_some_and(|(columns, rows)| exceeds_screen(report, columns, rows))
}

fn supports_paging(term: Option<&str>) -> bool {
    term != Some("dumb") && (cfg!(windows) || term.is_some_and(|value| !value.is_empty()))
}

fn visible_text(text: &str) -> impl Iterator<Item = &str> {
    let mut parts = text.split("\x1b[");
    parts
        .next()
        .into_iter()
        .chain(parts.map(|part| part.split_once('m').map_or(part, |(_, rest)| rest)))
}

fn exceeds_screen(text: &str, columns: u16, rows: u16) -> bool {
    if columns == 0 || rows == 0 {
        return false;
    }
    let columns = usize::from(columns);
    let mut remaining = rows;
    for line in text.split_terminator('\n') {
        remaining -= 1;
        if remaining == 0 {
            return true;
        }
        let mut column = 0;
        for cluster in visible_text(line).flat_map(|part| part.graphemes(true)) {
            if cluster == "\t" {
                column += 8 - column % 8;
            } else {
                let width = cluster.width().min(columns);
                if column + width > columns {
                    // A wide grapheme wraps as a unit, leaving the last cell unused.
                    column = columns;
                }
                column += width;
            }
            while column > columns {
                remaining -= 1;
                if remaining == 0 {
                    return true;
                }
                column -= columns;
            }
        }
    }
    false
}

fn get_global_pager() -> Option<String> {
    let program = resolve_program("git").ok()?;
    let args = ["--no-pager", "config", "--global", "--get", "core.pager"];
    let output = git::sanitized_command_for(&program, None, &args)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

struct Pager {
    child: Child,
    is_plain: bool,
}

fn start_pager() -> io::Result<Option<Pager>> {
    let preference = env::var_os("GIT_PAGER")
        .or_else(|| get_global_pager().map(Into::into))
        .or_else(|| env::var_os("PAGER"));
    if let Some(preference) = preference {
        let preference = preference.to_string_lossy();
        let command = preference.trim();
        if matches!(command, "" | "cat") {
            return Ok(None);
        }
        let args =
            parse_command(command).ok_or_else(|| io::Error::other("invalid pager command"))?;
        return spawn_pager(&args[0], &args[1..]).map(|child| {
            Some(Pager {
                child,
                is_plain: false,
            })
        });
    }
    Ok(["less", "more"].into_iter().find_map(|name| {
        spawn_pager(name, &[]).ok().map(|child| Pager {
            child,
            is_plain: name == "more",
        })
    }))
}

fn parse_command(command: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut word = None;
    let mut quote = None;
    for ch in command.chars() {
        if quote == Some(ch) {
            quote = None;
        } else if quote.is_none() && matches!(ch, '"' | '\'') {
            quote = Some(ch);
            word.get_or_insert_with(String::new);
        } else if quote.is_none() && ch.is_whitespace() {
            args.extend(word.take());
        } else {
            word.get_or_insert_with(String::new).push(ch);
        }
    }
    args.extend(word);
    (quote.is_none() && !args.first()?.is_empty()).then_some(args)
}

fn get_candidates(program: &Path, is_windows: bool) -> io::Result<Vec<PathBuf>> {
    if !is_windows {
        return Ok(vec![program.to_owned()]);
    }
    match program.extension() {
        None if program
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("more")) =>
        {
            Ok(vec![
                program.with_extension("com"),
                program.with_extension("exe"),
            ])
        }
        None => Ok(vec![program.with_extension("exe")]),
        Some(ext) if ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com") => {
            Ok(vec![program.to_owned()])
        }
        _ => Err(io::Error::other("expected an executable (.exe or .com)")),
    }
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    if rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_err() {
        return false;
    }
    path.is_file()
}

fn resolve_program(name: &str) -> io::Result<PathBuf> {
    let program = Path::new(name);
    let candidates = get_candidates(program, cfg!(windows))?;
    if program.is_absolute() {
        return candidates
            .into_iter()
            .find(|path| path.is_file())
            .ok_or(io::ErrorKind::NotFound.into());
    }
    if program.file_name() != Some(program.as_os_str()) {
        return Err(io::Error::other("use a program name or an absolute path"));
    }
    let cwd = env::current_dir()?.canonicalize()?;
    for dir in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        if !dir.is_absolute() {
            continue;
        }
        for candidate in &candidates {
            let path = dir.join(candidate);
            if is_executable(&path) && dir.canonicalize().is_ok_and(|resolved| resolved != cwd) {
                return Ok(path);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "executable not found on PATH",
    ))
}

fn spawn_pager(program: &str, args: &[String]) -> io::Result<Child> {
    let mut cmd = Command::new(resolve_program(program)?);
    cmd.args(args).stdin(Stdio::piped());
    for (key, value) in [("LESS", "FRX"), ("LV", "-c")] {
        if env::var_os(key).is_none() {
            cmd.env(key, value);
        }
    }
    cmd.spawn()
}

impl Pager {
    fn send_report(mut self, report: &str) -> bool {
        let stripped;
        let text = if self.is_plain {
            let (mut plain, body) = terminal::logo::split_plain_header(report);
            plain.extend(visible_text(body));
            stripped = plain;
            &stripped
        } else {
            report
        };
        let written = self.child.stdin.take().unwrap().write_all(text.as_bytes());
        self.child.wait().is_ok_and(|status| status.success())
            && !written.is_err_and(|error| error.kind() != io::ErrorKind::BrokenPipe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_native_windows_executables_without_shell_scripts() {
        for (name, expected) in [
            ("more", &["more.com", "more.exe"][..]),
            ("more.COM", &["more.COM"]),
            ("less", &["less.exe"]),
            ("git", &["git.exe"]),
            ("pager.EXE", &["pager.EXE"]),
        ] {
            let candidates = get_candidates(Path::new(name), true).unwrap();

            assert_eq!(
                candidates,
                expected.iter().map(PathBuf::from).collect::<Vec<_>>()
            );
        }
        for name in ["more.bat", "pager.cmd", "less.ps1"] {
            assert!(get_candidates(Path::new(name), true).is_err());
        }
    }

    #[test]
    fn requires_a_usable_terminal() {
        assert!(supports_paging(Some("xterm")));
        assert!(!supports_paging(Some("dumb")));
        assert_eq!(supports_paging(None), cfg!(windows));
        assert_eq!(supports_paging(Some("")), cfg!(windows));
    }

    #[test]
    fn reserves_one_row_and_counts_blank_lines_and_wraps() {
        for (text, columns, occupied) in [
            ("1234\n", 4, 1),
            ("12345\n\n", 4, 3),
            ("ab界\n", 4, 1),
            ("abc界界\n", 4, 2),
            ("abc界界x\n", 4, 3),
            ("e\u{301}👩‍💻\n", 3, 1),
            ("\x1b[1;32mabc\x1b[0m\n", 3, 1),
            ("a\tb\n", 8, 2),
            ("a\tb\n", 9, 1),
            ("a\tb\n", 4, 3),
        ] {
            assert!(exceeds_screen(text, columns, occupied), "{text:?}");
            assert!(!exceeds_screen(text, columns, occupied + 1), "{text:?}");
        }
        assert!(!exceeds_screen("", 1, 1));
        assert!(!exceeds_screen("x\n", 0, 1));
        assert!(!exceeds_screen("x\n", 1, 0));
    }

    #[test]
    fn splits_literal_arguments_without_shell_expansion() {
        assert_eq!(
            parse_command(r#""C:\Program Files\less.exe" -R 'a b' "" $HOME"#).unwrap(),
            [r"C:\Program Files\less.exe", "-R", "a b", "", "$HOME"]
        );
        assert!(parse_command("less '").is_none());
        assert!(parse_command("''").is_none());
    }
}
