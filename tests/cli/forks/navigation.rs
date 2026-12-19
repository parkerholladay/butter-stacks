use super::{add_layer, bs, git, reject_without_changes, setup};

#[test]
fn fork_b_listing_joins_sorted_children_and_uses_independent_cutoffs() {
    let f = setup();
    add_layer(&f, "docs", "trunk");
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    add_layer(&f, "ui", "web");
    git(&f, &["switch", "api"]);
    git(&f, &["commit", "--amend", "--allow-empty", "-m", "new api"]);
    add_layer(&f, "mobile", "api");

    let compact = bs(&f, &["ls"]);
    let long = bs(&f, &["ls", "--long"]);

    assert_eq!(
        compact,
        "◉   mobile\n│ ◯ ui\n│ ◯ web (needs restack)\n◯─┘ api\n│ ◯ docs\n◯─┘ trunk\n"
    );
    let subjects: Vec<_> = long
        .lines()
        .filter(|line| !line.contains(['◯', '◉']))
        .collect();
    assert_eq!(subjects.len(), 5);
    for (line, subject) in subjects.iter().zip([
        "work on mobile",
        "work on ui",
        "work on web",
        "new api",
        "work on docs",
    ]) {
        assert!(line.ends_with(subject), "{long}");
    }
}

#[test]
fn fork_b_listing_reports_stale_arms_separately_and_keeps_healthy_history() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    for branch in ["mobile", "web", "other"] {
        add_layer(&f, branch, "api");
    }
    for branch in ["mobile", "web"] {
        git(&f, &["branch", "-f", branch, "trunk"]);
    }

    let output = f.run_butter(&f.root.join("repo"), &["ls", "--long"]);

    assert!(!output.status.success());
    let rows = String::from_utf8(output.stdout).unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(rows.contains("work on other"));
    assert!(!errors.contains("bs track --refresh"));
    for branch in ["mobile", "web"] {
        assert!(rows.lines().any(|line| line.ends_with(branch)));
        assert!(
            errors.contains(&format!("  - {branch}\nInspect")),
            "{errors}"
        );
    }

    git(&f, &["branch", "-f", "api", "trunk"]);

    let errors = reject_without_changes(&f, &["ls"]);

    for branch in ["mobile", "web"] {
        assert!(errors.contains(&format!("bs track --refresh '{branch}'")));
        bs(&f, &["track", "--refresh", branch]);
    }
}

#[test]
fn fork_b_noninteractive_choices_stop_before_switching_even_from_trunk() {
    let f = setup();
    add_layer(&f, "docs", "trunk");
    add_layer(&f, "api", "trunk");
    add_layer(&f, "web", "api");
    add_layer(&f, "mobile", "api");
    git(&f, &["switch", "trunk"]);

    let error = reject_without_changes(&f, &["top", "--stack", "api"]);
    assert!(
        error.contains("mobile, web") && error.contains("bs top"),
        "{error}"
    );
    bs(&f, &["up", "--stack", "api"]);
    for command in ["up", "top"] {
        let error = reject_without_changes(&f, &[command]);
        assert!(error.contains("mobile, web"), "{error}");
        assert!(error.contains("git switch -- 'mobile'"), "{error}");
    }
    assert_eq!(git(&f, &["branch", "--show-current"]), "api");
}

#[test]
fn fork_b_top_stops_at_nested_fork_and_unique_paths_respect_worktrees() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "mobile", "api");
    add_layer(&f, "web", "api");
    add_layer(&f, "ui", "web");
    git(&f, &["switch", "web"]);
    bs(&f, &["top"]);
    assert_eq!(git(&f, &["branch", "--show-current"]), "ui");
    add_layer(&f, "tablet", "ui");
    add_layer(&f, "desktop", "ui");
    git(&f, &["switch", "web"]);

    assert_eq!(
        bs(&f, &["ls"]),
        "◯     mobile\n│ ◯   desktop\n│ │ ◯ tablet\n│ ◯─┘ ui\n│ ◉   web\n◯─┘   api\n◯     trunk\n"
    );
    let error = reject_without_changes(&f, &["top"]);
    assert!(error.contains("desktop, tablet"), "{error}");
    bs(&f, &["up"]);
    assert_eq!(git(&f, &["branch", "--show-current"]), "ui");
    bs(&f, &["down"]);
    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    bs(&f, &["bottom"]);
    assert_eq!(git(&f, &["branch", "--show-current"]), "api");
    git(&f, &["switch", "web"]);
    git(&f, &["worktree", "add", "../occupied", "ui"]);
    assert!(reject_without_changes(&f, &["up"]).contains("already checked out"));
}
