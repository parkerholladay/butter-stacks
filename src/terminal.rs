use std::io::IsTerminal;

use inquire::ui::{Attributes, RenderConfig, Styled};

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
        config.with_highlighted_option_prefix(self.picker_prefix("❯"))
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
    {
        let size = rustix::termios::tcgetwinsize(std::io::stderr()).ok()?;
        Some((size.ws_col, size.ws_row))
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
        let selector = inquire::Select::new(prompt, choices);
        if self.no_color {
            selector.with_render_config(inquire::ui::RenderConfig::empty())
        } else {
            selector
        }
    }
}
