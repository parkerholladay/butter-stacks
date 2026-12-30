use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

use serde_json::{Value, json};

fn create_result() -> Value {
    json!({
        "command": "create",
        "depth": "standard",
        "parent": "api",
        "branch": "web",
        "outcome": "branch_only",
        "parent_oid": "a".repeat(40),
        "branch_oid": "a".repeat(40),
    })
}

fn run(input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bs-education"))
        .env_clear()
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

fn render(result: Value) -> String {
    let output = run(result.to_string().as_bytes());
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn explains_shared_tip_without_a_commit() {
    let result = create_result();

    let text = render(result);

    assert!(text.contains("git switch -c 'web'\n\n"));
    assert!(text.contains("No commit was made"));
    assert!(text.contains("tracks 'api' as the parent"));
    assert!(text.contains(&"a".repeat(40)));
    assert!(!text.contains("git commit"));
    assert!(!text.contains("update-ref"));
}

#[test]
fn distinguishes_the_commit_from_the_cutoff_and_shows_exact_refs() {
    let mut result = create_result();
    result["parent_oid"] = json!("b".repeat(64));
    result["branch_oid"] = json!("c".repeat(64));
    result["outcome"] = json!("committed");
    result["depth"] = json!("deep");

    let text = render(result);

    assert!(text.contains("git switch -c 'web'\n    git commit\n"));
    assert!(text.contains(&format!("new commit is:\n\n    {}", "c".repeat(64))));
    assert!(text.contains(&format!("cutoff:\n\n    {}", "b".repeat(64))));
    assert!(text.contains("Instead of `git switch -c`"));
    assert!(text.contains("git update-ref --stdin"));
    assert!(text.contains("git show-ref --verify 'refs/heads/api' 'refs/heads/web'"));
}

#[test]
fn quotes_names_once_even_when_they_look_like_shell_or_template_syntax() {
    let mut result = create_result();
    result["parent"] = json!("a'$(id)");
    result["branch"] = json!("topic/{parent};`id`");
    result["depth"] = json!("deep");

    let text = render(result);

    assert!(text.contains("git switch -c 'topic/{parent};`id`'\n"));
    assert!(text.contains(
        r"git show-ref --verify 'refs/heads/a'\''$(id)' 'refs/heads/topic/{parent};`id`'"
    ));
}

fn assert_rejected(input: &[u8]) {
    let output = run(input);
    assert!(!output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.starts_with("bs-education:"));
    assert!(!stderr.contains("secret"));
}

#[test]
fn rejects_unsafe_or_invalid_branch_names() {
    for name in [
        "secret\x1b]8",
        "a\nb",
        "a\u{202e}b",
        "bad ref",
        "",
        "-f",
        "@",
        "HEAD",
        "f..o",
        "x@{1}",
        "a//b",
        ".foo",
        "a/b.lock",
        "bad.",
        "x:y",
        "a\\b",
        "api",
        "api/child",
    ] {
        let mut result = create_result();
        result["branch"] = json!(name);

        assert_rejected(result.to_string().as_bytes());
    }
}

#[test]
fn rejects_inconsistent_or_unsupported_facts() {
    for (field, value) in [
        ("outcome", json!("committed")),
        ("outcome", json!("failed")),
        ("branch_oid", json!("b".repeat(40))),
        ("parent_oid", json!("a".repeat(64))),
        ("parent", json!("bad\nname")),
        ("command", json!("modify")),
        ("depth", json!("off")),
        ("depth", json!({"deep": null})),
        ("outcome", json!({"branch_only": null})),
        ("message", json!("secret")),
        ("branch", json!(true)),
    ] {
        let mut result = create_result();
        result[field] = value;

        assert_rejected(result.to_string().as_bytes());
    }
    for oid in ["a".repeat(39), "z".repeat(40), "0".repeat(64)] {
        let mut result = create_result();
        result["parent_oid"] = json!(oid);
        result["branch_oid"] = json!(oid);

        assert_rejected(result.to_string().as_bytes());
    }
}

#[test]
fn rejects_positional_arrays_even_with_valid_create_facts() {
    let oid = "a".repeat(40);
    let array = json!(["create", "standard", "branch_only", "api", "web", oid, oid]);

    assert_rejected(array.to_string().as_bytes());
}

#[test]
fn requires_one_complete_object_within_the_byte_limit() {
    let valid = format!(" \t\r\n{}", create_result());
    let padded = format!("{valid:4096}");
    let mut incomplete = create_result();
    incomplete.as_object_mut().unwrap().remove("depth");

    let output = run(padded.as_bytes());

    assert!(output.status.success());
    assert_rejected(format!("{padded} ").as_bytes());
    assert_rejected(incomplete.to_string().as_bytes());
    assert_rejected(format!("{valid}{valid}").as_bytes());
    assert_rejected(valid.replacen('{', r#"{"depth":"deep","#, 1).as_bytes());
    assert_rejected(b"{secret");
    assert_rejected(b"");
}
