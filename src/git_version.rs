use std::process::Command;

pub(super) fn require_supported_version() -> Result<(), String> {
    let output = Command::new("git")
        .arg("--version")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_IMPLICIT_WORK_TREE")
        .env_remove("GIT_PREFIX")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_QUARANTINE_PATH")
        .env_remove("GIT_NAMESPACE")
        .env_remove("GIT_GRAFT_FILE")
        .env_remove("GIT_SHALLOW_FILE")
        .env_remove("GIT_REPLACE_REF_BASE")
        .env_remove("GIT_CONFIG")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|error| {
            format!(
                "Git 2.39 or newer is required; could not run Git: {error}. Install Git 2.39+ and ensure it is on PATH"
            )
        })?;
    if !output.status.success() {
        return Err(format!(
            "could not determine Git version (exit {}): {}; install Git 2.39+ and ensure it is on PATH",
            output.status,
            escape_output(&output.stderr)
        ));
    }

    let version = String::from_utf8_lossy(&output.stdout);
    match parse_git_version(&version) {
        Some(_) if supports_git_version(&version) => Ok(()),
        Some(_) => Err(format!(
            "Git 2.39 or newer is required (detected {}); upgrade Git or adjust PATH to select Git 2.39+",
            escape_output(output.stdout.trim_ascii())
        )),
        None => Err(format!(
            "could not determine Git version from `{}`; install Git 2.39+ and ensure it is on PATH",
            escape_output(output.stdout.trim_ascii())
        )),
    }
}

fn parse_git_version(value: &str) -> Option<(u32, u32)> {
    let version = value
        .strip_prefix("git version ")?
        .split_whitespace()
        .next()?;
    let mut components = version.splitn(3, '.');
    let major = components.next()?.parse().ok()?;
    let minor = components.next()?.parse().ok()?;
    let patch = components.next()?;
    let patch_digits = patch.bytes().take_while(u8::is_ascii_digit).count();
    if patch_digits == 0 {
        return None;
    }
    let suffix = &patch[patch_digits..];
    if !suffix.is_empty() && !suffix.starts_with(['.', '-']) {
        return None;
    }
    Some((major, minor))
}

fn supports_git_version(value: &str) -> bool {
    parse_git_version(value).is_some_and(|version| version >= (2, 39))
}

fn escape_output(bytes: &[u8]) -> String {
    let mut escaped = String::new();
    for byte in bytes {
        if (0x20..=0x7e).contains(byte) && *byte != b'\\' && *byte != b'`' {
            escaped.push(*byte as char);
        } else if *byte == b'\\' {
            escaped.push_str("\\\\");
        } else {
            escaped.push_str(&format!("\\x{byte:02x}"));
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::{parse_git_version, supports_git_version};

    #[test]
    fn parses_numeric_versions_and_vendor_suffixes() {
        assert_eq!(parse_git_version("git version 2.38.9"), Some((2, 38)));
        assert_eq!(parse_git_version("git version 2.39.0"), Some((2, 39)));
        assert_eq!(
            parse_git_version("git version 2.39.0.windows.1"),
            Some((2, 39))
        );
        assert_eq!(
            parse_git_version("git version 2.56.1 Apple Git-123"),
            Some((2, 56))
        );
        assert_eq!(parse_git_version("git version 3.0.0"), Some((3, 0)));
        assert_eq!(parse_git_version("git version 2.39garbage"), None);
        assert_eq!(parse_git_version("not a version"), None);
        assert!(!supports_git_version("git version 2.38.9"));
        assert!(supports_git_version("git version 2.39.0"));
        assert!(supports_git_version("git version 3.0.0"));
    }
}
