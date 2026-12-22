use std::{cell::Cell, collections::HashSet, fmt};

use inquire::ui::{RenderConfig, Styled};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{CliResult, Diagnostic, Invocation, failure, git, list, nav, stack, terminal, warning};

enum Selection<'a> {
    Trunk,
    Named(&'a str),
    Picker { is_stack: bool },
}

pub(super) fn run(args: &[String], invocation: &Invocation) -> CliResult<()> {
    let selection = match args {
        [] => Selection::Picker { is_stack: false },
        [flag] if flag == "--stack" => Selection::Picker { is_stack: true },
        [flag] if matches!(flag.as_str(), "--trunk" | "-t") => Selection::Trunk,
        [name] if !name.starts_with('-') && !name.is_empty() => Selection::Named(name),
        [separator, name] if separator == "--" && !name.is_empty() => Selection::Named(name),
        _ => {
            return Err(Diagnostic::usage(
                "bs switch [--stack | --trunk | -t | [--] <branch>]",
            ));
        }
    };
    git::require_supported_version()?;
    let (path, bytes, state) = nav::read_metadata()?;
    let inventory = stack::inventory(&state)?;
    let current = nav::read_current_branch()?;
    let target = match selection {
        Selection::Trunk => state.trunk,
        Selection::Named(name) => {
            let reference = format!("refs/heads/{name}");
            if !inventory.tips.contains_key(&reference) {
                if inventory.missing.contains(&reference) {
                    return Err(missing_branch(&reference));
                }
                return Err(warning(format!(
                    "`{}` is not a tracked branch or trunk",
                    nav::escape_ref_name(&reference)
                ))
                .inspect("bs ls"));
            }
            reference
        }
        Selection::Picker { is_stack } => {
            let common = path.parent().expect("metadata has a parent directory");
            let original = match inventory.tips.get(&current) {
                Some(tip) => Some(tip.clone()),
                None => git::lookup_local(common, &current)?,
            };
            let selected = choose_branch(&state, &inventory, &current, is_stack, invocation)?;
            nav::revalidate_selection(&path, &bytes, &current)?;
            if git::lookup_local(common, &current)? != original {
                return Err(warning("current branch changed during selection"));
            }
            if selected != current && git::lookup_local(common, selected)?.is_none() {
                return Err(missing_branch(selected));
            }
            selected.to_owned()
        }
    };
    if target == current {
        invocation.status(format_args!("already on {}", nav::escape_ref_name(&target)));
        return Ok(());
    }
    nav::switch_to_branch(&target, invocation)
}

fn missing_branch(reference: &str) -> Diagnostic {
    warning(format!(
        "missing local branch `{}`",
        nav::escape_ref_name(reference)
    ))
    .inspect("bs ls")
}

fn choose_branch<'a>(
    state: &'a stack::StackState,
    inventory: &stack::Inventory,
    current: &str,
    is_stack: bool,
    invocation: &Invocation,
) -> CliResult<&'a str> {
    let mut rows = state.leaf_first();
    if is_stack && current != state.trunk {
        let line: HashSet<_> = state
            .relative(current)
            .into_iter()
            .map(|edge| &edge.child)
            .collect();
        if line.is_empty() {
            return Err(warning("--stack requires a tracked branch or trunk")
                .text("; use ")
                .command("bs switch")
                .text(" to see all branches"));
        }
        rows.retain(|edge| line.contains(&edge.child));
    }
    if !invocation.is_interactive() {
        return Err(warning("branch selection requires an interactive terminal")
            .text("; use ")
            .command("bs switch <branch>")
            .text(" or ")
            .command("bs switch --trunk")
            .inspect("bs ls"));
    }

    pick(
        &state.trunk,
        rows,
        inventory,
        current,
        Picker::Switch,
        invocation,
    )
}

pub(super) enum Picker {
    Switch,
    Move,
}

pub(super) fn pick<'a>(
    trunk: &'a str,
    rows: Vec<&'a stack::Edge>,
    inventory: &stack::Inventory,
    current: &str,
    picker: Picker,
    invocation: &Invocation,
) -> CliResult<&'a str> {
    let (action, prompt) = match picker {
        Picker::Move => ("Move", "Choose a branch as destination"),
        Picker::Switch => ("Switch", "Choose a branch"),
    };
    let graph = list::layout_graph(trunk, rows, inventory, Some(current), |edge, child| {
        matches!(picker, Picker::Switch) && matches!(stack::is_stale(edge, child), Ok(false))
    });
    let color = terminal::prompt_color(invocation.stderr());
    let is_filtered = Cell::new(false);
    let choices: Vec<_> = graph
        .into_iter()
        .filter(|row| !row.is_missing())
        .map(|row| Choice {
            name: nav::escape_ref_name(row.branch),
            row,
            color,
            is_filtered: &is_filtered,
        })
        .collect();
    let cursor = choices
        .iter()
        .position(|choice| choice.row.branch == current)
        .unwrap_or(choices.len() - 1);
    let page_size = get_page_size(&choices, prompt);
    let selected = inquire::Select::new(prompt, choices)
        .with_render_config(picker_config(color))
        .with_page_size(page_size)
        .with_starting_cursor(cursor)
        .with_formatter(&|choice| choice.value.name.clone())
        .with_scorer(&|query, choice, _, index| {
            is_filtered.set(!query.is_empty());
            let name = list::get_short_branch_name(choice.row.branch);
            inquire::Select::DEFAULT_SCORER(query, choice, name, index)
        })
        .prompt()
        .map_err(|error| match error {
            inquire::InquireError::OperationCanceled => {
                // Inquire replaces the menu with "? Choose a branch " and a newline.
                if terminal::supports_ansi(std::io::stderr())
                    && terminal::stderr_size().is_some_and(|(width, height)| {
                        height >= 4 && usize::from(width) > prompt.len() + 3
                    })
                {
                    eprint!("\x1b[1A\r\x1b[2K");
                }
                Diagnostic::cancelled(action)
            }
            inquire::InquireError::OperationInterrupted => {
                eprintln!();
                Diagnostic::cancelled(action)
            }
            error => failure("could not select a branch").detail(error),
        })?;
    Ok(selected.row.branch)
}

fn get_page_size(choices: &[Choice<'_, '_>], prompt: &str) -> usize {
    let Some((width, height)) = terminal::stderr_size().filter(|&(w, h)| w > 0 && h > 0) else {
        return 10;
    };
    let width = usize::from(width);
    // Allow for "? … " plus cursor, bracketed help and Inquire's final newline.
    let prompt_rows = (prompt.width() + 4).div_ceil(width);
    let help_rows = inquire::Select::<&str>::DEFAULT_HELP_MESSAGE
        .map_or(0, |help| (help.width() + 2).div_ceil(width));
    let mut available = usize::from(height).saturating_sub(prompt_rows + help_rows + 1);
    // Inquire uses one page size even when fuzzy search reorders the choices.
    let mut heights: Vec<_> = choices
        .iter()
        .map(|choice| choice.get_height(width))
        .collect();
    heights.sort_unstable();
    let mut count = 0;
    for rows in heights.into_iter().rev().take(10) {
        if rows > available {
            break;
        }
        available -= rows;
        count += 1;
    }
    count.max(1)
}

struct Choice<'a, 'prompt> {
    row: list::GraphRow<'a>,
    name: String,
    color: terminal::Color,
    is_filtered: &'prompt Cell<bool>,
}

impl Choice<'_, '_> {
    fn get_height(&self, width: usize) -> usize {
        let line = self.row.render(terminal::Color(false), &self.name, false);
        let mut rows = 1;
        let mut column = 0;
        for grapheme in "❯ ".graphemes(true).chain(line.graphemes(true)) {
            let cells = grapheme.width();
            if column + cells > width {
                rows += 1;
                column = 0;
            }
            column += cells;
        }
        rows
    }
}

impl fmt::Display for Choice<'_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            &self
                .row
                .render(self.color, &self.name, self.is_filtered.get()),
        )
    }
}

fn picker_config(color: terminal::Color) -> RenderConfig<'static> {
    color
        .picker_config()
        .with_selected_option(None)
        .with_scroll_up_prefix(color.picker_prefix("↑"))
        .with_scroll_down_prefix(color.picker_prefix("↓"))
        .with_canceled_prompt_indicator(Styled::new(""))
}
