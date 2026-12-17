#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    fs,
    io::{self, Write},
    path::Path,
    process::Command,
};

#[cfg(windows)]
use super::windows::{Stage as TempDir, create_stage};
#[cfg(unix)]
use tempfile::TempDir;

use super::{
    BINARY, CliResult, Diagnostic, Invocation, Release, archive, failure,
    ownership::{Installation, receipt_for},
    warning,
};

fn staging_error(e: io::Error) -> Diagnostic {
    failure("cannot stage upgrade")
        .detail(e)
        .text("; check installation directory permissions and free space, then retry")
}

#[cfg(unix)]
fn create_stage(directory: &Path) -> io::Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".bs-upgrade-");
    builder.permissions(fs::Permissions::from_mode(0o700));
    builder.tempdir_in(directory)
}

fn write_receipt(path: &Path, receipt: &str) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .create_new(true)
        .write(true)
        .open(path)?
        .write_all(receipt.as_bytes())
}

pub(super) fn replace(
    install: Installation,
    release: &Release,
    invocation: &Invocation,
) -> CliResult<()> {
    let stage = create_stage(install.binary.parent().unwrap()).map_err(staging_error)?;
    let candidate = stage.path().join(BINARY);
    archive::stage(release, &candidate)?;
    #[cfg(unix)]
    {
        let mode = fs::metadata(&install.binary)
            .map_err(staging_error)?
            .permissions()
            .mode()
            & 0o777;
        fs::set_permissions(&candidate, fs::Permissions::from_mode(mode)).map_err(staging_error)?;
    }
    let output = Command::new(&candidate)
        .arg("--version")
        .output()
        .map_err(|e| {
            failure("cannot run downloaded bs")
                .detail(e)
                .text("; verify the release and retry")
        })?;
    let expected = format!("bs {}", release.version);
    if !output.status.success()
        || !str::from_utf8(&output.stdout).is_ok_and(|s| s.lines().eq([expected.as_str()]))
    {
        return Err(failure("downloaded bs failed version check").text(format!(
            "; expected {expected}; verify the release and retry"
        )));
    }
    let receipt = receipt_for(&candidate, &release.version).map_err(staging_error)?;
    write_receipt(&stage.path().join(".bs-install"), &receipt).map_err(staging_error)?;
    install.revalidate()?;
    commit(install, stage, promote, invocation)
}

struct PromotionError {
    cause: io::Error,
    moved: bool,
}

#[cfg(unix)]
fn promote(install: &Installation, stage: &Path) -> Result<(), PromotionError> {
    fs::rename(stage.join(BINARY), &install.binary).map_err(|cause| PromotionError {
        cause,
        moved: false,
    })
}

#[cfg(any(windows, test))]
fn promote_windows(install: &Installation, stage: &Path) -> Result<(), PromotionError> {
    fs::rename(&install.binary, stage.join("previous.exe")).map_err(|cause| PromotionError {
        cause,
        moved: false,
    })?;
    fs::rename(stage.join(BINARY), &install.binary)
        .map_err(|cause| PromotionError { cause, moved: true })
}

#[cfg(windows)]
use promote_windows as promote;

fn commit(
    install: Installation,
    stage: TempDir,
    promote: fn(&Installation, &Path) -> Result<(), PromotionError>,
    invocation: &Invocation,
) -> CliResult<()> {
    fs::copy(&install.receipt, stage.path().join("previous-receipt")).map_err(staging_error)?;
    fs::rename(stage.path().join(".bs-install"), &install.receipt).map_err(staging_error)?;
    if let Err(error) = promote(&install, stage.path()) {
        return Err(rollback(&install, stage, error));
    }
    let path = stage.path().display().to_string();
    if let Err(e) = stage.close() {
        let message = warning("could not clean up upgrade files")
            .detail(e)
            .text(format!("; remove {path} after bs exits"));
        eprintln!("{}", message.report(invocation.stderr()));
    }
    Ok(())
}

fn rollback(install: &Installation, stage: TempDir, error: PromotionError) -> Diagnostic {
    let message = failure("cannot replace bs").detail(error.cause);
    let mut recovery = Vec::new();
    let mut restore = |name: &str, path: &Path| {
        let backup = stage.path().join(name);
        if let Err(e) = fs::rename(&backup, path) {
            recovery.push(format!(
                "restore {} to {} after bs exits ({e})",
                backup.display(),
                path.display()
            ));
        }
    };
    if error.moved {
        restore("previous.exe", &install.binary);
    }
    restore("previous-receipt", &install.receipt);
    if recovery.is_empty() {
        message.text("; original installation restored; check permissions and retry")
    } else {
        let _ = stage.keep();
        message.text("; ").text(recovery.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::upgrade::INSTALLED;

    #[cfg(unix)]
    #[test]
    fn keeps_staged_files_private_inside_the_install_directory() {
        let root = tempfile::tempdir().unwrap();

        let stage = create_stage(root.path()).unwrap();

        assert_eq!(stage.path().parent(), Some(root.path()));
        assert_eq!(
            fs::metadata(stage.path()).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    fn fixture(root: &Path) -> (Installation, TempDir) {
        let binary = root.join(BINARY);
        fs::write(&binary, b"original").unwrap();
        fs::write(
            root.join(".bs-install"),
            receipt_for(&binary, INSTALLED).unwrap(),
        )
        .unwrap();
        let stage = create_stage(root).unwrap();
        fs::write(stage.path().join(".bs-install"), b"replacement").unwrap();
        (Installation::inspect(binary, None).unwrap(), stage)
    }

    #[test]
    fn missing_windows_candidate_restores_moved_executable_and_published_receipt() {
        let root = tempfile::tempdir().unwrap();
        let (install, stage) = fixture(root.path());
        let original = fs::read(&install.receipt).unwrap();

        let error = commit(install, stage, promote_windows, &Invocation::default()).unwrap_err();

        assert!(error.to_string().contains("restored"));
        assert!(error.to_string().contains("retry"));
        assert_eq!(fs::read(root.path().join(BINARY)).unwrap(), b"original");
        assert_eq!(fs::read(root.path().join(".bs-install")).unwrap(), original);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[test]
    fn keeps_and_identifies_only_backups_that_failed_to_restore() {
        for (block_binary, block_receipt) in [(true, false), (false, true), (true, true)] {
            let root = tempfile::tempdir().unwrap();
            let (install, stage) = fixture(root.path());
            let backup = stage.path().join("previous.exe");
            let previous = stage.path().join("previous-receipt");
            fs::rename(&install.receipt, &previous).unwrap();
            fs::rename(stage.path().join(".bs-install"), &install.receipt).unwrap();
            let error = promote_windows(&install, stage.path()).unwrap_err();
            assert!(error.moved);
            if block_binary {
                fs::create_dir(&install.binary).unwrap();
            }
            if block_receipt {
                fs::remove_file(&install.receipt).unwrap();
                fs::create_dir(&install.receipt).unwrap();
            }

            let message = rollback(&install, stage, error).to_string();

            assert!(message.contains("restore "));
            for (blocked, source, destination) in [
                (block_binary, backup, install.binary),
                (block_receipt, previous, install.receipt),
            ] {
                assert_eq!(source.is_file(), blocked);
                assert_eq!(destination.is_file(), !blocked);
                assert_eq!(message.contains(&source.display().to_string()), blocked);
                assert_eq!(
                    message.contains(&destination.display().to_string()),
                    blocked
                );
            }
        }
    }
}
