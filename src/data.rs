use crate::{
    CliResult, Diagnostic, git,
    list::{self, get_short_branch_name},
    nav,
    stack::{self, Edge, StackState},
    warning,
};

pub(super) fn parse_args<'a>(command: &str, args: &'a [String]) -> CliResult<Option<&'a str>> {
    match args {
        [] => Ok(None),
        _ if command == "trunk" => Err(Diagnostic::usage("bs trunk")),
        [flag, name]
            if matches!(flag.as_str(), "-b" | "--branch")
                && !name.is_empty()
                && !name.starts_with('-') =>
        {
            Ok(Some(name))
        }
        _ => Err(Diagnostic::usage(format!(
            "bs {command} [-b|--branch <branch>]"
        ))),
    }
}

struct Relationships<'a> {
    edge: Option<&'a Edge>,
    children: Vec<&'a str>,
}

fn resolve_relationships<'a>(state: &'a StackState, target: &str) -> CliResult<Relationships<'a>> {
    let edge = state.edges.iter().find(|edge| edge.child == target);
    if edge.is_none() && target != state.trunk {
        return Err(warning("branch is not tracked").inspect("bs ls"));
    }
    let children = state
        .children(target)
        .into_iter()
        .map(|edge| edge.child.as_str())
        .collect();
    Ok(Relationships { edge, children })
}

pub(super) fn run(command: &str, args: &[String], invocation: &crate::Invocation) -> CliResult<()> {
    let selected = parse_args(command, args)?;
    git::require_supported_version()?;
    let (_, _, state) = nav::read_metadata()?;
    if command != "info" {
        stack::validate_graph(&state)?;
    }
    if command == "trunk" {
        return print_names(&[&state.trunk]);
    }
    let target = match selected {
        Some(name) => format!("refs/heads/{name}"),
        None => nav::read_current_branch().map_err(|error| {
            error
                .text(". To inspect without switching, run ")
                .command(format!("bs {command} -b <branch>"))
        })?,
    };
    let links = resolve_relationships(&state, &target)?;
    if command == "info" {
        let report = render_info(&state, &target, links)?;
        crate::pager::write_report(invocation, &report);
        return Ok(());
    }
    if selected.is_some() {
        git::validate_saved_reference(&target)?;
    }
    if command == "parent" {
        return print_names(links.edge.map(|edge| edge.parent.as_str()).as_slice());
    }
    print_names(&links.children)
}

fn print_names(names: &[&str]) -> CliResult<()> {
    for name in names {
        git::validate_saved_reference(name)?;
    }
    for name in names {
        println!("{}", get_short_branch_name(name));
    }
    Ok(())
}

fn render_info(state: &StackState, target: &str, links: Relationships<'_>) -> CliResult<String> {
    let inventory = stack::inventory(state)?;
    let (parent, hint, commits) = if let Some(edge) = links.edge {
        let child = inventory
            .tips
            .get(target)
            .ok_or_else(|| stack::missing_branch(target))?;
        if inventory.blockers.contains(&edge.child) {
            return Err(warning("missing local ancestor").inspect("bs ls"));
        }
        if stack::is_stale(edge, child)? {
            return Err(stack::stale_cutoff(target).inspect("bs ls"));
        }
        let hint = if inventory.tips[&edge.parent].oid == edge.cutoff {
            "no"
        } else {
            "yes"
        };
        let mut details = String::new();
        for (oid, subject) in list::get_branch_commits(&edge.cutoff, target)? {
            details.push_str("\n  ");
            details.push_str(&list::format_commit_detail(&oid, &subject));
        }
        if details.is_empty() {
            details.push_str(" (none)");
        }
        (get_short_branch_name(&edge.parent), hint, details)
    } else {
        ("(none)", "not applicable", " not applicable".to_owned())
    };
    let children = if links.children.is_empty() {
        "(none)".to_owned()
    } else {
        links
            .children
            .into_iter()
            .map(get_short_branch_name)
            .collect::<Vec<_>>()
            .join(", ")
    };
    Ok(format!(
        "Branch: {}\nTrunk: {}\nParent: {parent}\nChildren: {children}\nNeeds restack: {hint}\nCommits:{commits}\n",
        get_short_branch_name(target),
        get_short_branch_name(&state.trunk)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_only_saved_neighbors_and_distinguishes_trunk_from_unknown() {
        let state = StackState {
            trunk: "main".into(),
            edges: [("a", "main"), ("b", "a"), ("c", "a"), ("d", "b")]
                .map(|(child, parent)| Edge {
                    child: child.into(),
                    parent: parent.into(),
                    cutoff: "same".into(),
                })
                .into(),
        };

        let links = resolve_relationships(&state, "a").unwrap();

        assert_eq!(links.edge.unwrap().parent, "main");
        assert_eq!(links.children, ["b", "c"]);
        assert!(
            resolve_relationships(&state, "main")
                .unwrap()
                .edge
                .is_none()
        );
        assert!(resolve_relationships(&state, "other").is_err());
    }
}
