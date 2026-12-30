use super::*;
use crate::terminal::Color;
use lesson::{API, Edit, MAIN, SEARCH, SORT, UI, WEB};
use std::collections::HashMap;

const SEARCH_TITLE: &str = "Search the catalog";
const WEB_TITLE: &str = "Show search results";
const FIXUP_TITLE: &str = "fixup! Search the catalog";
const GRAPH: &str = "git log --oneline --decorate --graph --all";

pub(super) fn setup(root: &Path) -> CliResult<String> {
    for (branch, file, contents, subject) in [
        ("api", "api.js", SEARCH, SEARCH_TITLE),
        ("web", "web.js", WEB, WEB_TITLE),
    ] {
        git(root, &["switch", "-q", "-c", branch])?;
        write_new(&root.join(file), contents)?;
        git(root, &["add", file])?;
        git(root, &["commit", "-q", "-m", subject])?;
    }
    git(root, &["rev-parse", MAIN, API, UI])
}

fn with_restart(problem: Diagnostic) -> Diagnostic {
    problem
        .text(". If unsure, leave the fixup directory, move it aside to keep your work and restart with ")
        .command("bs guide fixup")
}

fn mismatch() -> Diagnostic {
    with_restart(warning("unexpected fixup history").inspect(GRAPH))
}

#[derive(PartialEq)]
enum State {
    Prepare,
    Unstaged,
    Staged,
    Committed,
    Complete,
}

fn inspect(root: &Path, original: &[String]) -> CliResult<State> {
    lesson::check_operations(root)?;
    if exists(&root.join(".git/butter-stacks"))? {
        return Err(with_restart(
            warning("unexpected tracking in the fixup practice repository")
                .text("; this exercise uses ordinary Git branches without Butter Stacks tracking"),
        ));
    }
    if fs::read_to_string(root.join(".git/HEAD"))
        .map_err(io_error)?
        .trim()
        != "ref: refs/heads/web"
    {
        return Err(warning("fixup practice requires the web branch")
            .inspect("git status")
            .text(" and preserve any changes before running ")
            .command("git switch web"));
    }
    let [main, api, web] = original else {
        return Err(mismatch());
    };
    let (main, api, web) = (main.as_str(), api.as_str(), web.as_str());
    let refs = lesson::read_refs(root)?;
    let tips = lesson::parse_practice_tips(&refs)?;
    if tips.get(MAIN) != Some(&main) {
        return Err(mismatch());
    }
    let api_tip = *tips.get(API).ok_or_else(mismatch)?;
    let web_tip = *tips.get(UI).ok_or_else(mismatch)?;
    let log = lesson::read_log(root)?;
    let commits = lesson::parse_log(&log).map_err(|_| mismatch())?;
    let staged = git(root, &["ls-files", "-sv"])?;
    let (index, blobs) = lesson::read_index_and_blobs(root, &staged, &commits)?;
    let check = |(id, revision): (&str, &'static str),
                 parent,
                 subject,
                 file: &'static str,
                 content,
                 modified| {
        let change = commits.get(id).ok_or_else(mismatch)?;
        if change.subject != subject {
            let problem = if subject == FIXUP_TITLE {
                warning("expected the fixup on web to target api")
            } else {
                warning(format!("unexpected commit subject at {revision}"))
            };
            return Err(with_restart(problem.inspect(GRAPH)));
        }
        if (change.parent, change.file, change.modified) != (parent, file, modified) {
            return Err(mismatch());
        }
        if blobs.get(change.blob).map(String::as_str) != Some(content) {
            return Err(with_restart(
                warning(format!("unexpected committed contents of {file}"))
                    .inspect(&format!("git show {revision}:{file}")),
            ));
        }
        Ok(())
    };
    check(
        (main, "main"),
        "",
        "Start the catalog",
        ".gitattributes",
        ATTRIBUTES,
        false,
    )?;
    let tip = commits.get(web_tip).ok_or_else(mismatch)?;
    let state = if web_tip == web || tip.parent == web {
        if api_tip != api {
            return Err(mismatch());
        }
        check((api, "api"), main, SEARCH_TITLE, "api.js", SEARCH, false)?;
        let display = if web_tip == web { "web" } else { "web^" };
        check((web, display), api, WEB_TITLE, "web.js", WEB, false)?;
        if web_tip == web {
            State::Prepare
        } else {
            check((web_tip, "web"), web, FIXUP_TITLE, "api.js", SORT, true)?;
            State::Committed
        }
    } else {
        check(
            (web_tip, "web"),
            tip.parent,
            WEB_TITLE,
            "web.js",
            WEB,
            false,
        )?;
        check(
            (tip.parent, "web^"),
            main,
            SEARCH_TITLE,
            "api.js",
            SORT,
            false,
        )?;
        if api_tip != tip.parent {
            return Err(warning("api does not point to the rewritten parent of web")
                .text("; without ")
                .reference("--update-refs")
                .text(", api can stay behind")
                .inspect(GRAPH)
                .text(" and ")
                .command("git show web^:api.js")
                .text(" before correcting api and retrying"));
        }
        State::Complete
    };
    let awaiting_edit = state == State::Prepare;
    let expected = HashMap::from([
        (".gitattributes", ATTRIBUTES),
        ("api.js", if awaiting_edit { SEARCH } else { SORT }),
        ("web.js", WEB),
    ]);
    let edit = lesson::check_files(root, awaiting_edit.then_some(SORT), expected, index, &blobs)?;
    Ok(match edit {
        Edit::Clean => state,
        Edit::Unstaged => State::Unstaged,
        Edit::Staged => State::Staged,
    })
}

pub(super) fn run(
    root: &Path,
    new: bool,
    next: bool,
    preview: bool,
    cd: &str,
    color: Color,
) -> CliResult<()> {
    let original = if new {
        None
    } else {
        Some(verify(root, FIXUP)?)
    };
    let outside = !new && !inside(root)?;
    if next && outside {
        return Err(warning("return to the practice directory first").text(format!(": {cd}")));
    }
    let state = match &original {
        Some(saved) if !outside => Some(inspect(root, saved)?),
        _ => None,
    };
    let prepare = state == Some(State::Prepare) && next;
    let step = match state {
        None => "start",
        Some(State::Prepare) if !prepare || preview => "prepare",
        Some(State::Prepare | State::Unstaged) => "unstaged",
        Some(State::Staged) => "staged",
        Some(State::Committed) => "committed",
        Some(State::Complete) => "complete",
    };
    let lesson = crate::education::guide(FIXUP, step)?;
    if !preview {
        if new {
            start(root, FIXUP)
                .map_err(|e| e.text(format!("; inspect {} before retrying", root.display())))?;
        } else if prepare {
            let saved = verify(root, FIXUP)?;
            if Some(&saved) != original.as_ref() || inspect(root, &saved)? != State::Prepare {
                return Err(warning("practice changed; review with ").command("bs guide fixup"));
            }
            lesson::prepare(root, "api.js", SORT)?;
        }
    }
    if !next {
        print!("{}", color.stdout_logo());
    }
    if preview {
        display_preview(color);
        if new {
            lesson::display_text(
                "`Would create` a practice repository with local Git settings at",
                color,
            );
            println!("{}\n", root.display());
            lesson::display_text(
                "Stack: main → api (api.js) → web (web.js). Start on web.",
                color,
            );
            println!();
            lesson::display_prose("Run `bs guide fixup` to begin.", color, "36");
            return Ok(());
        }
        if prepare {
            lesson::display_text("`Would prepare` api.js (unstaged).", color);
        }
        println!();
    } else if prepare {
        lesson::display_text("Prepared api.js (unstaged).", color);
        println!();
    }
    if outside || new {
        lesson::display_text("Enter the fixup practice directory first:", color);
        println!("\n{cd}\n");
        if outside {
            lesson::display_continuation(preview, color);
            return Ok(());
        }
    }
    for line in lesson.trim_end().lines() {
        if let Some(cmd) = line.strip_prefix("  ") {
            println!("  {}", color.paint("36", cmd));
        } else {
            lesson::display_text(line, color);
        }
    }
    Ok(())
}
