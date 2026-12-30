use serde::Deserialize;

pub enum Block {
    Text(&'static str),
    Command(&'static str),
}

include!(concat!(env!("OUT_DIR"), "/fixup.rs"));

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    guide: String,
    state: String,
}

pub fn render(input: &[u8]) -> Option<String> {
    let request: Request = serde_json::from_slice(input).ok()?;
    if request.guide != "fixup" {
        return None;
    }
    let blocks = match request.state.as_str() {
        "start" => fixup::START,
        "prepare" => fixup::PREPARE,
        "unstaged" => fixup::UNSTAGED,
        "staged" => fixup::STAGED,
        "committed" => fixup::COMMITTED,
        "complete" => fixup::COMPLETE,
        _ => return None,
    };
    let mut lesson = String::new();
    let mut previous_command = None;
    for block in blocks {
        let is_command = matches!(block, Block::Command(_));
        if previous_command.is_some_and(|previous| previous != is_command) {
            lesson.push('\n');
        }
        previous_command = Some(is_command);
        match block {
            Block::Text(text) => lesson.push_str(text),
            Block::Command(cmd) => {
                lesson.push_str("  ");
                lesson.push_str(cmd);
            }
        }
        lesson.push('\n');
    }
    Some(lesson)
}
