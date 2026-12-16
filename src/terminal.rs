use std::io::IsTerminal;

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
}

fn supports_color(stream: impl IsTerminal) -> bool {
    let is_color_terminal = stream.is_terminal()
        && !std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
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
