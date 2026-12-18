use super::Fixture;
use std::process::{Command, Output};

#[derive(Clone, Copy)]
pub(crate) enum Terminal {
    Stdout(u16),
    Stderr,
}

pub(crate) fn expected_problem(code: u8, reason: &str) -> String {
    format!("\x1b[{code}mbs:\x1b[0m \x1b[{code}m{reason}\x1b[0m")
}

pub(crate) fn strip_color(text: &str) -> String {
    [
        "0", "1", "31", "32", "33", "34", "35", "36", "1;32", "1;33", "1;34", "1;35", "1;36",
    ]
    .iter()
    .fold(text.to_owned(), |s, code| {
        s.replace(&format!("\x1b[{code}m"), "")
    })
}

impl Fixture {
    pub(crate) fn terminal_env(&self, program: &str) -> Command {
        self.command(program, &self.root.join("repo"))
    }

    pub(crate) fn terminal_command(&self, terminal: Option<Terminal>) -> Command {
        let mut cmd = if let Some(terminal) = terminal {
            let (width, stream) = match terminal {
                Terminal::Stdout(width) => (width, "stdout"),
                Terminal::Stderr => (120, "stderr"),
            };
            let mut python = self.terminal_env("python3");
            python
                .args([
                    "-c",
                    r#"
import errno, fcntl, os, select, struct, subprocess, sys, termios, time, tty
master, slave = os.openpty()
tty.setraw(slave)
fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 24, int(sys.argv[1]), 0, 0))
stream = sys.argv[2]
child = subprocess.Popen(sys.argv[3:], **{stream: slave})
os.close(slave)
try:
    end = time.monotonic() + 15
    while select.select([master], [], [], max(0, end - time.monotonic()))[0]:
        data = os.read(master, 4096)
        if not data:
            break
        getattr(sys, stream).buffer.write(data)
    else:
        child.kill()
        child.wait()
        raise TimeoutError()
except OSError as error:
    if error.errno != errno.EIO:
        raise
sys.exit(child.wait(timeout=2))
"#,
                ])
                .arg(width.to_string())
                .arg(stream)
                .arg(env!("CARGO_BIN_EXE_bs"));
            python
        } else {
            self.terminal_env(env!("CARGO_BIN_EXE_bs"))
        };
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        cmd
    }

    pub(crate) fn terminal_error(&self, args: &[&str]) -> String {
        self.terminal(Terminal::Stderr, args, false)
    }

    pub(crate) fn assert_color_parity(
        &self,
        stream: Terminal,
        args: &[&str],
        success: bool,
    ) -> (String, String) {
        let styled = self.terminal(stream, args, success);
        let plain = self.terminal(stream, &[args, &["--no-color"]].concat(), success);
        assert_eq!(strip_color(&styled), plain, "{args:?}");
        (styled, plain)
    }

    pub(crate) fn terminal_output(&self, stream: Terminal, args: &[&str]) -> Output {
        self.run_command(
            self.terminal_command(Some(stream))
                .env("TERM", "xterm")
                .args(args),
        )
    }

    pub(crate) fn terminal(&self, stream: Terminal, args: &[&str], success: bool) -> String {
        let out = self.terminal_output(stream, args);
        assert_eq!(
            out.status.code(),
            Some(i32::from(!success)),
            "{args:?}: {out:?}"
        );
        String::from_utf8(match stream {
            Terminal::Stdout(_) => out.stdout,
            Terminal::Stderr => out.stderr,
        })
        .unwrap()
    }
}
