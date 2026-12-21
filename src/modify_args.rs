use crate::{CliResult, warning};

#[derive(Default)]
pub(crate) struct Options {
    pub(crate) message: Option<String>,
    pub(crate) stage_all: bool,
    pub(crate) stage_update: bool,
    pub(crate) dry_run: bool,
    pub(crate) no_verify: bool,
    pub(crate) commit: bool,
    pub(crate) no_edit: bool,
    pub(crate) edit: bool,
}

pub(crate) fn parse_args(args: &[String]) -> CliResult<Options> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let unknown = || {
            warning(format!("unexpected modify argument `{arg}`"))
                .text("; see ")
                .command("bs help modify")
        };
        let short = match arg.as_str() {
            "--all" => "a",
            "--update" => "u",
            "--message" => "m",
            "--commit" => "c",
            "--no-edit" => "n",
            "--edit" | "--dry-run" | "--no-verify" => {
                let flag = match arg.as_str() {
                    "--edit" => &mut options.edit,
                    "--no-verify" => &mut options.no_verify,
                    _ => &mut options.dry_run,
                };
                if *flag {
                    return Err(warning(format!("duplicate {arg}")));
                }
                *flag = true;
                continue;
            }
            "-" => return Err(unknown()),
            _ => arg.strip_prefix('-').ok_or_else(unknown)?,
        };
        let mut flags = short.chars();
        while let Some(flag) = flags.next() {
            match flag {
                'a' | 'u' => {
                    if options.stage_all || options.stage_update {
                        return Err(warning("use only one of --all or --update"));
                    }
                    options.stage_all = flag == 'a';
                    options.stage_update = flag == 'u';
                }
                'c' if options.commit => return Err(warning("duplicate --commit")),
                'c' => options.commit = true,
                'n' if options.no_edit => return Err(warning("duplicate --no-edit")),
                'n' => options.no_edit = true,
                'm' if flags.as_str().is_empty() => {
                    if options.message.is_some() {
                        return Err(warning("duplicate --message"));
                    }
                    let message = args
                        .next()
                        .filter(|value| !value.starts_with('-'))
                        .ok_or_else(|| warning(format!("missing value for {arg}")))?;
                    options.message = Some(message.clone());
                }
                _ => return Err(unknown()),
            }
        }
    }
    if options.edit || options.no_edit {
        if options.commit {
            return Err(warning("--edit and --no-edit apply only when amending"));
        }
        if options.message.is_some() || (options.edit && options.no_edit) {
            return Err(warning("use only one of --message, --edit or --no-edit"));
        }
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_amending_with_the_current_index_and_no_message_override() {
        let options = parse_args(&[]).unwrap();

        assert!(!options.commit && !options.dry_run);
        assert!(!options.stage_all && !options.stage_update);
        assert!(!options.edit && !options.no_edit && options.message.is_none());
    }

    #[test]
    fn keeps_global_looking_values_in_the_message_slot() {
        for flag in [
            "-m",
            "--message",
            "-am",
            "-um",
            "-cm",
            "-cam",
            "-acm",
            "-ucm",
            "-cum",
        ] {
            let mut invocation = crate::Invocation::default();
            let args = ["-q", "modify", flag, "--no-color"].map(String::from);

            let local = invocation.parse(args.into()).unwrap();

            assert!(invocation.quiet && !invocation.no_color);
            assert_eq!(local, ["modify", flag, "--no-color"]);
            assert!(parse_args(&local[1..]).is_err());
        }
    }

    #[test]
    fn accepts_long_options_and_short_clusters_with_separate_messages() {
        for args in [
            vec!["--commit", "--update", "--message", "help", "--dry-run"],
            vec!["--dry-run", "-ucm", "help"],
            vec!["-cum", "help", "--dry-run"],
        ] {
            let args = args.into_iter().map(String::from).collect::<Vec<_>>();

            let options = parse_args(&args).unwrap();

            assert!(options.commit && options.stage_update && options.dry_run);
            assert_eq!(options.message.as_deref(), Some("help"));
        }
    }

    #[test]
    fn rejects_duplicates_conflicts_and_invalid_arguments() {
        for args in [
            "-aa",
            "--update -u",
            "-au",
            "-c --commit",
            "-nn",
            "--edit --edit",
            "--dry-run --dry-run",
            "-m one --message two",
            "-m",
            "-am",
            "--message -q",
            "-ma text",
            "-cmtext",
            "-aq",
            "-cn",
            "--edit -c",
            "-n --edit",
            "-nm text",
            "-m text --edit",
            "branch",
            "--",
            "-",
            "--patch",
            "-p",
        ] {
            let words = args
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();

            let result = parse_args(&words);

            assert!(result.is_err(), "{args}");
        }
    }
}
