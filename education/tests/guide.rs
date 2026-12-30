use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

use serde_json::{Value, json};

fn request(input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bs-education"))
        .arg("--guide")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn teaches_the_current_step_without_suggesting_later_changes() {
    for (state, command) in [
        ("start", "git log"),
        ("prepare", "git status"),
        ("unstaged", "git add api.js"),
        ("staged", "git commit --fixup=api"),
        ("committed", "git rebase -i --autosquash --update-refs main"),
        ("complete", "git diff --name-only api web"),
    ] {
        let input = json!({"guide":"fixup","state":state});

        let output = request(&input.to_string());

        assert!(output.status.success(), "{state}: {output:?}");
        assert!(output.stderr.is_empty());
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(response.as_object().unwrap().len(), 1);
        let lesson = response["lesson"].as_str().unwrap();
        assert!(!lesson.starts_with('\n') && !lesson.ends_with("\n\n"));
        assert!(!lesson.contains("\n\n\n"));
        assert!(lesson.contains(&format!("\n  {command}")));
        assert_eq!(lesson.contains("  bs guide --next"), state != "complete");
        assert_eq!(lesson.contains("  git add "), state == "unstaged");
        assert_eq!(lesson.contains("  git commit "), state == "staged");
        assert_eq!(lesson.contains("  git rebase "), state == "committed");
    }
}

#[test]
fn explains_the_initial_todo_and_cancellation_before_starting_the_rebase() {
    let input = json!({"guide":"fixup","state":"committed"});

    let output = request(&input.to_string());

    assert!(output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let lesson = response["lesson"].as_str().unwrap();
    let (before, after) = lesson
        .split_once("  git rebase -i --autosquash --update-refs main")
        .unwrap();
    let todo = before
        .split("\n\n")
        .find(|group| group.contains("`update-ref refs/heads/api`"))
        .unwrap();
    assert_eq!(todo.lines().count(), 4, "{todo}");
    let mut remaining = before;
    for item in ["`pick`", "`fixup`", "`update-ref refs/heads/api`", "`pick`"] {
        remaining = remaining
            .split_once(item)
            .unwrap_or_else(|| panic!("missing {item}: {lesson}"))
            .1;
    }
    for instruction in ["clear the entire", "save and close", "unchanged"] {
        assert!(remaining.contains(instruction), "{lesson}");
    }
    assert!(!before.contains("bs guide --next"));
    assert!(after.contains("succeeds") && after.contains("  bs guide --next"));
}

#[test]
fn contrasts_explicit_targeting_with_tracked_alternatives_without_suggesting_them_here() {
    let input = json!({"guide":"fixup","state":"complete"});

    let output = request(&input.to_string());

    assert!(output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let lesson = response["lesson"].as_str().unwrap();
    for reference in [
        "git commit --fixup=api",
        "bs modify",
        "bs absorb --dry-run",
        "bs restack",
    ] {
        assert!(lesson.contains(&format!("`{reference}`")), "{lesson}");
    }
    assert!(!lesson.contains("\n  bs "));
}

#[test]
fn rejects_malformed_or_unrecognized_requests_without_echoing_input() {
    for input in [
        "{",
        r#"["fixup","start"]"#,
        r#"{"guide":"fixup","state":"start"} {}"#,
        r#"{"guide":"intro","state":"start"}"#,
        r#"{"guide":"fixup","state":"secret"}"#,
        r#"{"guide":"fixup","state":{"start":null}}"#,
        r#"{"guide":"fixup","state":"start","state":"start"}"#,
        r#"{"guide":"fixup","guide":"fixup","state":"start"}"#,
        r#"{"guide":"fixup","state":"start","path":"secret"}"#,
        r#"{"guide":"fixup"}"#,
        r#"{"state":"start"}"#,
    ] {
        let output = request(input);

        assert!(!output.status.success(), "{input}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
        assert!(!String::from_utf8(output.stderr).unwrap().contains("secret"));
    }
}

#[test]
fn bounds_the_request_including_whitespace() {
    let input = format!("{:4096}", r#"{"guide":"fixup","state":"staged"}"#);

    let at_limit = request(&input);
    let oversized = request(&format!("{input} "));

    assert!(at_limit.status.success());
    assert!(!oversized.status.success());
    assert!(oversized.stdout.is_empty());
}
