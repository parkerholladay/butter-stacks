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
    run_with_args(input, &[])
}

fn run_with_args(input: &[u8], args: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bs-education"))
        .args(args)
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

fn request(outcome: &str) -> Value {
    let mut facts = create_result();
    facts["outcome"] = json!(outcome);
    facts["staging"] = json!("keep");
    facts["no_verify"] = json!(true);
    match outcome {
        "committed" | "tracking_failed" => facts["branch_oid"] = json!("b".repeat(40)),
        "branch_only" | "cleanup_failed" => {}
        _ => {
            facts.as_object_mut().unwrap().remove("branch_oid");
        }
    }
    facts
}

fn lesson(facts: Value) -> String {
    let output = run_with_args(facts.to_string().as_bytes(), &["--render"]);
    assert!(output.status.success(), "{facts}: {output:?}");
    assert!(output.stderr.is_empty());
    assert!(output.stdout.len() <= 32768);
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response.as_object().unwrap().len(), 1);
    let text = response["lesson"].as_str().unwrap();
    assert!(!text.trim().is_empty());
    assert!(text.chars().all(|c| c == '\n' || !c.is_control()));
    text.to_owned()
}

#[test]
fn uses_lf_line_endings_in_plain_and_json_lessons() {
    let facts = request("plan_failed");

    let plain = render(create_result());
    let preview = lesson(facts);

    for text in [plain, preview] {
        assert!(text.contains('\n'));
        assert!(!text.contains('\r'), "{text:?}");
    }
}

#[test]
fn separates_staging_and_committing_from_the_git_equivalent() {
    let mut facts = request("committed");
    facts["staging"] = json!("all");
    facts["staging_result"] = json!("live");
    facts["depth"] = json!("deep");

    let text = lesson(facts);
    let shared = lesson(request("branch_only"));

    assert!(text.contains("git add -A"));
    assert!(text.contains("live index"));
    assert!(text.contains("git switch -c 'web'\n    git commit --no-verify"));
    assert!(text.contains("pre-commit"));
    assert!(text.contains("git update-ref --stdin"));
    assert!(text.contains(&"b".repeat(40)));
    assert!(shared.contains("No commit was made"));
    assert!(!shared.contains("--no-verify"));
}

#[test]
fn previews_never_report_completed_work_or_predict_a_commit_id() {
    let mut facts = request("plan_commit");
    facts["depth"] = json!("deep");
    facts["staging"] = json!("update");
    facts["branch"] = json!("a'$(id)");

    let text = lesson(facts);
    let shared = lesson(request("plan_branch"));

    assert!(text.contains("git add -u"));
    assert!(text.contains(r"git switch -c 'a'\''$(id)'"));
    assert!(text.contains("git commit --no-verify"));
    assert!(text.contains("would"));
    assert!(text.contains("hooks"));
    assert!(shared.contains("no commit"));
    assert!(!shared.contains("git commit"));
    for plan in [text, shared] {
        assert!(plan.contains("Dry run"));
        assert!(plan.contains(&"a".repeat(40)));
        assert!(!plan.contains("HEAD now"));
        assert!(!plan.contains("Butter Stacks tracks"));
    }
}

#[test]
fn distinguishes_staging_progress_and_publication_from_switching() {
    for (outcome, progress, expected) in [
        ("failed", "alternate_only", "installation was not confirmed"),
        ("publish_failed", "live", "creation was not confirmed"),
        ("switch_failed", "alternate_ready", "no changes to commit"),
    ] {
        let mut facts = request(outcome);
        facts["staging"] = json!("update");
        facts["staging_result"] = json!(progress);

        let text = lesson(facts);

        assert!(text.contains(expected), "{text}");
        assert!(text.contains("git add -u"));
        assert_eq!(text.contains("live index"), progress == "live");
        assert_eq!(text.contains("created 'web'"), outcome == "switch_failed");
        assert!(!text.contains("HEAD now"));
        assert!(!text.contains("git switch -c"));
    }
}

#[test]
fn teaches_recovery_only_from_confirmed_milestones() {
    for (outcome, expected) in [
        ("failed", "Create stopped"),
        ("plan_failed", "Dry run stopped"),
        ("commit_failed", "switched to 'web'"),
        ("tracking_failed", "could not confirm tracking"),
        ("cleanup_failed", "recorded tracking"),
    ] {
        let mut facts = request(outcome);
        facts["depth"] = json!("deep");
        if outcome == "commit_failed" {
            facts["cleanup"] = json!("removed");
        }
        if matches!(outcome, "failed" | "plan_failed") {
            for field in ["parent", "parent_oid", "branch"] {
                facts.as_object_mut().unwrap().remove(field);
            }
        }

        let text = lesson(facts);

        assert!(text.contains(expected), "{text}");
        assert!(text.contains("diagnostic"));
        if matches!(outcome, "tracking_failed" | "cleanup_failed") {
            assert!(text.contains("`bs ls`"), "{text}");
        }
        assert_eq!(text.contains("removed"), outcome == "commit_failed");
        assert_eq!(text.contains(&"b".repeat(40)), outcome == "tracking_failed");
        assert!(!text.contains("HEAD now"));
    }
    let mut facts = request("switch_failed");
    facts["cleanup"] = json!("incomplete");

    assert!(lesson(facts).contains("cleanup was incomplete"));
}

#[test]
fn rejects_inconsistent_render_requests_without_echoing_input() {
    for (outcome, field, value) in [
        ("plan_commit", "branch_oid", json!("b".repeat(40))),
        ("plan_branch", "staging_result", json!("live")),
        ("failed", "parent", Value::Null),
        ("failed", "cleanup", json!("removed")),
        ("failed", "staging", json!({"all": null})),
        ("failed", "staging_result", json!("alternate_only")),
        ("publish_failed", "cleanup", json!("incomplete")),
        ("switch_failed", "cleanup", json!("done")),
        ("commit_failed", "branch_oid", json!("b".repeat(40))),
        ("branch_only", "message", json!("secret")),
        ("branch_only", "no_verify", json!("false")),
        ("committed", "branch_oid", json!("a".repeat(40))),
        ("committed", "staging_result", Value::Null),
        ("tracking_failed", "branch_oid", json!("0".repeat(40))),
    ] {
        let mut facts = request(outcome);
        facts[field] = value;

        reject_render(facts);
    }
    for (outcome, field) in [
        ("plan_failed", "branch"),
        ("failed", "no_verify"),
        ("failed", "staging"),
        ("cleanup_failed", "branch_oid"),
    ] {
        let mut facts = request(outcome);
        facts.as_object_mut().unwrap().remove(field);

        reject_render(facts);
    }
    for outcome in [
        "committed",
        "plan_commit",
        "publish_failed",
        "commit_failed",
    ] {
        let mut facts = request(outcome);
        facts["staging"] = json!("all");
        facts["staging_result"] = json!("alternate_only");

        reject_render(facts);
    }
}

#[test]
fn keeps_protocol_modes_separate_and_limits_expanded_output() {
    let facts = request("branch_only");
    let mut expanded = facts.clone();
    expanded["depth"] = json!("deep");
    expanded["branch"] = json!("'".repeat(3000));

    assert!(expanded.to_string().len() < 4096);
    reject_render(expanded);
    reject_render(create_result());
    assert_rejected(facts.to_string().as_bytes());
    for args in [&["--unknown"][..], &["--render", "--render"]] {
        let output = run_with_args(facts.to_string().as_bytes(), args);

        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
}

fn reject_render(facts: Value) {
    let output = run_with_args(facts.to_string().as_bytes(), &["--render"]);
    assert!(!output.status.success(), "{facts}");
    assert!(output.stdout.is_empty());
    assert!(output.stderr.starts_with(b"bs-education:"));
    assert!(!String::from_utf8(output.stderr).unwrap().contains("secret"));
}
