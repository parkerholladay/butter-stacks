use super::{Edge, StackState, nav, short, stack::Inspection};

pub(super) struct Scope<'a> {
    pub branch: &'a str,
    pub landed: Option<&'a str>,
    // Empty for a branch-relative restack. Sync can leave multiple roots.
    pub roots: Vec<String>,
}

impl<'a> Scope<'a> {
    pub fn edges<'s>(&self, state: &'s StackState) -> Vec<&'s Edge> {
        if self.roots.is_empty() {
            return state.relative(self.branch);
        }
        self.roots
            .iter()
            .flat_map(|root| state.subtree(root))
            .collect()
    }

    pub fn rerun(&self, state: &StackState, remaining: &[&Edge]) -> crate::Diagnostic {
        let advice = crate::Diagnostic::advice("After handling any active rebase, retry ");
        if self.roots.is_empty() {
            return advice
                .text("this scope: ")
                .command(format!(
                    "git switch {}",
                    nav::bash_quote(short(self.branch))
                ))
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
            self.roots.join("\t")
        );
        for edge in self.edges(state) {
            saved.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                edge.child,
                edge.parent,
                edge.cutoff,
                inspection.tips[&edge.child].oid,
                inspection.tips[&edge.parent].oid
            ));
        }
        saved
    }

    pub fn parse(saved: &'a str) -> Option<(Self, usize)> {
        let mut lines = saved.lines();
        let branch = lines.next()?;
        let landed = lines.next()?;
        let index = lines.next()?.parse().ok()?;
        let roots = lines
            .next()?
            .split_terminator('\t')
            .map(str::to_owned)
            .collect();
        Some((
            Self {
                branch,
                landed: (!landed.is_empty()).then_some(landed),
                roots,
            },
            index,
        ))
    }
}
