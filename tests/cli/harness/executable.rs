use super::Fixture;
use std::{fs, io, os::unix::fs::PermissionsExt, path::Path, process::Command};

pub(crate) fn install_executable(path: &Path, script: &str, mode: u32) {
    match fs::symlink_metadata(path) {
        Ok(meta) => assert!(meta.is_file(), "not a regular fixture file: {path:?}"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => panic!("inspect fixture executable {path:?}: {error}"),
    }

    // A writer opened in the harness can be inherited by another test's child, causing ETXTBSY.
    let output = Command::new("/bin/sh")
        .env_clear()
        .args([
            "-c",
            r#"printf '%s' "$1" > "$2""#,
            "install-executable",
            script,
        ])
        .arg(path)
        .output()
        .expect("run fixture executable writer");
    assert!(
        output.status.success(),
        "write fixture executable {path:?}: {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

impl Fixture {
    pub(crate) fn record_curl_calls(&mut self) {
        let curl = self.root.join("curl");
        install_executable(
            &curl,
            "#!/bin/sh\n: > \"${0%/*}/curl-called\"\nexit 1\n",
            0o755,
        );
        self.path = std::env::join_paths(
            std::iter::once(self.root.clone()).chain(std::env::split_paths(&self.path)),
        )
        .unwrap();
    }

    pub(crate) fn wrap_git(&mut self, script: &str) {
        let bin = self.root.join("git-bin");
        fs::create_dir(&bin).unwrap();
        let real_git = std::env::split_paths(&self.path)
            .map(|dir| dir.join("git"))
            .find(|path| path.is_file())
            .unwrap();
        std::os::unix::fs::symlink(real_git, bin.join("real-git")).unwrap();
        let wrapper = bin.join("git");
        install_executable(
            &wrapper,
            &format!("#!/bin/sh\n{script}\nexec real-git \"$@\"\n"),
            0o755,
        );
        self.path =
            std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&self.path)))
                .unwrap();
    }
}
