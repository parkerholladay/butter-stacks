#[path = "commands.rs"]
mod commands;

use std::{collections::BTreeMap, fmt::Write};
use yaml_rust2::{Yaml, YamlLoader};

const INTRO_STEPS: &[&str] = &[
    "welcome", "resume", "return", "init", "search", "web", "down", "switch", "sort", "empty",
    "restack", "up", "next", "complete",
];

const IMPLEMENTED: &[(&str, &[&str])] = &[("intro", INTRO_STEPS)];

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

fn is_safe(value: &str) -> bool {
    !value.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            )
    })
}

fn is_single_line(value: &str) -> bool {
    !value.trim().is_empty() && is_safe(value)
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

fn validate_attention(mut text: &str) -> bool {
    let is_plain = |span: &str| !span.contains(['*', '_', '~', '[', ']', '<', '>', '|', '\\']);
    while let Some((before, after)) = text.split_once("**") {
        let Some((span, tail)) = after.split_once("**") else {
            return false;
        };
        if !is_plain(before) || !is_plain(span) || span.is_empty() || span.trim() != span {
            return false;
        }
        text = tail;
    }
    is_plain(text)
}

fn validate_prose(line: &str) -> bool {
    if line.starts_with([' ', '#', '-', '+', '='])
        || line
            .split_once(['.', ')'])
            .is_some_and(|(n, rest)| rest.starts_with(' ') && n.parse::<usize>().is_ok())
    {
        return false;
    }
    let mut rest = line;
    while let Some((text, after)) = rest.split_once('`') {
        let Some((code, tail)) = after.split_once('`') else {
            return false;
        };
        if !validate_attention(text) || code.trim().is_empty() {
            return false;
        }
        rest = tail;
    }
    validate_attention(rest)
}

fn compile_steps<'a>(
    guide: &str,
    required: &[&str],
    lines: impl Iterator<Item = (usize, &'a str)>,
) -> Result<String, String> {
    let mut steps = BTreeMap::new();
    let mut current = None;
    let mut fence = None;
    let mut last_prose_line = None;
    for (index, line) in lines {
        let number = index + 1;
        if !is_safe(line) {
            return Err(format!("line {number}: unsafe character"));
        }
        if let Some(id) = line.strip_prefix("## ")
            && fence.is_none()
        {
            if !required.contains(&id) || steps.insert(id, String::new()).is_some() {
                return Err(format!("line {number}: unknown or duplicate step {id}"));
            }
            current = Some(id);
            last_prose_line = None;
            continue;
        }
        if line.is_empty() && fence.is_none() {
            continue;
        }
        let id = current.ok_or_else(|| format!("line {number}: expected ## step"))?;
        let body = steps.get_mut(id).unwrap();
        match (fence, line) {
            (None, "```sh") => {
                fence = Some(number);
                last_prose_line = None;
            }
            (Some(start), "```") if number > start + 1 => fence = None,
            (Some(_), cmd) if !cmd.trim().is_empty() && !cmd.contains('`') => {
                writeln!(body, "Block::Command({cmd:?}),").unwrap();
            }
            (None, text) if validate_prose(text) => {
                if last_prose_line.is_some_and(|previous| number > previous + 1) {
                    body.push_str("Block::Text(\"\"),\n");
                }
                writeln!(body, "Block::Text({text:?}),").unwrap();
                last_prose_line = Some(number);
            }
            _ => return Err(format!("line {number}: invalid prose or sh block in {id}")),
        }
    }
    if let Some(start) = fence {
        return Err(format!("line {start}: unclosed sh block"));
    }
    let mut output = format!(
        "pub mod {} {{\nuse super::Block;\n",
        guide.replace('-', "_")
    );
    for &id in required {
        let body = steps
            .get(id)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("missing or empty step {id}"))?;
        writeln!(
            output,
            "pub const {}: &[Block] = &[{body}];",
            id.to_ascii_uppercase()
        )
        .unwrap();
    }
    output.push_str("}\n");
    Ok(output)
}

fn compile_guide(id: &str, required: &[&str], source: &str) -> Result<(String, String), String> {
    let mut lines = source.lines().enumerate();
    if lines.next() != Some((0, "---")) {
        return Err("expected frontmatter at line 1".into());
    }
    let mut header = String::new();
    loop {
        match lines.next() {
            Some((_, "---")) => break,
            Some((_, line)) => writeln!(header, "{line}").unwrap(),
            None => return Err("unclosed frontmatter".into()),
        }
    }
    Ok((
        compile_metadata(id, &header)?,
        compile_steps(id, required, lines)?,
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
        let (meta, steps) =
            compile_guide(id, required, source).map_err(|e| format!("{name}: {e}"))?;
        writeln!(catalog, "{meta},").unwrap();
        lessons.push_str(&steps);
    }
    if let Some((name, _)) = sources.first_key_value() {
        return Err(format!("{name}: no implementation for this guide"));
    }
    Ok(format!(
        "pub const GUIDES: &[Guide] = &[{catalog}];\n{lessons}"
    ))
}
