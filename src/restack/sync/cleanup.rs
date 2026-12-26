use std::{collections::HashMap, fs, io, path::Path};

use super::{LandingCheckout, Result, git, short, stack};
use crate::{Invocation, failure, git::BranchTip, untrack::occupied_branches, warning};

enum LocalRef {
    Direct(String),
    Symbolic,
}

fn inspect_refs(tips: &[BranchTip]) -> Result<HashMap<String, LocalRef>> {
    let mut args = vec![
        "for-each-ref",
        "--format=%(refname)%09%(objectname)%09%(symref)",
    ];
    args.extend(tips.iter().map(|tip| tip.reference.as_str()));
    let output = git::run_git_output(&args)?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(failure("cannot verify local branches").stderr(&output.stderr));
    }
    Ok(output
        .stdout
        .split(|&b| b == b'\n')
        .filter_map(|row| {
            let mut fields = std::str::from_utf8(row).ok()?.split('\t');
            let name = fields.next()?;
            let oid = fields.next()?;
            let branch = match fields.next()? {
                "" => LocalRef::Direct(oid.to_owned()),
                _ => LocalRef::Symbolic,
            };
            Some((name.to_owned(), branch))
        })
        .collect())
}

fn check_candidate(
    tip: &BranchTip,
    common: &Path,
    occupied: &[Vec<u8>],
    refs: &HashMap<String, LocalRef>,
    state: Option<&stack::StackState>,
) -> Result<()> {
    if let Some(state) = state
        && (state.trunk == tip.reference || state.edges.iter().any(|e| e.child == tip.reference))
    {
        return Err(warning("branch is now tracked or trunk"));
    }
    if occupied.iter().any(|name| name == tip.reference.as_bytes()) {
        return Err(warning("in use by a worktree"));
    }
    match fs::symlink_metadata(common.join(&tip.reference)) {
        Ok(entry) if entry.is_symlink() => return Err(warning("not a direct local branch")),
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(failure("cannot inspect local branch").detail(error));
        }
        _ => {}
    }
    match refs.get(&tip.reference) {
        Some(LocalRef::Direct(oid)) if oid == &tip.oid => Ok(()),
        Some(LocalRef::Direct(_)) => Err(warning("tip changed")),
        Some(LocalRef::Symbolic) => Err(warning("not a direct local branch")),
        None => Err(warning("local branch missing")),
    }
}

fn read_tracking(common: &Path) -> Result<stack::StackState> {
    let bytes = fs::read(common.join("butter-stacks")).map_err(stack::read_error)?;
    let state = stack::parse_state(&bytes)?;
    stack::validate_graph(&state)?;
    Ok(state)
}

pub(super) fn check_start(
    tip: &BranchTip,
    common: &Path,
    preview: bool,
    is_staying: bool,
) -> Result<()> {
    let state = (!preview).then(|| read_tracking(common)).transpose()?;
    let occupied = if is_staying {
        Vec::new()
    } else {
        occupied_branches(true)?
    };
    check_candidate(
        tip,
        common,
        &occupied,
        &inspect_refs(std::slice::from_ref(tip))?,
        state.as_ref(),
    )
}

fn delete(tip: &BranchTip, common: &Path, occupied: &[Vec<u8>]) -> Result<()> {
    // An earlier deletion hook may have moved a later branch.
    check_candidate(
        tip,
        common,
        occupied,
        &inspect_refs(std::slice::from_ref(tip))?,
        Some(&read_tracking(common)?),
    )?;
    let output = git::run_git_output(&["branch", "-D", "--", short(&tip.reference)])?;
    if !output.status.success() {
        return Err(warning("Git refused deletion").stderr(&output.stderr));
    }
    if !output.stderr.is_empty() {
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
    }
    Ok(())
}

fn candidates<'a>(
    tips: &'a [BranchTip],
    common: &Path,
    destination: LandingCheckout<'_>,
    dry_run: bool,
    invocation: &Invocation,
) -> Result<Vec<&'a BranchTip>> {
    let occupied = occupied_branches(dry_run && matches!(destination, LandingCheckout::Vacate))?;
    let refs = inspect_refs(tips)?;
    let state = (!dry_run).then(|| read_tracking(common)).transpose()?;
    let mut eligible = Vec::new();
    for tip in tips {
        if matches!(destination, LandingCheckout::KeepOccupied(name) if name == tip.reference) {
            continue;
        }
        match check_candidate(tip, common, &occupied, &refs, state.as_ref()) {
            Ok(()) => eligible.push(tip),
            Err(error) => {
                let name = short(&tip.reference);
                if dry_run {
                    println!(
                        "{} {name}: {}",
                        invocation.stdout().bold("Would skip"),
                        error.render(invocation.stdout())
                    );
                } else {
                    eprintln!(
                        "{}",
                        error
                            .context(format!("Skipped {name}: "))
                            .report(invocation.stderr())
                    );
                }
            }
        }
    }
    Ok(eligible)
}

fn confirms_deletion(answer: &str) -> bool {
    let answer = answer.trim();
    answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes")
}

#[derive(Clone, Copy)]
pub(in crate::restack) enum Outcome {
    Preview,
    Sync,
    Continued,
    Aborted,
}

impl Outcome {
    pub(super) fn description(self) -> &'static str {
        match self {
            Self::Preview => "Sync preview",
            Self::Sync => "Sync completed",
            Self::Continued => "Sync replay completed",
            Self::Aborted => "Rebase aborted",
        }
    }
}

pub(super) fn offer(
    tips: &[BranchTip],
    common: &Path,
    destination: LandingCheckout<'_>,
    outcome: Outcome,
    invocation: &Invocation,
) -> Result<()> {
    let context = outcome.description();
    offer_inner(tips, common, destination, outcome, invocation)
        .map_err(|error| error.context(format!("{context}; local cleanup stopped: ")))
}

fn offer_inner(
    tips: &[BranchTip],
    common: &Path,
    destination: LandingCheckout<'_>,
    outcome: Outcome,
    invocation: &Invocation,
) -> Result<()> {
    let dry_run = matches!(outcome, Outcome::Preview);
    let context = outcome.description();
    let interactive = !dry_run && invocation.is_interactive();
    if !interactive && !dry_run && invocation.quiet {
        return Ok(());
    }
    let eligible = candidates(tips, common, destination, dry_run, invocation)?;
    if eligible.is_empty() {
        return Ok(());
    }
    let count = eligible.len();
    let noun = if count == 1 { "branch" } else { "branches" };
    let mut review = format!("{count} local {noun} eligible for deletion:\n");
    for tip in &eligible {
        review.push_str(&format!("  {}\n", short(&tip.reference)));
    }
    if dry_run {
        print!(
            "{}: {review}",
            invocation.stdout().bold("Would offer local cleanup")
        );
        return Ok(());
    }
    if !interactive {
        let action = if matches!(outcome, Outcome::Sync) {
            "sync"
        } else {
            "recovery"
        };
        println!("{review}Kept local branches: non-interactive {action}.");
        return Ok(());
    }
    eprint!("{review}");
    let result = invocation
        .text("Delete these local branches? [y/N]")
        .prompt();
    let answer = crate::terminal::handle_prompt(result, "Cleanup", |error| {
        failure("cannot read confirmation").detail(error)
    })?;
    if !confirms_deletion(&answer) {
        invocation.status("Kept local branches: deletion not confirmed.");
        return Ok(());
    }
    let occupied = occupied_branches(false)?;
    let tracking = read_tracking(common)?;
    let refs = inspect_refs(tips)?;
    for tip in eligible {
        let name = short(&tip.reference);
        match check_candidate(tip, common, &occupied, &refs, Some(&tracking))
            .and_then(|()| delete(tip, common, &occupied))
        {
            Ok(()) => invocation.status(format_args!("Deleted local branch {name}")),
            Err(error) => eprintln!(
                "{}",
                error
                    .context(format!("{context}. Skipped {name}: "))
                    .report(invocation.stderr())
            ),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::confirms_deletion;

    #[test]
    fn accepts_y_and_yes_in_any_ascii_case_surrounded_by_whitespace() {
        for answer in ["y", "Y\n", "yes", "YES", " \tYeS\r\n", "\u{2003}yEs\u{a0}"] {
            let is_confirmed = confirms_deletion(answer);

            assert!(is_confirmed, "{answer:?}");
        }
    }

    #[test]
    fn rejects_blank_negative_partial_and_non_ascii_answers() {
        for answer in [
            "",
            "\n",
            " \t\r\n",
            "n\n",
            "NO",
            "ye",
            "yesterday\n",
            "yes!",
            "y es",
            "yes please",
            "yeſ",
            "ｙ",
            "\x04",
            "yes\0",
            "\x1by",
        ] {
            let is_confirmed = confirms_deletion(answer);

            assert!(!is_confirmed, "{answer:?}");
        }
    }
}
