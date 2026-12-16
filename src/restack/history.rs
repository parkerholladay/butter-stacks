use super::{Result, git};

#[derive(Clone, Copy)]
pub(super) enum History<'a> {
    Local,
    Preview(&'a git::PreviewRepo),
}

impl History<'_> {
    pub fn merge_bases(self, child: &str, parent: &str, trunk: Option<&str>) -> Result<String> {
        // Git compares the first commit with a hypothetical merge of the rest.
        let mut args = vec!["merge-base", "--all", child, parent];
        args.extend(trunk);
        let output = self.output(&args)?;
        if !output.status.success() {
            return Err(crate::failure("cannot verify shared history").stderr(&output.stderr));
        }
        git::decode_stdout(output.stdout)
    }

    pub fn output(self, args: &[&str]) -> Result<git::GitOutput> {
        match self {
            Self::Local => Ok(git::run_git_output(args)?),
            Self::Preview(repo) => repo
                .command(args)
                .output()
                .map(Into::into)
                .map_err(|e| format!("cannot run Git for preview: {e}").into()),
        }
    }

    pub fn is_ancestor(self, ancestor: &str, descendant: &str) -> Result<bool> {
        if matches!(self, Self::Local) {
            return git::is_ancestor(ancestor, descendant);
        }
        let output = self.output(&["merge-base", "--is-ancestor", ancestor, descendant])?;
        if output.stderr.is_empty() && output.stdout.is_empty() {
            match output.status.code() {
                Some(0) => return Ok(true),
                Some(1) => return Ok(false),
                _ => {}
            }
        }
        Err(crate::failure("cannot verify ancestry").stderr(&output.stderr))
    }

    pub fn has_commit(self, oid: &str) -> Result<bool> {
        if matches!(self, Self::Local) {
            return git::has_cutoff_commit(oid);
        }
        let output = self.output(&["cat-file", "-t", oid])?;
        Ok(output.status.success() && output.stdout.trim_ascii() == b"commit")
    }
}
