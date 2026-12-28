use std::fmt::Display;

#[derive(Default)]
pub(crate) struct Invocation {
    pub lesson: Option<crate::education::CreateLesson>,
    pub quiet: bool,
    pub no_color: bool,
    pub no_interactive: bool,
    pub no_pager: bool,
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
                "--no-pager" => (&mut self.no_pager, "--no-pager"),
                _ => {
                    if local.is_empty()
                        && let Some(command) = crate::help::resolve_alias(&arg)
                    {
                        local.push(command.to_owned());
                        continue;
                    }
                    expects_value = matches!(
                        (local.first().map(String::as_str), arg.as_str()),
                        (Some("create"), "-m" | "-am" | "-um")
                            | (Some("squash"), "-m" | "--message")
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
                            | (Some("parent" | "children" | "info"), "-b" | "--branch")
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

#[cfg(test)]
mod tests {
    use super::Invocation;

    #[test]
    fn resolves_only_exact_command_aliases_before_protecting_values() {
        for (input, expected) in [
            ("-q c sw -am --no-color", "create sw -am --no-color"),
            ("-q m -ucm --no-color", "modify -ucm --no-color"),
            ("-q tr --parent --no-color", "track --parent --no-color"),
            (
                "-q update --version --no-color",
                "upgrade --version --no-color",
            ),
            ("-q mv -s co -- c", "move -s co -- c"),
            ("-q -- sw", "-- sw"),
            ("-q swi", "swi"),
            ("-q SW", "SW"),
            ("-q get", "get"),
            ("-q g", "g"),
        ] {
            let mut invocation = Invocation::default();
            let args = input.split_whitespace().map(String::from).collect();

            let local = invocation.parse(args).unwrap();

            assert_eq!(local.join(" "), expected);
            assert!(invocation.quiet && !invocation.no_color);
        }
    }

    #[test]
    fn extracts_globals_anywhere_before_the_separator_and_preserves_local_order() {
        for (input, retained, flags) in [
            ("--quiet ls -l", "ls -l", (true, false, false)),
            ("create -m -- -q", "create -m -- -q", (false, false, false)),
            (
                "track --parent -q",
                "track --parent -q",
                (false, false, false),
            ),
            ("ls --stack -q", "ls --stack", (true, false, false)),
            (
                "-q create --no-color api -a --no-interactive",
                "create api -a",
                (true, true, true),
            ),
            (
                "move --no-interactive -- -q",
                "move -- -q",
                (false, false, true),
            ),
            (
                "--no-color -- --quiet --no-interactive",
                "-- --quiet --no-interactive",
                (false, true, false),
            ),
            (
                "create -qq -aq -qm text",
                "create -qq -aq -qm text",
                (false, false, false),
            ),
        ] {
            let mut invocation = Invocation::default();
            let args = input.split_whitespace().map(String::from).collect();

            let local = invocation.parse(args).unwrap();

            assert_eq!(
                local,
                retained.split_whitespace().collect::<Vec<_>>(),
                "{input}"
            );
            assert_eq!(
                (
                    invocation.quiet,
                    invocation.no_color,
                    invocation.no_interactive
                ),
                flags,
                "{input}"
            );
        }
    }

    #[test]
    fn protects_exactly_one_value_after_each_value_taking_option() {
        for (command, options) in [
            ("create", "-m -am -um"),
            ("modify", "--message -m -am -um -cm -cam -acm -cum -ucm"),
            ("squash", "-m --message"),
            ("track", "--parent"),
            ("parent", "-b --branch"),
            ("children", "-b --branch"),
            ("info", "-b --branch"),
            ("upgrade", "--version"),
            ("move", "-s --source"),
            ("up", "--stack"),
            ("top", "--stack"),
            ("bottom", "--stack"),
            ("restack", "--stack"),
            ("sync", "--stack"),
        ] {
            for option in options.split_whitespace() {
                let mut invocation = Invocation::default();
                let args = ["-q", command, option, "--no-color", "--no-interactive"];

                let local = invocation.parse(args.map(String::from).into()).unwrap();

                assert_eq!(local, [command, option, "--no-color"]);
                assert!(invocation.quiet && !invocation.no_color && invocation.no_interactive);
            }
        }
    }

    #[test]
    fn respects_pager_flag_position_values_and_separator() {
        for (input, retained, disabled) in [
            ("--no-pager ls", "ls", true),
            ("ls -l --no-pager", "ls -l", true),
            ("create -m --no-pager", "create -m --no-pager", false),
            ("init -- --no-pager", "init -- --no-pager", false),
        ] {
            let mut invocation = Invocation::default();

            let args = invocation
                .parse(input.split_whitespace().map(String::from).collect())
                .unwrap();

            assert_eq!(args.join(" "), retained);
            assert_eq!(invocation.no_pager, disabled);
            assert!(!invocation.no_interactive);
        }
    }

    #[test]
    fn reports_duplicate_aliases_and_still_honors_later_color_suppression() {
        for (input, expected) in [
            ("-q ls --quiet --no-color", "duplicate --quiet"),
            ("--quiet ls -q --no-color", "duplicate --quiet"),
            ("ls -q -q --no-color", "duplicate --quiet"),
            (
                "--no-interactive ls --no-interactive --no-color",
                "duplicate --no-interactive",
            ),
            ("--no-color ls --no-color", "duplicate --no-color"),
            (
                "--no-pager ls --no-pager --no-color",
                "duplicate --no-pager",
            ),
        ] {
            let mut invocation = Invocation::default();
            let args = input.split_whitespace().map(String::from).collect();

            let error = invocation.parse(args).unwrap_err();

            assert_eq!(error.to_string(), expected);
            assert!(invocation.no_color);
        }
    }
}
