use std::{
    io::{self, Read, Write},
    process::ExitCode,
};

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "command", rename_all = "snake_case", deny_unknown_fields)]
enum Lesson {
    Create {
        depth: String,
        outcome: String,
        parent: String,
        branch: String,
        parent_oid: String,
        branch_oid: String,
    },
}

fn main() -> ExitCode {
    if std::env::args_os().nth(1).is_some() {
        return reject_input();
    }
    let mut input = Vec::new();
    if io::stdin().take(4097).read_to_end(&mut input).is_err()
        || input.len() > 4096
        || !input.trim_ascii_start().starts_with(b"{")
    {
        return reject_input();
    }
    let Some(text) = serde_json::from_slice(&input).ok().and_then(render) else {
        return reject_input();
    };
    if io::stdout().write_all(text.as_bytes()).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn reject_input() -> ExitCode {
    eprintln!("bs-education: expected one valid create result (up to 4096 bytes)");
    ExitCode::FAILURE
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn is_safe_branch(name: &str) -> bool {
    !matches!(name, "@" | "HEAD")
        && !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && name
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"~^:?*[\\".contains(&b))
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

fn is_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && value.contains(|c| c != '0')
}

fn render(lesson: Lesson) -> Option<String> {
    let Lesson::Create {
        depth,
        outcome,
        parent,
        branch,
        parent_oid,
        branch_oid,
    } = lesson;
    if !matches!(depth.as_str(), "standard" | "deep")
        || !is_safe_branch(&parent)
        || !is_safe_branch(&branch)
        || parent == branch
        || parent.starts_with(&format!("{branch}/"))
        || branch.starts_with(&format!("{parent}/"))
        || !is_oid(&parent_oid)
        || !is_oid(&branch_oid)
        || parent_oid.len() != branch_oid.len()
    {
        return None;
    }
    let (commit, result) = match outcome.as_str() {
        "branch_only" if parent_oid == branch_oid => {
            ("", include_str!("../lessons/branch-only.md").to_owned())
        }
        "committed" if parent_oid != branch_oid => (
            "\n    git commit",
            format!(include_str!("../lessons/committed.md"), tip = branch_oid),
        ),
        _ => return None,
    };
    let mut text = format!(
        include_str!("../lessons/create.md"),
        parent = quote(&parent),
        branch = quote(&branch),
        cutoff = parent_oid,
        commit = commit,
        result = result,
    );
    if depth == "deep" {
        text.push_str(&format!(
            include_str!("../lessons/deep.md"),
            parent_ref = quote(&format!("refs/heads/{parent}")),
            branch_ref = quote(&format!("refs/heads/{branch}")),
        ));
    }
    Some(text)
}
