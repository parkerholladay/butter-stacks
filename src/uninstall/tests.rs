use super::*;
use crate::upgrade::{BINARY, ownership::receipt_for};

fn create_installation(dir: &Path) -> Installation {
    let binary = dir.join(BINARY);
    fs::write(&binary, "original").unwrap();
    fs::write(
        dir.join(".bs-install"),
        receipt_for(&binary, INSTALLED).unwrap(),
    )
    .unwrap();
    Installation::inspect_for_uninstall(binary).unwrap()
}

#[test]
fn accepts_only_explicit_yes() {
    for answer in ["y\n", "Y", " yes ", "YES\r\n"] {
        assert!(is_affirmative(answer));
    }
    for answer in ["", "\n", "no", "1", "yes!", "y n"] {
        assert!(!is_affirmative(answer));
    }
}

#[test]
fn stops_before_deletion_when_the_binary_and_receipt_are_replaced_together() {
    let root = tempfile::tempdir().unwrap();
    let install = create_installation(root.path());
    fs::write(&install.binary, "new").unwrap();
    let replacement = receipt_for(&install.binary, INSTALLED).unwrap();
    fs::write(&install.receipt, &replacement).unwrap();

    let error = remove_installation(&install, &mut Invocation::default()).unwrap_err();

    assert!(error.to_string().contains("retry"));
    assert_eq!(fs::read(&install.binary).unwrap(), b"new");
    assert_eq!(fs::read_to_string(&install.receipt).unwrap(), replacement);
}

#[test]
fn preserves_changed_receipt_and_gives_manual_recovery_after_binary_removal() {
    let root = tempfile::tempdir().unwrap();
    let install = create_installation(root.path());
    fs::remove_file(&install.binary).unwrap();
    fs::write(&install.receipt, "unrelated").unwrap();

    let message = remove_receipt(&install).unwrap_err().to_string();

    assert!(message.contains("binary removed"));
    assert!(message.contains(&install.receipt.display().to_string()));
    assert!(message.contains("manually"));
    assert_eq!(fs::read(&install.receipt).unwrap(), b"unrelated");
}

#[test]
fn recommends_only_the_matching_homebrew_uninstall_command() {
    let root = tempfile::tempdir().unwrap();
    let keg = root.path().join("Cellar/butter-stacks").join(INSTALLED);
    let binary = keg.join("bin").join(BINARY);
    fs::create_dir_all(binary.parent().unwrap()).unwrap();
    fs::write(&binary, "original").unwrap();
    fs::write(
        keg.join("INSTALL_RECEIPT.json"),
        r#"{"source":{"tap":"parkerholladay/tap"}}"#,
    )
    .unwrap();

    let message = Installation::inspect_for_uninstall(binary.clone())
        .err()
        .unwrap()
        .to_string();

    assert!(message.contains("brew uninstall parkerholladay/tap/butter-stacks"));
    assert!(!message.contains("upgrade"));
    assert_eq!(fs::read(binary).unwrap(), b"original");
}

#[test]
fn windows_move_cleans_only_the_moved_executable() {
    let root = tempfile::tempdir().unwrap();
    let install = create_installation(root.path());
    let stage = tempfile::tempdir_in(root.path()).unwrap().keep();
    let other = stage.join("unrelated");
    fs::write(&other, "keep").unwrap();

    let message = move_and_clean(&install.binary, &stage)
        .unwrap()
        .unwrap()
        .to_string();

    assert!(!install.binary.exists());
    assert!(install.receipt.is_file());
    assert!(!stage.join("previous.exe").exists());
    assert_eq!(fs::read(other).unwrap(), b"keep");
    assert!(message.contains(&stage.display().to_string()));
    assert!(message.contains("when empty"));
}

#[test]
fn windows_cleanup_failure_names_the_exact_leftover_and_directory() {
    let stage = tempfile::tempdir().unwrap();
    let moved = stage.path().join("previous.exe");
    fs::create_dir(&moved).unwrap();

    let message = clean_stage(&moved, stage.path()).unwrap().to_string();

    assert!(message.contains("after bs exits"));
    assert!(message.contains(&moved.display().to_string()));
    assert!(message.contains(&format!("then {} when empty", stage.path().display())));
    assert!(moved.is_dir());
}
