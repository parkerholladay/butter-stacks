use std::io::IsTerminal;

use crate::{CliResult, Diagnostic};
use inquire::ui::{Attributes, RenderConfig, Styled};

pub(crate) mod logo;

pub(crate) fn handle_prompt<T>(
    result: Result<T, inquire::InquireError>,
    action: &str,
    on_error: impl FnOnce(inquire::InquireError) -> Diagnostic,
) -> CliResult<T> {
    result.map_err(|error| match error {
        inquire::InquireError::OperationCanceled => Diagnostic::cancelled(action),
        inquire::InquireError::OperationInterrupted => {
            // Inquire leaves the cursor in the input on interrupt.
            eprintln!();
            Diagnostic::cancelled(action)
        }
        error => on_error(error),
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Color(pub bool);

impl Color {
    pub fn paint(self, code: &str, text: &str) -> String {
        if self.0 {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_owned()
        }
    }

    pub fn bold(self, text: &str) -> String {
        self.paint("1", text)
    }

    pub fn yellow(self, text: &str) -> String {
        self.paint("33", text)
    }

    pub fn picker_prefix(self, symbol: &'static str) -> Styled<&'static str> {
        let styled = Styled::new(symbol);
        if self.0 {
            styled
                .with_fg(inquire::ui::Color::LightCyan)
                .with_attr(Attributes::BOLD)
        } else {
            styled
        }
    }

    pub fn picker_config(self) -> RenderConfig<'static> {
        let config = if self.0 {
            RenderConfig::default_colored()
        } else {
            RenderConfig::empty()
        };
        config
            .with_highlighted_option_prefix(self.picker_prefix("❯"))
            .with_canceled_prompt_indicator(Styled::new(""))
    }
}

pub(crate) fn supports_ansi(stream: impl IsTerminal) -> bool {
    let is_color_terminal = stream.is_terminal()
        && std::env::var("TERM").is_ok_and(|term| !term.is_empty() && term != "dumb");

    #[cfg(windows)]
    {
        is_color_terminal && crossterm::ansi_support::supports_ansi()
    }

    #[cfg(not(windows))]
    {
        is_color_terminal
    }
}

fn supports_color(stream: impl IsTerminal) -> bool {
    supports_ansi(stream) && std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty())
}

pub(crate) fn stderr_size() -> Option<(u16, u16)> {
    #[cfg(unix)]
    return terminal_size(std::io::stderr());
    #[cfg(not(unix))]
    stdout_size()
}

#[cfg(unix)]
fn terminal_size(stream: impl std::os::fd::AsFd) -> Option<(u16, u16)> {
    let size = rustix::termios::tcgetwinsize(stream).ok()?;
    Some((size.ws_col, size.ws_row))
}

pub(crate) fn stdout_size() -> Option<(u16, u16)> {
    #[cfg(unix)]
    {
        terminal_size(std::io::stdout())
    }
    #[cfg(windows)]
    {
        crossterm::terminal::size().ok()
    }
    #[cfg(not(any(unix, windows)))]
    None
}

pub(crate) fn prompt_color(color: Color) -> Color {
    Color(color.0 && std::env::var_os("NO_COLOR").is_none())
}

impl crate::Invocation {
    pub fn stdout(&self) -> Color {
        Color(!self.no_color && supports_color(std::io::stdout()))
    }

    pub fn stderr(&self) -> Color {
        Color(!self.no_color && supports_color(std::io::stderr()))
    }

    pub fn is_interactive(&self) -> bool {
        !self.no_interactive && std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
    }

    pub fn select<'a, T: std::fmt::Display>(
        &self,
        prompt: &'a str,
        choices: Vec<T>,
    ) -> inquire::Select<'a, T> {
        inquire::Select::new(prompt, choices)
            .with_render_config(prompt_color(self.stderr()).picker_config())
    }

    pub fn text<'a>(&self, prompt: &'a str) -> inquire::Text<'a, 'a> {
        inquire::Text::new(prompt).with_render_config(prompt_color(self.stderr()).picker_config())
    }
}
