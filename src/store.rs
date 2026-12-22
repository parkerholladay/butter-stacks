use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

use crate::{CliResult, Diagnostic, failure, terminal::Color, warning};

pub(super) const STATE_HEADER: &str = "butter-stacks-v0\n";

pub(super) fn locked() -> Diagnostic {
    warning("another butter metadata update is in progress (lock exists)")
}

pub(super) fn transact(
    common_dir: &Path,
    state_path: &Path,
    lock_name: &str,
    expected: Option<&[u8]>,
    desired: &[u8],
    color: Color,
    validate: impl Fn() -> CliResult<()>,
) -> CliResult<bool> {
    replace(
        common_dir,
        state_path,
        lock_name,
        expected,
        desired,
        color,
        (&validate, &validate),
    )
}

pub(super) fn replace(
    common_dir: &Path,
    state_path: &Path,
    lock_name: &str,
    expected: Option<&[u8]>,
    desired: &[u8],
    color: Color,
    (before_stage, before_replace): (
        impl FnOnce() -> CliResult<()>,
        impl FnOnce() -> CliResult<()>,
    ),
) -> CliResult<bool> {
    let lock = common_dir.join(lock_name);
    fs::create_dir(&lock).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            locked()
        } else {
            failure("could not create metadata lock").detail(error)
        }
    })?;

    let mut owned_temp = None;
    let result = (|| {
        let current = match fs::read(state_path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(failure("could not read tracked stacks metadata").detail(error));
            }
        };
        if current.as_deref() != expected {
            return Err("tracked stacks metadata changed during operation".into());
        }
        before_stage()?;
        if current.as_deref() == Some(desired) {
            return Ok(false);
        }

        let temp = common_dir.join(format!(".butter-stacks-{}.tmp", std::process::id()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| failure("could not create temporary metadata").detail(error))?;
        owned_temp = Some(temp.clone());
        file.write_all(desired)
            .map_err(|error| failure("could not write temporary metadata").detail(error))?;
        file.sync_all()
            .map_err(|error| failure("could not sync temporary metadata").detail(error))?;
        drop(file);
        before_replace()?;
        fs::rename(&temp, state_path)
            .map_err(|error| failure("could not replace tracked stacks metadata").detail(error))?;
        owned_temp = None;
        Ok(true)
    })();
    let temp_cleanup = owned_temp.map(fs::remove_file);
    let cleanup = fs::remove_dir(&lock);
    if let Err(error) = cleanup {
        let lock_warning = if result.is_ok() {
            warning("warning:")
                .text(" metadata operation succeeded, but ")
                .problem("could not remove its lock")
        } else {
            warning("warning: could not remove metadata lock after failure").detail(error)
        };
        eprintln!("{}", lock_warning.report(color));
    }
    if let Some(Err(error)) = temp_cleanup {
        eprintln!(
            "{}",
            warning("warning: could not remove owned temporary metadata")
                .detail(error)
                .report(color)
        );
    }
    result
}
