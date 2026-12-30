use std::{collections::BTreeMap, fmt::Write};

pub const FIXUP_STEPS: &[&str] = &[
    "start",
    "prepare",
    "unstaged",
    "staged",
    "committed",
    "complete",
];

pub fn is_safe(value: &str) -> bool {
    !value.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
            )
    })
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

pub fn compile_guide(
    guide: &str,
    required: &[&str],
    source: &str,
) -> Result<(String, String), String> {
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
    Ok((header, output))
}
