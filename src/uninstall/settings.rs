mod lines;
#[cfg(any(windows, test))]
mod recovery;
#[cfg(windows)]
mod windows;

use crate::{CliResult, Invocation, completion, failure};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Plan {
    edits: Vec<Edit>,
    notes: Vec<String>,
    #[cfg(windows)]
    registry: Option<windows::Edit>,
}

struct Edit {
    path: PathBuf,
    original: String,
    updated: String,
    action: &'static str,
}

impl Plan {
    pub(super) fn inspect(binary: &Path) -> CliResult<Self> {
        let mut plan = Self::default();
        let executable = binary.to_str().filter(|name| {
            env::var_os("PATH").is_some_and(|path| {
                let separator = if cfg!(windows) { b';' } else { b':' };
                path.as_encoded_bytes()
                    .split(|byte| *byte == separator)
                    .any(|entry| entry == name.as_bytes())
            })
        });
        #[cfg(unix)]
        let paths = executable
            .map(|path| lines::get_path_lines(path, false))
            .unwrap_or_default();
        #[cfg(windows)]
        if let Some(binary) = executable {
            match windows::Edit::inspect(binary) {
                Ok(edit) => plan.registry = edit,
                Err(error) => plan
                    .notes
                    .push(format!("Check your user PATH manually ({error}).")),
            }
        }

        for shell in completion::SHELLS {
            let Ok((_, path, loader)) = completion::get_destination(shell) else {
                plan.notes.push(format!(
                    "Could not locate {shell} settings; check them manually."
                ));
                continue;
            };
            if !path.is_absolute()
                || (shell == "powershell"
                    && path.file_name().is_none_or(|name| name != "profile.ps1"))
            {
                plan.notes.push(format!(
                    "Check {shell} settings manually: {}",
                    path.display()
                ));
                continue;
            }
            #[cfg(unix)]
            match shell {
                "bash" | "zsh" => {
                    if !paths.is_empty() {
                        let extra = if shell == "bash" {
                            &[".bash_profile", ".bash_login", ".profile"][..]
                        } else {
                            &[".zprofile"][..]
                        };
                        for name in extra {
                            plan.inspect_file(path.with_file_name(name), "", &paths);
                        }
                    }
                    plan.inspect_file(path, loader, &paths);
                    continue;
                }
                "fish" if let Some(binary) = executable => {
                    let config = path.parent().unwrap().with_file_name("config.fish");
                    plan.inspect_file(config, "", &lines::get_path_lines(binary, true));
                }
                _ => {}
            }
            plan.inspect_file(path, loader, &[]);
        }
        Ok(plan)
    }

    fn inspect_file(&mut self, path: PathBuf, loader: &str, paths: &[String]) {
        let original = match read_profile(&path) {
            Ok((content, _)) => content,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(error) => {
                self.notes
                    .push(format!("Check {} manually ({error}).", path.display()));
                return;
            }
        };
        let (updated, has_loader, has_path) = lines::remove_lines(
            &original,
            loader,
            paths,
            lines::Shell::get_for_profile(&path),
        );
        if updated.lines().any(|line| {
            (!loader.is_empty() && line == loader) || paths.iter().any(|entry| entry == line)
        }) {
            self.notes.push(format!(
                "Kept embedded or ambiguous settings in {}; review them manually.",
                path.display()
            ));
        }
        let action = match (has_loader, has_path) {
            (true, true) => "completion loader and executable PATH entry",
            (true, false) => "completion loader",
            (false, true) => "executable PATH entry",
            (false, false) => return,
        };
        self.edits.push(Edit {
            path,
            original,
            updated,
            action,
        });
    }

    pub(super) fn describe(&self, _: &Invocation) {
        for edit in &self.edits {
            eprintln!("Remove {} from {}", edit.action, edit.path.display());
        }
        #[cfg(windows)]
        if self.registry.is_some() {
            eprintln!("Remove the executable entry from your Windows user PATH.");
        }
        for note in &self.notes {
            eprintln!("{note}");
        }
        eprintln!(
            "Other copies of bs may need shell completion reinstalled. Review custom or multiline settings and PATH directories manually."
        );
    }

    pub(super) fn apply(self, invocation: &mut Invocation) -> CliResult<()> {
        for edit in self.edits {
            let path = edit.path.display();
            edit.apply().map_err(|error| get_failure(&path, error))?;
            invocation.completed(format!("Removed {} from {path}", edit.action));
        }
        #[cfg(windows)]
        if let Some(edit) = self.registry {
            edit.apply()
                .map_err(|error| get_failure("Windows user PATH", error))?;
            invocation.completed(
                "Removed the executable from your user PATH. Sign out and back in to apply it.",
            );
        }
        Ok(())
    }
}

fn get_failure(path: impl std::fmt::Display, error: io::Error) -> crate::Diagnostic {
    failure("could not update settings")
        .text(format!(
            " in {path}: {error}. Review this setting and retry "
        ))
        .command("bs uninstall")
}

fn read_profile(path: &Path) -> io::Result<(String, fs::Metadata)> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.permissions().readonly() {
        return Err(io::Error::other("expected a writable regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(io::Error::other("multiple links"));
        }
        check_acl(path)?;
    }
    #[cfg(windows)]
    windows::check_profile(path, &metadata)?;
    let content = fs::read_to_string(path)?;
    if content.contains('\0') {
        return Err(io::Error::other("unsupported profile encoding"));
    }
    Ok((content, metadata))
}

#[cfg(target_os = "linux")]
fn check_acl(path: &Path) -> io::Result<()> {
    for (target, attr) in [
        (path, "system.posix_acl_access"),
        (path.parent().unwrap(), "system.posix_acl_default"),
    ] {
        match rustix::fs::getxattr_query(target, attr) {
            Err(rustix::io::Errno::NODATA) => {}
            Err(error) => return Err(error.into()),
            Ok(_) => return Err(io::Error::other("profile or parent has an ACL")),
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn check_acl(path: &Path) -> io::Result<()> {
    // macOS ls -e prints each extended ACL entry on a separate line.
    let result = std::process::Command::new("/bin/ls")
        .arg("-lde")
        .arg(path)
        .output()?;
    if !result.status.success()
        || !result.stderr.is_empty()
        || result.stdout.iter().filter(|&&byte| byte == b'\n').count() != 1
    {
        return Err(io::Error::other("cannot rule out an extended ACL"));
    }
    Ok(())
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn check_acl(_: &Path) -> io::Result<()> {
    Err(io::Error::other("cannot verify profile ACLs"))
}

impl Edit {
    fn apply(&self) -> io::Result<()> {
        let (current, metadata) = read_profile(&self.path)?;
        if current != self.original {
            return Err(io::Error::other("profile changed after inspection"));
        }
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::MetadataExt;
            let mut temp = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
            check_acl(temp.path())?;
            let replacement = temp.as_file().metadata()?;
            if (metadata.uid(), metadata.gid()) != (replacement.uid(), replacement.gid()) {
                return Err(io::Error::other("cannot preserve profile ownership"));
            }
            temp.write_all(self.updated.as_bytes())?;
            temp.as_file().set_permissions(metadata.permissions())?;
            temp.persist(&self.path)?;
        }
        #[cfg(windows)]
        {
            let _ = metadata;
            let stage = crate::upgrade::windows::create_profile_stage(&self.path)?.keep();
            recovery::publish(&self.path, &stage, &self.updated, windows::replace_profile)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn preserves_profiles_with_named_access_or_inherited_acls() {
        use rustix::fs::{XattrFlags, getxattr, setxattr};
        // Linux POSIX ACL v2: owner rw, named user 12345 r, group -, mask r, other -.
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, permissions, id) in [
            (1u16, 6u16, u32::MAX),
            (2, 4, 12345),
            (4, 0, u32::MAX),
            (16, 4, u32::MAX),
            (32, 0, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(permissions.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        for is_inherited in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join(".bashrc");
            fs::write(&path, "loader\n").unwrap();
            let (target, name) = if is_inherited {
                (root.path(), "system.posix_acl_default")
            } else {
                (path.as_path(), "system.posix_acl_access")
            };
            setxattr(target, name, &acl, XattrFlags::CREATE).unwrap();
            let mut plan = Plan::default();

            plan.inspect_file(path.clone(), "loader", &[]);
            assert!(
                plan.notes
                    .iter()
                    .any(|note| note.contains(".bashrc") && note.contains("ACL"))
            );
            plan.apply(&mut Invocation::default()).unwrap();

            assert_eq!(fs::read(&path).unwrap(), b"loader\n");
            let mut actual = vec![0; acl.len()];
            getxattr(target, name, &mut actual[..]).unwrap();
            assert_eq!(actual, acl);
        }
    }

    #[test]
    fn identifies_ambiguous_profiles_and_only_removes_standalone_loaders() {
        let root = tempfile::tempdir().unwrap();
        for (file, prefix, end) in [
            (".bashrc", "echo start; if true; then", "fi"),
            ("bs.fish", "if test -f a", "end"),
        ] {
            let path = root.path().join(file);
            let keep = format!("{prefix}\nloader\n{end}\n");
            fs::write(&path, format!("{keep}loader\n")).unwrap();
            let mut plan = Plan::default();

            plan.inspect_file(path.clone(), "loader", &[]);

            assert!(
                plan.notes
                    .iter()
                    .any(|note| note.contains(file) && note.contains("manually"))
            );
            assert_eq!(plan.edits[0].updated, keep);
        }
    }

    #[test]
    fn preserves_bash_loader_as_pending_function_body() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(".bashrc");
        let loader =
            "if command -v bs >/dev/null 2>&1; then source <(bs completion bash --print); fi";
        for header in [
            "setup_bs()",
            "setup_bs ( ) # comment",
            "function setup_bs",
            "function setup_bs ()",
        ] {
            fs::write(&path, format!("{header}\n{loader}\n")).unwrap();
            let mut plan = Plan::default();

            plan.inspect_file(path.clone(), loader, &[]);

            assert!(plan.edits.is_empty(), "{header}");
            assert!(
                plan.notes
                    .iter()
                    .any(|note| note.contains(".bashrc") && note.contains("manually"))
            );
        }
    }

    #[test]
    fn preserves_fish_path_inside_prefixed_blocks() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.fish");
        let paths = lines::get_path_lines("/opt/bin/bs", true);
        for prefix in ["and", "or", "not", "and not"] {
            fs::write(
                &path,
                format!(
                    "status is-interactive; {prefix} begin\nset -gx PATH /opt/bin/bs $PATH\nend\n"
                ),
            )
            .unwrap();
            let mut plan = Plan::default();

            plan.inspect_file(path.clone(), "", &paths);

            assert!(plan.edits.is_empty(), "{prefix}");
            assert!(
                plan.notes
                    .iter()
                    .any(|note| note.contains("config.fish") && note.contains("manually"))
            );
        }
    }

    #[test]
    fn stops_when_profile_changes_after_inspection() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("profile.ps1");
        fs::write(&path, "loader\n").unwrap();
        let mut plan = Plan::default();
        plan.inspect_file(path.clone(), "loader", &[]);
        assert_eq!(fs::read(&path).unwrap(), b"loader\n");
        fs::write(&path, "changed\n").unwrap();

        let error = plan.apply(&mut Invocation::default()).unwrap_err();

        assert!(error.to_string().contains("retry"));
        assert_eq!(fs::read(path).unwrap(), b"changed\n");
        assert_eq!(root.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn keeps_empty_profiles_and_preserves_bom() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("profile.ps1");
        fs::write(&path, "\u{feff}loader\r\n").unwrap();
        let mut plan = Plan::default();
        plan.inspect_file(path.clone(), "loader", &[]);

        plan.apply(&mut Invocation::default()).unwrap();

        assert_eq!(fs::read(path).unwrap(), b"\xef\xbb\xbf");
    }

    #[cfg(unix)]
    #[test]
    fn skips_links_and_preserves_permissions_on_regular_profiles() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("profile");
        let hard = root.path().join("hard");
        let link = root.path().join("link");
        fs::write(&file, "loader\n# keep").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        fs::hard_link(&file, &hard).unwrap();
        symlink(&file, &link).unwrap();
        let mut plan = Plan::default();
        plan.inspect_file(hard.clone(), "loader", &[]);
        fs::remove_file(hard).unwrap();
        plan.inspect_file(link.clone(), "loader", &[]);
        plan.inspect_file(file.clone(), "loader", &[]);

        plan.apply(&mut Invocation::default()).unwrap();

        assert!(link.is_symlink());
        assert_eq!(fs::read(&file).unwrap(), b"# keep");
        assert_eq!(
            fs::metadata(file).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
