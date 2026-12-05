use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
};

pub(super) const STATE_HEADER: &str = "butter-stacks-v0\n";

pub(super) fn transact(
    common_dir: &Path,
    state_path: &Path,
    lock_name: &str,
    expected: Option<&[u8]>,
    desired: &[u8],
    validate: impl Fn() -> Result<(), String>,
) -> Result<bool, String> {
    let lock = common_dir.join(lock_name);
    fs::create_dir(&lock).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            "another butter metadata update is in progress (lock exists)".to_owned()
        } else {
            format!("could not create metadata lock: {error}")
        }
    })?;

    let mut owned_temp = None;
    let result = (|| {
        let current = match fs::read(state_path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(format!("could not read tracked stacks metadata: {error}")),
        };
        if current.as_deref() != expected {
            return Err("tracked stacks metadata changed during operation".to_owned());
        }
        validate()?;
        if current.as_deref() == Some(desired) {
            return Ok(false);
        }

        let temp = common_dir.join(format!(".butter-stacks-{}.tmp", std::process::id()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| format!("could not create temporary metadata: {error}"))?;
        owned_temp = Some(temp.clone());
        file.write_all(desired)
            .map_err(|error| format!("could not write temporary metadata: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("could not sync temporary metadata: {error}"))?;
        drop(file);
        validate()?;
        fs::rename(&temp, state_path)
            .map_err(|error| format!("could not replace tracked stacks metadata: {error}"))?;
        owned_temp = None;
        Ok(true)
    })();
    let temp_cleanup = owned_temp.map(fs::remove_file);
    let cleanup = fs::remove_dir(&lock);
    match (result, cleanup) {
        (Err(error), Err(cleanup_error)) => {
            eprintln!(
                "butter: warning: could not remove metadata lock after failure: {cleanup_error}"
            );
            if let Some(Err(temp_error)) = temp_cleanup {
                eprintln!(
                    "butter: warning: could not remove owned temporary metadata: {temp_error}"
                );
            }
            Err(error)
        }
        (Err(error), Ok(())) => {
            if let Some(Err(temp_error)) = temp_cleanup {
                eprintln!(
                    "butter: warning: could not remove owned temporary metadata: {temp_error}"
                );
            }
            Err(error)
        }
        (Ok(committed), Err(_)) => {
            eprintln!(
                "butter: warning: metadata operation succeeded, but could not remove its lock"
            );
            Ok(committed)
        }
        (Ok(committed), Ok(())) => {
            if let Some(Err(temp_error)) = temp_cleanup {
                eprintln!(
                    "butter: warning: could not remove owned temporary metadata: {temp_error}"
                );
            }
            Ok(committed)
        }
    }
}
