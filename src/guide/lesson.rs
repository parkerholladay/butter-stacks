use super::*;
use crate::{stack, terminal::Color};
use std::{collections::HashMap, process::Stdio};

const SEARCH: &str =
    "export const search = (items, q) => items.filter(item => item.includes(q));\n";
const SORT: &str =
    "export const search = (items, q) => items.filter(item => item.includes(q)).sort();\n";
const EMPTY: &str =
    "export const search = (items, q) => q ? items.filter(item => item.includes(q)).sort() : [];\n";
const WEB: &str =
    "import { search } from './api.js';\nconsole.table(search(['Tea', 'Bread'], 'e'));\n";
const MAIN: &str = "refs/heads/main";
const API: &str = "refs/heads/api";
const UI: &str = "refs/heads/web";

#[derive(PartialEq, Debug)]
pub(super) enum Goal {
    Return,
    Init,
    Down,
    Up,
    Switch(&'static str),
    Edit(&'static str, bool),
    Restack,
    Complete,
}

impl Goal {
    pub(super) fn teach(
        self,
        root: &Path,
        next: bool,
        preview: bool,
        color: Color,
    ) -> CliResult<()> {
        let (why, commands): (_, &[&str]) = match self {
            Self::Return => ("Continue inside this folder.", &[]),
            Self::Init => (
                "Build catalog search in two layers. Set main as the trunk first.",
                &["bs init main"],
            ),
            Self::Down => (
                "Find ◉ web above its parent api above main. Go down to review api.",
                &["bs ls", "bs down"],
            ),
            Self::Up => (
                "The child is aligned. Go up to see both fixes on web.",
                &["bs up"],
            ),
            Self::Switch(cmd) => ("Return to the lesson branch.", &[cmd]),
            Self::Edit(content, pending) => {
                let file = if content == WEB { "web.js" } else { "api.js" };
                let (goal, cmds): (_, &[&str]) = match content {
                    SEARCH => (
                        "Add search on api above main. -a stages everything, so check for just api.js.",
                        &["git status", "bs create api -am \"Search the catalog\""],
                    ),
                    WEB => (
                        "Add the display as a child of api. Expect ◉ (current) web above api above main.",
                        &[
                            "git status",
                            "bs create web -am \"Show search results\"",
                            "bs ls",
                            "bs down",
                        ],
                    ),
                    SORT => (
                        "Review 1: sort the results. -u stages tracked changes; -n keeps the message.\nbs modify amends api and restacks web for you. You'll return to api.",
                        &["git diff HEAD -- api.js", "bs modify -u -n", "bs ls --long"],
                    ),
                    _ => (
                        "Review 2: ignore empty queries. This time, amend api with Git alone.\nweb still builds on the previous api commit.",
                        &[
                            "git diff HEAD -- api.js",
                            "git add api.js",
                            "git commit --amend --no-edit",
                        ],
                    ),
                };
                if !pending && !next {
                    println!("{goal}\nPrepare {file} first:");
                    ("", &[])
                } else {
                    if !pending && preview {
                        println!("{} {file} (unstaged).", color.bold("Would prepare"));
                    } else if !pending {
                        prepare(root, file, content)?;
                        println!("Prepared {file} (unstaged).");
                    }
                    (goal, cmds)
                }
            }
            Self::Restack => (
                "Preview the restack first. The saved cutoff is the previous api commit.\nOnly the work after it belongs to web. Here, bs restack replays just the\ndisplay commit onto the updated api.",
                &["bs ls", "bs restack --dry-run", "bs restack", "bs up"],
            ),
            Self::Complete => (
                "Both fixes reached web with one display commit. Inspect the stack:",
                &["bs ls --long"],
            ),
        };
        if !why.is_empty() {
            println!("{why}");
        }
        for cmd in commands {
            println!("  {}", color.paint("36", cmd));
        }
        if self == Self::Complete {
            println!(
                "In a configured GitHub project, {} from web would publish two PRs:\napi → main, then web → api. From api it excludes web unless you use --stack.\nEven {} needs authenticated gh and a remote.\n  {}\nLeave with cd .. and inspect before manually removing this folder.",
                color.bold("bs submit"),
                color.bold("bs submit --dry-run"),
                color.paint("36", "bs help submit")
            );
        } else {
            println!("  {}", color.paint("36", "bs guide --next"));
        }
        Ok(())
    }
}

fn prepare(root: &Path, file: &str, content: &str) -> CliResult<()> {
    let path = root.join(file);
    if matches!(content, SEARCH | WEB) {
        return write_new(&path, content);
    }
    let mut temp = tempfile::NamedTempFile::new_in(root).map_err(io_error)?;
    temp.write_all(content.as_bytes()).map_err(io_error)?;
    temp.persist(path).map_err(|e| io_error(e.error))?;
    Ok(())
}

fn mismatch() -> Diagnostic {
    warning("unexpected practice history or tracking").inspect("bs ls --long")
}

// Every lesson commit adds exactly one file. Read those blobs and the index together.
fn read_blobs<'a>(
    root: &Path,
    ids: impl Iterator<Item = &'a str>,
) -> CliResult<HashMap<String, String>> {
    let mut child = command(root, &["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(io_error)?;
    let mut input = child.stdin.take().unwrap();
    for id in ids {
        writeln!(input, "{id}").map_err(io_error)?;
    }
    drop(input);
    let out = child.wait_with_output().map_err(io_error)?;
    if !out.status.success() {
        return Err(mismatch());
    }
    let text = git::decode_stdout(out.stdout)?;
    let mut rest = text.as_str();
    let mut blobs = HashMap::new();
    while let Some((header, body)) = rest.split_once('\n') {
        let (id, size) = header.split_once(" blob ").ok_or_else(mismatch)?;
        let len = size.parse().map_err(|_| mismatch())?;
        let (data, after) = body.split_at_checked(len).ok_or_else(mismatch)?;
        blobs.insert(id.to_owned(), data.to_owned());
        rest = after.strip_prefix('\n').ok_or_else(mismatch)?;
    }
    Ok(blobs)
}

pub(super) fn inspect(root: &Path, main: &str) -> CliResult<Goal> {
    let dir = root.join(".git");
    crate::create::ensure_no_other_operation(&dir)?;
    for name in ["rebase-merge", "index.lock", "butter-stacks.lock"] {
        if exists(&dir.join(name))? {
            return Err(warning("practice operation in progress").inspect("git status"));
        }
    }
    let state = dir.join("butter-stacks");
    let tracking = if exists(&state)? {
        Some(stack::parse_state(&fs::read(state).map_err(io_error)?)?)
    } else {
        None
    };
    let refs = git(
        root,
        &["for-each-ref", "--format=%(refname) %(objectname)%(symref)"],
    )?;
    let tips: HashMap<_, _> = refs.lines().filter_map(|l| l.split_once(' ')).collect();
    let head = git(root, &["symbolic-ref", "--no-recurse", "HEAD"])?;
    let head = head.trim();
    if !tips.contains_key(head)
        || tips.get(MAIN) != Some(&main)
        || tips.keys().any(|k| !matches!(*k, MAIN | API | UI))
    {
        return Err(mismatch());
    }
    let log = git(
        root,
        &[
            "log",
            "--branches",
            "-5",
            "--raw",
            "--root",
            "--no-show-signature",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-abbrev",
            "--format=%H %P",
        ],
    )?;
    let mut commits = HashMap::new();
    let mut lines = log.lines().filter(|l| !l.is_empty());
    while let Some(header) = lines.next() {
        let (oid, parent) = header.split_once(' ').ok_or_else(mismatch)?;
        let (change, file) = lines
            .next()
            .and_then(|l| l.split_once('\t'))
            .ok_or_else(mismatch)?;
        let fields: Vec<_> = change.split(' ').collect();
        let [":000000", "100644", _, blob, "A"] = fields[..] else {
            return Err(mismatch());
        };
        commits.insert(oid, (parent, file, blob));
    }
    let staged = git(root, &["ls-files", "-sv"])?;
    let mut index = HashMap::new();
    for row in staged.lines() {
        let (entry, file) = row.split_once('\t').ok_or_else(mismatch)?;
        let fields: Vec<_> = entry.split(' ').collect();
        let ["H", "100644", oid, "0"] = fields[..] else {
            return Err(warning("unexpected practice index").inspect("git status"));
        };
        if !matches!(file, ".gitattributes" | "api.js" | "web.js") {
            return Err(warning("unexpected staged file").inspect("git status"));
        }
        index.insert(file, oid);
    }
    let blobs = read_blobs(
        root,
        commits.values().map(|c| c.2).chain(index.values().copied()),
    )?;
    let added = |oid, parent, name| {
        let &(p, file, blob) = commits.get(oid).ok_or_else(mismatch)?;
        if (p, file) != (parent, name) {
            return Err(mismatch());
        }
        blobs.get(blob).map(String::as_str).ok_or_else(mismatch)
    };
    if added(main, "", ".gitattributes")? != ATTRIBUTES {
        return Err(mismatch());
    }
    let mut edges = vec![];
    let api = tips
        .get(API)
        .map(|id| added(*id, main, "api.js"))
        .transpose()?;
    if api.is_some() {
        edges.push((API, MAIN, main));
    }
    let web_base = if let Some(web) = tips.get(UI) {
        let base = commits.get(web).ok_or_else(mismatch)?.0;
        if added(*web, base, "web.js")? != WEB {
            return Err(mismatch());
        }
        edges.push((UI, API, base));
        Some((base, added(base, main, "api.js")?))
    } else {
        None
    };
    if let Some(s) = &tracking {
        if s.trunk != MAIN
            || !s
                .edges
                .iter()
                .map(|e| (e.child.as_str(), e.parent.as_str(), e.cutoff.as_str()))
                .eq(edges)
        {
            return Err(mismatch());
        }
    } else if !edges.is_empty() {
        return Err(mismatch());
    }
    let aligned = web_base.is_some_and(|(base, _)| tips.get(API) == Some(&base));
    let goal = plan(
        tracking.is_some(),
        head,
        api,
        web_base.map(|b| b.1),
        aligned,
    )?;
    let mut expected = HashMap::from([(".gitattributes", ATTRIBUTES)]);
    if head == API {
        expected.insert("api.js", api.ok_or_else(mismatch)?);
    } else if head == UI {
        expected.insert("api.js", web_base.ok_or_else(mismatch)?.1);
        expected.insert("web.js", WEB);
    }
    check_files(root, goal, expected, index, &blobs)
}

fn check_files(
    root: &Path,
    goal: Goal,
    mut expected: HashMap<&str, &str>,
    index: HashMap<&str, &str>,
    blobs: &HashMap<String, String>,
) -> CliResult<Goal> {
    let dirty = || warning("unexpected practice files or staged changes").inspect("git status");
    let mut files = HashMap::new();
    for item in fs::read_dir(root).map_err(io_error)? {
        let path = item.map_err(io_error)?.path();
        if path == root.join(".git") {
            continue;
        }
        let name = path.file_name().unwrap().to_str().ok_or_else(dirty)?;
        if !matches!(name, ".gitattributes" | "api.js" | "web.js")
            || !exists(&path)?
            || !is_single_file(&path)?
        {
            return Err(dirty());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let meta = path.metadata().map_err(io_error)?;
            if meta.mode() & 0o100 != 0 {
                return Err(dirty());
            }
        }
        files.insert(name.to_owned(), fs::read_to_string(path).map_err(io_error)?);
    }
    let matches_index = |snapshot: &HashMap<_, _>| {
        index.len() == snapshot.len()
            && index
                .iter()
                .all(|(file, id)| blobs.get(*id).map(String::as_str) == snapshot.get(file).copied())
    };
    let matches_files = |snapshot: &HashMap<_, _>| {
        files.len() == snapshot.len()
            && snapshot
                .iter()
                .all(|(file, data)| files.get(*file).map(String::as_str) == Some(*data))
    };
    let clean_index = matches_index(&expected);
    if clean_index && matches_files(&expected) {
        return Ok(goal);
    }
    if let Goal::Edit(content, _) = goal {
        expected.insert(if content == WEB { "web.js" } else { "api.js" }, content);
        if matches_files(&expected) && (clean_index || matches_index(&expected)) {
            return Ok(Goal::Edit(content, true));
        }
    }
    Err(dirty())
}

fn plan(
    initialized: bool,
    head: &str,
    api: Option<&str>,
    base: Option<&str>,
    aligned: bool,
) -> CliResult<Goal> {
    use Goal::*;
    let goal = match (api, base) {
        (None, None) if !initialized => Init,
        (None, None) => Edit(SEARCH, false),
        (Some(SEARCH), None) => Edit(WEB, false),
        (Some(SEARCH), Some(SEARCH)) if aligned => Edit(SORT, false),
        (Some(SORT), Some(SORT)) if aligned => Edit(EMPTY, false),
        (Some(EMPTY), Some(SORT)) => Restack,
        (Some(EMPTY), Some(EMPTY)) if aligned => Complete,
        _ => return Err(mismatch()),
    };
    Ok(match (&goal, head) {
        (Complete, API) => Up,
        (Complete, MAIN) => Switch("git switch web"),
        (Complete, UI) => Complete,
        (_, UI) => Down,
        (_, MAIN) if api.is_some() => Switch("git switch api"),
        _ => goal,
    })
}

#[test]
fn distinguishes_replay_from_a_new_parent_with_identical_contents() {
    assert!(plan(true, UI, Some(EMPTY), Some(EMPTY), false).is_err());
    assert_eq!(
        plan(true, API, Some(EMPTY), Some(SORT), false).unwrap(),
        Goal::Restack
    );
    assert_eq!(
        plan(true, UI, Some(EMPTY), Some(EMPTY), true).unwrap(),
        Goal::Complete
    );
}
