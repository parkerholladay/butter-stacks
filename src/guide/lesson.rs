use super::*;
use crate::{stack, terminal::Color};
use catalog::{Block, intro};
use std::{collections::HashMap, io::IsTerminal, process::Stdio, sync::LazyLock};
use unicode_width::UnicodeWidthStr;

pub(super) const SEARCH: &str =
    "export const search = (items, q) => items.filter(item => item.includes(q));\n";
pub(super) const SORT: &str =
    "export const search = (items, q) => items.filter(item => item.includes(q)).sort();\n";
const EMPTY: &str =
    "export const search = (items, q) => q ? items.filter(item => item.includes(q)).sort() : [];\n";
pub(super) const WEB: &str =
    "import { search } from './api.js';\nconsole.table(search(['Tea', 'Bread'], 'e'));\n";
pub(super) const MAIN: &str = "refs/heads/main";
pub(super) const API: &str = "refs/heads/api";
pub(super) const UI: &str = "refs/heads/web";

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

pub(super) fn display(groups: &[&[Block]], color: Color) {
    let mut previous_command = None;
    for block in groups.iter().copied().flatten() {
        let is_command = matches!(block, Block::Command(_));
        if previous_command.is_some_and(|was_command| was_command != is_command) {
            println!();
        }
        previous_command = Some(is_command);
        match block {
            Block::Command(cmd) => println!("  {}", color.paint("36", cmd)),
            Block::Text(text) => display_text(text, color),
        }
    }
}

pub(super) fn display_text(text: &str, color: Color) {
    display_prose(text, color, "1");
}

pub(super) fn display_prose(text: &str, color: Color, style: &str) {
    static WIDTH: LazyLock<Option<u16>> = LazyLock::new(|| {
        io::stdout()
            .is_terminal()
            .then(crate::terminal::stdout_size)
            .flatten()
            .map(|(columns, _)| columns)
    });
    println!("{}", render_prose(text, color, style, *WIDTH));
}

fn render_prose(text: &str, color: Color, style: &str, width: Option<u16>) -> String {
    let mut visible = String::new();
    let mut spans = Vec::new();
    for (index, part) in text.split('`').enumerate() {
        if index % 2 == 1 {
            spans.push((visible.len()..visible.len() + part.len(), style));
            visible.push_str(part);
            continue;
        }
        for (index, span) in part.split("**").enumerate() {
            if index % 2 == 1 {
                spans.push((visible.len()..visible.len() + span.len(), "33"));
            }
            visible.push_str(span);
        }
    }

    // Replacing spaces with newlines preserves the byte ranges of styled spans.
    let mut wrapped = String::new();
    let width = width
        .filter(|&w| w > 0)
        .map(usize::from)
        .unwrap_or(usize::MAX);
    let mut column = 0;
    for (index, word) in visible.split(' ').enumerate() {
        let cells = word.width();
        if index > 0 {
            if column + 1 + cells > width {
                wrapped.push('\n');
                column = 0;
            } else {
                wrapped.push(' ');
                column += 1;
            }
        }
        wrapped.push_str(word);
        column += cells;
    }
    let mut result = String::new();
    let mut start = 0;
    for (range, code) in spans {
        result.push_str(&wrapped[start..range.start]);
        start = range.end;
        result.push_str(&color.paint(code, &wrapped[range]));
    }
    result.push_str(&wrapped[start..]);
    result
}

pub(super) fn display_continuation(preview: bool, color: Color) {
    let command = if preview {
        "bs guide --next --dry-run"
    } else {
        "bs guide --next"
    };
    println!("  {}", color.paint("36", command));
}

impl Goal {
    pub(super) fn teach(
        self,
        root: &Path,
        next: bool,
        preview: bool,
        color: Color,
    ) -> CliResult<()> {
        let step = match self {
            Self::Return => {
                display(&[intro::RETURN], color);
                println!();
                display_continuation(preview, color);
                return Ok(());
            }
            Self::Init => intro::INIT,
            Self::Down => intro::DOWN,
            Self::Up => intro::UP,
            Self::Switch(cmd) => {
                display(&[intro::SWITCH, &[Block::Command(cmd)], intro::NEXT], color);
                return Ok(());
            }
            Self::Edit(content, pending) => {
                let file = if content == WEB { "web.js" } else { "api.js" };
                let step = match content {
                    SEARCH => intro::SEARCH,
                    WEB => intro::WEB,
                    SORT => intro::SORT,
                    EMPTY => intro::EMPTY,
                    _ => unreachable!(),
                };
                if !pending && (!next || preview) {
                    let prose = step
                        .iter()
                        .take_while(|b| matches!(b, Block::Text(_)))
                        .count();
                    if next {
                        display_text(&format!("`Would prepare` {file} (unstaged)."), color);
                        println!();
                    }
                    display(&[&step[..prose]], color);
                    println!();
                    if preview {
                        display_prose(
                            &format!("Run `bs guide --next` to prepare {file}."),
                            color,
                            "36",
                        );
                        return Ok(());
                    }
                    display_text(&format!("Prepare {file} first:"), color);
                    println!();
                    display(&[intro::NEXT], color);
                    return Ok(());
                }
                if !pending {
                    prepare(root, file, content)?;
                    display_text(&format!("Prepared {file} (unstaged)."), color);
                    println!();
                }
                step
            }
            Self::Restack => intro::RESTACK,
            Self::Complete => {
                display(&[intro::COMPLETE], color);
                return Ok(());
            }
        };
        display(&[step, intro::NEXT], color);
        Ok(())
    }
}

pub(super) fn prepare(root: &Path, file: &str, content: &str) -> CliResult<()> {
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

// Each lesson commit changes one file. Read those blobs and the index together.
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

pub(super) fn check_operations(root: &Path) -> CliResult<()> {
    let dir = root.join(".git");
    crate::create::ensure_no_other_operation(&dir)?;
    if exists(&dir.join("rebase-merge"))? {
        return Err(warning("practice rebase in progress")
            .inspect("git status")
            .text(" and finish or abort the rebase before continuing"));
    }
    for name in ["index.lock", "butter-stacks.lock"] {
        if exists(&dir.join(name))? {
            return Err(warning("practice operation in progress").inspect("git status"));
        }
    }
    Ok(())
}

pub(super) fn read_refs(root: &Path) -> CliResult<String> {
    git(
        root,
        &["for-each-ref", "--format=%(refname) %(objectname)%(symref)"],
    )
}

pub(super) fn parse_practice_tips(refs: &str) -> CliResult<HashMap<&str, &str>> {
    let tips: HashMap<_, _> = refs
        .lines()
        .filter_map(|line| line.split_once(' '))
        .collect();
    if tips.keys().any(|name| !matches!(*name, MAIN | API | UI)) {
        return Err(warning("unexpected refs in the practice repository")
            .text("; only the main, api and web branches belong here")
            .inspect("git show-ref"));
    }
    Ok(tips)
}

pub(super) fn read_log(root: &Path) -> CliResult<String> {
    git(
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
            "--format=%H %P%x09%s",
        ],
    )
}

pub(super) struct Change<'a> {
    pub parent: &'a str,
    pub subject: &'a str,
    pub file: &'a str,
    pub blob: &'a str,
    pub modified: bool,
}

pub(super) fn parse_log(log: &str) -> CliResult<HashMap<&str, Change<'_>>> {
    let mut commits = HashMap::new();
    let mut lines = log.lines().filter(|l| !l.is_empty());
    while let Some(header) = lines.next() {
        if header.starts_with(':') {
            return Err(mismatch());
        }
        let (ids, subject) = header.split_once('\t').ok_or_else(mismatch)?;
        let (oid, parent) = ids.split_once(' ').ok_or_else(mismatch)?;
        let (change, file) = lines
            .next()
            .and_then(|l| l.split_once('\t'))
            .ok_or_else(mismatch)?;
        let fields: Vec<_> = change.split(' ').collect();
        let (blob, modified) = match fields[..] {
            [":000000", "100644", _, blob, "A"] => (blob, false),
            [":100644", "100644", _, blob, "M"] => (blob, true),
            _ => return Err(mismatch()),
        };
        commits.insert(
            oid,
            Change {
                parent,
                subject,
                file,
                blob,
                modified,
            },
        );
    }
    Ok(commits)
}

pub(super) fn inspect(root: &Path, main: &str) -> CliResult<Goal> {
    check_operations(root)?;
    let state = root.join(".git/butter-stacks");
    let tracking = if exists(&state)? {
        Some(stack::parse_state(&fs::read(state).map_err(io_error)?)?)
    } else {
        None
    };
    let refs = read_refs(root)?;
    let tips = parse_practice_tips(&refs)?;
    let head = git(root, &["symbolic-ref", "--no-recurse", "HEAD"])?;
    let head = head.trim();
    if !tips.contains_key(head) || tips.get(MAIN) != Some(&main) {
        return Err(mismatch());
    }
    let log = read_log(root)?;
    let commits = parse_log(&log)?;
    if commits.values().any(|c| c.modified) {
        return Err(mismatch());
    }
    let staged = git(root, &["ls-files", "-sv"])?;
    let (index, blobs) = read_index_and_blobs(root, &staged, &commits)?;
    let added = |oid, parent, name| {
        let change = commits.get(oid).ok_or_else(mismatch)?;
        if (change.parent, change.file) != (parent, name) {
            return Err(mismatch());
        }
        blobs
            .get(change.blob)
            .map(String::as_str)
            .ok_or_else(mismatch)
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
        let base = commits.get(web).ok_or_else(mismatch)?.parent;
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
    let edit = match goal {
        Goal::Edit(content, _) => Some(content),
        _ => None,
    };
    let status = check_files(root, edit, expected, index, &blobs)?;
    match (edit, status) {
        (Some(content), Edit::Unstaged | Edit::Staged) => Ok(Goal::Edit(content, true)),
        _ => Ok(goal),
    }
}

type Index<'a> = HashMap<&'a str, &'a str>;
type Blobs = HashMap<String, String>;

pub(super) fn read_index_and_blobs<'a>(
    root: &Path,
    staged: &'a str,
    commits: &HashMap<&str, Change<'_>>,
) -> CliResult<(Index<'a>, Blobs)> {
    let mut index = HashMap::new();
    for row in staged.lines() {
        let (entry, file) = row.split_once('\t').ok_or_else(mismatch)?;
        let fields: Vec<_> = entry.split(' ').collect();
        let ["H", "100644", oid, "0"] = fields[..] else {
            return Err(warning("unexpected practice index").inspect("git status"));
        };
        if !matches!(file, ".gitattributes" | "api.js" | "web.js") {
            return Err(unexpected_files("unexpected staged file"));
        }
        index.insert(file, oid);
    }
    let blobs = read_blobs(
        root,
        commits
            .values()
            .map(|c| c.blob)
            .chain(index.values().copied()),
    )?;
    Ok((index, blobs))
}

pub(super) enum Edit {
    Clean,
    Unstaged,
    Staged,
}

fn unexpected_files(problem: &str) -> Diagnostic {
    warning(problem)
        .inspect("git status")
        .text(" and check the practice directory for hidden entries and empty directories")
}

pub(super) fn check_files(
    root: &Path,
    edit: Option<&'static str>,
    mut expected: HashMap<&str, &str>,
    index: HashMap<&str, &str>,
    blobs: &HashMap<String, String>,
) -> CliResult<Edit> {
    let dirty = || unexpected_files("unexpected practice files or staged changes");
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
        return Ok(Edit::Clean);
    }
    if let Some(content) = edit {
        expected.insert(if content == WEB { "web.js" } else { "api.js" }, content);
        if matches_files(&expected) && (clean_index || matches_index(&expected)) {
            return Ok(if clean_index {
                Edit::Unstaged
            } else {
                Edit::Staged
            });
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
fn wraps_visible_words_without_losing_inline_style_or_punctuation() {
    let text = "看 `git status`, then e\u{301}.";

    let styled = render_prose(text, Color(true), "1", Some(6));
    let plain = render_prose(text, Color(false), "1", Some(6));

    assert_eq!(styled, "看 \x1b[1mgit\nstatus\x1b[0m,\nthen\ne\u{301}.");
    assert_eq!(plain, "看 git\nstatus,\nthen\ne\u{301}.");
    assert_eq!(
        render_prose(text, Color(false), "1", Some(5)),
        "看\ngit\nstatus,\nthen\ne\u{301}."
    );
    assert_eq!(
        render_prose(text, Color(false), "1", Some(7)),
        "看 git\nstatus,\nthen e\u{301}."
    );
    for width in [None, Some(0)] {
        assert_eq!(
            render_prose(text, Color(false), "1", width),
            "看 git status, then e\u{301}."
        );
    }
}

#[test]
fn wraps_attention_without_styling_punctuation_or_parsing_code() {
    let text = "看 **one two**, `**`.";

    let styled = render_prose(text, Color(true), "1", Some(6));
    let plain = render_prose(text, Color(false), "1", Some(6));

    assert_eq!(styled, "看 \x1b[33mone\ntwo\x1b[0m,\n\x1b[1m**\x1b[0m.");
    assert_eq!(plain, "看 one\ntwo,\n**.");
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
