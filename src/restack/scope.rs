use super::{Edge, StackState, nav, short, stack::Inspection};

#[derive(Clone, Copy)]
pub(super) enum Reparent<'a> {
    Move,
    Reorder { start: &'a str },
}

pub(super) struct Scope<'a> {
    pub branch: &'a str,
    pub reparent: Option<Reparent<'a>>,
    pub landed: Option<&'a str>,
    pub descendants_only: bool,
    // Sync can leave multiple roots.
    pub roots: Vec<String>,
}

impl<'a> Scope<'a> {
    pub fn descendants(branch: &'a str) -> Self {
        Self {
            branch,
            reparent: None,
            landed: None,
            roots: Vec::new(),
            descendants_only: true,
        }
    }

    pub fn is_move(&self) -> bool {
        matches!(self.reparent, Some(Reparent::Move))
    }

    pub fn edges<'s>(&self, state: &'s StackState) -> Vec<&'s Edge> {
        if self.descendants_only {
            return state.subtree(self.branch).into_iter().skip(1).collect();
        }
        if self.roots.is_empty() {
            return state.relative(self.branch);
        }
        self.roots
            .iter()
            .flat_map(|root| state.subtree(root))
            .collect()
    }

    pub fn rerun(&self, state: &StackState, remaining: &[&Edge]) -> crate::Diagnostic {
        if self.descendants_only {
            return crate::Diagnostic::advice("After handling any active rebase, run ")
                .command(format!(
                    "git switch {}",
                    nav::bash_quote(short(self.branch))
                ))
                .text(" then ")
                .command("bs restack")
                .text(" (also checks and may restack ancestors).");
        }
        let advice = crate::Diagnostic::advice("After handling any active rebase, retry ");
        if self.is_move() {
            let source = self.edges(state)[0];
            return advice
                .command(format!(
                    "bs move --source {} {}",
                    nav::bash_quote(short(&source.child)),
                    nav::bash_quote(short(&source.parent))
                ))
                .text(".");
        }
        if self.roots.is_empty() || self.reparent.is_some() {
            let branch = self.roots.first().map_or(self.branch, String::as_str);
            return advice
                .text("this scope: ")
                .command(format!("git switch {}", nav::bash_quote(short(branch))))
                .text(" then ")
                .command("bs restack")
                .text(".");
        }
        let path = state.path(&remaining[0].child);
        let mut advice = advice.text("from trunk: ").command(format!(
            "git switch {}",
            nav::bash_quote(short(&state.trunk))
        ));
        for (index, root) in self
            .roots
            .iter()
            .skip_while(|root| **root != path[0].child)
            .enumerate()
        {
            advice = advice
                .text(if index == 0 { " then " } else { ", then " })
                .command(format!(
                    "bs restack --stack {}",
                    nav::bash_quote(short(root))
                ));
        }
        advice.text(".")
    }

    pub fn marker(&self, state: &StackState, inspection: &Inspection, index: usize) -> String {
        let mut saved = format!(
            "{}\n{}\n{index}\n{}\n",
            self.branch,
            self.landed.unwrap_or_default(),
            if self.is_move() {
                format!(
                    "move\t{}\t{}\t{}",
                    self.roots[0], self.branch, inspection.tips[self.branch].oid
                )
            } else if let Some(Reparent::Reorder { start }) = self.reparent {
                format!("reorder\t{start}\t{}", self.roots[0])
            } else if self.descendants_only {
                "descendants".into()
            } else {
                self.roots.join("\t")
            }
        );
        let snapshot = if self.descendants_only {
            state.subtree(self.branch)
        } else {
            self.edges(state)
        };
        for edge in snapshot {
            saved.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                edge.child,
                edge.parent,
                edge.cutoff,
                inspection.tips[&edge.child].oid,
                if self.descendants_only && edge.child == self.branch {
                    ""
                } else {
                    &inspection.tips[&edge.parent].oid
                }
            ));
        }
        saved
    }

    pub fn parse(saved: &'a str) -> Option<(Self, usize)> {
        let mut lines = saved.lines();
        let branch = lines.next()?;
        let landed = lines.next()?;
        let index = lines.next()?.parse().ok()?;
        let selection = lines.next()?;
        if let Some(rest) = selection.strip_prefix("move\t") {
            let (source, rest) = rest.split_once('\t')?;
            let (start, oid) = rest.split_once('\t')?;
            if !landed.is_empty()
                || start != branch
                || !branch.starts_with("refs/heads/")
                || !source.starts_with("refs/heads/")
                || !matches!(oid.len(), 40 | 64)
                || !oid.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
            return Some((
                Self {
                    branch,
                    reparent: Some(Reparent::Move),
                    landed: None,
                    descendants_only: false,
                    roots: vec![source.into()],
                },
                index,
            ));
        }
        if selection == "descendants" {
            return landed
                .is_empty()
                .then(|| (Self::descendants(branch), index));
        }
        let (reparent, selection) = if let Some(rest) = selection.strip_prefix("reorder\t") {
            let (start, root) = rest.split_once('\t')?;
            if !landed.is_empty()
                || !start.starts_with("refs/heads/")
                || root.contains('\t')
                || root.is_empty()
            {
                return None;
            }
            (Some(Reparent::Reorder { start }), root)
        } else {
            (None, selection)
        };
        let roots: Vec<_> = selection
            .split_terminator('\t')
            .map(str::to_owned)
            .collect();
        if roots.iter().any(|root| !root.starts_with("refs/heads/")) {
            return None;
        }
        Some((
            Self {
                branch,
                reparent,
                descendants_only: false,
                landed: (!landed.is_empty()).then_some(landed),
                roots,
            },
            index,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack() -> StackState {
        let edges = [
            ("api", "main"),
            ("mobile", "api"),
            ("ui", "web"),
            ("web", "api"),
            ("widget", "ui"),
            ("www", "web"),
        ]
        .map(|(child, parent)| Edge {
            child: format!("refs/heads/{child}"),
            parent: format!("refs/heads/{parent}"),
            cutoff: "old".into(),
        });
        StackState {
            trunk: "refs/heads/main".into(),
            edges: edges.into(),
        }
    }

    #[test]
    fn move_recovery_rejects_mixed_or_incomplete_selections() {
        let oid = "a".repeat(40);
        for selection in [
            format!("move\trefs/heads/web\trefs/heads/other\t{oid}"),
            format!("move\tweb\trefs/heads/api\t{oid}"),
            format!("move\trefs/heads/web\trefs/heads/api\t{oid}\textra"),
            "move\trefs/heads/web\trefs/heads/api".into(),
        ] {
            let saved = format!("refs/heads/api\n\n0\n{selection}\n");

            assert!(Scope::parse(&saved).is_none());
        }
    }

    #[test]
    fn modify_resume_only_visits_descendants_in_parent_first_order() {
        let state = stack();
        let (scope, index) = Scope::parse("refs/heads/web\n\n1\ndescendants\n").unwrap();

        let children: Vec<_> = scope
            .edges(&state)
            .iter()
            .map(|e| short(&e.child))
            .collect();

        assert_eq!(children, ["ui", "widget", "www"]);
        assert_eq!(children[index], "widget");
    }

    #[test]
    fn modify_scope_rejects_landed_or_mixed_markers() {
        assert!(Scope::parse("refs/heads/web\nabc\n0\ndescendants\n").is_none());
        assert!(Scope::parse("refs/heads/web\n\n0\ndescendants\trefs/heads/api\n").is_none());
    }

    #[test]
    fn modify_marker_checks_the_modified_branch_but_not_its_sibling() {
        let state = stack();
        let mut inspection = Inspection {
            tips: state
                .edges
                .iter()
                .flat_map(|edge| [&edge.child, &edge.parent])
                .map(|name| {
                    (
                        name.clone(),
                        crate::git::BranchTip {
                            reference: name.clone(),
                            oid: "original".into(),
                        },
                    )
                })
                .collect(),
            stale: Default::default(),
        };
        let saved = Scope::descendants("refs/heads/web").marker(&state, &inspection, 1);

        let (scope, index) = Scope::parse(&saved).unwrap();
        inspection.tips.get_mut("refs/heads/mobile").unwrap().oid = "moved".into();
        let sibling_moved = scope.marker(&state, &inspection, index);
        inspection.tips.get_mut("refs/heads/web").unwrap().oid = "moved".into();
        let branch_moved = scope.marker(&state, &inspection, index);

        assert_eq!(saved, sibling_moved);
        assert_ne!(saved, branch_moved);
    }

    #[test]
    fn existing_relative_marker_keeps_ancestry() {
        let state = stack();
        let (scope, _) = Scope::parse("refs/heads/web\n\n0\n\n").unwrap();

        let children: Vec<_> = scope
            .edges(&state)
            .iter()
            .map(|e| short(&e.child))
            .collect();

        assert_eq!(children, ["api", "web", "ui", "widget", "www"]);
    }
}
