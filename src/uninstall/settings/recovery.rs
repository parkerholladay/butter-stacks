use std::{fs, io, io::Write, path::Path};

pub(super) fn publish(
    profile: &Path,
    stage: &Path,
    updated: &str,
    replace: impl FnOnce(&Path, &Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let backup = stage.join("original");
    let replacement = stage.join("updated");
    let mut file = fs::File::create_new(&replacement).map_err(|error| {
        io::Error::other(format!(
            "{error}; inspect {} and remove {} when empty",
            replacement.display(),
            stage.display()
        ))
    })?;
    let write = file.write_all(updated.as_bytes());
    drop(file);
    let result = write.and_then(|()| replace(profile, &replacement, &backup));

    let (status, files) = match result {
        Ok(()) => (None, vec![&backup]),
        Err(error) => {
            // ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 can leave the original only at backup.
            // A hard link restores it without overwriting a newly occupied profile path.
            match fs::symlink_metadata(&backup) {
                Ok(_) => {
                    if let Err(restore) = fs::hard_link(&backup, profile) {
                        return Err(io::Error::other(format!(
                            "{error}; cannot restore {} ({restore}). Recover the original manually from {}; inspect {} and remove {} only when empty",
                            profile.display(),
                            backup.display(),
                            replacement.display(),
                            stage.display()
                        )));
                    }
                    (
                        Some(format!("{error}; original profile restored")),
                        vec![&backup, &replacement],
                    )
                }
                Err(missing) if missing.kind() == io::ErrorKind::NotFound => {
                    if !profile.is_file() {
                        return Err(io::Error::other(format!(
                            "{error}; original profile and backup unavailable. Inspect {} for recovery before removing {}",
                            replacement.display(),
                            stage.display()
                        )));
                    }
                    (Some(error.to_string()), vec![&replacement])
                }
                Err(check) => {
                    return Err(io::Error::other(format!(
                        "{error}; cannot check backup ({check}); inspect {} and {} manually",
                        backup.display(),
                        replacement.display()
                    )));
                }
            }
        }
    };
    let description = status.as_deref().unwrap_or("profile updated");
    for file in files {
        if let Err(error) = fs::remove_file(file)
            && error.kind() != io::ErrorKind::NotFound
        {
            return Err(io::Error::other(format!(
                "{description}; cleanup failed ({error}); inspect {} and {} manually and remove {} when empty",
                backup.display(),
                replacement.display(),
                stage.display()
            )));
        }
    }
    fs::remove_dir(stage).map_err(|error| {
        io::Error::other(format!(
            "{description}; remove {} when empty ({error})",
            stage.display()
        ))
    })?;
    status.map_or(Ok(()), |message| Err(io::Error::other(message)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_only_the_backup_after_publishing() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile");
        let stage = tempfile::tempdir_in(root.path()).unwrap().keep();
        fs::write(&profile, "original").unwrap();
        fs::write(stage.join("other"), "keep").unwrap();

        let error = publish(&profile, &stage, "new", |profile, replacement, backup| {
            fs::rename(profile, backup)?;
            fs::rename(replacement, profile)
        })
        .unwrap_err();

        assert_eq!(fs::read(profile).unwrap(), b"new");
        assert!(!stage.join("original").exists());
        assert_eq!(fs::read(stage.join("other")).unwrap(), b"keep");
        assert!(error.to_string().contains("profile updated"));
        assert!(error.to_string().contains(&stage.display().to_string()));
    }

    #[test]
    fn restores_original_after_windows_error_1177() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile");
        let stage = tempfile::tempdir_in(root.path()).unwrap().keep();
        fs::write(&profile, "original").unwrap();

        let error = publish(&profile, &stage, "new", |profile, _, backup| {
            fs::rename(profile, backup)?;
            Err(io::Error::from_raw_os_error(1177))
        })
        .unwrap_err();

        assert!(error.to_string().contains("restored"));
        assert_eq!(fs::read(profile).unwrap(), b"original");
        assert!(!stage.exists());
    }

    #[test]
    fn keeps_and_names_backup_when_restore_would_overwrite_another_file() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile");
        let stage = tempfile::tempdir_in(root.path()).unwrap().keep();
        fs::write(&profile, "original").unwrap();

        let error = publish(&profile, &stage, "new", |profile, _, backup| {
            fs::rename(profile, backup)?;
            fs::write(profile, "unexpected")?;
            Err(io::Error::from_raw_os_error(1177))
        })
        .unwrap_err();

        assert_eq!(fs::read(profile).unwrap(), b"unexpected");
        assert_eq!(fs::read(stage.join("original")).unwrap(), b"original");
        for file in ["original", "updated"] {
            assert!(
                error
                    .to_string()
                    .contains(&stage.join(file).display().to_string())
            );
        }
    }
}
