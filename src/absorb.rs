use std::{collections::BTreeMap, fs, path::PathBuf};

use crate::{
    CliResult as Result, Diagnostic, Invocation,
    create::{self, CheckoutPreview, StageSelection},
    failure, git, modify, nav, restack,
    stack::{self, Edge, Inspection, StackState},
    terminal, warning,
};

mod edits;
mod publish;
mod replay;

#[derive(Default)]
pub(crate) struct Options {
    pub(crate) stage_all: bool,
    pub(crate) stage_update: bool,
    pub(crate) force: bool,
    pub(crate) dry_run: bool,
}

pub(crate) fn parse_args(args: &[String]) -> Result<Options> {
    let usage = || Diagnostic::usage("bs absorb [-a|--all | -u|--update] [-f|--force] [--dry-run]");
    let mut options = Options::default();
    for arg in args {
        let flags = match arg.as_str() {
            "--all" => "a",
            "--update" => "u",
            "--force" => "f",
            "--dry-run" if !options.dry_run => {
                options.dry_run = true;
                continue;
            }
            _ => arg
                .strip_prefix('-')
                .filter(|s| !s.is_empty())
                .ok_or_else(usage)?,
        };
        for flag in flags.chars() {
            match flag {
                'a' if !options.stage_all && !options.stage_update => options.stage_all = true,
                'u' if !options.stage_all && !options.stage_update => options.stage_update = true,
                'f' if !options.force => options.force = true,
                _ => return Err(usage()),
            }
        }
    }
    Ok(options)
}

fn short(branch: &str) -> &str {
    branch.strip_prefix("refs/heads/").unwrap_or(branch)
}

struct Snapshot {
    common: PathBuf,
    file: PathBuf,
    metadata: Vec<u8>,
    state: StackState,
    inspection: Inspection,
    branch: String,
    index: create::IndexSnapshot,
}

struct Layer<'a> {
    edge: &'a Edge,
    base: String,
    commits: Vec<String>,
}

impl Snapshot {
    fn load() -> Result<Self> {
        if git::run_git(&["rev-parse", "--is-inside-work-tree"])?.trim() != "true" {
            return Err(Diagnostic::outside_checkout("bs absorb"));
        }
        let (common, file) = stack::get_state_paths()?;
        modify::check_operations(&common)?;
        restack::check_history_overlays(&common)?;
        let branch = nav::read_current_branch()?;
        let metadata = fs::read(&file).map_err(stack::read_error)?;
        let state = stack::parse_state(&metadata)?;
        let inspection = stack::inspect_state(&state)?;
        if branch == state.trunk {
            return Err(warning("cannot absorb on trunk").inspect("bs ls"));
        }
        if !inspection.tips.contains_key(&branch) {
            return Err(stack::untracked_branch());
        }
        Ok(Self {
            common,
            file,
            metadata,
            state,
            inspection,
            branch,
            index: create::snapshot_index()?,
        })
    }

    fn tip(&self, branch: &str) -> &str {
        &self.inspection.tips[branch].oid
    }

    fn check_refs(&self, edges: &[&Edge]) -> Result<()> {
        if nav::read_current_branch()? != self.branch {
            return Err(warning("current branch changed").inspect("git status"));
        }
        let direct = restack::direct_tips(&["refs/heads/"])?;
        restack::verify_tip(&self.inspection, &direct, &self.state.trunk)?;
        for edge in edges {
            restack::verify_tip(&self.inspection, &direct, &edge.child)?;
        }
        Ok(())
    }

    fn layer<'a>(&self, edge: &'a Edge, on_path: bool) -> Result<Layer<'a>> {
        if self.inspection.stale.contains(&edge.child) {
            return Err(stack::stale_cutoff(&edge.child));
        }
        let base = restack::fold::projected_cutoff(edge, &self.inspection, "absorbing")?;
        let tip = self.tip(&edge.child);
        let parent = self.tip(&edge.parent);
        if on_path
            && base != parent
            && (edge.parent != self.state.trunk || !git::is_ancestor(&base, parent)?)
        {
            return Err(warning(format!("{} needs restack", short(&edge.child)))
                .text("; run ")
                .command("bs restack"));
        }
        let log = git::run_git(&[
            "rev-list",
            "--reverse",
            "--parents",
            &format!("{base}..{tip}"),
            &format!("^{}", self.tip(&self.state.trunk)),
            "--",
        ])?;
        let mut commits = Vec::new();
        let mut previous = base.as_str();
        for row in log.lines() {
            let (oid, parents) = row.split_once(' ').ok_or("missing commit parent")?;
            if previous != parents {
                return Err(
                    warning(format!("non-linear history on {}", short(&edge.child)))
                        .inspect("git log --graph"),
                );
            }
            commits.push(oid.to_owned());
            previous = oid;
        }
        if previous != tip {
            return Err(warning(format!(
                "{} includes trunk work in its replay range",
                short(&edge.child)
            ))
            .inspect("bs ls --long"));
        }
        Ok(Layer {
            edge,
            base,
            commits,
        })
    }
}

#[derive(Default)]
struct Plan {
    tips: BTreeMap<String, String>,
    cutoffs: BTreeMap<String, String>,
    conflicts: Vec<(String, &'static str)>,
}

fn confirm(invocation: &Invocation) -> Result<()> {
    if !invocation.is_interactive() {
        return Err(warning("rewriting commits requires confirmation")
            .text("; preview with ")
            .command("bs absorb --dry-run")
            .text(" or use ")
            .command("bs absorb --force"));
    }
    let result = invocation
        .select("Rewrite these commits?", vec!["No", "Yes"])
        .prompt();
    if terminal::handle_prompt(result, "Absorb", |e| {
        failure("cannot confirm rewrite").detail(e)
    })? != "Yes"
    {
        return Err(Diagnostic::cancelled("Absorb"));
    }
    Ok(())
}

pub(super) fn run(args: &[String], invocation: &mut Invocation) -> Result<()> {
    let options = parse_args(args)?;
    git::require_supported_version()?;
    let snapshot = Snapshot::load()?;
    let path = snapshot.state.path(&snapshot.branch);
    snapshot.check_refs(&path)?;
    let layers = path
        .iter()
        .map(|edge| snapshot.layer(edge, true))
        .collect::<Result<Vec<_>>>()?;
    let tip = snapshot.tip(&snapshot.branch);
    let view = CheckoutPreview::for_tip(&snapshot.common, tip, invocation.stderr())?;
    let selection = create::select_staging(
        options.stage_all,
        options.stage_update,
        Some(&view),
        invocation,
    )?;
    let show =
        options.dry_run || !invocation.quiet || (!options.force && invocation.is_interactive());
    let color = invocation.stdout();
    if show {
        view.preview_staging(selection, tip, color)?;
        println!(
            "{}: commit hooks and the editor are not run. Live staging filters and ref updates cannot be guaranteed.",
            color.bold("Absorb plan")
        );
    } else if let Some(mode) = selection {
        view.stage_changes(mode)?;
    }
    let repo = &view.repo;
    let drivers = replay::Drivers::load()?;
    replay::isolate(repo, &layers)?;
    let staged = replay::read_text(repo, &["write-tree"])?;
    let edits = edits::match_edits(
        repo,
        &drivers,
        &layers,
        &staged,
        tip,
        matches!(selection, Some(StageSelection::All)),
        show,
    )?;
    let Some(first) = edits.first_layer(&layers) else {
        invocation.status("Nothing to absorb. No changes made.");
        return Ok(());
    };
    let affected = snapshot.state.subtree(&layers[first].edge.child);
    restack::fold::check_worktrees(&snapshot.common, &affected)?;
    snapshot.check_refs(&affected)?;
    let plan = replay::build(
        repo,
        &drivers,
        &snapshot,
        &layers[first..],
        &affected,
        edits,
        show.then_some(color),
    )?;
    for (branch, reason) in &plan.conflicts {
        eprintln!(
            "{}",
            warning(format!("{reason} on {}", short(branch)))
                .text("; skipping this branch and its descendants. After rewriting, run ")
                .command(format!("git switch {}", nav::bash_quote(short(branch))))
                .text(" then ")
                .command("bs restack")
                .report(invocation.stderr())
        );
    }
    if options.dry_run {
        return Ok(());
    }
    if !options.force {
        confirm(invocation)?;
    }
    plan.publish(&snapshot, &affected, repo, selection, &staged, invocation)?;
    invocation.status(format!(
        "Absorbed changes across {} branch(es).",
        plan.tips.len()
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicate_unsupported_and_conflicting_flags() {
        for args in [
            "-au",
            "-ff",
            "-a --all",
            "--force -f",
            "--dry-run --dry-run",
            "-p",
            "--no-verify",
            "file",
            "-",
            "--",
        ] {
            let args = args
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>();

            let result = parse_args(&args);

            assert!(result.is_err(), "{args:?}");
        }
    }
}
