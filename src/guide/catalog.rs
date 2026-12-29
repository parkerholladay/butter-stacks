pub(crate) struct Guide {
    pub id: &'static str,
    pub description: &'static str,
    pub commands: &'static [&'static str],
    #[allow(dead_code)]
    pub techniques: &'static [&'static str],
    #[allow(dead_code)]
    pub related: &'static [&'static str],
}

impl Guide {
    pub fn listing(&self) -> String {
        format!("bs guide {}  {}", self.id, self.description)
    }
}

pub enum Block {
    Text(&'static str),
    Command(&'static str),
}

include!(concat!(env!("OUT_DIR"), "/guides.rs"));
