use std::fmt::Display;

use crate::terminal::Color;

pub(crate) type CliResult<T> = Result<T, Diagnostic>;

#[derive(Clone, Copy, Debug)]
enum Style {
    PromptCancellation,
    Warning,
    Failure,
    Suggestion,
    Reference,
    Plain,
}

impl Style {
    fn render(self, color: Color, text: String) -> String {
        if !color.0 {
            return text;
        }
        match self {
            Self::Warning | Self::PromptCancellation => color.yellow(&text),
            Self::Failure => color.paint("31", &text),
            Self::Suggestion => color.paint("36", &text),
            Self::Reference => color.bold(&text),
            Self::Plain => text,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Diagnostic {
    severity: Style,
    spans: Vec<(Style, String)>,
}

pub(crate) fn warning(reason: impl Into<String>) -> Diagnostic {
    Diagnostic::new(Style::Warning, reason)
}

pub(crate) fn failure(reason: impl Into<String>) -> Diagnostic {
    Diagnostic::new(Style::Failure, reason)
}

impl Diagnostic {
    pub fn cancelled(action: &str) -> Self {
        Self::new(Style::PromptCancellation, format!("✖ {action} cancelled"))
    }

    pub fn advice(text: impl Into<String>) -> Self {
        warning("").text(text)
    }

    pub fn failed_command(command: impl Into<String>) -> Self {
        failure("").reference(command).text(" ").problem("failed")
    }

    fn new(severity: Style, reason: impl Into<String>) -> Self {
        Self {
            severity,
            spans: Vec::new(),
        }
        .push(severity, reason)
    }

    fn push(mut self, style: Style, text: impl Into<String>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.spans.push((style, text));
        }
        self
    }

    pub fn text(self, text: impl Into<String>) -> Self {
        self.push(Style::Plain, text)
    }

    pub fn detail(self, detail: impl Display) -> Self {
        self.text(format!(": {detail}"))
    }

    pub fn stderr(self, bytes: &[u8]) -> Self {
        self.detail(String::from_utf8_lossy(bytes).trim())
    }

    pub fn github_access(self, stderr: &[u8]) -> Self {
        self.text("; check ")
            .command("gh auth status")
            .text(" and repository access")
            .stderr(stderr)
    }

    pub fn problem(self, reason: impl Into<String>) -> Self {
        let severity = self.severity;
        self.push(severity, reason)
    }

    pub fn suggest(self, command: impl Into<String>) -> Self {
        self.push(Style::Suggestion, command)
    }

    pub fn command(self, command: impl Into<String>) -> Self {
        self.text("`").suggest(command).text("`")
    }

    pub fn inspect(self, command: &str) -> Self {
        self.text("; inspect ").command(command)
    }

    pub fn outside_checkout(command: &str) -> Self {
        warning("not inside a Git working tree")
            .text("; run ")
            .command(command)
            .text(" from a checkout")
    }

    pub fn unknown_command() -> Self {
        warning("unknown command")
            .text("; run ")
            .command("bs --help")
            .text(" for usage")
    }

    pub fn reference(self, command: impl Into<String>) -> Self {
        self.push(Style::Reference, command)
    }

    pub fn usage(syntax: impl Into<String>) -> Self {
        warning("Usage:").text(" ").reference(syntax)
    }

    pub fn noninteractive_usage(syntax: &str) -> Self {
        warning("usage:")
            .text(" ")
            .reference(syntax)
            .text(" (interactive selection requires a terminal)")
    }

    pub fn append(mut self, other: Self) -> Self {
        self.spans.extend(other.spans);
        self
    }

    pub fn context(mut self, text: impl Into<String>) -> Self {
        self.spans.insert(0, (Style::Plain, text.into()));
        self
    }

    pub fn with_details(&self, heading: &str, details: String) -> Self {
        Self::new(self.severity, heading).text(details)
    }

    pub fn render(self, color: Color) -> String {
        self.spans
            .into_iter()
            .map(|(style, text)| style.render(color, text))
            .collect()
    }

    pub fn report(self, color: Color) -> String {
        if matches!(self.severity, Style::PromptCancellation) {
            return self.render(crate::terminal::prompt_color(color));
        }
        let prefix = self.severity.render(color, "bs:".into());
        format!("{prefix} {}", self.render(color))
    }
}

impl From<inquire::InquireError> for Diagnostic {
    fn from(error: inquire::InquireError) -> Self {
        match error {
            inquire::InquireError::OperationCanceled
            | inquire::InquireError::OperationInterrupted => warning(error.to_string()),
            _ => failure(error.to_string()),
        }
    }
}

impl From<String> for Diagnostic {
    fn from(reason: String) -> Self {
        failure(reason)
    }
}

impl From<&str> for Diagnostic {
    fn from(reason: &str) -> Self {
        failure(reason)
    }
}

impl Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (_, text) in &self.spans {
            f.write_str(text)?;
        }
        Ok(())
    }
}
