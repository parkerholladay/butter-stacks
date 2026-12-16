use std::fmt::Display;

#[derive(Default)]
pub(crate) struct Invocation {
    pub quiet: bool,
    pub no_color: bool,
    pub no_interactive: bool,
    progress: Vec<String>,
    pending_switch: Option<usize>,
}

impl Invocation {
    pub fn parse(&mut self, args: Vec<String>) -> crate::CliResult<Vec<String>> {
        let mut duplicate = None;
        let mut local = Vec::new();
        let mut args = args.into_iter();
        let mut expects_value = false;
        while let Some(arg) = args.next() {
            if arg == "--" {
                local.push(arg);
                local.extend(args);
                break;
            }
            if expects_value {
                local.push(arg);
                expects_value = false;
                continue;
            }
            let (flag, name) = match arg.as_str() {
                "-q" | "--quiet" => (&mut self.quiet, "--quiet"),
                "--no-color" => (&mut self.no_color, "--no-color"),
                "--no-interactive" => (&mut self.no_interactive, "--no-interactive"),
                _ => {
                    expects_value = matches!(
                        (local.first().map(String::as_str), arg.as_str()),
                        (Some("create"), "-m" | "-am" | "-um")
                            | (
                                Some("modify"),
                                "--message"
                                    | "-m"
                                    | "-am"
                                    | "-um"
                                    | "-cm"
                                    | "-cam"
                                    | "-acm"
                                    | "-cum"
                                    | "-ucm"
                            )
                            | (Some("track"), "--parent")
                            | (Some("upgrade"), "--version")
                            | (Some("move"), "-s" | "--source")
                            | (
                                Some("up" | "top" | "bottom" | "restack" | "sync"),
                                "--stack"
                            )
                    );
                    local.push(arg);
                    continue;
                }
            };
            if *flag {
                duplicate.get_or_insert(name);
            }
            *flag = true;
        }
        if let Some(name) = duplicate {
            return Err(crate::warning(format!("duplicate {name}")));
        }
        Ok(local)
    }

    pub fn status(&self, message: impl Display) {
        if !self.quiet {
            println!("{message}");
        }
    }

    pub fn completed(&mut self, message: impl Display) {
        if self.quiet {
            self.progress.push(message.to_string());
        } else {
            println!("{message}");
        }
    }

    pub fn checkpoint(&self) -> usize {
        self.progress.len()
    }

    pub fn remember_switch(&mut self, branch: String) {
        self.clear_switch();
        self.pending_switch = Some(self.progress.len());
        self.progress.push(format!("switched to {branch}"));
    }

    pub fn clear_switch(&mut self) {
        if let Some(index) = self.pending_switch.take() {
            self.progress.remove(index);
        }
    }

    pub fn discard_since(&mut self, checkpoint: usize) {
        self.pending_switch = self.pending_switch.filter(|&index| index < checkpoint);
        self.progress.truncate(checkpoint);
    }

    pub fn report_failure(&self) {
        for message in &self.progress {
            eprintln!("{message}");
        }
    }
}
