use super::Layer;
use crate::terminal::Color;
use std::io::{self, IsTerminal};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

enum Label {
    Url,
    Number,
    Link,
}

pub(super) struct Output {
    width: usize,
    label: Label,
    color: Color,
}

impl Output {
    pub(super) fn plain() -> Self {
        Self {
            width: usize::MAX,
            label: Label::Url,
            color: Color(false),
        }
    }

    pub(super) fn stdout(preview: bool, color: Color) -> Self {
        if !io::stdout().is_terminal() {
            return Self {
                width: usize::MAX,
                label: if preview { Label::Number } else { Label::Url },
                color,
            };
        }
        let links = std::env::var("TERM").as_deref() != Ok("dumb")
            && supports_hyperlinks::supports_hyperlinks();
        Self {
            width: terminal_width()
                .filter(|&cols| cols > 0)
                .map_or(usize::MAX, usize::from),
            label: if links { Label::Link } else { Label::Number },
            color,
        }
    }

    pub(super) fn header(&self, remote: &str) -> String {
        let full = "Dry run (no writes)";
        let detail = format!(": push to {remote}, set upstream and cache PRs");
        if full.width() + detail.width() <= self.width {
            return format!("{}{detail}", self.color.bold(full));
        }
        let prefix = "Dry run: ";
        if self.width <= prefix.len() {
            return self.color.bold("Dry run");
        }
        format!(
            "{}: {}",
            self.color.bold("Dry run"),
            shorten(remote, self.width - prefix.len())
        )
    }

    pub(super) fn result(&self, layer: &Layer<'_>, repo: &str, number: Option<u64>) -> String {
        let status = layer.action.status();
        let unknown = "head unknown";
        let mut budget = self
            .width
            .saturating_sub(": ()".len() + status.unwrap_or(unknown).width());
        let pr = match number {
            None => String::new(),
            Some(number) => {
                let label = format!("#{number}");
                budget = budget.saturating_sub(1 + label.width());
                let url = || format!("https://github.com/{repo}/pull/{number}");
                match self.label {
                    Label::Url => format!(" {}", url()),
                    Label::Number => format!(" {label}"),
                    Label::Link => format!(" \x1b]8;;{}\x1b\\{label}\x1b]8;;\x1b\\", url()),
                }
            }
        };
        let status = status.map_or_else(|| self.color.yellow(unknown), str::to_owned);
        format!("{}:{pr} ({status})", shorten(layer.head, budget))
    }
}

#[cfg(unix)]
fn terminal_width() -> Option<u16> {
    Some(rustix::termios::tcgetwinsize(io::stdout()).ok()?.ws_col)
}

#[cfg(windows)]
fn terminal_width() -> Option<u16> {
    Some(crossterm::terminal::size().ok()?.0)
}

#[cfg(not(any(unix, windows)))]
fn terminal_width() -> Option<u16> {
    None
}

fn shorten(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.into();
    }
    let mut remaining = width.saturating_sub(1);
    let mut prefix = String::new();
    let mut suffix = text.len();
    let mut parts = text.graphemes(true);
    let mut left = 0;
    let mut right = 0;
    while remaining > 0 {
        let from_start = left <= right;
        let part = if from_start {
            parts.next()
        } else {
            parts.next_back()
        };
        let Some(part) = part else { break };
        let cells = part.width();
        if cells > remaining {
            break;
        }
        remaining -= cells;
        if from_start {
            prefix.push_str(part);
            left += cells;
        } else {
            suffix -= part.len();
            right += cells;
        }
    }
    format!("{prefix}…{}", &text[suffix..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_only_over_budget_and_preserves_graphemes() {
        assert_eq!(shorten("界abc界", 7), "界abc界");
        assert_eq!(shorten("界abc界", 6), "界a…界");
        assert_eq!(shorten("a👩‍💻bcd", 4), "a…d");
        assert_eq!(shorten("abcdef", 1), "…");
    }

    #[test]
    fn keeps_dry_run_identifiable_when_the_remote_wont_fit() {
        let output = Output {
            width: 14,
            label: Label::Number,
            color: Color(false),
        };
        assert_eq!(output.header("origin"), "Dry run: or…in");
        assert_eq!(Output { width: 7, ..output }.header("origin"), "Dry run");
    }
}
