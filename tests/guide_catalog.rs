#[path = "../scripts/build/guides.rs"]
mod guides;

const INTRO: &str = include_str!("../education/guides/intro.md");
const FIXUP: &str = include_str!("../education/guides/fixup.md");

fn compile_catalog(intro: &str) -> Result<String, String> {
    guides::compile(&[("intro.md", intro), ("fixup.md", FIXUP)])
}

#[test]
fn preserves_one_gap_between_prose_paragraphs_only() {
    let intro = INTRO.replace("Build catalog", "◉ web\n\n\nSee `bs ls`.\nBuild catalog");

    let generated = compile_catalog(&intro).unwrap();

    assert_eq!(generated.matches("Block::Text(\"\")").count(), 1);
    assert!(
        generated.contains(
            "Block::Text(\"◉ web\"),\nBlock::Text(\"\"),\nBlock::Text(\"See `bs ls`.\"),"
        )
    );
}

#[test]
fn points_out_the_stale_child_before_the_restack_preview() {
    let generated = compile_catalog(INTRO).unwrap();

    let (before, _) = generated.split_once("bs restack --dry-run").unwrap();

    assert!(before.contains("web **(needs restack)**"));
}

#[test]
fn preserves_attention_and_literal_stars_in_references_and_commands() {
    let prose = "**Look here**: `git add **` or **there**.";
    let source = INTRO
        .replace("Build catalog", prose)
        .replace("bs init main", "git add **");

    let generated = compile_catalog(&source).unwrap();

    assert!(generated.contains(prose));
    assert!(generated.contains("Block::Command(\"git add **\")"));
}

#[test]
fn embeds_only_metadata_for_the_companion_but_validates_its_steps() {
    let invalid = FIXUP.replace("## staged", "## committed");

    let catalog = compile_catalog(INTRO).unwrap();
    let error = guides::compile(&[("intro.md", INTRO), ("fixup.md", &invalid)]).unwrap_err();

    assert!(catalog.contains(r#"id: "fixup""#));
    assert!(catalog.contains(r#"["modify", "absorb", "restack"]"#));
    assert!(!catalog.contains("git commit --fixup=api"));
    assert!(error.contains("fixup.md") && error.contains("duplicate step"));
}

#[test]
fn compiles_catalog_and_lesson_from_the_same_escaped_source() {
    let source = INTRO.replace("Build a stack", r#"Build "a" stack"#);

    let generated = compile_catalog(&source).unwrap();

    let (catalog, steps) = generated.split_once("mod intro").unwrap();
    assert!(catalog.contains(r#"Build \"a\" stack"#));
    assert!(catalog.contains(r#"["create", "modify", "restack"]"#));
    assert!(catalog.contains(r#"["staging", "commit --amend"]"#));
    assert!(!catalog.contains("git diff"));
    assert!(steps.contains(r#"bs create api -am \"Search the catalog\""#));
}

fn reject(from: &str, to: &str, location: &str) {
    let original = INTRO.replace("\r\n", "\n");
    let source = original.replacen(from, to, 1);
    assert_ne!(source, original);

    let error = compile_catalog(&source).unwrap_err();

    assert!(
        error.contains("intro.md") && error.contains(location),
        "{error}"
    );
}

#[test]
fn rejects_directional_marks_in_descriptions_prose_and_commands() {
    let mut failures = Vec::new();
    for mark in ['\u{061c}', '\u{200e}', '\u{200f}'] {
        for (text, location) in [
            ("Build a stack", "description"),
            ("Build catalog", "line"),
            ("bs init main", "line"),
        ] {
            let source = INTRO.replacen(text, &format!("{text}{mark}"), 1);

            let result = compile_catalog(&source);

            if !result.is_err_and(|error| error.contains("intro.md") && error.contains(location)) {
                failures.push((mark, text));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn accepts_git_techniques_with_flags() {
    let source = INTRO.replace("staging", "rebase --onto");

    let generated = compile_catalog(&source).unwrap();

    assert!(generated.contains(r#""rebase --onto""#));
}

#[test]
fn rejects_invalid_metadata_at_the_source() {
    for (from, to, field) in [
        ("---", "", "frontmatter"),
        ("id: intro", "id: ../intro", "id"),
        ("id: intro", "id: another", "id"),
        ("id: intro", "id: true", "id"),
        ("id: intro", "id: intro\nid: intro", "id"),
        ("id: intro", "id: intro\nextra: true", "extra"),
        (
            "description: Build",
            "description: \"\\e\"\n# Build",
            "description",
        ),
        (
            "description: Build",
            "description: ''\n# Build",
            "description",
        ),
        ("[create, modify, restack]", "create", "commands"),
        ("create,", "c,", "commands"),
        ("create,", "fixup,", "commands"),
        ("modify,", "modify, modify,", "commands"),
        ("staging", "1", "techniques"),
        ("staging", "'   '", "techniques"),
        ("staging", r#""commit\n--amend""#, "techniques"),
        ("staging", r#""commit\e""#, "techniques"),
        ("staging", "rebase --onto, rebase --onto", "techniques"),
        ("related: []", "", "related"),
        ("related: []", "related: [intro]", "related"),
        ("related: []", "related: [missing]", "related"),
    ] {
        reject(from, to, field);
    }
}

#[test]
fn requires_one_source_per_implemented_guide() {
    let other = INTRO.replace("id: intro", "id: other");

    for files in [
        vec![],
        vec![("intro.md", INTRO)],
        vec![
            ("intro.md", INTRO),
            ("fixup.md", FIXUP),
            ("other.md", &other),
        ],
        vec![("intro.md", INTRO), ("intro.md", INTRO)],
    ] {
        assert!(guides::compile(&files).is_err());
    }
}

#[test]
fn rejects_invalid_steps_and_markup_with_context() {
    for (from, to, location) in [
        ("## init", "## missing", "missing"),
        ("## init", "## sort", "sort"),
        ("## next", "", "next"),
        ("## welcome", "# Welcome", "line"),
        ("Build catalog", "*Build* catalog", "line"),
        ("Build catalog", "**broken", "line"),
        ("Build catalog", "**two\nlines**", "line"),
        ("Build catalog", "****", "line"),
        ("Build catalog", "**   **", "line"),
        ("Build catalog", "**outer **inner** end**", "line"),
        ("Build catalog", "**`bs ls`**", "line"),
        ("Build catalog", "***italic***", "line"),
        ("Build catalog", "[link](url)", "line"),
        ("Build catalog", "1. item", "line"),
        ("Build catalog", "bad\x1b", "line"),
        ("Build catalog", "`broken", "line"),
        ("Build catalog", "``", "line"),
        ("bs init main", "bs init main\u{202e}", "line"),
        ("```sh", "```bash", "line"),
        ("bs init main", "", "line"),
        ("bs init main\n```", "bs init main", "line"),
    ] {
        reject(from, to, location);
    }
}
