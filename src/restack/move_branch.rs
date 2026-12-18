use std::collections::{HashMap, HashSet, hash_map::Entry};

use super::{Result, git, nav, reorder, stack, warning};
use crate::{Diagnostic, Invocation, switch};

#[derive(Default)]
pub(crate) struct Options<'a> {
    pub source: Option<&'a str>,
    pub destination: Option<&'a str>,
    pub dry_run: bool,
}

pub(crate) fn parse_args(args: &[String]) -> Result<Options<'_>> {
    let usage = || Diagnostic::usage("bs move [<destination>] [-s|--source <branch>] [--dry-run]");
    let mut options = Options::default();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "--dry-run" if !options.dry_run => options.dry_run = true,
            "-s" | "--source" if options.source.is_none() => {
                let name = args.next().ok_or_else(usage)?;
                if name.is_empty() || name.starts_with('-') {
                    return Err(usage());
                }
                options.source = Some(name);
            }
            "--" if options.destination.is_none() && args.len() == 1 => {
                options.destination =
                    Some(args.next().filter(|s| !s.is_empty()).ok_or_else(usage)?);
            }
            name if !name.is_empty() && !name.starts_with('-') && options.destination.is_none() => {
                options.destination = Some(name);
            }
            _ => return Err(usage()),
        }
    }
    Ok(options)
}

pub(super) fn include_return_branch(
    tips: &mut HashMap<String, git::BranchTip>,
    start: &str,
) -> Result<()> {
    nav::check_switch_name(start)?;
    if let Entry::Vacant(entry) = tips.entry(start.to_owned()) {
        let (common, _) = stack::get_state_paths()?;
        entry.insert(
            git::lookup_local(&common, start)?
                .ok_or_else(|| warning("missing local return branch").inspect("git branch"))?,
        );
    }
    Ok(())
}

pub(crate) fn run(args: &[String], invocation: &mut Invocation) -> Result<()> {
    let options = parse_args(args)?;
    git::require_supported_version()?;
    let (_, _, state) = nav::read_metadata()?;
    let start = nav::read_current_branch()?;
    let mut inventory = stack::inventory(&state)?;
    let source = options.source.map(|name| format!("refs/heads/{name}"));
    let source = source.as_deref().unwrap_or(&start);
    let moved: HashSet<_> = state
        .subtree(source)
        .into_iter()
        .map(|e| &e.child)
        .collect();
    if moved.is_empty() {
        return Err(warning("move requires a tracked non-trunk source")
            .text("; specify ")
            .command("bs move --source <branch> <destination>")
            .inspect("bs ls"));
    }
    include_return_branch(&mut inventory.tips, &start)?;
    let destination = if let Some(name) = options.destination {
        let target = format!("refs/heads/{name}");
        if moved.contains(&target) {
            return Err(warning("cannot move onto the source or its descendants").inspect("bs ls"));
        }
        if target != state.trunk && !state.edges.iter().any(|edge| edge.child == target) {
            return Err(
                warning("destination must be trunk or a tracked local branch").inspect("bs ls"),
            );
        }
        target
    } else {
        if !invocation.is_interactive() {
            return Err(
                warning("destination selection requires an interactive terminal")
                    .text("; use ")
                    .command("bs move <destination> [-s <branch>]")
                    .inspect("bs ls"),
            );
        }
        let mut rows = state.leaf_first();
        rows.retain(|edge| !moved.contains(&edge.child));
        switch::pick(
            &state.trunk,
            rows,
            &inventory,
            &start,
            switch::Picker::Move,
            invocation,
        )?
        .to_owned()
    };
    let inspection = stack::inspect_inventory(&state, inventory)?;
    reorder::reparent(
        &state,
        inspection,
        &start,
        source,
        reorder::Change::Move(&destination),
        options.dry_run,
        invocation,
    )
}

#[cfg(test)]
mod tests {
    use super::parse_args;

    #[test]
    fn parses_optional_source_and_destination_in_either_order() {
        for (input, source, destination, dry_run) in [
            ("", None, None, false),
            ("--dry-run", None, None, true),
            ("main", None, Some("main"), false),
            ("--source api", Some("api"), None, false),
            ("-s api main --dry-run", Some("api"), Some("main"), true),
            ("main --source api", Some("api"), Some("main"), false),
            (
                "--dry-run -s api -- --source",
                Some("api"),
                Some("--source"),
                true,
            ),
            ("-- --dry-run", None, Some("--dry-run"), false),
        ] {
            let args = input
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();

            let options = parse_args(&args).unwrap();

            assert_eq!(options.source, source, "{input}");
            assert_eq!(options.destination, destination, "{input}");
            assert_eq!(options.dry_run, dry_run, "{input}");
        }
    }

    #[test]
    fn rejects_incomplete_empty_and_ambiguous_move_arguments() {
        for words in [
            &["-s"][..],
            &["--source", "--quiet"],
            &["-s", ""],
            &["-s", "x", "--source", "y"],
            &["a", "b"],
            &["--dry-run", "--dry-run"],
            &["--stack", "a"],
            &["--"],
            &["--", "a", "b"],
            &["a", "--", "b"],
            &["--", ""],
            &[""],
        ] {
            let args = words.iter().copied().map(String::from).collect::<Vec<_>>();

            assert!(parse_args(&args).is_err(), "{words:?}");
        }
    }
}
