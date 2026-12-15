use std::io::IsTerminal;

pub(super) fn supports_color() -> bool {
    let is_color_terminal = std::io::stdout().is_terminal()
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
