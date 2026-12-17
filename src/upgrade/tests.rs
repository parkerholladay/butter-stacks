use super::*;
use ownership::{Installation, receipt_for};
use serde_json::json;
use std::{fs, path::Path};

#[test]
fn selects_only_stable_versions_in_numeric_order() {
    assert!(parse_version("1.10.0") > parse_version("1.9.99"));
    for invalid in [
        "",
        "1",
        "1.2",
        "1.2.3.4",
        "1.02.3",
        "1.2.+3",
        "1.2.3-rc1",
        "1.2.3+build",
    ] {
        assert_eq!(parse_version(invalid), None, "{invalid}");
    }
}

#[test]
fn checks_and_installs_use_the_same_release_decision() {
    let installed = [1, 9, 1];
    for pinned in [false, true] {
        assert_eq!(select(installed, [1, 10, 0], pinned), Decision::Upgrade);
        assert_eq!(select(installed, installed, pinned), Decision::Current);
    }
    assert_eq!(select(installed, [1, 9, 0], false), Decision::Newer);
    assert_eq!(select(installed, [1, 9, 0], true), Decision::Downgrade);
}

#[test]
fn accepts_either_order_and_rejects_duplicate_or_incomplete_options() {
    let parse = |args: &str| {
        parse_args(
            &args
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
    };
    for args in ["--check --version v1.2.3", "--version 1.2.3 --check"] {
        let options = parse(args).unwrap();
        assert!(options.check);
        assert_eq!(options.pin.as_deref(), Some("1.2.3"));
    }
    for args in [
        "--version",
        "--version vv1.2.3",
        "--version --check",
        "--check --check",
        "--version 1.2.3 --version 2.3.4",
        "--dry-run",
        "1.2.3",
    ] {
        assert!(parse(args).is_err(), "{args}");
    }
}

#[test]
fn selects_installer_archives_only_for_supported_platforms() {
    assert_eq!(
        target("linux", "x86_64").unwrap(),
        "x86_64-unknown-linux-musl.tar.gz"
    );
    assert_eq!(
        target("macos", "aarch64").unwrap(),
        "aarch64-apple-darwin.tar.gz"
    );
    assert_eq!(
        target("windows", "x86_64").unwrap(),
        "x86_64-pc-windows-msvc.zip"
    );
    assert_eq!(
        target("linux", "aarch64").unwrap(),
        "aarch64-unknown-linux-musl.tar.gz"
    );
    assert!(target("windows", "aarch64").is_err());
    assert!(target("linux", "arm").is_err());
    assert!(target("macos", "x86_64").is_err());
}

#[test]
fn requires_one_valid_matching_checksum_and_version() {
    let target = target("linux", "x86_64").unwrap();
    let row = format!("{}  butter-v1.2.3-{target}", "a".repeat(64));
    let resolve = |text: &str| resolve_release(text, target, Some("1.2.3"));

    assert_eq!(
        resolve(&format!("other\n{row}\r\n")).unwrap().version,
        "1.2.3"
    );
    for invalid in [
        "".into(),
        format!("{row}\n{row}"),
        format!("{row}\nbad  butter-v1.2.3-{target}"),
        row.replace("1.2.3", "1.2.4"),
        row.replace("1.2.3", "1.2.3-beta"),
        row.replacen('a', "z", 1),
        row.replace("  ", " "),
    ] {
        assert!(resolve(&invalid).is_err(), "{invalid}");
    }
}

fn rejection(binary: &Path) -> String {
    Installation::inspect(binary.to_owned(), None)
        .err()
        .expect("unsafe destination accepted")
        .to_string()
}

#[test]
fn rechecks_exact_receipt_and_binary_before_publication() {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join(BINARY);
    let receipt = dir.path().join(".bs-install");
    fs::write(&binary, "original").unwrap();
    let original = receipt_for(&binary, INSTALLED).unwrap();
    fs::write(&receipt, &original).unwrap();
    let install = Installation::inspect(binary.clone(), None).unwrap();

    for invalid in [
        original.replace(INSTALLED, "0.0.0"),
        format!("{original}\n"),
        original.trim_end().to_string() + "\r\n",
    ] {
        fs::write(&receipt, invalid).unwrap();
        assert!(install.revalidate().is_err());
    }
    fs::write(&receipt, original).unwrap();
    fs::write(&binary, "different").unwrap();
    assert!(install.revalidate().is_err());
    fs::write(&receipt, receipt_for(&binary, INSTALLED).unwrap()).unwrap();
    assert!(install.revalidate().is_err());
}

#[test]
fn refuses_hard_linked_destinations() {
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join(BINARY);
    fs::write(&binary, "original").unwrap();
    fs::write(
        dir.path().join(".bs-install"),
        receipt_for(&binary, INSTALLED).unwrap(),
    )
    .unwrap();
    let alias = dir.path().join("alias");
    for destination in [&binary, &dir.path().join(".bs-install")] {
        fs::hard_link(destination, &alias).unwrap();

        assert!(Installation::inspect(binary.clone(), None).is_err());
        fs::remove_file(&alias).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_destinations_even_when_contents_match() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join(BINARY);
    let receipt = dir.path().join(".bs-install");
    fs::write(dir.path().join("original"), "original").unwrap();
    symlink("original", &binary).unwrap();
    fs::write(&receipt, receipt_for(&binary, INSTALLED).unwrap()).unwrap();
    assert!(Installation::inspect(binary.clone(), None).is_err());

    fs::remove_file(&binary).unwrap();
    fs::rename(dir.path().join("original"), &binary).unwrap();
    fs::rename(&receipt, dir.path().join("receipt")).unwrap();
    symlink("receipt", &receipt).unwrap();
    assert!(Installation::inspect(binary, None).is_err());
}

#[test]
fn recommends_cargo_only_for_matching_package_binary_and_source() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(if cfg!(windows) { "Bin" } else { "bin" });
    fs::create_dir(&dir).unwrap();
    let binary = dir.join(BINARY);
    fs::write(&binary, "original").unwrap();
    let record = |source: &str, bin: &str| {
        let package = format!("butter-stacks {INSTALLED} ({source})");
        let metadata = json!({"installs": {package: {"bins": [bin]}}});
        fs::write(root.path().join(".crates2.json"), metadata.to_string()).unwrap();
    };
    let git = format!("git+{REPOSITORY}?tag=v{INSTALLED}#abc");

    record(&git, "other");
    assert!(!rejection(&binary).contains("Cargo"));
    record("git+https://example.org/other#abc", BINARY);
    assert!(!rejection(&binary).contains("cargo install"));
    record(
        "registry+https://github.com/rust-lang/crates.io-index",
        BINARY,
    );
    let pinned = || {
        Installation::inspect(binary.clone(), Some("1.2.3"))
            .err()
            .unwrap()
            .to_string()
    };
    let registry = rejection(&binary);
    assert!(registry.contains(&root.path().display().to_string()));
    assert!(
        registry.contains(
            "cargo install --locked --root \"<root>\" --registry crates-io butter-stacks"
        )
    );
    assert!(pinned().contains("--registry crates-io --version 1.2.3 butter-stacks"));
    record(&git, BINARY);
    let git = rejection(&binary);
    assert!(git.contains(&root.path().display().to_string()));
    assert!(git.contains(&format!(
        "cargo install --locked --root \"<root>\" --git {REPOSITORY} --tag \"$TAG\" butter-stacks"
    )));
    assert!(pinned().contains("--tag v1.2.3 butter-stacks"));
    fs::write(
        dir.join(".bs-install"),
        receipt_for(&binary, INSTALLED).unwrap(),
    )
    .unwrap();
    assert!(rejection(&binary).contains("conflicting"));
}

#[cfg(unix)]
#[test]
fn uses_prefix_links_only_for_unambiguous_homebrew_advice() {
    let root = tempfile::tempdir().unwrap();
    let keg = root.path().join("Cellar/butter-stacks").join(INSTALLED);
    let binary = keg.join("bin/bs");
    let link = root.path().join("bin/bs");
    fs::create_dir_all(binary.parent().unwrap()).unwrap();
    fs::create_dir(link.parent().unwrap()).unwrap();
    fs::write(&binary, "original").unwrap();
    std::os::unix::fs::symlink(&binary, &link).unwrap();
    let record = keg.join("INSTALL_RECEIPT.json");
    let advises_brew =
        || rejection(&link).contains("brew upgrade parkerholladay/tap/butter-stacks");

    fs::write(&record, r#"{"source":{"tap":"other/tap"}}"#).unwrap();
    assert!(!advises_brew());
    fs::write(&record, r#"{"source":{"tap":"parkerholladay/tap"}}"#).unwrap();
    assert!(advises_brew());
    let wrong_version = keg.with_file_name("0.0.0");
    fs::rename(&keg, &wrong_version).unwrap();
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(wrong_version.join("bin/bs"), &link).unwrap();
    assert!(!advises_brew());
    fs::rename(&wrong_version, &keg).unwrap();
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&binary, &link).unwrap();
    let cargo = root.path().join(".crates2.json");
    let package = format!("butter-stacks {INSTALLED} (git+{REPOSITORY})");
    fs::write(
        &cargo,
        json!({"installs": {package: {"bins": [BINARY]}}}).to_string(),
    )
    .unwrap();
    assert!(!advises_brew());
    fs::remove_file(cargo).unwrap();
    let receipt = receipt_for(&binary, INSTALLED).unwrap();
    fs::write(root.path().join("bin/.bs-install"), &receipt).unwrap();
    assert!(!advises_brew());
    fs::remove_file(root.path().join("bin/.bs-install")).unwrap();
    fs::write(keg.join("bin/.bs-install"), &receipt).unwrap();
    assert!(!advises_brew());
    fs::remove_file(record).unwrap();
    assert!(Installation::inspect(link, None).is_err());
}

#[test]
fn requires_matching_tap_and_cellar_layout_for_homebrew_advice() {
    let root = tempfile::tempdir().unwrap();
    let keg = root.path().join("Cellar/butter-stacks").join(INSTALLED);
    let binary = keg.join("bin").join(BINARY);
    fs::create_dir_all(keg.join("bin")).unwrap();
    fs::write(&binary, "original").unwrap();
    let record = keg.join("INSTALL_RECEIPT.json");

    assert!(!rejection(&binary).contains("brew upgrade"));
    fs::write(&record, r#"{"source":{"tap":"other/tap"}}"#).unwrap();
    assert!(!rejection(&binary).contains("brew upgrade"));
    fs::write(&record, r#"{"source":{"tap":"parkerholladay/tap"}}"#).unwrap();
    assert!(rejection(&binary).contains("brew upgrade parkerholladay/tap/butter-stacks"));
    let elsewhere = root.path().join("other");
    fs::rename(&keg, &elsewhere).unwrap();
    assert!(!rejection(&elsewhere.join("bin").join(BINARY)).contains("brew upgrade"));
}

#[test]
fn uninstall_refuses_malformed_cargo_bins_even_with_a_valid_receipt() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("bin");
    fs::create_dir(&dir).unwrap();
    let binary = dir.join(BINARY);
    fs::write(&binary, "original").unwrap();
    fs::write(
        dir.join(".bs-install"),
        receipt_for(&binary, INSTALLED).unwrap(),
    )
    .unwrap();
    fs::write(
        root.path().join(".crates2.json"),
        json!({"installs": {"broken": {"bins": [null]}}}).to_string(),
    )
    .unwrap();

    let result = Installation::inspect_for_uninstall(binary);

    assert!(result.is_err());
}

#[test]
fn rejects_duplicate_cargo_keys_before_trusting_an_installer_receipt() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("bin");
    fs::create_dir(&dir).unwrap();
    let binary = dir.join(BINARY);
    fs::write(&binary, "original").unwrap();
    fs::write(
        dir.join(".bs-install"),
        receipt_for(&binary, INSTALLED).unwrap(),
    )
    .unwrap();
    let record = root.path().join(".crates2.json");
    let package = format!("butter-stacks {INSTALLED} (git+{REPOSITORY})");
    let installs = json!({&package: {"bins": [BINARY]}});
    for invalid in [
        format!(r#"{{"installs":{installs},"installs":{{}}}}"#),
        format!(r#"{{"installs":{{"{package}":{{"bins":["{BINARY}"],"b\u0069ns":[]}}}}}}"#),
        r#"{"installs":{},"details":[{"key":null,"key":true}]}"#.into(),
    ] {
        fs::write(&record, &invalid).unwrap();

        let result = Installation::inspect_for_uninstall(binary.clone());

        assert!(result.is_err(), "accepted {invalid}");
    }
    fs::write(
        &record,
        r#"{"installs":{},"details":[{"key":null},{"key":true}]}"#,
    )
    .unwrap();
    assert!(Installation::inspect_for_uninstall(binary).is_ok());
}

#[test]
fn rejects_conflicting_homebrew_taps_instead_of_recommending_a_package_command() {
    let root = tempfile::tempdir().unwrap();
    let keg = root.path().join("Cellar/butter-stacks").join(INSTALLED);
    let binary = keg.join("bin").join(BINARY);
    fs::create_dir_all(keg.join("bin")).unwrap();
    fs::write(&binary, "original").unwrap();
    fs::write(
        keg.join("INSTALL_RECEIPT.json"),
        r#"{"source":{"tap":"other/tap","t\u0061p":"parkerholladay/tap"}}"#,
    )
    .unwrap();

    let message = rejection(&binary);

    assert!(message.contains("cannot verify"), "{message}");
    assert!(!message.contains("brew upgrade"));
}
