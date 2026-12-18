use super::{
    get_navigation_snapshot,
    harness::{add_layer, bs, git, reject_without_changes, setup},
};

#[path = "forks/navigation.rs"]
mod navigation;

#[test]
fn fork_a_create_preserves_the_existing_child_and_its_cutoff() {
    let f = setup();
    add_layer(&f, "api", "trunk");
    add_layer(&f, "mobile", "api");
    let mobile = git(&f, &["rev-parse", "mobile"]);
    let old_api = git(&f, &["rev-parse", "api"]);
    git(&f, &["switch", "api"]);
    git(&f, &["commit", "--amend", "--allow-empty", "-m", "new api"]);
    let api = git(&f, &["rev-parse", "api"]);

    bs(&f, &["create", "web"]);
    bs(&f, &["track", "--refresh", "api"]);

    assert_eq!(git(&f, &["branch", "--show-current"]), "web");
    assert_eq!(git(&f, &["rev-parse", "web"]), api);
    assert_eq!(git(&f, &["rev-parse", "mobile"]), mobile);
    let saved = std::fs::read_to_string(f.root.join("repo/.git/butter-stacks")).unwrap();
    assert!(saved.contains(&format!("refs/heads/mobile\trefs/heads/api\t{old_api}\n")));
    assert!(saved.contains(&format!("refs/heads/web\trefs/heads/api\t{api}\n")));
}

#[test]
fn fork_a_track_accepts_equal_tips_and_corrects_only_one_edge() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    let api = git(&f, &["rev-parse", "api"]);
    for branch in ["mobile", "web", "ui"] {
        git(&f, &["branch", branch]);
    }
    bs(&f, &["track", "mobile", "--parent", "api"]);
    let mut expected = get_navigation_snapshot(&f, &repo);
    expected.metadata.extend_from_slice(
        format!("refs/heads/ui\trefs/heads/web\t{api}\nrefs/heads/web\trefs/heads/api\t{api}\n")
            .as_bytes(),
    );

    bs(&f, &["track", "web", "--parent", "api"]);
    bs(&f, &["track", "ui", "--parent", "web"]);
    assert_eq!(get_navigation_snapshot(&f, &repo), expected);
    bs(&f, &["track", "web", "--parent", "trunk"]);
    assert!(bs(&f, &["track", "web", "--parent", "api"]).contains("Updated 1"));

    assert_eq!(get_navigation_snapshot(&f, &repo), expected);
    assert!(reject_without_changes(&f, &["track", "api", "--parent", "ui"]).contains("cycle"));
}

#[test]
fn fork_a_refresh_is_atomic_and_excludes_stale_siblings() {
    let f = setup();
    let repo = f.root.join("repo");
    add_layer(&f, "api", "trunk");
    add_layer(&f, "mobile", "api");
    add_layer(&f, "web", "api");
    add_layer(&f, "ui", "web");
    git(&f, &["switch", "api"]);
    git(&f, &["commit", "--amend", "--allow-empty", "-m", "new api"]);
    git(&f, &["branch", "-f", "web", "api"]);
    git(&f, &["branch", "-f", "mobile", "trunk"]);
    git(&f, &["branch", "-f", "ui", "trunk"]);
    assert!(reject_without_changes(&f, &["track", "--refresh", "web"]).contains("not an ancestor"));
    git(&f, &["branch", "-f", "ui", "web"]);
    let mut expected = get_navigation_snapshot(&f, &repo);
    let api = git(&f, &["rev-parse", "api"]);
    let mut saved = String::from_utf8(expected.metadata).unwrap();
    saved.truncate(saved.find("refs/heads/ui\t").unwrap());
    saved.push_str(&format!(
        "refs/heads/ui\trefs/heads/web\t{api}\nrefs/heads/web\trefs/heads/api\t{api}\n"
    ));
    expected.metadata = saved.into_bytes();

    bs(&f, &["track", "--refresh", "web"]);

    assert_eq!(get_navigation_snapshot(&f, &repo), expected);
    assert!(reject_without_changes(&f, &["track", "--refresh", "api"]).contains("not an ancestor"));
}
