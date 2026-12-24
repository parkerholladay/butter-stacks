use super::{Edge, StackState, nav, short, stack::Inspection};
use crate::git::{BranchTip, validate_saved_reference};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt::Write;

fn checksum(snapshot: &str) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(snapshot) {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Landing<'a> {
    LegacyReturn(&'a str),
    Sync(Vec<BranchTip>),
}

#[derive(Clone, Copy)]
pub(super) enum Reparent<'a> {
    Move,
    Delete,
    Reorder { start: &'a str },
}

#[derive(Clone)]
pub(super) struct Scope<'a> {
    pub branch: &'a str,
    pub reparent: Option<Reparent<'a>>,
    pub landed: Option<Landing<'a>>,
    pub descendants_only: bool,
    // Sync and delete can leave multiple roots.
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

    pub fn pins_return(&self) -> bool {
        matches!(self.reparent, Some(Reparent::Move | Reparent::Delete))
    }

    pub fn edges<'s>(&self, state: &'s StackState) -> Vec<&'s Edge> {
        if self.descendants_only {
            return state.subtree(self.branch).into_iter().skip(1).collect();
        }
        if self.roots.is_empty() && !matches!(self.reparent, Some(Reparent::Delete)) {
            return state.relative(self.branch);
        }
        self.roots
            .iter()
            .flat_map(|root| state.subtree(root))
            .collect()
    }

    pub fn rerun(&self, state: &StackState, remaining: &[&Edge]) -> crate::Diagnostic {
        let advice = crate::Diagnostic::advice("After handling any active rebase:\n");
        if self.descendants_only {
            return advice
                .text("Run:\n  ")
                .command(format!(
                    "git switch {}",
                    nav::bash_quote(short(self.branch))
                ))
                .text("\n  ")
                .command("bs restack")
                .text("\nThis also checks and may restack ancestors.");
        }
        if matches!(self.reparent, Some(Reparent::Delete)) {
            let mut advice =
                advice.text("Deletion and new parents stay in place. Retry remaining arms:");
            let path = state.path(&remaining[0].child);
            for root in self
                .roots
                .iter()
                .skip_while(|root| !path.iter().any(|e| e.child == **root))
            {
                let edge = state.edges.iter().find(|e| e.child == *root).unwrap();
                advice = advice.text("\n  ").command(format!(
                    "bs move --source {} {}",
                    nav::bash_quote(short(root)),
                    nav::bash_quote(short(&edge.parent))
                ));
            }
            return advice;
        }
        if self.is_move() {
            let source = self.edges(state)[0];
            return advice.text("Retry:\n  ").command(format!(
                "bs move --source {} {}",
                nav::bash_quote(short(&source.child)),
                nav::bash_quote(short(&source.parent))
            ));
        }
        if self.roots.is_empty() || self.reparent.is_some() {
            let branch = self.roots.first().map_or(self.branch, String::as_str);
            return advice
                .text("Retry this scope:\n  ")
                .command(format!("git switch {}", nav::bash_quote(short(branch))))
                .text("\n  ")
                .command("bs restack");
        }
        let path = state.path(&remaining[0].child);
        let mut advice = advice.text("Retry from trunk:\n  ").command(format!(
            "git switch {}",
            nav::bash_quote(short(&state.trunk))
        ));
        for root in self.roots.iter().skip_while(|root| **root != path[0].child) {
            advice = advice.text("\n  ").command(format!(
                "bs restack --stack {}",
                nav::bash_quote(short(root))
            ));
        }
        advice
    }

    pub fn marker(&self, state: &StackState, inspection: &Inspection, index: usize) -> String {
        let mut saved = format!(
            "{}\n{}\n{index}\n{}\n",
            self.branch,
            match &self.landed {
                Some(Landing::LegacyReturn(oid)) => (*oid).to_owned(),
                Some(Landing::Sync(tips)) => format!("sync-v1\t{}", tips.len()),
                None => String::new(),
            },
            if self.is_move() {
                format!(
                    "move\t{}\t{}\t{}",
                    self.roots[0], self.branch, inspection.tips[self.branch].oid
                )
            } else if matches!(self.reparent, Some(Reparent::Delete)) {
                format!(
                    "delete\t{}\t{}",
                    inspection.tips[self.branch].oid,
                    self.roots.join("\t")
                )
            } else if let Some(Reparent::Reorder { start }) = self.reparent {
                format!("reorder\t{start}\t{}", self.roots[0])
            } else if self.descendants_only {
                "descendants".into()
            } else {
                self.roots.join("\t")
            }
        );
        if let Some(Landing::Sync(tips)) = &self.landed {
            for tip in tips {
                saved.push_str(&format!("{}\t{}\n", tip.reference, tip.oid));
            }
        }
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
        if matches!(self.landed, Some(Landing::Sync(_))) {
            saved.push_str(&checksum(&saved));
            saved.push('\n');
        }
        saved
    }

    pub fn valid_sync(&self, state: &StackState, inspection: &Inspection) -> bool {
        let Some(Landing::Sync(tips)) = &self.landed else {
            return false;
        };
        let width = inspection.tips[&state.trunk].oid.len();
        self.roots.iter().all(|root| {
            state
                .edges
                .iter()
                .any(|edge| edge.child == *root && edge.parent == state.trunk)
        }) && tips
            .iter()
            .all(|tip| !inspection.tips.contains_key(&tip.reference) && tip.oid.len() == width)
            && (self.branch == state.trunk
                || tips.iter().any(|tip| tip.reference == self.branch)
                || self
                    .edges(state)
                    .iter()
                    .any(|edge| edge.child == self.branch))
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
        let (reparent, selection) = if let Some(rest) = selection.strip_prefix("delete\t") {
            let (oid, roots) = rest.split_once('\t')?;
            if !landed.is_empty()
                || !branch.starts_with("refs/heads/")
                || roots.is_empty()
                || !matches!(oid.len(), 40 | 64)
                || !oid.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return None;
            }
            (Some(Reparent::Delete), roots)
        } else if let Some(rest) = selection.strip_prefix("reorder\t") {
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
        let landed = if let Some(count) = landed.strip_prefix("sync-v1\t") {
            let count = count.parse::<usize>().ok()?;
            let (body, digest) = saved.strip_suffix('\n')?.rsplit_once('\n')?;
            if count == 0
                || roots.is_empty()
                || reparent.is_some()
                || !roots.is_sorted_by(|a, b| a < b)
                || digest != checksum(&saved[..=body.len()])
            {
                return None;
            }
            let mut names = HashSet::new();
            let mut tips = Vec::new();
            for _ in 0..count {
                let (reference, oid) = lines.next()?.split_once('\t')?;
                if !names.insert(reference)
                    || validate_saved_reference(reference).is_err()
                    || !matches!(oid.len(), 40 | 64)
                    || !oid
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    || oid.bytes().all(|b| b == b'0')
                {
                    return None;
                }
                tips.push(BranchTip {
                    reference: reference.into(),
                    oid: oid.into(),
                });
            }
            Some(Landing::Sync(tips))
        } else if landed.is_empty() {
            None
        } else {
            if roots.is_empty()
                || !matches!(landed.len(), 40 | 64)
                || !landed.bytes().all(|b| b.is_ascii_hexdigit())
                || validate_saved_reference(branch).is_err()
            {
                return None;
            }
            Some(Landing::LegacyReturn(landed))
        };
        Some((
            Self {
                branch,
                reparent,
                descendants_only: false,
                landed,
                roots,
            },
            index,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_snapshot(width: usize) -> (StackState, Inspection) {
        let state = StackState {
            trunk: "refs/heads/main".into(),
            edges: [
                ("api", "main", "1"),
                ("mobile", "main", "2"),
                ("ui", "web", "3"),
                ("web", "api", "4"),
            ]
            .map(|(child, parent, cutoff)| Edge {
                child: format!("refs/heads/{child}"),
                parent: format!("refs/heads/{parent}"),
                cutoff: cutoff.repeat(width),
            })
            .into(),
        };
        let tips = [
            ("main", "a"),
            ("api", "b"),
            ("mobile", "c"),
            ("ui", "d"),
            ("web", "e"),
        ]
        .into_iter()
        .map(|(name, digit)| {
            let reference = format!("refs/heads/{name}");
            let tip = crate::git::BranchTip {
                reference: reference.clone(),
                oid: digit.repeat(width),
            };
            (reference, tip)
        })
        .collect();
        (
            state,
            Inspection {
                tips,
                stale: Default::default(),
            },
        )
    }

    #[test]
    fn move_marker_pins_the_return_tip_and_only_the_source_subtree() {
        for width in [40, 64] {
            let (state, inspection) = make_snapshot(width);
            let saved = format!(
                "refs/heads/mobile\n\n1\nmove\trefs/heads/web\trefs/heads/mobile\t{mobile}\n\
                 refs/heads/web\trefs/heads/api\t{web_base}\t{web}\t{api}\n\
                 refs/heads/ui\trefs/heads/web\t{ui_base}\t{ui}\t{web}\n",
                mobile = "c".repeat(width),
                web_base = "4".repeat(width),
                web = "e".repeat(width),
                api = "b".repeat(width),
                ui_base = "3".repeat(width),
                ui = "d".repeat(width),
            );

            let (scope, index) = Scope::parse(&saved).unwrap();

            assert!(scope.is_move() && !scope.descendants_only);
            assert_eq!(scope.branch, "refs/heads/mobile");
            assert_eq!(scope.landed, None);
            assert_eq!(scope.roots, ["refs/heads/web"]);
            assert_eq!(index, 1);
            assert_eq!(scope.edges(&state), [&state.edges[3], &state.edges[2]]);
            assert_eq!(scope.marker(&state, &inspection, index), saved);
        }
    }

    const API_SNAPSHOT: &str = "\
        refs/heads/api\trefs/heads/main\t1111111111111111111111111111111111111111\tbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\taaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n\
        refs/heads/web\trefs/heads/api\t4444444444444444444444444444444444444444\teeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee\tbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\n\
        refs/heads/ui\trefs/heads/web\t3333333333333333333333333333333333333333\tdddddddddddddddddddddddddddddddddddddddd\teeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee\n";

    #[test]
    fn reorder_marker_distinguishes_original_checkout_edited_tip_and_root() {
        let (state, inspection) = make_snapshot(40);
        let saved =
            format!("refs/heads/ui\n\n2\nreorder\trefs/heads/web\trefs/heads/api\n{API_SNAPSHOT}");

        let (scope, index) = Scope::parse(&saved).unwrap();

        assert!(matches!(
            scope.reparent,
            Some(Reparent::Reorder {
                start: "refs/heads/web"
            })
        ));
        assert_eq!(scope.branch, "refs/heads/ui");
        assert_eq!(scope.roots, ["refs/heads/api"]);
        assert_eq!(scope.landed, None);
        assert_eq!(index, 2);
        let [api, _, ui, web] = &state.edges[..] else {
            unreachable!()
        };
        assert_eq!(scope.edges(&state), [api, web, ui]);
        assert_eq!(scope.marker(&state, &inspection, index), saved);
    }

    #[test]
    fn sync_marker_keeps_landed_context_and_visits_split_roots_in_saved_order() {
        let (state, inspection) = make_snapshot(40);
        let landed = "f".repeat(40);
        let saved = format!(
            "refs/heads/landed\n{landed}\n1\nrefs/heads/mobile\trefs/heads/api\n\
             refs/heads/mobile\trefs/heads/main\t2222222222222222222222222222222222222222\tcccccccccccccccccccccccccccccccccccccccc\taaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n\
             {API_SNAPSHOT}"
        );

        let (scope, index) = Scope::parse(&saved).unwrap();

        assert!(scope.reparent.is_none() && !scope.descendants_only);
        assert_eq!(scope.branch, "refs/heads/landed");
        assert_eq!(scope.landed, Some(Landing::LegacyReturn(&landed)));
        assert_eq!(scope.roots, ["refs/heads/mobile", "refs/heads/api"]);
        assert_eq!(index, 1);
        let [api, mobile, ui, web] = &state.edges[..] else {
            unreachable!()
        };
        assert_eq!(scope.edges(&state), [mobile, api, web, ui]);
        assert_eq!(scope.marker(&state, &inspection, index), saved);
    }

    #[test]
    fn preserves_ordered_sync_batches_and_rejects_substitutions() {
        for width in [40, 64] {
            let (state, inspection) = make_snapshot(width);
            let tips = ["one", "two"].map(|name| BranchTip {
                reference: format!("refs/heads/{name}"),
                oid: "f".repeat(width),
            });
            for branch in ["refs/heads/main", "refs/heads/two", "refs/heads/ui"] {
                let scope = Scope {
                    branch,
                    reparent: None,
                    descendants_only: false,
                    roots: vec!["refs/heads/api".into(), "refs/heads/mobile".into()],
                    landed: Some(Landing::Sync(tips.to_vec())),
                };
                let saved = scope.marker(&state, &inspection, 3);

                let (parsed, index) = Scope::parse(&saved).unwrap();

                assert!(parsed.valid_sync(&state, &inspection));
                assert_eq!(parsed.roots, scope.roots);
                assert_eq!(parsed.landed, scope.landed);
                assert_eq!(parsed.marker(&state, &inspection, index), saved);
                assert!(Scope::parse(&saved.replace("heads/one", "heads/alias")).is_none());
                assert!(Scope::parse(&saved[..saved.len() - 2]).is_none());
                assert!(Scope::parse(&saved.replace("sync-v1", "sync-v2")).is_none());
            }
        }
    }

    #[test]
    fn rejects_invalid_sync_records_even_with_matching_checksums() {
        let (state, inspection) = make_snapshot(40);
        let tip = BranchTip {
            reference: "refs/heads/one".into(),
            oid: "a".repeat(40),
        };
        let scope = Scope {
            branch: "refs/heads/main",
            reparent: None,
            descendants_only: false,
            roots: vec!["refs/heads/api".into()],
            landed: Some(Landing::Sync(vec![tip.clone()])),
        };
        let rejects = |scope: &Scope<'_>| {
            let saved = scope.marker(&state, &inspection, 0);

            let parsed = Scope::parse(&saved);

            assert!(
                parsed.is_none_or(|(scope, _)| !scope.valid_sync(&state, &inspection)),
                "{saved}"
            );
        };
        for reference in [
            "refs/heads/main",
            "refs/heads/mobile",
            "refs/heads/../bad",
            "refs/tags/no",
            "refs/heads/a.lock",
            "refs/heads/",
        ] {
            let invalid = BranchTip {
                reference: reference.into(),
                ..tip.clone()
            };
            rejects(&Scope {
                landed: Some(Landing::Sync(vec![invalid])),
                ..scope.clone()
            });
        }
        for oid in [
            "0".repeat(40),
            "g".repeat(40),
            "a".repeat(64),
            "a".repeat(39),
        ] {
            let invalid = BranchTip { oid, ..tip.clone() };
            rejects(&Scope {
                landed: Some(Landing::Sync(vec![invalid])),
                ..scope.clone()
            });
        }
        for tips in [vec![], vec![tip.clone(), tip]] {
            rejects(&Scope {
                landed: Some(Landing::Sync(tips)),
                ..scope.clone()
            });
        }
        for roots in [
            vec![],
            vec!["refs/heads/web".into()],
            vec!["refs/heads/api".into(); 2],
        ] {
            rejects(&Scope {
                roots,
                ..scope.clone()
            });
        }
        rejects(&Scope {
            branch: "refs/heads/mobile",
            ..scope.clone()
        });
        rejects(&Scope {
            reparent: Some(Reparent::Move),
            ..scope
        });
    }

    #[test]
    fn rejects_truncated_headers_and_invalid_indices_but_leaves_snapshot_and_bounds_to_resume() {
        for saved in [
            "",
            "refs/heads/api\n",
            "refs/heads/api\n\n",
            "refs/heads/api\n\n0\n",
            "refs/heads/api\n\n\n\n",
            "refs/heads/api\n\n-1\n\n",
            "refs/heads/api\n\n1x\n\n",
            "refs/heads/api\n\n18446744073709551616\n\n",
        ] {
            assert!(Scope::parse(saved).is_none(), "{saved:?}");
        }
        let saved = "refs/heads/api\n\n99\nrefs/heads/api\nincomplete snapshot\n";

        let (scope, index) = Scope::parse(saved).unwrap();

        assert_eq!(index, 99);
        assert!(scope.edges(&stack()).get(index).is_none());
    }

    #[test]
    fn rejects_invalid_roots_mixed_modes_and_malformed_move_tips() {
        let oid = "a".repeat(40);
        for selection in [
            "api",
            "refs/heads/api\tweb",
            "refs/heads/api\t\trefs/heads/web",
            "reorder\trefs/heads/web",
            "reorder\tweb\trefs/heads/api",
            "reorder\trefs/heads/web\t",
            "reorder\trefs/heads/web\tapi",
            "reorder\trefs/heads/web\trefs/heads/api\trefs/heads/ui",
            "move\trefs/heads/web\trefs/heads/api\tabc",
            &format!("move\trefs/heads/web\trefs/heads/api\t{}", "g".repeat(40)),
        ] {
            let saved = format!("refs/heads/api\n\n0\n{selection}\n");

            assert!(Scope::parse(&saved).is_none(), "{selection:?}");
        }
        for selection in [
            format!("move\trefs/heads/web\trefs/heads/api\t{oid}"),
            "reorder\trefs/heads/web\trefs/heads/api".into(),
        ] {
            let saved = format!("refs/heads/api\n{oid}\n0\n{selection}\n");

            assert!(Scope::parse(&saved).is_none(), "{selection:?}");
        }
    }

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
