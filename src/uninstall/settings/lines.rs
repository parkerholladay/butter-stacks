#[derive(Clone, Copy, PartialEq)]
pub(super) enum Shell {
    Sh,
    Fish,
    Pwsh,
}

impl Shell {
    pub(super) fn get_for_profile(path: &std::path::Path) -> Self {
        match path.extension().and_then(|ext| ext.to_str()) {
            Some("fish") => Self::Fish,
            Some("ps1") => Self::Pwsh,
            _ => Self::Sh,
        }
    }
}

pub(super) fn remove_lines(
    input: &str,
    loader: &str,
    paths: &[String],
    shell: Shell,
) -> (String, bool, bool) {
    let mut has_loader = false;
    let mut has_path = false;
    let mut output = String::with_capacity(input.len());
    let body = input.strip_prefix('\u{feff}').unwrap_or(input);
    output.push_str(&input[..input.len() - body.len()]);
    let mut remaining = body;
    let mut blocks = Vec::new();
    for raw in body.split_inclusive('\n') {
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if blocks.is_empty() && !loader.is_empty() && line == loader {
            has_loader = true;
        } else if blocks.is_empty() && paths.iter().any(|path| path == line) {
            has_path = true;
        } else {
            if !track_blocks(line, shell, &mut blocks) {
                output.push_str(remaining);
                break;
            }
            output.push_str(raw);
        }
        remaining = &remaining[raw.len()..];
    }
    (output, has_loader, has_path)
}

// Only resume after simple, balanced blocks. Leave the rest for manual review
// once a continuation, multiline literal or uncertain construct appears.
fn track_blocks(line: &str, shell: Shell, blocks: &mut Vec<&'static str>) -> bool {
    let mut syntax = String::new();
    let mut quote = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '#'
            && quote.is_none()
            && (syntax.is_empty() || syntax.ends_with(char::is_whitespace))
        {
            break;
        }
        if c == '`' {
            return false;
        }
        if c == '\\' && shell != Shell::Pwsh && (quote != Some('\'') || shell == Shell::Fish) {
            if chars.next().is_none() {
                return false;
            }
            syntax.push('_');
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_none() {
            if matches!(c, '\'' | '"') {
                quote = Some(c);
                syntax.push('_');
            } else {
                syntax.push(c);
            }
        }
    }
    let syntax = syntax.trim();
    if quote.is_some()
        || syntax.contains("<<")
        || syntax.contains("<#")
        || syntax.ends_with(['|', '&'])
        || syntax.matches('(').count() > syntax.matches(')').count()
        || syntax.matches('{').count() != syntax.matches('}').count()
    {
        return false;
    }
    if shell == Shell::Pwsh {
        return true;
    }
    for command in syntax.split([';', '|', '&']) {
        let mut words = command.split_ascii_whitespace();
        let mut first = words.next();
        if shell == Shell::Sh && matches!(first, Some("then" | "else" | "do")) && blocks.is_empty()
        {
            return false;
        }
        if shell == Shell::Sh && matches!(first, Some("then" | "else" | "do" | "!")) {
            first = words.next();
        }
        if shell == Shell::Sh
            && ((first == Some("function") && words.clone().count() == 1)
                || command
                    .trim_end()
                    .strip_suffix(')')
                    .is_some_and(|head| head.trim_end().ends_with('(') && !head.contains('=')))
        {
            // The next compound command may itself be the function body.
            return false;
        }
        while shell == Shell::Fish && matches!(first, Some("and" | "or" | "not" | "!" | "time")) {
            first = words.next();
        }
        let Some(keyword) = first else { continue };
        match (shell, keyword) {
            (Shell::Fish, "if" | "while" | "for" | "function" | "switch" | "begin") => {
                blocks.push("end")
            }
            (Shell::Sh, "if") => blocks.push("fi"),
            (Shell::Sh, "case") => blocks.push("esac"),
            (Shell::Sh, "while" | "until" | "for" | "select") => blocks.push("done"),
            (Shell::Sh, "fi" | "done" | "esac") | (Shell::Fish, "end")
                if words.next().is_some() || blocks.last() != Some(&keyword) =>
            {
                return false;
            }
            (Shell::Sh, "fi" | "done" | "esac") | (Shell::Fish, "end") => {
                blocks.pop();
            }
            _ => {}
        }
        if blocks.len() > 16 {
            return false;
        }
    }
    true
}

#[cfg(any(unix, test))]
pub(super) fn get_path_lines(binary: &str, fish: bool) -> Vec<String> {
    if binary.contains(':') || binary.chars().any(char::is_control) {
        return Vec::new();
    }
    let quoted = if fish {
        binary.replace('\\', "\\\\").replace('\'', "\\'")
    } else {
        binary.replace('\'', "'\\''")
    };
    let mut lines = Vec::new();
    let mut literals = vec![format!("'{quoted}'")];
    if binary
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/._+-".contains(&b))
    {
        literals.push(binary.to_owned());
    }
    if !binary.contains(['$', '`', '"', '\\', '!']) {
        literals.push(format!("\"{binary}\""));
        if !fish {
            for prefix in ["export PATH=", "PATH="] {
                lines.push(format!("{prefix}\"{binary}:$PATH\""));
                lines.push(format!("{prefix}\"$PATH:{binary}\""));
            }
        }
    }
    if fish {
        lines.push(format!(
            "contains -- '{quoted}' $PATH; or set -gx PATH '{quoted}' $PATH"
        ));
        for literal in literals {
            lines.push(format!("set -gx PATH {literal} $PATH"));
            lines.push(format!("set -gx PATH $PATH {literal}"));
        }
    } else {
        lines.push(format!(
            "case \":$PATH:\" in *':{quoted}:'*) ;; *) export PATH='{quoted}':\"$PATH\" ;; esac"
        ));
        for literal in literals {
            for path in ["$PATH", "\"$PATH\""] {
                for prefix in ["export PATH=", "PATH="] {
                    lines.push(format!("{prefix}{literal}:{path}"));
                    lines.push(format!("{prefix}{path}:{literal}"));
                }
            }
        }
    }
    lines
}

#[cfg(any(windows, test))]
pub(super) fn remove_windows_entry(raw: &str, binary: &str) -> String {
    raw.split(';')
        .filter(|entry| *entry != binary)
        .collect::<Vec<_>>()
        .join(";")
}

#[cfg(test)]
mod tests {
    use super::*;

    const BINARY: &str = "/opt/bin/bs";
    const LOADER: &str = "bs completion bash --print";

    #[test]
    fn removes_only_literal_executable_entries_and_exact_loaders() {
        let keep = format!(
            "\u{feff}# user\r\nexport PATH=\"/opt/bin:$PATH\"\nexport PATH=\"$HOME/bin/bs:$PATH\"\n{LOADER} # modified\n"
        );
        let input = format!(
            "{keep}export PATH=\"{BINARY}:$PATH\"\r\nPATH=$PATH:{BINARY}\n{LOADER}\r\n# last"
        );

        let (result, _, _) =
            remove_lines(&input, LOADER, &get_path_lines(BINARY, false), Shell::Sh);

        assert_eq!(result, format!("{keep}# last"));
        assert!(
            remove_lines(&input, LOADER, &[], Shell::Sh)
                .0
                .contains(BINARY)
        );
    }

    #[test]
    fn removes_installer_and_fish_forms_without_touching_neighbors() {
        let sh = "case \":$PATH:\" in *':/opt/bin/bs:'*) ;; *) export PATH='/opt/bin/bs':\"$PATH\" ;; esac\n";
        let fish = "contains -- '/opt/bin/bs' $PATH; or set -gx PATH '/opt/bin/bs' $PATH\nset -gx PATH $PATH /opt/bin/bs\nset -gx PATH /opt/bin/bs2 $PATH\n";

        let (cleaned, _, _) =
            remove_lines(fish, LOADER, &get_path_lines(BINARY, true), Shell::Fish);

        assert_eq!(cleaned, "set -gx PATH /opt/bin/bs2 $PATH\n");
        assert_eq!(
            remove_lines(sh, LOADER, &get_path_lines(BINARY, false), Shell::Sh).0,
            ""
        );
    }

    #[test]
    fn preserves_embedded_examples_and_ambiguous_values() {
        for prefix in [
            "echo \\\n",
            "cat <<EOF\nexample\n",
            "x='\n",
            "<#\n",
            "if true; then\n",
        ] {
            let input = format!("{prefix}{LOADER}\nexport PATH=\"{BINARY}:$PATH\"\n");

            let (result, _, _) =
                remove_lines(&input, LOADER, &get_path_lines(BINARY, false), Shell::Sh);

            assert_eq!(result, input);
        }
        assert!(
            !get_path_lines("/$VAR/bs", false).contains(&"export PATH=\"/$VAR/bs:$PATH\"".into())
        );
    }

    #[test]
    fn preserves_commands_inside_compounds() {
        for prefix in [
            "echo start; if true; then",
            "setup() { # comment",
            "if\ttrue; then",
        ] {
            let input = format!("{prefix}\n# keep\r\n{LOADER}\nexport PATH=\"{BINARY}:$PATH\"\n");

            let (result, _, _) =
                remove_lines(&input, LOADER, &get_path_lines(BINARY, false), Shell::Sh);

            assert_eq!(result, input);
        }
    }

    #[test]
    fn resumes_after_complete_commands_and_prompt_escapes() {
        for prefix in [
            "if [ -f \"$HOME/.aliases\" ]; then . \"$HOME/.aliases\"; fi",
            "if true; then\n  echo hello\nfi",
            "case \"$TERM\" in\n  xterm*) echo hello ;;\nesac",
            r"PS1='\u@\h:\w\$ '",
            r#"$env:HOME = "C:\Users\me""#,
        ] {
            let input = format!("{prefix}\n{LOADER}\nexport PATH=\"{BINARY}:$PATH\"\n");

            let (result, _, _) =
                remove_lines(&input, LOADER, &get_path_lines(BINARY, false), Shell::Sh);

            assert_eq!(result, format!("{prefix}\n"));
        }
    }

    #[test]
    fn distinguishes_windows_paths_from_powershell_multiline_examples() {
        let prefix = "$dir = 'C:\\Users\\me\\'\r\n";
        let keep = format!("$example = @\"\r\n{LOADER}\r\n\"@\r\n");
        let input = format!("{prefix}{LOADER}\r\n{keep}");

        let (result, _, _) = remove_lines(&input, LOADER, &[], Shell::Pwsh);

        assert_eq!(result, format!("{prefix}{keep}"));
    }

    #[test]
    fn retains_empty_windows_segments_and_unexpanded_references() {
        let binary = r"C:\bin\bs.exe";
        let raw = format!(r";{binary};C:\bin;;%USERPROFILE%\bs.exe;{binary};");

        let result = remove_windows_entry(&raw, binary);

        assert_eq!(result, r";C:\bin;;%USERPROFILE%\bs.exe;");
    }
}
