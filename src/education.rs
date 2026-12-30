use crate::create::{Options, StageSelection};
use serde_core::de::{Deserializer, Error, MapAccess, Visitor};
use serde_json::json;
use std::{
    env, fmt, fs,
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const MAX_INPUT: usize = 4096;
const MAX_OUTPUT: usize = 32 * 1024;
const TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) struct CreateLesson {
    depth: &'static str,
    no_verify: bool,
    refs: Option<(String, String, String)>,
    pub outcome: &'static str,
    pub staging: Option<StageSelection>,
    pub staging_result: Option<&'static str>,
    pub cleanup: Option<&'static str>,
    pub branch_oid: Option<String>,
}

impl CreateLesson {
    pub fn new(depth: &'static str, options: &Options) -> Self {
        Self {
            depth,
            no_verify: options.no_verify,
            refs: None,
            outcome: if options.dry_run {
                "plan_failed"
            } else {
                "failed"
            },
            staging: StageSelection::from_flags(options.stage_all, options.stage_update),
            staging_result: None,
            cleanup: None,
            branch_oid: None,
        }
    }

    pub fn set_refs(&mut self, parent_ref: &str, branch: &str, parent_oid: &str) {
        if self.depth != "off" {
            self.refs = Some((parent_ref.into(), branch.into(), parent_oid.into()));
        }
    }

    fn encode(&self) -> Option<Vec<u8>> {
        let staging = match self.staging {
            None => "keep",
            Some(StageSelection::All) => "all",
            Some(StageSelection::Update) => "update",
        };
        let mut facts = json!({
            "command": "create",
            "depth": self.depth,
            "outcome": self.outcome,
            "staging": staging,
            "no_verify": self.no_verify,
        });
        if let Some((parent_ref, branch, parent_oid)) = &self.refs {
            let parent = parent_ref.strip_prefix("refs/heads/")?;
            if !is_safe_branch(parent) || !is_safe_branch(branch) || !is_oid(parent_oid) {
                return None;
            }
            facts["parent"] = json!(parent);
            facts["branch"] = json!(branch);
            facts["parent_oid"] = json!(parent_oid);
            if let Some(oid) = &self.branch_oid {
                if !is_oid(oid) || oid.len() != parent_oid.len() {
                    return None;
                }
                facts["branch_oid"] = json!(oid);
            }
        }
        if let Some(result) = self.staging_result {
            facts["staging_result"] = json!(result);
        }
        if let Some(cleanup) = self.cleanup {
            facts["cleanup"] = json!(cleanup);
        }
        let input = serde_json::to_vec(&facts).ok()?;
        (input.len() <= MAX_INPUT).then_some(input)
    }

    pub fn report(&self, color: crate::terminal::Color) {
        let lesson = match self
            .encode()
            .ok_or(RenderError::Failed)
            .and_then(|input| render("--render", input))
        {
            Ok(lesson) => lesson,
            Err(error) => {
                let warning = match error {
                    RenderError::Missing => crate::warning("bs-education not found")
                        .text("; install it beside the bs executable"),
                    RenderError::Failed => {
                        crate::warning("bs-education could not provide an explanation")
                    }
                };
                warning
                    .text(". The result and exit status are unchanged. Don't undo or retry just for the explanation.")
                    .report(color)
            }
        };
        let _ = writeln!(io::stderr().lock(), "{}", lesson.trim_end_matches('\n'));
    }
}

fn is_safe_branch(name: &str) -> bool {
    !matches!(name, "@" | "HEAD")
        && !name.starts_with('-')
        && !name.ends_with('.')
        && !name.contains("..")
        && !name.contains("@{")
        && name
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"~^:?*[\\".contains(&b))
        && name
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

fn is_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && value.contains(|c| c != '0')
}

enum RenderError {
    Missing,
    Failed,
}

pub(crate) fn guide(guide: &str, state: &str) -> crate::CliResult<String> {
    let input = json!({ "guide": guide, "state": state }).to_string();
    render("--guide", input.into_bytes()).map_err(|error| {
        let problem = match error {
            RenderError::Missing => "bs-education not found",
            RenderError::Failed => "bs-education could not provide this guide",
        };
        crate::warning(problem)
            .text("; install a matching bs-education beside the bs executable; see ")
            .command("bs help guide")
    })
}

fn render(mode: &str, input: Vec<u8>) -> Result<String, RenderError> {
    let executable = env::current_exe().map_err(|_| RenderError::Failed)?;
    let directory = executable.parent().ok_or(RenderError::Failed)?;
    let peer = directory.join(format!("bs-education{}", env::consts::EXE_SUFFIX));
    let metadata = fs::symlink_metadata(&peer).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => RenderError::Missing,
        _ => RenderError::Failed,
    })?;
    if !metadata.is_file() || crate::create::is_reparse_point(&metadata) {
        return Err(RenderError::Failed);
    }
    let mut child = Command::new(peer)
        .arg(mode)
        .env_clear()
        .current_dir(directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| RenderError::Failed)?;
    let Some(bytes) = exchange(&mut child, input) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(RenderError::Failed);
    };
    decode_lesson(&bytes).ok_or(RenderError::Failed)
}

fn decode_lesson(bytes: &[u8]) -> Option<String> {
    let mut decoder = serde_json::Deserializer::from_slice(bytes);
    let lesson = decoder.deserialize_map(LessonResponse).ok()?;
    decoder.end().ok()?;
    (!lesson.trim().is_empty() && lesson.chars().all(is_plain_character)).then_some(lesson)
}

fn is_plain_character(c: char) -> bool {
    let is_bidi_control = matches!(
        c,
        '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    );
    c == '\n' || (!c.is_control() && !is_bidi_control)
}

fn exchange(child: &mut Child, input: Vec<u8>) -> Option<Vec<u8>> {
    let deadline = Instant::now() + TIMEOUT;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let (send, receive) = mpsc::channel();
    // A descendant may keep a pipe open even after the companion exits.
    thread::Builder::new()
        .spawn(move || {
            let mut bytes = Vec::new();
            if stdin.write_all(&input).is_err() {
                return;
            }
            drop(stdin);
            if stdout
                .take(MAX_OUTPUT as u64 + 1)
                .read_to_end(&mut bytes)
                .is_ok()
                && bytes.len() <= MAX_OUTPUT
            {
                let _ = send.send(bytes);
            }
        })
        .ok()?;
    let bytes = receive
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()?;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().ok()? {
            return status.success().then_some(bytes);
        }
        thread::sleep(Duration::from_millis(5));
    }
    None
}

struct LessonResponse;

impl<'de> Visitor<'de> for LessonResponse {
    type Value = String;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("one lesson")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<String, M::Error> {
        if map.next_key::<String>()?.as_deref() != Some("lesson") {
            return Err(M::Error::missing_field("lesson"));
        }
        let lesson = map.next_value()?;
        if map.next_key::<String>()?.is_some() {
            return Err(M::Error::custom("unexpected field"));
        }
        Ok(lesson)
    }
}
