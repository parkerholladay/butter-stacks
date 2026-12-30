#[path = "commands.rs"]
mod commands;
#[path = "steps.rs"]
mod steps;

use std::{collections::BTreeMap, fmt::Write};
use yaml_rust2::{Yaml, YamlLoader};

const INTRO_STEPS: &[&str] = &[
    "welcome", "resume", "return", "init", "search", "web", "down", "switch", "sort", "empty",
    "restack", "up", "next", "complete",
];

const IMPLEMENTED: &[(&str, &[&str])] = &[("intro", INTRO_STEPS), ("fixup", steps::FIXUP_STEPS)];

fn is_id(value: &str) -> bool {
    value.len() <= 32
        && value.starts_with(|c: char| c.is_ascii_lowercase())
        && value.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn is_single_line(value: &str) -> bool {
    !value.trim().is_empty() && steps::is_safe(value)
}

fn compile_metadata(expected: &str, header: &str) -> Result<String, String> {
    let docs = YamlLoader::load_from_str(header).map_err(|e| format!("frontmatter: {e}"))?;
    let [Yaml::Hash(fields)] = docs.as_slice() else {
        return Err("expected one frontmatter mapping".into());
    };
    for key in fields.keys() {
        if !matches!(
            key.as_str(),
            Some("id" | "description" | "commands" | "techniques" | "related")
        ) {
            return Err(format!("unknown field {key:?}"));
        }
    }
    let meta = &docs[0];
    let id = meta["id"].as_str().unwrap_or_default();
    if !is_id(id) || id != expected {
        return Err("id: expected a short lowercase ID matching the filename".into());
    }
    let description = meta["description"].as_str().unwrap_or_default();
    if !is_single_line(description) {
        return Err("description: expected nonempty single-line text".into());
    }
    let list = |key: &str, is_valid: fn(&str) -> bool| {
        let items = meta[key]
            .as_vec()
            .ok_or_else(|| format!("{key}: expected a list"))?;
        let mut values = Vec::new();
        for item in items {
            let value = item.as_str().unwrap_or_default();
            if !is_valid(value) || values.contains(&value) {
                return Err(format!("{key}: invalid or duplicate value {item:?}"));
            }
            values.push(value);
        }
        Ok(values)
    };
    let commands = list("commands", is_id)?;
    for command in &commands {
        if !commands::TOPICS.contains(command) {
            return Err(format!("commands: unknown command {command}"));
        }
    }
    let techniques = list("techniques", is_single_line)?;
    let related = list("related", is_id)?;
    for &target in &related {
        if target == id || !IMPLEMENTED.iter().any(|&(name, _)| name == target) {
            return Err(format!("related: missing or self link {target}"));
        }
    }
    Ok(format!(
        "Guide {{ id: {id:?}, description: {description:?}, commands: &{commands:?}, techniques: &{techniques:?}, related: &{related:?} }}"
    ))
}

pub fn compile(files: &[(&str, &str)]) -> Result<String, String> {
    let mut sources = BTreeMap::new();
    for &(name, source) in files {
        if sources.insert(name, source).is_some() {
            return Err(format!("{name}: duplicate guide source"));
        }
    }
    let mut catalog = String::new();
    let mut lessons = String::new();
    for &(id, required) in IMPLEMENTED {
        let name = format!("{id}.md");
        let source = sources
            .remove(name.as_str())
            .ok_or_else(|| format!("{name}: missing guide"))?;
        let (header, steps) =
            steps::compile_guide(id, required, source).map_err(|e| format!("{name}: {e}"))?;
        let meta = compile_metadata(id, &header).map_err(|e| format!("{name}: {e}"))?;
        writeln!(catalog, "{meta},").unwrap();
        if id == "intro" {
            lessons.push_str(&steps);
        }
    }
    if let Some((name, _)) = sources.first_key_value() {
        return Err(format!("{name}: no implementation for this guide"));
    }
    Ok(format!(
        "pub const GUIDES: &[Guide] = &[{catalog}];\n{lessons}"
    ))
}
