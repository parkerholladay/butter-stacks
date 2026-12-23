use std::{collections::HashMap, fs, io};

use crate::{CliResult, Diagnostic, failure, git, stack, warning};

const LANE_COLORS: [u8; 5] = [32, 36, 34, 35, 33];

#[derive(Clone, Copy)]
enum Segment {
    Lane(usize),
    Current(Option<usize>),
    Missing,
    Plain,
}

impl Segment {
    fn render(self, color: crate::terminal::Color, text: &str) -> String {
        match self {
            Self::Lane(lane) | Self::Current(Some(lane)) => {
                let code = LANE_COLORS[lane % LANE_COLORS.len()];
                let bold = if matches!(self, Self::Current(_)) {
                    "1;"
                } else {
                    ""
                };
                color.paint(&format!("{bold}{code}"), text)
            }
            Self::Current(None) => color.bold(text),
            Self::Missing => color.yellow(text),
            Self::Plain => text.to_owned(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListStyle {
    Long,
    Compact,
}

pub(super) fn parse_args(args: &[String]) -> CliResult<ListStyle> {
    if args.is_empty() {
        return Ok(ListStyle::Compact);
    }
    if args == ["-l"] || args == ["--long"] {
        return Ok(ListStyle::Long);
    }
    Err(warning("invalid ls arguments")
        .text("; run ")
        .command("bs ls --help")
        .text(" for usage"))
}

pub(super) fn list_stacks(style: ListStyle, invocation: &crate::Invocation) -> CliResult<()> {
    let worktree = git::run_git_output(&["rev-parse", "--is-inside-work-tree"])?;
    if !worktree.status.success() || String::from_utf8_lossy(&worktree.stdout).trim() != "true" {
        return Err(Diagnostic::outside_checkout("bs ls"));
    }

    let (common, state_path) = crate::stack::get_state_paths()?;
    let bytes = match fs::read(&state_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            crate::pager::write_report(invocation, "No tracked stacks.\n");
            return Ok(());
        }
        Err(error) => {
            return Err(failure("could not read tracked stacks metadata").detail(error));
        }
    };
    let mut state = stack::parse_state(&bytes).map_err(|e| format_diagnostic(e.into()))?;
    let inventory = stack::inventory(&state).map_err(format_diagnostic)?;
    let mut stale = stack::find_stale(&state, &inventory.tips).map_err(format_diagnostic)?;
    let repairs = stack::native::resolve_repairs(&common, &state, &inventory.tips, &stale);
    state.apply_repairs(&repairs, &mut stale);
    if state.edges.is_empty() {
        crate::pager::write_report(invocation, "No tracked stacks.\n");
        return Ok(());
    }

    let attached = git::run_git_output(&["symbolic-ref", "--quiet", "HEAD"])?;
    let current_ref = if attached.status.success() {
        Some(
            git::decode_stdout(attached.stdout)?
                .trim_end_matches(['\r', '\n'])
                .to_owned(),
        )
    } else if attached.status.code() == Some(1) {
        None
    } else {
        return Err(failure("could not resolve current local branch").stderr(&attached.stderr));
    };

    let rows = layout_graph(
        &state.trunk,
        state.leaf_first(),
        &inventory,
        current_ref.as_deref(),
        |edge, _| !stale.contains(&edge.child),
    );
    let mut stale_paths = Vec::new();
    let mut report = String::new();
    let color = invocation.stdout();
    for row in rows {
        let branch = row.branch;
        if row.cutoff.is_none() && row.children == 0 {
            continue;
        }
        let name = if row.is_missing() {
            "(missing)"
        } else {
            get_short_branch_name(branch)
        };
        report.push_str(&row.render(color, name, false));
        report.push('\n');
        let Some(cutoff) = row.cutoff else { continue };
        if row.children == 0 {
            stale_paths.push(Vec::new());
        }
        if stale.contains(branch) {
            stale_paths
                .last_mut()
                .expect("a leaf starts each path")
                .push(branch.to_owned());
        } else if style == ListStyle::Long
            && !row.is_missing()
            && !inventory.blockers.iter().any(|blocked| blocked == branch)
        {
            for (oid, subject) in get_branch_commits(cutoff, branch)? {
                let lane = row.prefix.len();
                let padding = " ".repeat((row.width - lane - 1) * 2);
                let mut detail = row.render_prefix(color);
                detail.push_str(&Segment::Lane(lane).render(color, &format!("│ {padding}")));
                detail.push_str(&format_commit_detail(&oid, &subject));
                report.push_str(&detail);
                report.push('\n');
            }
        }
    }
    let mut warnings = Vec::new();
    let inspection = if inventory.missing.is_empty() {
        Some(stack::Inspection {
            tips: inventory.tips,
            stale,
        })
    } else {
        let occupied = crate::untrack::occupied_branches(!inventory.blockers.is_empty())?;
        warnings.push(
            stack::branch_warning("Missing local branches:", &inventory.missing)
                .append(stack::missing_advice(&state, &inventory, &occupied)),
        );
        None
    };
    for affected in stale_paths {
        if let Some(branch) = affected.first() {
            let problem = stack::branch_warning(
                "stale tracked stacks metadata (missing or unreachable cutoff):",
                &affected,
            );
            let advice = match &inspection {
                Some(inspection) if crate::track::can_refresh(&state, inspection, branch) => {
                    let quoted = crate::nav::bash_quote(get_short_branch_name(branch));
                    problem
                        .text("Run ")
                        .suggest(format!("bs track --refresh {quoted}"))
                }
                Some(_) => problem
                    .text("Inspect the branch history and saved parents; see ")
                    .suggest("bs help track")
                    .text(" for parent correction."),
                None => problem
                    .text("Resolve missing branches first, then rerun ")
                    .suggest("bs ls")
                    .text("."),
            };
            warnings.push(advice);
        }
    }

    crate::pager::write_report(invocation, &report);
    if let Some(warning) = warnings.into_iter().reduce(|a, b| a.text("\n").append(b)) {
        return Err(warning);
    }
    Ok(())
}

pub(super) struct GraphRow<'a> {
    pub branch: &'a str,
    cutoff: Option<&'a str>,
    prefix: Vec<Segment>,
    children: usize,
    width: usize,
    label: Segment,
    needs_restack: bool,
}

pub(super) fn layout_graph<'a>(
    trunk: &'a str,
    mut edges: Vec<&'a stack::Edge>,
    inventory: &stack::Inventory,
    current: Option<&str>,
    can_hint: impl Fn(&stack::Edge, &git::BranchTip) -> bool,
) -> Vec<GraphRow<'a>> {
    // Leaf-first order lets us retain missing parents only where live paths join them.
    let mut children = HashMap::new();
    edges.retain(|edge| {
        if inventory.tips.contains_key(&edge.child) || children.contains_key(edge.child.as_str()) {
            *children.entry(edge.parent.as_str()).or_insert(0) += 1;
            true
        } else {
            false
        }
    });
    let mut prefix = Vec::new();
    let mut rows = Vec::new();
    let mut width = 1;
    for (branch, edge) in edges
        .into_iter()
        .map(|edge| (edge.child.as_str(), Some(edge)))
        .chain([(trunk, None)])
    {
        let cutoff = edge.map(|edge| edge.cutoff.as_str());
        let children = children.get(branch).copied().unwrap_or(0);
        let lane = prefix.len() - children;
        prefix.truncate(lane);
        let tip = inventory.tips.get(branch);
        let is_missing = tip.is_none();
        let needs_restack = edge.zip(tip).is_some_and(|(edge, child)| {
            inventory
                .tips
                .get(&edge.parent)
                .is_some_and(|parent| parent.oid != edge.cutoff && can_hint(edge, child))
        });
        let lane_index = cutoff.filter(|_| !is_missing).map(|_| lane);
        let segment = lane_index.map_or(Segment::Plain, Segment::Lane);
        let label = if is_missing {
            Segment::Missing
        } else if current == Some(branch) {
            Segment::Current(lane_index)
        } else {
            segment
        };
        rows.push(GraphRow {
            branch,
            cutoff,
            prefix: prefix.clone(),
            children,
            width,
            label,
            needs_restack,
        });
        prefix.push(segment);
        width = width.max(prefix.len());
    }
    for row in &mut rows {
        row.width = width;
    }
    rows
}

impl GraphRow<'_> {
    pub fn is_missing(&self) -> bool {
        matches!(self.label, Segment::Missing)
    }

    fn render_prefix(&self, color: crate::terminal::Color) -> String {
        self.prefix
            .iter()
            .map(|segment| segment.render(color, "│ "))
            .collect()
    }

    pub fn render(&self, color: crate::terminal::Color, name: &str, is_flat: bool) -> String {
        let marker = match self.label {
            Segment::Missing => "×",
            Segment::Current(_) => "◉",
            _ => "◯",
        };
        let mut line = if is_flat {
            String::new()
        } else {
            self.render_prefix(color)
        };
        line.push_str(&self.label.render(color, marker));
        if !is_flat {
            let lane = self.prefix.len();
            for offset in 1..self.children {
                let join = if offset + 1 == self.children {
                    "─┘"
                } else {
                    "─┴"
                };
                line.push_str(&Segment::Lane(lane + offset).render(color, join));
            }
            line.push_str(&" ".repeat((self.width - lane - self.children.max(1)) * 2));
        }
        line.push(' ');
        line.push_str(&self.label.render(color, name));
        if self.needs_restack {
            line.push(' ');
            line.push_str(&color.yellow("(needs restack)"));
        }
        line
    }
}

fn format_diagnostic(diagnostic: Diagnostic) -> Diagnostic {
    let error = diagnostic.to_string();
    let reason = error
        .strip_prefix("malformed tracked stacks metadata: ")
        .unwrap_or(&error);
    diagnostic.with_details(
        "Cannot inspect tracked stacks metadata:",
        format!("\n  - {}", sanitize_text(reason)),
    )
}

pub(super) fn get_branch_commits(cutoff: &str, branch: &str) -> CliResult<Vec<(String, String)>> {
    let range = format!("{cutoff}..{branch}");
    let output = git::run_git_output(&[
        "--no-pager",
        "log",
        "--no-color",
        "--no-decorate",
        "--no-notes",
        "--no-show-signature",
        "--no-patch",
        "--topo-order",
        "--encoding=UTF-8",
        "-z",
        "--format=%h%x09%s",
        &range,
        "--",
    ])?;
    if !output.status.success() {
        return Err(failure(format!(
            "could not list commits for {}",
            get_short_branch_name(branch)
        ))
        .detail(sanitize_text(&String::from_utf8_lossy(&output.stderr))));
    }
    parse_commit_records(&output.stdout).map_err(|_| {
        failure(format!(
            "invalid commit history output for branch {}",
            get_short_branch_name(branch)
        ))
    })
}

fn parse_commit_records(bytes: &[u8]) -> Result<Vec<(String, String)>, &'static str> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.last() != Some(&0) {
        return Err("missing final NUL");
    }

    bytes[..bytes.len() - 1]
        .split(|byte| *byte == 0)
        .map(|record| {
            if record.is_empty() {
                return Err("empty record");
            }
            let tab = record
                .iter()
                .position(|byte| *byte == b'\t')
                .ok_or("missing subject delimiter")?;
            let oid = &record[..tab];
            if !(4..=64).contains(&oid.len()) || !oid.iter().all(u8::is_ascii_hexdigit) {
                return Err("invalid abbreviated object ID");
            }

            Ok((
                String::from_utf8_lossy(oid).into_owned(),
                sanitize_text(&String::from_utf8_lossy(&record[tab + 1..])),
            ))
        })
        .collect()
}

fn sanitize_text(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                format!("\\u{{{:x}}}", character as u32)
            } else {
                character.to_string()
            }
        })
        .collect()
}

pub(super) fn format_commit_detail(oid: &str, subject: &str) -> String {
    if subject.is_empty() {
        oid.to_owned()
    } else {
        format!("{oid} {subject}")
    }
}

pub(super) fn get_short_branch_name(reference: &str) -> &str {
    reference.strip_prefix("refs/heads/").unwrap_or(reference)
}

#[cfg(test)]
mod tests {
    use super::{format_commit_detail, parse_commit_records};

    #[test]
    fn defaults_to_compact_and_accepts_only_one_long_option() {
        use super::{ListStyle, parse_args};
        assert_eq!(parse_args(&[]).unwrap(), ListStyle::Compact);
        for flag in ["-l", "--long"] {
            assert_eq!(parse_args(&[flag.into()]).unwrap(), ListStyle::Long);
        }
        for args in ["-ll", "-l --long", "--compact", "branch"] {
            let words = args
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();
            assert!(parse_args(&words).is_err(), "{args}");
        }
    }

    fn make_inventory(live: &[&str]) -> crate::stack::Inventory {
        let mut tips = std::collections::HashMap::new();
        for &branch in live {
            let tip = crate::git::BranchTip {
                reference: branch.into(),
                oid: "tip".into(),
            };
            tips.insert(branch.into(), tip);
        }
        crate::stack::Inventory {
            tips,
            missing: vec![],
            blockers: vec![],
        }
    }

    fn make_edge(child: &str, parent: &str, cutoff: &str) -> crate::stack::Edge {
        crate::stack::Edge {
            child: child.into(),
            parent: parent.into(),
            cutoff: cutoff.into(),
        }
    }

    fn render_rows(rows: &[super::GraphRow<'_>]) -> Vec<String> {
        rows.iter()
            .map(|row| row.render(crate::terminal::Color(false), row.branch, false))
            .collect()
    }

    #[test]
    fn cycles_lane_colors_without_changing_plain_text() {
        use crate::terminal::Color;

        for (lane, code) in [32, 36, 34, 35, 33, 32].into_iter().enumerate() {
            let segment = super::Segment::Lane(lane);

            let colored = segment.render(Color(true), "│ ");
            let plain = segment.render(Color(false), "│ ");

            assert_eq!(colored, format!("\x1b[{code}m│ \x1b[0m"));
            assert_eq!(plain, "│ ");
        }
    }

    #[test]
    fn lays_out_trunk_and_linear_rows_with_distinct_cutoffs() {
        let inventory = make_inventory(&["main", "api", "web"]);
        let web = make_edge("web", "api", "api-base");
        let api = make_edge("api", "main", "main-base");

        let empty = super::layout_graph("main", vec![], &inventory, Some("main"), |_, _| true);
        let rows =
            super::layout_graph("main", vec![&web, &api], &inventory, Some("api"), |_, _| {
                true
            });

        assert_eq!(render_rows(&empty), ["◉ main"]);
        assert_eq!(
            render_rows(&rows),
            ["◯ web (needs restack)", "◉ api (needs restack)", "◯ main"]
        );
        assert_eq!(
            rows.iter().map(|row| row.cutoff).collect::<Vec<_>>(),
            [Some("api-base"), Some("main-base"), None]
        );
    }

    #[test]
    fn marks_only_valid_mismatches_even_when_the_child_already_inherits_the_parent_tip() {
        let inventory = make_inventory(&["main", "api", "web", "docs", "stale"]);
        let edges = [
            make_edge("web", "api", "tip"),
            make_edge("api", "main", "old"),
            make_edge("docs", "main", "tip"),
            make_edge("stale", "main", "unreachable"),
        ];

        let rows = super::layout_graph(
            "main",
            edges.iter().collect(),
            &inventory,
            None,
            |edge, _| {
                assert_ne!(edge.cutoff, "tip");
                edge.child != "stale"
            },
        );

        assert_eq!(
            render_rows(&rows),
            [
                "◯     web",
                "◯     api (needs restack)",
                "│ ◯   docs",
                "│ │ ◯ stale",
                "◯─┴─┘ main",
            ]
        );
    }

    #[test]
    fn closes_nested_fork_lanes_before_joining_independent_roots() {
        let inventory = make_inventory(&["main", "a", "b", "c", "d", "e", "f"]);
        let edges = [
            make_edge("a", "main", "1"),
            make_edge("c", "b", "2"),
            make_edge("e", "d", "3"),
            make_edge("f", "d", "4"),
            make_edge("d", "b", "5"),
            make_edge("b", "main", "6"),
        ];

        let rows = super::layout_graph(
            "main",
            edges.iter().collect(),
            &inventory,
            Some("d"),
            |_, _| false,
        );

        assert_eq!(
            render_rows(&rows),
            [
                "◯       a",
                "│ ◯     c",
                "│ │ ◯   e",
                "│ │ │ ◯ f",
                "│ │ ◉─┘ d",
                "│ ◯─┘   b",
                "◯─┘     main",
            ]
        );
    }

    #[test]
    fn prunes_missing_leaves_but_keeps_missing_connectors_on_live_paths() {
        let inventory = make_inventory(&["main", "live"]);
        let edges = [
            make_edge("gone", "base", "1"),
            make_edge("live", "base", "2"),
            make_edge("base", "main", "3"),
        ];

        let rows = super::layout_graph("main", edges.iter().collect(), &inventory, None, |_, _| {
            panic!("missing endpoint")
        });

        assert_eq!(render_rows(&rows), ["◯ live", "× base", "◯ main"]);
        assert!(rows[1].is_missing());
        assert_eq!(rows[1].cutoff, Some("3"));
    }

    #[test]
    fn parse_commit_records_preserves_framing_and_sanitizes_subject_bytes() {
        let records = b"abc123\tbad\xff\ttext\0def456\t\0";
        let parsed = parse_commit_records(records).unwrap();
        assert_eq!(parsed[0].0, "abc123");
        assert_eq!(parsed[0].1, "bad\u{fffd}\\u{9}text");
        assert_eq!(parsed[1], ("def456".to_owned(), String::new()));
        assert_eq!(format_commit_detail(&parsed[1].0, &parsed[1].1), "def456");
    }

    #[test]
    fn parse_commit_records_rejects_malformed_git_framing_and_ids() {
        for records in [
            &b"abc123\tsubject"[..],
            b"abc123subject\0",
            b"abc123\tsubject\0\0",
            b"ab\x1b123\tsubject\0",
            b"ghij\tsubject\0",
            b"abc\tsubject\0",
            b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\tsubject\0",
        ] {
            assert!(parse_commit_records(records).is_err(), "{records:?}");
        }
        assert!(parse_commit_records(b"").unwrap().is_empty());

        let full_oid_record = format!("{}\tsubject\0", "a".repeat(64));
        let parsed = parse_commit_records(full_oid_record.as_bytes()).unwrap();
        assert_eq!(parsed[0].0.len(), 64);
    }
}
